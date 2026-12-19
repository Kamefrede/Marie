//! The run's sound on the Vita: the frame thread sends the engine's audio commands to an audio decode thread, which
//! decodes voices and SE whole and streams BGM through `res` in chunks into an `audio::Mixer`. A mixer thread pulls
//! 512-frame grains from it into `sceAudioOut`.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::time::Duration;

use audio::{Channel, Mixer};
use engine::Audio;
use format::cfi::RotateKey;
use format::libp::Entry;
use platform_vita::{Archives, AudioOut, log, place_current_thread};
use res::{Source as _, Vfs};

/// Every Ogg file in the game seen so far is 44.1 kHz; the BGM-type port takes that rate, so nothing resamples.
const RATE: u32 = 44_100;
/// Lessons, Sound: 2 x 128-frame grains ran dry under load; 512-frame grains at a higher priority gave 23 ms slack.
const GRAIN: usize = 512;
/// Architecture §3.1: the mixer on core 2 at the highest priority of ours, audio decode on core 1 above I/O.
const CORE_1: i32 = 0x20000;
const CORE_2: i32 = 0x40000;
const MIXER_PRIORITY: i32 = 64;
const DECODE_PRIORITY: i32 = 120;
/// BGM is read in chunks of this size, a new one whenever less than a second is queued.
const BGM_CHUNK: u64 = 64 * 1024;

pub struct Sound {
    commands: mpsc::Sender<Audio>,
    mixer: Arc<Mutex<Mixer>>,
}

impl Sound {
    /// Mounts the sound archives under `dir` and starts the decode and mixer threads. Sound reads the PC copy's
    /// `data1.dat` (BGM, SE) and `data2.dat` (voices) under `data4.dat` when both are there, else `data4.dat` alone.
    pub fn start(dir: &str) -> Result<Self, String> {
        let pc = [format!("{dir}/data1.dat"), format!("{dir}/data2.dat")];
        let mut paths = Vec::new();
        let mut keys = Vec::new();
        if pc.iter().all(|path| std::fs::metadata(path).is_ok()) {
            paths.extend(pc);
            keys.extend([RotateKey::AMANTES_AMENTES; 2]);
        }
        paths.push(format!("{dir}/data4.dat"));
        keys.push(RotateKey::ACTA_EST_FABULA);
        let archives = Archives::open(&paths).map_err(|error| error.to_string())?;
        let vfs = Vfs::mount(archives, keys)?;
        log(&format!("marie: sound mounts {} archives", paths.len()));

        let mixer = Arc::new(Mutex::new(Mixer::new(RATE)));
        let (commands, received) = mpsc::channel();
        let mut decoder = Decoder {
            vfs,
            mixer: Arc::clone(&mixer),
            bgm: None,
        };
        std::thread::spawn(move || {
            if let Err(error) = place_current_thread(CORE_1, DECODE_PRIORITY) {
                log(&format!("marie: audio decode placement: {error}"));
            }
            decoder.run(&received);
        });
        let output = AudioOut::open(GRAIN, RATE).map_err(|error| error.to_string())?;
        let pull = Arc::clone(&mixer);
        std::thread::spawn(move || {
            if let Err(error) = place_current_thread(CORE_2, MIXER_PRIORITY) {
                log(&format!("marie: mixer placement: {error}"));
            }
            let mut grain = vec![0; GRAIN * 2];
            loop {
                lock(&pull).mix(&mut grain);
                if let Err(error) = output.output(&grain) {
                    log(&format!("marie: audio out: {error}"));
                    return;
                }
            }
        });
        Ok(Self { commands, mixer })
    }

    pub fn play(&self, commands: Vec<Audio>) {
        for command in commands {
            drop(self.commands.send(command));
        }
    }

    /// Output frames where an open channel had no samples ready.
    pub fn underruns(&self) -> u64 {
        lock(&self.mixer).underruns()
    }
}

fn lock(mixer: &Mutex<Mixer>) -> MutexGuard<'_, Mixer> {
    mixer.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Bgm {
    entry: Entry,
    read: u64,
    stream: codec::VorbisStream,
    started: bool,
}

struct Decoder {
    vfs: Vfs<Archives>,
    mixer: Arc<Mutex<Mixer>>,
    bgm: Option<Bgm>,
}

impl Decoder {
    fn run(&mut self, commands: &mpsc::Receiver<Audio>) {
        loop {
            match commands.recv_timeout(Duration::from_millis(10)) {
                Ok(command) => {
                    if let Err(error) = self.apply(command) {
                        log(&format!("marie: sound: {error}"));
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
            if let Err(error) = self.feed_bgm() {
                log(&format!("marie: bgm: {error}"));
                self.bgm = None;
            }
        }
    }

    fn apply(&mut self, command: Audio) -> Result<(), String> {
        let (channel, path, volume, fade) = match command {
            Audio::Se { src } => (Channel::Se, Some(format!("data/se/{src}.ogg")), None, 0),
            Audio::Voice { name } => (
                Channel::Voice,
                name.get(2..4)
                    .map(|folder| format!("data/voice/{folder}/{name}.ogg")),
                None,
                0,
            ),
            Audio::Music { src, volume, fade } => (
                Channel::Bgm,
                src.map(|src| format!("data/bgm/{src}.ogg")),
                volume,
                audio::fade_frames(fade, RATE),
            ),
        };
        if let Some(volume) = volume {
            lock(&self.mixer).fade(channel, volume, fade);
        }
        let Some(path) = path else {
            return Ok(());
        };
        let entry = self
            .vfs
            .lookup(&path)
            .ok_or_else(|| format!("{path} is not mounted"))?;
        if channel == Channel::Bgm {
            self.bgm = Some(Bgm {
                entry,
                read: 0,
                stream: codec::VorbisStream::new(),
                started: false,
            });
            return Ok(());
        }
        let len = usize::try_from(entry.read_len()).map_err(|error| error.to_string())?;
        let mut file = self.vfs.read(entry, 0, len)?;
        file.truncate(entry.size as usize);
        let mut pcm = Vec::new();
        let format = codec::decode_vorbis(&file, |samples| pcm.extend_from_slice(samples))
            .map_err(|error| format!("{path}: {error}"))?;
        let mut mixer = lock(&self.mixer);
        mixer.start(channel);
        let pushed = mixer.push(channel, format, &pcm);
        mixer.end(channel);
        drop(mixer);
        pushed.map_err(|error| format!("{path}: {error}"))
    }

    /// Reads and decodes BGM chunks until a second is queued or the file ends. The channel starts with its first
    /// samples, so a track's start is no underrun.
    fn feed_bgm(&mut self) -> Result<(), String> {
        let Some(bgm) = &mut self.bgm else {
            return Ok(());
        };
        let size = u64::from(bgm.entry.size);
        while bgm.read < size && lock(&self.mixer).queued(Channel::Bgm) < RATE as usize {
            let len = BGM_CHUNK.min(bgm.entry.read_len() - bgm.read);
            let chunk = self.vfs.read(
                bgm.entry,
                bgm.read,
                usize::try_from(len).map_err(|error| error.to_string())?,
            )?;
            let real =
                usize::try_from(len.min(size - bgm.read)).map_err(|error| error.to_string())?;
            bgm.read += len;
            bgm.stream.push(&chunk[..real]);
            if bgm.read >= size {
                bgm.stream.finish();
            }
            let mut pcm = Vec::new();
            let ended = bgm
                .stream
                .decode(|samples| pcm.extend_from_slice(samples))
                .map_err(|error| error.to_string())?;
            let mut mixer = lock(&self.mixer);
            if let Some(format) = bgm.stream.format() {
                if !bgm.started {
                    mixer.start(Channel::Bgm);
                    bgm.started = true;
                }
                mixer
                    .push(Channel::Bgm, format, &pcm)
                    .map_err(|error| error.to_string())?;
            }
            if ended {
                mixer.end(Channel::Bgm);
            }
        }
        Ok(())
    }
}
