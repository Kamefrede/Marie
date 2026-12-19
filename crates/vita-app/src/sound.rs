//! The run's sound on the Vita: the frame thread sends the engine's audio commands to an audio decode thread, which
//! streams every file through `res` in chunks and decodes it a packet at a time into the mixer's fixed rings. A mixer
//! thread pulls 512-frame grains into `sceAudioOut`. The two share no lock (architecture §3.1).

use std::io::{self, Write};
use std::sync::mpsc;
use std::time::Duration;

use audio::{Channel, Feeder, Meter};
use codec::Decoded;
use engine::Audio;
use format::cfi::RotateKey;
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

pub struct Sound {
    commands: mpsc::Sender<Audio>,
    meter: Meter,
    /// Per channel, the starved frames already written to the underrun log.
    logged: [u64; 4],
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

        let (feeder, mut mixer) = audio::mixer(RATE);
        let meter = feeder.meter();
        let (commands, received) = mpsc::channel();
        let mut decoder = Decoder {
            vfs,
            feeder,
            streams: Vec::new(),
        };
        std::thread::spawn(move || {
            if let Err(error) = place_current_thread(CORE_1, DECODE_PRIORITY) {
                log(&format!("marie: audio decode placement: {error}"));
            }
            decoder.run(&received);
        });
        let output = AudioOut::open(GRAIN, RATE).map_err(|error| error.to_string())?;
        std::thread::spawn(move || {
            if let Err(error) = place_current_thread(CORE_2, MIXER_PRIORITY) {
                log(&format!("marie: mixer placement: {error}"));
            }
            let mut grain = vec![0; GRAIN * 2];
            loop {
                mixer.mix(&mut grain);
                if let Err(error) = output.output(&grain) {
                    log(&format!("marie: audio out: {error}"));
                    return;
                }
            }
        });
        Ok(Self {
            commands,
            meter,
            logged: [0; 4],
        })
    }

    pub fn play(&self, commands: Vec<Audio>) {
        for command in commands {
            drop(self.commands.send(command));
        }
    }

    /// Output frames where an open channel had no samples ready.
    pub fn underruns(&self) -> u64 {
        self.meter.underruns()
    }

    /// Writes one `underruns.csv` row per channel that starved since the last call: the frame, the channel, the
    /// starved output frames, the ring's fill now, and the frame's step and submit times.
    pub fn log_underruns(
        &mut self,
        out: &mut impl Write,
        frame: u64,
        step_us: u64,
        submit_us: u64,
    ) -> io::Result<()> {
        let channels = [
            Channel::Bgm,
            Channel::Se,
            Channel::Voice,
            Channel::SystemVoice,
        ];
        for (channel, logged) in channels.into_iter().zip(&mut self.logged) {
            let starved = self.meter.starved(channel);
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
        }
        Ok(())
    }
}

/// A file being read in chunks and decoded into its channel's ring a packet at a time. A channel's
/// stream outlives its file: the next file on the channel restarts it and reuses its decoder's tables.
struct Stream {
    channel: Channel,
    entry: Entry,
    read: u64,
    vorbis: codec::VorbisStream,
    resampler: codec::Resampler,
    started: bool,
    playing: bool,
}

struct Decoder {
    vfs: Vfs<Archives>,
    feeder: Feeder,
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
            let feeder = &mut self.feeder;
            for stream in self.streams.iter_mut().filter(|stream| stream.playing) {
                stream.playing = feed(vfs, feeder, stream).unwrap_or_else(|error| {
                    log(&format!("marie: sound {:?}: {error}", stream.channel));
                    feeder.stop(stream.channel);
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
            Audio::MusicStop { fade } => {
                self.music_stop(audio::fade_frames(fade, RATE));
                return Ok(());
            }
        };
        if let Some(volume) = volume {
            self.feeder.fade(channel, volume, fade);
        }
        let Some(path) = path else {
            return Ok(());
        };
        let entry = self
            .vfs
            .lookup(&path)
            .ok_or_else(|| format!("{path} is not mounted"))?;
        self.feeder.stop(channel);
        match self
            .streams
            .iter_mut()
            .find(|stream| stream.channel == channel)
        {
            Some(stream) => {
                stream.entry = entry;
                stream.read = 0;
                stream.vorbis.restart();
                stream.resampler.reset();
                stream.started = false;
                stream.playing = true;
            }
            None => self.streams.push(Stream {
                channel,
                entry,
                read: 0,
                vorbis: codec::VorbisStream::new(),
                resampler: codec::Resampler::new(RATE),
                started: false,
                playing: true,
            }),
        }
        Ok(())
    }

    /// Fades the music out over `frames`, decoding only what the fade still plays. A track with nothing queued yet
    /// stops at once.
    fn music_stop(&mut self, frames: u32) {
        let Some(stream) = self
            .streams
            .iter_mut()
            .find(|stream| stream.channel == Channel::Bgm && stream.playing)
        else {
            self.feeder.fade(Channel::Bgm, 0.0, frames);
            return;
        };
        if stream.started {
            self.feeder.fade_out(Channel::Bgm, frames);
            stream.playing = !self.feeder.closed(Channel::Bgm);
        } else {
            self.feeder.stop(Channel::Bgm);
            stream.playing = false;
        }
    }
}

/// Decodes `stream` a packet at a time, reading a chunk whenever the decoder runs out of whole pages, until a second
/// is queued, the ring has no room for a packet, or the file ends; false once it ended. The channel starts with its
/// first samples, so a file's start is no underrun.
fn feed(vfs: &Vfs<Archives>, feeder: &mut Feeder, stream: &mut Stream) -> Result<bool, String> {
    let size = u64::from(stream.entry.size);
    while feeder.queued(stream.channel) < RATE as usize
        && feeder.free(stream.channel) >= codec::MAX_PACKET_FRAMES
    {
        let (format, samples) = match stream
            .vorbis
            .decode_packet()
            .map_err(|error| error.to_string())?
        {
            Decoded::Packet(format, samples) => stream.resampler.process(format, samples),
            Decoded::Ended => {
                if let Some(format) = stream.vorbis.format() {
                    let format = codec::Pcm {
                        rate: RATE,
                        ..format
                    };
                    feeder
                        .push(stream.channel, format, stream.resampler.finish())
                        .map_err(|error| error.to_string())?;
                }
                feeder.end(stream.channel);
                return Ok(false);
            }
            Decoded::Starved if stream.read < size => {
                read_chunk(vfs, stream)?;
                continue;
            }
            Decoded::Starved => return Err("the file ends mid-packet".to_owned()),
        };
        if !stream.started {
            feeder.start(stream.channel);
            stream.started = true;
        }
        feeder
            .push(stream.channel, format, samples)
            .map_err(|error| error.to_string())?;
        if feeder.closed(stream.channel) {
            return Ok(false);
        }
    }
    Ok(true)
}

fn read_chunk(vfs: &Vfs<Archives>, stream: &mut Stream) -> Result<(), String> {
    let size = u64::from(stream.entry.size);
    let len = CHUNK.min(stream.entry.read_len() - stream.read);
    let chunk = vfs.read(
        stream.entry,
        stream.read,
        usize::try_from(len).map_err(|error| error.to_string())?,
    )?;
    let real = usize::try_from(len.min(size - stream.read)).map_err(|error| error.to_string())?;
    stream.read += len;
    stream.vorbis.push(&chunk[..real]);
    if stream.read >= size {
        stream.vorbis.finish();
    }
    Ok(())
}
