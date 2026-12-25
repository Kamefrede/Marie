//! The run's sound on the Vita. A decode thread streams each file into the mixer's rings, and a mixer thread pulls
//! 512-frame grains into `sceAudioOut`. The two share no lock.
//!
//! Each record of the grain log is the engine frame whose commands were sent last (u32 LE), the grain's frame count
//! (u32 LE), then its stereo samples (i16 LE).

use std::io::{self, Write};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use std::borrow::Cow;

use audio::{Channel, Fed, Feeder, Meter, Streamed};
use engine::{Audio, SystemSe};
use format::libp::Entry;
use platform_vita::{Archives, AudioOut, log, place_current_thread};
use res::{Source as _, Vfs};

use crate::outage::Outage;

const RATE: u32 = 44_100;
/// Smaller grains run dry when the CPU is busy.
const GRAIN: usize = 512;
const GRAIN_TIME: Duration = Duration::from_micros(GRAIN as u64 * 1_000_000 / RATE as u64);
const CORE_1: i32 = 0x20000;
const CORE_2: i32 = 0x40000;
const MIXER_PRIORITY: i32 = 64;
const DECODE_PRIORITY: i32 = 120;
const CHUNK: u64 = 16 * 1024;

pub struct Sound {
    commands: mpsc::Sender<Audio>,
    frame: Arc<AtomicU32>,
    meter: Meter,
    voices_to_open: Arc<AtomicU32>,
    tracks_to_open: Arc<AtomicU32>,
    voice_ms: Arc<AtomicU32>,
    problems: mpsc::Receiver<Problem>,
    logged: [u64; audio::CHANNELS.len()],
}

pub struct Problem {
    pub about: String,
    pub line: String,
}

impl Sound {
    pub fn start(
        vfs: Arc<Vfs<Archives>>,
        mut grains: Option<impl Write + Send + 'static>,
    ) -> Result<Self, String> {
        let keys = SystemSe::ALL.map(SystemSe::key);
        let (clips, problems) = audio::system_se::load(&keys, RATE, |path| {
            let entry = vfs
                .lookup(path)
                .ok_or_else(|| format!("{path} is not mounted"))?;
            vfs.read(
                entry,
                0,
                usize::try_from(entry.read_len()).map_err(|error| error.to_string())?,
            )
        });
        let (tell, told) = mpsc::channel();
        for problem in problems {
            drop(tell.send(Problem {
                about: problem.clone(),
                line: format!("system sound: {problem}"),
            }));
        }
        let (feeder, mut mixer) = audio::mixer(RATE, clips, audio::Volumes::PC);
        let meter = feeder.meter();
        let (commands, received) = mpsc::channel();
        let grains_out = Arc::new(AtomicU32::new(0));
        let voices_to_open = Arc::new(AtomicU32::new(0));
        let tracks_to_open = Arc::new(AtomicU32::new(0));
        let voice_ms = Arc::new(AtomicU32::new(0));
        let mut decoder = Decoder {
            vfs,
            preview: None,
            feeder,
            streams: Vec::new(),
            grains_out: Arc::clone(&grains_out),
            voices_to_open: Arc::clone(&voices_to_open),
            tracks_to_open: Arc::clone(&tracks_to_open),
            voice_ms: Arc::clone(&voice_ms),
            tell: tell.clone(),
        };
        std::thread::spawn(move || {
            if let Err(error) = place_current_thread(CORE_1, DECODE_PRIORITY) {
                log(&format!("marie: audio decode placement: {error}"));
            }
            platform_vita::site(c"audio decode");
            decoder.run(&received);
        });
        let mut output = Some(AudioOut::open(GRAIN, RATE).map_err(|error| error.to_string())?);
        let frame = Arc::new(AtomicU32::new(0));
        let mixed_frame = Arc::clone(&frame);
        std::thread::spawn(move || {
            if let Err(error) = place_current_thread(CORE_2, MIXER_PRIORITY) {
                log(&format!("marie: mixer placement: {error}"));
            }
            platform_vita::site(c"audio mixer");
            let mut grain = vec![0; GRAIN * 2];
            let mut outage = Outage::default();
            loop {
                mixer.mix(&mut grain);
                grains_out.fetch_add(1, Ordering::Relaxed);
                if let Some(log_file) = &mut grains
                    && let Err(error) =
                        log_grain(log_file, mixed_frame.load(Ordering::Relaxed), &grain)
                {
                    log(&format!("marie: grain log: {error}"));
                    grains = None;
                }
                let Some(error) = output
                    .as_ref()
                    .and_then(|output| output.output(&grain).err())
                    .map(|error| error.to_string())
                    .or_else(|| output.is_none().then(|| "no port".to_owned()))
                else {
                    outage.passed();
                    continue;
                };
                if outage.tells() {
                    drop(tell.send(Problem {
                        about: "audio out".to_owned(),
                        line: format!("audio out: {error}"),
                    }));
                }
                if outage.failed() {
                    // The old port is closed first, because the system has one of this type.
                    drop(output.take());
                    output = AudioOut::open(GRAIN, RATE)
                        .inspect_err(|error| log(&format!("marie: audio port: {error}")))
                        .ok();
                }
                // Sleeps for the time the port would have taken. Without it the mixer would run through the voices at
                // once.
                std::thread::sleep(GRAIN_TIME);
            }
        });
        Ok(Self {
            commands,
            frame,
            meter,
            voices_to_open,
            tracks_to_open,
            voice_ms,
            problems: told,
            logged: [0; audio::CHANNELS.len()],
        })
    }

    pub fn play(&self, frame: u32, commands: Vec<Audio>) {
        self.frame.store(frame, Ordering::Relaxed);
        for command in commands {
            if matches!(command, Audio::Voice { .. }) {
                self.voices_to_open.fetch_add(1, Ordering::Relaxed);
            }
            if is_track(&command) {
                self.tracks_to_open.fetch_add(1, Ordering::Relaxed);
            }
            drop(self.commands.send(command));
        }
    }

    pub fn voice(&self) -> bool {
        self.voices_to_open.load(Ordering::Acquire) > 0 || self.meter.sounds(Channel::Voice)
    }

    pub fn voice_clock(&self) -> Option<engine::VoiceClock> {
        let opened = self.voices_to_open.load(Ordering::Acquire) == 0;
        let length_ms = self.voice_ms.load(Ordering::Acquire);
        let played = self.meter.played(Channel::Voice);
        (opened && length_ms > 0).then(|| engine::VoiceClock {
            played_ms: audio::frames_millis(played as u64, RATE),
            length_ms: length_ms.into(),
        })
    }

    pub fn music(&self) -> bool {
        self.tracks_to_open.load(Ordering::Acquire) > 0 || self.meter.sounds(Channel::Bgm)
    }

    pub fn problems(&self) -> impl Iterator<Item = Problem> + '_ {
        self.problems.try_iter()
    }

    pub fn underruns(&self) -> u64 {
        self.meter.underruns()
    }

    pub fn log_underruns(
        &mut self,
        out: &mut impl Write,
        frame: u64,
        step_us: u64,
        submit_us: u64,
    ) -> io::Result<()> {
        for ((channel, starved), logged) in self.meter.starved().into_iter().zip(&mut self.logged) {
            if starved == *logged {
                continue;
            }
            let queued = self.meter.queued(channel);
            writeln!(
                out,
                "{frame},{channel:?},{},{queued},{step_us},{submit_us}",
                starved - *logged
            )?;
            *logged = starved;
            out.flush()?;
        }
        Ok(())
    }
}

fn log_grain(out: &mut impl Write, frame: u32, grain: &[i16]) -> io::Result<()> {
    let frames = u32::try_from(grain.len() / 2).map_err(io::Error::other)?;
    out.write_all(&frame.to_le_bytes())?;
    out.write_all(&frames.to_le_bytes())?;
    let bytes: Vec<u8> = grain
        .iter()
        .flat_map(|sample| sample.to_le_bytes())
        .collect();
    out.write_all(&bytes)?;
    // The mixer thread never ends, so its log is never dropped, and a grain left in the buffer would not reach the
    // file.
    out.flush()
}

struct Stream {
    path: String,
    source: Source,
    track: Streamed,
    fill: Fill,
    playing: bool,
}

enum Source {
    Archive(Entry),
    Memory(Arc<[u8]>),
}

impl Source {
    fn size(&self) -> u64 {
        match self {
            Self::Archive(entry) => u64::from(entry.size),
            Self::Memory(bytes) => bytes.len() as u64,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Fill {
    Empty,
    Held,
    Open,
}

struct Decoder {
    vfs: Arc<Vfs<Archives>>,
    preview: Option<Arc<[u8]>>,
    feeder: Feeder,
    streams: Vec<Stream>,
    grains_out: Arc<AtomicU32>,
    voices_to_open: Arc<AtomicU32>,
    tracks_to_open: Arc<AtomicU32>,
    voice_ms: Arc<AtomicU32>,
    tell: mpsc::Sender<Problem>,
}

const fn is_track(command: &Audio) -> bool {
    matches!(command, Audio::Music { src: Some(_), .. })
}

impl Decoder {
    /// Takes every waiting command before it decodes a step of one file, so a stop or a new file never waits for
    /// another file to fill.
    fn run(&mut self, commands: &mpsc::Receiver<Audio>) {
        let mut voices = 0;
        let mut tracks = 0;
        let mut idle = false;
        loop {
            let first = if idle {
                match commands.recv_timeout(Duration::from_millis(10)) {
                    Ok(command) => Some(command),
                    Err(mpsc::RecvTimeoutError::Timeout) => None,
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                }
            } else {
                None
            };
            for command in first.into_iter().chain(commands.try_iter()) {
                voices += u32::from(matches!(command, Audio::Voice { .. }));
                tracks += u32::from(is_track(&command));
                if let Err(error) = self.apply(command) {
                    drop(self.tell.send(Problem {
                        line: format!("sound: {error}"),
                        about: error,
                    }));
                }
            }
            idle = !self.feed_next();
            if voices > 0 && !self.opening(Channel::Voice) {
                let ms = self.measure_voice().unwrap_or_else(|error| {
                    log(&format!("marie: voice length: {error}"));
                    0
                });
                self.voice_ms.store(ms, Ordering::Release);
                self.voices_to_open.fetch_sub(voices, Ordering::Release);
                voices = 0;
            }
            if tracks > 0 && !self.opening(Channel::Bgm) {
                self.tracks_to_open.fetch_sub(tracks, Ordering::Release);
                tracks = 0;
            }
        }
    }

    fn opening(&self, channel: Channel) -> bool {
        self.streams.iter().any(|stream| {
            stream.track.channel == channel && stream.playing && stream.fill != Fill::Open
        })
    }

    fn feed_next(&mut self) -> bool {
        let mut playing: Vec<&mut Stream> = self
            .streams
            .iter_mut()
            .filter(|stream| stream.playing)
            .collect();
        let needs = playing
            .iter()
            .map(|stream| (stream.track.channel, stream.fill == Fill::Open));
        let Some((index, target)) = audio::next_feed(&self.feeder, needs) else {
            return false;
        };
        let stream = &mut *playing[index];
        let opened = stream.fill == Fill::Open;
        stream.playing =
            feed(&self.vfs, &mut self.feeder, stream, target).unwrap_or_else(|error| {
                drop(self.tell.send(Problem {
                    line: format!("sound {}: {error}", stream.path),
                    about: stream.path.clone(),
                }));
                self.feeder.stop(stream.track.channel);
                false
            });
        if stream.fill == Fill::Open && !opened {
            log(&format!(
                "marie: sound {:?} opens at grain {}",
                stream.track.channel,
                self.grains_out.load(Ordering::Relaxed)
            ));
        }
        true
    }

    fn apply(&mut self, command: Audio) -> Result<(), String> {
        if let Some((channel, frames)) = command.stop(RATE) {
            self.fade_stop(channel, frames);
            return Ok(());
        }
        let (looping, rises) = (command.loops(), command.rises());
        if let Audio::Se { cut_ms, .. } = command {
            self.make_way_for_effect(cut_ms);
        }
        let mut voice_volumes = None;
        let (channel, path, volume, fade) = match command {
            Audio::Volumes(volumes) => {
                self.feeder.set_volumes(volumes);
                return Ok(());
            }
            Audio::MusicHold { held } => {
                self.feeder.hold(Channel::Bgm, held);
                return Ok(());
            }
            Audio::MusicMark => {
                self.feeder.mark(Channel::Bgm);
                return Ok(());
            }
            Audio::MusicStop { .. }
            | Audio::SeStop { .. }
            | Audio::VoiceStop { .. }
            | Audio::PreviewStop => {
                return Ok(());
            }
            Audio::System(sound) => {
                return self.one_shot(sound as usize);
            }
            Audio::Picture { path } => (Channel::Se, Some(path), Some(1.0), 0),
            Audio::Se {
                src,
                volume,
                rise_ms,
                ..
            } => (
                Channel::Se,
                Some(format!("data/se/{src}.ogg")),
                Some(volume),
                audio::millis_frames(rise_ms, RATE),
            ),
            // A key wait may have faded the channel to 0, and a new voice plays at full volume.
            Audio::Voice { name, volumes } => {
                voice_volumes = volumes;
                (
                    Channel::Voice,
                    name.get(2..4)
                        .map(|folder| format!("data/voice/{folder}/{name}.ogg")),
                    Some(1.0),
                    0,
                )
            }
            Audio::Music {
                src,
                volume,
                fade,
                rise_ms,
                ..
            } => (
                Channel::Bgm,
                src.map(|src| format!("data/bgm/{src}.ogg")),
                volume,
                if rise_ms > 0 {
                    audio::millis_frames(rise_ms, RATE)
                } else {
                    audio::fade_frames(fade, RATE)
                },
            ),
            // The clip of the sound effect test comes after the screen sounds.
            Audio::SeTest => {
                return self.one_shot(SystemSe::ALL.len());
            }
            Audio::Preview { path } => {
                return self.play_preview(&path);
            }
        };
        self.make_way(channel, path.as_deref(), voice_volumes);
        match volume {
            Some(volume) if rises => self.feeder.rise(channel, volume, fade),
            Some(volume) => self.feeder.fade(channel, volume, fade),
            None => {}
        }
        let Some(path) = path else {
            return Ok(());
        };
        self.open(channel, &path, looping);
        Ok(())
    }

    fn make_way(
        &mut self,
        channel: Channel,
        path: Option<&str>,
        voice_volumes: Option<audio::Volumes>,
    ) {
        let set_aside = match (channel, path) {
            (Channel::Bgm, Some(track)) => self.feeder.set_music_aside(track),
            (Channel::Voice, Some(voice)) => self.feeder.set_voice_aside(voice, voice_volumes),
            (Channel::Voice, None) => {
                if let Some(volumes) = voice_volumes {
                    self.feeder.set_volumes(volumes);
                }
                false
            }
            _ => false,
        };
        if set_aside {
            self.swap_streams(channel);
        }
    }

    fn one_shot(&mut self, clip: usize) -> Result<(), String> {
        self.feeder
            .one_shot(clip)
            .map_err(|error| error.to_string())
    }

    fn play_preview(&mut self, path: &str) -> Result<(), String> {
        self.feeder.fade(Channel::Preview, 1.0, 0);
        let bytes = self.preview(path)?;
        self.start_stream(Channel::Preview, path, Source::Memory(bytes), false);
        Ok(())
    }

    /// The voice's length in ms, 0 when the file does not tell. Call it once the voice is queued, so that it delays no
    /// voice.
    fn measure_voice(&self) -> Result<u32, String> {
        let playing = self
            .streams
            .iter()
            .find(|stream| stream.track.channel == Channel::Voice);
        let Some(Source::Archive(entry)) = playing.map(|stream| &stream.source) else {
            return Ok(0);
        };
        let size = u64::from(entry.size);
        // The last whole chunk and what follows it, because a voice's last page starts inside them.
        let tail = (size / CHUNK).saturating_sub(1) * CHUNK;
        let read = |from: u64, to: u64| {
            let len = usize::try_from(to - from).map_err(|error| error.to_string())?;
            self.vfs.read(*entry, from, len)
        };
        let head = read(0, entry.read_len().min(64))?;
        let end = read(tail, entry.read_len())?;
        let ms = codec::vorbis_ms(&head, &end).unwrap_or(0);
        u32::try_from(ms).map_err(|error| error.to_string())
    }

    fn preview(&mut self, path: &str) -> Result<Arc<[u8]>, String> {
        if let Some(bytes) = &self.preview {
            return Ok(Arc::clone(bytes));
        }
        let ogg = format!("data/{}.ogg", path.trim_end_matches(".webm"));
        let entry = self
            .vfs
            .lookup(&ogg)
            .ok_or_else(|| format!("{ogg} is in no archive"))?;
        let len = usize::try_from(entry.size).map_err(|error| error.to_string())?;
        let bytes: Arc<[u8]> = self
            .vfs
            .read(entry, 0, len)
            .map_err(|error| format!("{ogg}: {error}"))?
            .into();
        self.preview = Some(Arc::clone(&bytes));
        Ok(bytes)
    }

    /// An effect no archive holds plays nothing, as in the PC game: the script names one such.
    fn open(&mut self, channel: Channel, path: &str, looping: bool) {
        match self.vfs.lookup(path) {
            Some(entry) => self.start_stream(channel, path, Source::Archive(entry), looping),
            None => log(&format!("marie: sound: {path} is in no archive")),
        }
    }

    fn start_stream(&mut self, channel: Channel, path: &str, source: Source, looping: bool) {
        self.feeder.stop(channel);
        match self
            .streams
            .iter_mut()
            .find(|stream| stream.track.channel == channel)
        {
            Some(stream) => {
                stream.track.restart(source.size(), looping);
                path.clone_into(&mut stream.path);
                stream.source = source;
                stream.fill = Fill::Empty;
                stream.playing = true;
            }
            None => self.streams.push(Stream {
                path: path.to_owned(),
                track: Streamed::new(channel, source.size(), looping, RATE),
                source,
                fill: Fill::Empty,
                playing: true,
            }),
        }
    }

    fn make_way_for_effect(&mut self, cut_ms: u32) {
        let set_aside = cut_ms > 0
            && self
                .feeder
                .set_effect_aside(audio::millis_frames(cut_ms, RATE));
        if set_aside {
            self.swap_streams(Channel::Se);
        }
    }

    fn swap_streams(&mut self, current: Channel) {
        let fading = match current {
            Channel::Bgm => Channel::FadingBgm,
            Channel::Se => Channel::FadingSe,
            _ => Channel::FadingVoice,
        };
        for stream in &mut self.streams {
            if stream.track.channel == current {
                stream.track.channel = fading;
            } else if stream.track.channel == fading {
                stream.track.channel = current;
            }
        }
    }

    /// A track with nothing queued yet stops at once.
    fn fade_stop(&mut self, channel: Channel, frames: u32) {
        let Some(stream) = self
            .streams
            .iter_mut()
            .find(|stream| stream.track.channel == channel && stream.playing)
        else {
            self.feeder.fade_out(channel, frames);
            return;
        };
        if stream.fill == Fill::Empty {
            self.feeder.stop(channel);
            stream.playing = false;
        } else {
            self.feeder.fade_out(channel, frames);
            stream.playing = !self.feeder.closed(channel);
        }
        if !stream.playing {
            stream.track.close();
        }
    }
}

/// False once the file ended. The channel plays only once `target` frames are queued, so the start of a file does not
/// count as an underrun.
fn feed(
    vfs: &Vfs<Archives>,
    feeder: &mut Feeder,
    stream: &mut Stream,
    target: usize,
) -> Result<bool, String> {
    if stream.fill == Fill::Empty {
        feeder.start(stream.track.channel);
        stream.fill = Fill::Held;
    }
    let source = &stream.source;
    let fed = stream.track.feed(feeder, target, |offset| match source {
        Source::Archive(entry) => {
            let len = CHUNK.min(entry.read_len() - offset);
            let chunk = vfs.read(
                *entry,
                offset,
                usize::try_from(len).map_err(|error| error.to_string())?,
            )?;
            Ok(Cow::Owned(chunk))
        }
        Source::Memory(bytes) => {
            let start = usize::try_from(offset).map_err(|error| error.to_string())?;
            let end = bytes
                .len()
                .min(start + usize::try_from(CHUNK).unwrap_or(usize::MAX));
            Ok(Cow::Borrowed(&bytes[start..end]))
        }
    })?;
    match fed {
        Fed::Queued => {
            feeder.play(stream.track.channel);
            stream.fill = Fill::Open;
            Ok(true)
        }
        Fed::Full => Ok(true),
        Fed::Hollow => Err("a looping file holds no samples".to_owned()),
        Fed::Ended => {
            stream.fill = Fill::Open;
            Ok(false)
        }
    }
}
