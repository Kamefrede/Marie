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

use audio::{Channel, Feeder, Meter};
use codec::Decoded;
use engine::{Audio, SystemSe};
use format::libp::Entry;
use platform_vita::{Archives, AudioOut, log, place_current_thread};
use res::{Source as _, Vfs};

/// The BGM-type port's rate. All SE files and all but 17 BGM and voice files are 44.1 kHz; the rest are resampled.
const RATE: u32 = 44_100;
/// Lessons, Sound: 2 x 128-frame grains ran dry under load; 512-frame grains at a higher priority gave 23 ms slack.
const GRAIN: usize = 512;
/// Architecture §3.1: the mixer on core 2 at the highest priority of ours, audio decode on core 1 above I/O.
const CORE_1: i32 = 0x20000;
const CORE_2: i32 = 0x40000;
const MIXER_PRIORITY: i32 = 64;
const DECODE_PRIORITY: i32 = 120;
/// Every file is read in chunks of this size, a new one whenever its decoder runs out of whole pages.
const CHUNK: u64 = 16 * 1024;
/// A started file plays once this much is queued, a tenth of a second, and fills on to [`AHEAD`] from there. Holding it
/// until the whole second was decoded started every track late by that decode.
const OPEN_AT: usize = RATE as usize / 10;
/// The frames a playing channel is kept ahead by.
const AHEAD: usize = RATE as usize;

pub struct Sound {
    commands: mpsc::Sender<Audio>,
    /// The engine frame whose commands were sent last, for the grain log.
    frame: Arc<AtomicU32>,
    meter: Meter,
    /// Voices sent to the decoder and not yet started on their channel.
    voices_to_open: Arc<AtomicU32>,
    /// Tracks sent to the decoder and not yet started on the music channel.
    tracks_to_open: Arc<AtomicU32>,
    /// Per mixer lane, the starved frames already written to the underrun log.
    logged: [u64; audio::CHANNELS.len()],
}

impl Sound {
    /// Starts the decode and mixer threads on `vfs`, the run's archives. Sound reads the PC copy's `data1.dat` (BGM,
    /// SE) and `data2.dat` (voices) under `dir`; `data4.dat` holds no sound file, so without them there is no sound.
    pub fn start(
        dir: &str,
        vfs: Arc<Vfs<Archives>>,
        mut grains: Option<impl Write + Send + 'static>,
    ) -> Result<Self, String> {
        for path in [format!("{dir}/data1.dat"), format!("{dir}/data2.dat")] {
            std::fs::metadata(&path).map_err(|error| format!("{path}: {error}"))?;
        }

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
        for problem in problems {
            log(&format!("marie: system sound: {problem}"));
        }
        let (feeder, mut mixer) = audio::mixer(RATE, clips, audio::Volumes::PC);
        let meter = feeder.meter();
        let (commands, received) = mpsc::channel();
        let grains_out = Arc::new(AtomicU32::new(0));
        let voices_to_open = Arc::new(AtomicU32::new(0));
        let tracks_to_open = Arc::new(AtomicU32::new(0));
        let mut decoder = Decoder {
            vfs,
            install: format!("{dir}/install"),
            preview: None,
            feeder,
            streams: Vec::new(),
            grains_out: Arc::clone(&grains_out),
            voices_to_open: Arc::clone(&voices_to_open),
            tracks_to_open: Arc::clone(&tracks_to_open),
        };
        std::thread::spawn(move || {
            if let Err(error) = place_current_thread(CORE_1, DECODE_PRIORITY) {
                log(&format!("marie: audio decode placement: {error}"));
            }
            platform_vita::site(c"audio decode");
            decoder.run(&received);
        });
        let output = AudioOut::open(GRAIN, RATE).map_err(|error| error.to_string())?;
        let frame = Arc::new(AtomicU32::new(0));
        let mixed_frame = Arc::clone(&frame);
        std::thread::spawn(move || {
            if let Err(error) = place_current_thread(CORE_2, MIXER_PRIORITY) {
                log(&format!("marie: mixer placement: {error}"));
            }
            platform_vita::site(c"audio mixer");
            let mut grain = vec![0; GRAIN * 2];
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
                if let Err(error) = output.output(&grain) {
                    log(&format!("marie: audio out: {error}"));
                    return;
                }
            }
        });
        Ok(Self {
            commands,
            frame,
            meter,
            voices_to_open,
            tracks_to_open,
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

    /// Whether the music channel sounds, a track still to open counted as sounding.
    pub fn music(&self) -> bool {
        self.tracks_to_open.load(Ordering::Acquire) > 0 || self.meter.sounds(Channel::Bgm)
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
/// stream outlives its file: the next file on the channel restarts it and reuses its decoder's tables.
struct Stream {
    channel: Channel,
    source: Source,
    read: u64,
    vorbis: codec::VorbisStream,
    fill: Fill,
    playing: bool,
    /// Back to the first packet at the end: music always, an effect when the script asks.
    looping: bool,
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
    /// Started on its channel, held until [`OPEN_AT`] frames are queued.
    Held,
    /// The mixer plays it, or the file ended.
    Open,
}

struct Decoder {
    vfs: Arc<Vfs<Archives>>,
    /// Where `tools vita-install` wrote its files.
    install: String,
    /// Config's preview sound once read.
    preview: Option<Arc<[u8]>>,
    feeder: Feeder,
    /// At most one per channel: a new file on a channel replaces the one playing there. The two music streams
    /// trade channels when a track is set aside, so its fade decodes on and the new track reuses the other's tables.
    streams: Vec<Stream>,
    /// Grains the mixer has output, so the log can say which grain a file opened at.
    grains_out: Arc<AtomicU32>,
    /// Voices received and not yet started, shared with [`Sound::voice`].
    voices_to_open: Arc<AtomicU32>,
    /// Tracks received and not yet started, shared with [`Sound::music`].
    tracks_to_open: Arc<AtomicU32>,
}

/// Whether `command` starts a music file.
const fn is_track(command: &Audio) -> bool {
    matches!(command, Audio::Music { src: Some(_), .. })
}

impl Decoder {
    fn run(&mut self, commands: &mpsc::Receiver<Audio>) {
        loop {
            let mut voice = false;
            let mut track = false;
            match commands.recv_timeout(Duration::from_millis(10)) {
                Ok(command) => {
                    voice = matches!(command, Audio::Voice { .. });
                    track = is_track(&command);
                    if let Err(error) = self.apply(command) {
                        log(&format!("marie: sound: {error}"));
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
            let vfs = &self.vfs;
            let feeder = &mut self.feeder;
            // New files first open, each in turn, so one file's fill to a second delays no other file's start.
            for target in [OPEN_AT, AHEAD] {
                for stream in self.streams.iter_mut().filter(|stream| stream.playing) {
                    let opened = stream.fill == Fill::Open;
                    stream.playing = feed(vfs, feeder, stream, target).unwrap_or_else(|error| {
                        log(&format!("marie: sound {:?}: {error}", stream.channel));
                        feeder.stop(stream.channel);
                        false
                    });
                    if stream.fill == Fill::Open && !opened {
                        log(&format!(
                            "marie: sound {:?} opens at grain {}",
                            stream.channel,
                            self.grains_out.load(Ordering::Relaxed)
                        ));
                    }
                }
            }
            if voice {
                self.voices_to_open.fetch_sub(1, Ordering::Release);
            }
            if track {
                self.tracks_to_open.fetch_sub(1, Ordering::Release);
            }
        }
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
        self.open(channel, &path, looping)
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
        self.start_stream(Channel::Preview, Source::Memory(bytes), false);
        Ok(())
    }

    /// Config's preview `path` (a `WebM` below `data/`): its sound beside it in the install, read whole once.
    fn preview(&mut self, path: &str) -> Result<Arc<[u8]>, String> {
        if let Some(bytes) = &self.preview {
            return Ok(Arc::clone(bytes));
        }
        let ogg = format!(
            "{}/data/{}.ogg",
            self.install,
            path.trim_end_matches(".webm")
        );
        let bytes: Arc<[u8]> = std::fs::read(&ogg)
            .map_err(|error| format!("{ogg}: {error}"))?
            .into();
        self.preview = Some(Arc::clone(&bytes));
        Ok(bytes)
    }

    /// Starts file `path` on `channel`, streamed from its first sample.
    fn open(&mut self, channel: Channel, path: &str, looping: bool) -> Result<(), String> {
        let entry = self
            .vfs
            .lookup(path)
            .ok_or_else(|| format!("{path} is not mounted"))?;
        self.start_stream(channel, Source::Archive(entry), looping);
        Ok(())
    }

    /// Starts `source` on `channel`, streamed from its first sample.
    fn start_stream(&mut self, channel: Channel, source: Source, looping: bool) {
        self.feeder.stop(channel);
        match self
            .streams
            .iter_mut()
            .find(|stream| stream.channel == channel)
        {
            Some(stream) => {
                stream.source = source;
                stream.read = 0;
                stream.vorbis.restart();
                stream.fill = Fill::Empty;
                stream.playing = true;
                stream.looping = looping;
            }
            None => self.streams.push(Stream {
                channel,
                source,
                read: 0,
                vorbis: codec::VorbisStream::new(RATE),
                fill: Fill::Empty,
                playing: true,
                looping,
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
    /// file decodes on under the fade and the new file reuses the other stream's tables.
    fn swap_streams(&mut self, current: Channel) {
        let fading = match current {
            Channel::Bgm => Channel::FadingBgm,
            Channel::Se => Channel::FadingSe,
            _ => Channel::FadingVoice,
        };
        for stream in &mut self.streams {
            if stream.channel == current {
                stream.channel = fading;
            } else if stream.channel == fading {
                stream.channel = current;
            }
        }
    }

    /// Fades the music out over `frames`, decoding only what the fade still plays. A track with nothing queued yet
    /// stops at once.
    fn fade_stop(&mut self, channel: Channel, frames: u32) {
        let Some(stream) = self
            .streams
            .iter_mut()
            .find(|stream| stream.channel == channel && stream.playing)
        else {
            self.feeder.fade(channel, 0.0, frames);
            return;
        };
        if stream.fill == Fill::Empty {
            self.feeder.stop(channel);
            stream.playing = false;
        } else {
            self.feeder.fade_out(channel, frames);
            stream.playing = !self.feeder.closed(channel);
        }
    }
}

/// Decodes `stream` a packet at a time, reading a chunk whenever the decoder runs out of whole pages, until `target`
/// frames are queued, the ring has no room for a packet, or the file ends; false once it ended. The channel starts
/// with its first packet and plays once [`OPEN_AT`] frames are queued, so a file's start is no underrun.
fn feed(
    vfs: &Vfs<Archives>,
    feeder: &mut Feeder,
    stream: &mut Stream,
    target: usize,
) -> Result<bool, String> {
    let size = stream.source.size();
    while feeder.queued(stream.channel) < target
        && feeder.free(stream.channel) >= codec::MAX_PACKET_FRAMES
    {
        let (format, samples) = match stream
            .vorbis
            .decode_packet()
            .map_err(|error| error.to_string())?
        {
            Decoded::Packet(format, samples) => (format, samples),
            // The PC's `<sound>` and message 140 play music with the loop flag set and no loop points.
            Decoded::Ended => {
                if stream.looping {
                    if stream.vorbis.rewind() {
                        stream.read = 0;
                        continue;
                    }
                    log("marie: a looping file holds no samples, ending it");
                }
                feeder.end(stream.channel);
                stream.fill = Fill::Open;
                return Ok(false);
            }
            Decoded::Starved if stream.read < size => {
                read_chunk(vfs, stream)?;
                continue;
            }
            Decoded::Starved => return Err("the file ends mid-packet".to_owned()),
        };
        if stream.fill == Fill::Empty {
            feeder.start(stream.channel);
            stream.fill = Fill::Held;
        }
        feeder
            .push(stream.channel, format, samples)
            .map_err(|error| error.to_string())?;
        if feeder.closed(stream.channel) {
            return Ok(false);
        }
    }
    feeder.play(stream.channel);
    stream.fill = Fill::Open;
    Ok(true)
}

fn read_chunk(vfs: &Vfs<Archives>, stream: &mut Stream) -> Result<(), String> {
    let size = stream.source.size();
    let len = match &stream.source {
        Source::Archive(entry) => {
            let len = CHUNK.min(entry.read_len() - stream.read);
            let chunk = vfs.read(
                *entry,
                stream.read,
                usize::try_from(len).map_err(|error| error.to_string())?,
            )?;
            let real =
                usize::try_from(len.min(size - stream.read)).map_err(|error| error.to_string())?;
            stream.vorbis.push(&chunk[..real]);
            len
        }
        Source::Memory(bytes) => {
            let start = usize::try_from(stream.read).map_err(|error| error.to_string())?;
            let end = bytes
                .len()
                .min(start + usize::try_from(CHUNK).unwrap_or(usize::MAX));
            stream.vorbis.push(&bytes[start..end]);
            (end - start) as u64
        }
    };
    stream.read += len;
    if stream.read >= size {
        stream.vorbis.finish();
    }
    Ok(())
}
