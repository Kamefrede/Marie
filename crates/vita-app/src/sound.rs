//! The run's sound on the Vita: the frame thread sends the engine's audio commands to an audio decode thread, which
//! streams every file through `res` in chunks into an `audio::Mixer`. A mixer thread pulls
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
/// Every file is read in chunks of this size, a new one whenever less than a second of its channel is queued.
const CHUNK: u64 = 64 * 1024;

pub struct Sound {
    commands: mpsc::Sender<Audio>,
    mixer: Arc<Mutex<Mixer>>,
}

impl Sound {
    /// Mounts the sound archives under `dir` and starts the decode and mixer threads. Sound reads the PC copy's
    /// `data1.dat` (BGM, SE) and `data2.dat` (voices); `data4.dat` holds no sound file, so without the PC archives
    /// there is no sound.
    pub fn start(dir: &str) -> Result<Self, String> {
        let paths = [format!("{dir}/data1.dat"), format!("{dir}/data2.dat")];
        let archives = Archives::open(&paths).map_err(|error| error.to_string())?;
        let vfs = Vfs::mount(archives, vec![RotateKey::AMANTES_AMENTES; 2])?;
        log(&format!("marie: sound mounts {} archives", paths.len()));

        let mixer = Arc::new(Mutex::new(Mixer::new(RATE)));
        let (commands, received) = mpsc::channel();
        let mut decoder = Decoder {
            vfs,
            mixer: Arc::clone(&mixer),
            streams: Vec::new(),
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

/// A file being read and decoded into its channel in chunks, so memory holds about a second of it. A channel's
/// stream outlives its file: the next file on the channel restarts it and reuses its decoder's tables.
struct Stream {
    channel: Channel,
    entry: Entry,
    read: u64,
    vorbis: codec::VorbisStream,
    started: bool,
    playing: bool,
}

struct Decoder {
    vfs: Vfs<Archives>,
    mixer: Arc<Mutex<Mixer>>,
    /// At most one per channel: a new file on a channel replaces the one playing there.
    streams: Vec<Stream>,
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
            let vfs = &self.vfs;
            let mixer = &self.mixer;
            for stream in self.streams.iter_mut().filter(|stream| stream.playing) {
                stream.playing = feed(vfs, mixer, stream).unwrap_or_else(|error| {
                    log(&format!("marie: sound {:?}: {error}", stream.channel));
                    lock(mixer).stop(stream.channel);
                    false
                });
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
        lock(&self.mixer).stop(channel);
        match self
            .streams
            .iter_mut()
            .find(|stream| stream.channel == channel)
        {
            Some(stream) => {
                stream.entry = entry;
                stream.read = 0;
                stream.vorbis.restart();
                stream.started = false;
                stream.playing = true;
            }
            None => self.streams.push(Stream {
                channel,
                entry,
                read: 0,
                vorbis: codec::VorbisStream::new(),
                started: false,
                playing: true,
            }),
        }
        Ok(())
    }
}

/// Reads and decodes `stream`'s chunks until a second is queued or the file ends; false once it ended. The channel
/// starts with its first samples, so a file's start is no underrun.
fn feed(vfs: &Vfs<Archives>, mixer: &Mutex<Mixer>, stream: &mut Stream) -> Result<bool, String> {
    let size = u64::from(stream.entry.size);
    while stream.read < size && lock(mixer).queued(stream.channel) < RATE as usize {
        let len = CHUNK.min(stream.entry.read_len() - stream.read);
        let chunk = vfs.read(
            stream.entry,
            stream.read,
            usize::try_from(len).map_err(|error| error.to_string())?,
        )?;
        let real =
            usize::try_from(len.min(size - stream.read)).map_err(|error| error.to_string())?;
        stream.read += len;
        stream.vorbis.push(&chunk[..real]);
        if stream.read >= size {
            stream.vorbis.finish();
        }
        let mut pcm = Vec::new();
        let ended = stream
            .vorbis
            .decode(|samples| pcm.extend_from_slice(samples))
            .map_err(|error| error.to_string())?;
        let mut mixer = lock(mixer);
        if let Some(format) = stream.vorbis.format() {
            if !stream.started {
                mixer.start(stream.channel);
                stream.started = true;
            }
            mixer
                .push(stream.channel, format, &pcm)
                .map_err(|error| error.to_string())?;
        }
        if ended {
            mixer.end(stream.channel);
            return Ok(false);
        }
    }
    Ok(stream.read < size)
}
