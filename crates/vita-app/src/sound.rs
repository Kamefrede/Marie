//! The run's sound on the Vita: the frame thread sends the engine's audio commands to an audio decode thread, which
//! streams every file through `res` in chunks and decodes it a packet at a time into the mixer's fixed rings. A mixer
//! thread pulls 512-frame grains into `sceAudioOut`. The two share no lock (architecture §3.1).
//! With a grain log, each grain also goes to it as a record: the engine frame whose commands were sent last (u32 LE),
//! the grain's frame count (u32 LE), then its stereo samples (i16 LE). The desktop's `audio.wav` is the same mix, one
//! frame's 1,470 frames per engine frame, so the two compare sample for sample.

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

/// The BGM-type port's rate. All SE files and all but 17 BGM and voice files are 44.1 kHz; the rest are resampled.
const RATE: u32 = 44_100;
/// Lessons, Sound: 2 x 128-frame grains ran dry under load; 512-frame grains at a higher priority gave 23 ms slack.
const GRAIN: usize = 512;
const GRAIN_TIME: Duration = Duration::from_micros(GRAIN as u64 * 1_000_000 / RATE as u64);
/// Architecture §3.1: the mixer on core 2 at the highest priority of ours, audio decode on core 1 above I/O.
const CORE_1: i32 = 0x20000;
const CORE_2: i32 = 0x40000;
const MIXER_PRIORITY: i32 = 64;
const DECODE_PRIORITY: i32 = 120;
/// Every file is read in chunks of this size, a new one whenever its decoder runs out of whole pages.
const CHUNK: u64 = 16 * 1024;

pub struct Sound {
    commands: mpsc::Sender<Audio>,
    /// The engine frame whose commands were sent last, for the grain log.
    frame: Arc<AtomicU32>,
    meter: Meter,
    /// Voices sent to the decoder and not yet started on their channel.
    voices_to_open: Arc<AtomicU32>,
    /// Tracks sent to the decoder and not yet started on the music channel.
    tracks_to_open: Arc<AtomicU32>,
    /// The length in ms of the voice last started, 0 until it is read.
    voice_ms: Arc<AtomicU32>,
    /// What the player's log is to say: the sound threads write no file.
    problems: mpsc::Receiver<Problem>,
    /// Per mixer lane, the starved frames already written to the underrun log.
    logged: [u64; audio::CHANNELS.len()],
}

/// A line for the player's log.
pub struct Problem {
    /// The file it is about, or what else: the log keeps one line a run about each.
    pub about: String,
    pub line: String,
}

impl Sound {
    /// Starts the decode and mixer threads on `vfs`, the run's archives.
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
                    // The old port goes first: the system has one of this type.
                    drop(output.take());
                    output = AudioOut::open(GRAIN, RATE)
                        .inspect_err(|error| log(&format!("marie: audio port: {error}")))
                        .ok();
                }
                // The time the port would have taken: without it the mixer would run the voices out at once.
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

    /// Whether the voice channel sounds, a voice still to open counted as sounding.
    pub fn voice(&self) -> bool {
        self.voices_to_open.load(Ordering::Acquire) > 0 || self.meter.sounds(Channel::Voice)
    }

    /// How far the voice last started has played: none until it has opened and its length is read.
    pub fn voice_clock(&self) -> Option<engine::VoiceClock> {
        let opened = self.voices_to_open.load(Ordering::Acquire) == 0;
        let length_ms = self.voice_ms.load(Ordering::Acquire);
        let played = self.meter.played(Channel::Voice);
        (opened && length_ms > 0).then(|| engine::VoiceClock {
            played_ms: audio::frames_millis(played as u64, RATE),
            length_ms: length_ms.into(),
        })
    }

    /// Whether the music channel sounds, a track still to open counted as sounding.
    pub fn music(&self) -> bool {
        self.tracks_to_open.load(Ordering::Acquire) > 0 || self.meter.sounds(Channel::Bgm)
    }

    /// The problems met since the last call: a sound's each time, the output's first alone.
    pub fn problems(&self) -> impl Iterator<Item = Problem> + '_ {
        self.problems.try_iter()
    }

    /// Output frames where an open channel had no samples ready.
    pub fn underruns(&self) -> u64 {
        self.meter.underruns()
    }

    /// Writes one `underruns.csv` row per channel that starved since the last call: the frame, the channel, the
    /// starved output frames, the ring's fill now, and the frame's step and submit times. Rows are flushed as they
    /// come, so a run killed by its time limit keeps them.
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
    // The mixer thread never ends, so its log is never dropped: a grain left in the buffer would miss the spool's finish.
    out.flush()
}

/// A file being read in chunks and decoded into its channel's ring a packet at a time. A channel's
/// stream outlives its file: the next file on the channel restarts it.
struct Stream {
    /// The file's path.
    path: String,
    source: Source,
    track: Streamed,
    fill: Fill,
    playing: bool,
}

/// Where a stream's file lies.
enum Source {
    /// In the mounted archives.
    Archive(Entry),
    /// Read whole from the install: Config's preview sound, `tools vita-install`'s copy of its `WebM`'s track.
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

/// How far a file's start has come.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fill {
    /// No packet queued yet.
    Empty,
    /// Started on its channel, held until [`audio::feed_step`] frames are queued.
    Held,
    /// The mixer plays it, or the file ended.
    Open,
}

struct Decoder {
    vfs: Arc<Vfs<Archives>>,
    /// Config's preview sound once read.
    preview: Option<Arc<[u8]>>,
    feeder: Feeder,
    /// At most one per channel: a new file on a channel replaces the one playing there. The two music streams
    /// trade channels when a track is set aside, so its fade decodes on.
    streams: Vec<Stream>,
    /// Grains the mixer has output, so the log can say which grain a file opened at.
    grains_out: Arc<AtomicU32>,
    /// Voices received and not yet started, shared with [`Sound::voice`].
    voices_to_open: Arc<AtomicU32>,
    /// Tracks received and not yet started, shared with [`Sound::music`].
    tracks_to_open: Arc<AtomicU32>,
    /// The length of the voice last started, shared with [`Sound::voice_clock`].
    voice_ms: Arc<AtomicU32>,
    tell: mpsc::Sender<Problem>,
}

/// Whether `command` starts a music file.
const fn is_track(command: &Audio) -> bool {
    matches!(command, Audio::Music { src: Some(_), .. })
}

impl Decoder {
    /// Takes every command that has come before it decodes a step of one file ([`audio::next_feed`]), so a stop or a new
    /// file waits for no other file's fill.
    fn run(&mut self, commands: &mpsc::Receiver<Audio>) {
        // Taken and not yet started on their channels.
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

    /// Whether `channel`'s file has not begun to play yet.
    fn opening(&self, channel: Channel) -> bool {
        self.streams.iter().any(|stream| {
            stream.track.channel == channel && stream.playing && stream.fill != Fill::Open
        })
    }

    /// Decodes a step of the file that needs it most. False when none does.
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
            // A new effect plays at full volume after a <sestop> faded the channel to 0.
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
            // A voice plays at full volume after a key wait's cut faded the channel to 0.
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
            // The test's clip comes after the screen sounds' (`audio::system_se::load`).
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

    /// Sets aside what `channel` plays when `path` starts over it, and hands a voice's own volumes to the mixer.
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

    /// Plays Config's preview `path` once from its start.
    fn play_preview(&mut self, path: &str) -> Result<(), String> {
        self.feeder.fade(Channel::Preview, 1.0, 0);
        let bytes = self.preview(path)?;
        self.start_stream(Channel::Preview, path, Source::Memory(bytes), false);
        Ok(())
    }

    /// The playing voice's length in ms, 0 when its file does not tell: read from the file's ends once the voice is
    /// queued, so it delays no voice.
    fn measure_voice(&self) -> Result<u32, String> {
        let playing = self
            .streams
            .iter()
            .find(|stream| stream.track.channel == Channel::Voice);
        let Some(Source::Archive(entry)) = playing.map(|stream| &stream.source) else {
            return Ok(0);
        };
        let size = u64::from(entry.size);
        // The last whole chunk and what follows it: a voice's last page starts inside them.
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

    /// Config's preview `path` (a `WebM` below `data/`): its sound beside it in `packs.dat`, read whole once.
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

    /// Starts file `path` on `channel`, streamed from its first sample. The script names an effect no archive holds
    /// (`<se src='400'>`, `r_3v2_h01`): the PC finds none either and plays nothing.
    fn open(&mut self, channel: Channel, path: &str, looping: bool) {
        match self.vfs.lookup(path) {
            Some(entry) => self.start_stream(channel, path, Source::Archive(entry), looping),
            None => log(&format!("marie: sound: {path} is in no archive")),
        }
    }

    /// Starts `source` on `channel`, streamed from its first sample.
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

    /// Readies the `<se>` channel for a new effect: when `cut_ms` is set, the playing effect moves to
    /// [`Channel::FadingSe`] to fade out under the new one, its stream decoding on until the fade ends.
    fn make_way_for_effect(&mut self, cut_ms: u32) {
        let set_aside = cut_ms > 0
            && self
                .feeder
                .set_effect_aside(audio::millis_frames(cut_ms, RATE));
        if set_aside {
            self.swap_streams(Channel::Se);
        }
    }

    /// Follows the mixer's swap of `current` with its fading lane: the streams trade channels, so the set-aside
    /// file decodes on under the fade.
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

    /// Fades the music out over `frames`, decoding only what the fade still plays. A track with nothing queued yet
    /// stops at once.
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

/// Feeds `stream` until `target` frames are queued, the ring has no room for a packet, or the file ends; false once
/// it ended. The channel starts with its first fill and plays once `target` frames are queued, so a file's start is
/// no underrun.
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
