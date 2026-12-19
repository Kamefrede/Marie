//! The run's sound: the engine's audio commands drive an `audio::Mixer`, and each frame's 1/30 s of the mix is
//! written to `audio.wav`. The audio clock is the frame clock, as in compare mode. `audio.csv` gives, per command,
//! the WAV frame it starts on, so a segment can be checked against another decode of the same file.

use std::fs::File;
use std::io::{BufWriter, Seek as _, SeekFrom, Write as _};
use std::os::unix::fs::FileExt as _;
use std::path::{Path, PathBuf};

use audio::{Channel, Feeder, Mixer};
use codec::Decoded;
use engine::Audio;
use format::cfi::RotateKey;
use format::libp::Entry;
use res::{Source as _, Storage, Vfs};

/// The mix rate. All SE files and all but 17 BGM and voice files are 44.1 kHz; the rest are resampled to it.
const RATE: u32 = 44_100;
const FRAMES_PER_FRAME: usize = RATE as usize / 30;
/// BGM is read in chunks of this size, a new one whenever its decoder runs out of whole pages.
const BGM_CHUNK: u64 = 64 * 1024;

/// The archives sound reads from, one file per mounted archive.
pub struct Archives(Vec<(PathBuf, File)>);

impl Storage for Archives {
    fn read_at(&self, archive: u8, offset: u64, buf: &mut [u8]) -> Result<(), String> {
        let (path, file) = self
            .0
            .get(usize::from(archive))
            .ok_or("unmounted archive")?;
        file.read_exact_at(buf, offset)
            .map_err(|error| format!("{} at {offset}: {error}", path.display()))
    }
}

/// Mounts the sound archives: `data4` alone, or with `steam`, the PC copy's `data1` (BGM, SE) and `data2` (voices)
/// under it. `marie`'s pictures stay on `data4` alone either way.
pub fn mount(data4: &Path, steam: Option<&Path>) -> Result<Vfs<Archives>, String> {
    let mut archives = Vec::new();
    if let Some(steam) = steam {
        for name in ["data1.dat", "data2.dat"] {
            archives.push((steam.join(name), RotateKey::AMANTES_AMENTES));
        }
    }
    archives.push((data4.to_owned(), RotateKey::ACTA_EST_FABULA));
    let mut files = Vec::new();
    let mut keys = Vec::new();
    for (path, key) in archives {
        let file = File::open(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        files.push((path, file));
        keys.push(key);
    }
    Vfs::mount(Archives(files), keys)
}

struct Bgm {
    entry: Entry,
    read: u64,
    stream: codec::VorbisStream,
    resampler: codec::Resampler,
}

/// A sound effect or voice decoded whole at its command, entering its channel's ring as room frees up.
struct Pending {
    channel: Channel,
    format: codec::Pcm,
    samples: Vec<i16>,
    pushed: usize,
}

pub struct Sound {
    vfs: Vfs<Archives>,
    feeder: Feeder,
    mixer: Mixer,
    bgm: Option<Bgm>,
    pending: Vec<Pending>,
    wav: BufWriter<File>,
    events: BufWriter<File>,
    frames: u64,
    grain: Vec<i16>,
    missing: Vec<String>,
}

impl Sound {
    pub fn new(out: &Path, vfs: Vfs<Archives>) -> Result<Self, String> {
        let wav_path = out.join("audio.wav");
        let mut wav = BufWriter::new(
            File::create(&wav_path).map_err(|error| format!("{}: {error}", wav_path.display()))?,
        );
        wav.write_all(&wav_header(0))
            .map_err(|error| error.to_string())?;
        let csv_path = out.join("audio.csv");
        let mut events = BufWriter::new(
            File::create(&csv_path).map_err(|error| format!("{}: {error}", csv_path.display()))?,
        );
        writeln!(
            events,
            "frame,wav_frame,channel,path,volume,fade_frames,decoded_frames"
        )
        .map_err(|error| error.to_string())?;
        let (feeder, mixer) = audio::mixer(RATE);
        Ok(Self {
            vfs,
            feeder,
            mixer,
            bgm: None,
            pending: Vec::new(),
            wav,
            events,
            frames: 0,
            grain: vec![0; FRAMES_PER_FRAME * 2],
            missing: Vec::new(),
        })
    }

    /// Applies `commands`, then mixes one frame of output into the WAV.
    pub fn frame(&mut self, frame: u64, commands: Vec<Audio>) -> Result<(), String> {
        for command in commands {
            self.apply(frame, command)?;
        }
        self.feed_bgm()?;
        self.feed_pending()?;
        self.mixer.mix(&mut self.grain);
        let bytes: Vec<u8> = self
            .grain
            .iter()
            .flat_map(|sample| sample.to_le_bytes())
            .collect();
        self.wav
            .write_all(&bytes)
            .map_err(|error| error.to_string())?;
        self.frames += FRAMES_PER_FRAME as u64;
        Ok(())
    }

    fn apply(&mut self, frame: u64, command: Audio) -> Result<(), String> {
        let stop = matches!(command, Audio::MusicStop { .. });
        let (channel, path, volume, fade) = match command {
            Audio::Se { src } => (Channel::Se, Some(format!("data/se/{src}.ogg")), None, 0),
            Audio::Voice { name } => (Channel::Voice, voice_path(&name), None, 0),
            Audio::Music { src, volume, fade } => (
                Channel::Bgm,
                src.map(|src| format!("data/bgm/{src}.ogg")),
                volume,
                audio::fade_frames(fade, RATE),
            ),
            Audio::MusicStop { fade } => (
                Channel::Bgm,
                None,
                Some(0.0),
                audio::fade_frames(fade, RATE),
            ),
        };
        if stop {
            self.feeder.fade_out(channel, fade);
            if self.feeder.closed(channel) {
                self.bgm = None;
            }
        } else if let Some(volume) = volume {
            self.feeder.fade(channel, volume, fade);
        }
        let mut decoded = 0;
        if let Some(path) = &path {
            match self.vfs.lookup(path) {
                None => self.missing.push(path.clone()),
                Some(entry) if channel == Channel::Bgm => {
                    self.feeder.start(Channel::Bgm);
                    self.bgm = Some(Bgm {
                        entry,
                        read: 0,
                        stream: codec::VorbisStream::new(),
                        resampler: codec::Resampler::new(RATE),
                    });
                }
                Some(entry) => {
                    let file = whole(&self.vfs, entry)?;
                    let mut pcm = Vec::new();
                    let file_format =
                        codec::decode_vorbis(&file, |samples| pcm.extend_from_slice(samples))
                            .map_err(|error| format!("{path}: {error}"))?;
                    let mut converter = codec::Resampler::new(RATE);
                    let (format, at_rate) = converter.process(file_format, &pcm);
                    let mut pcm = at_rate.to_vec();
                    pcm.extend_from_slice(converter.finish());
                    self.feeder.start(channel);
                    decoded = pcm.len() / usize::from(format.channels);
                    self.pending.retain(|pending| pending.channel != channel);
                    self.pending.push(Pending {
                        channel,
                        format,
                        samples: pcm,
                        pushed: 0,
                    });
                }
            }
        }
        writeln!(
            self.events,
            "{frame},{},{channel:?},{},{},{fade},{decoded}",
            self.frames,
            path.unwrap_or_default(),
            volume.map_or_else(String::new, |volume| volume.to_string()),
        )
        .map_err(|error| error.to_string())
    }

    /// Decodes BGM a packet at a time, reading a chunk whenever the decoder runs out of whole pages, until a second
    /// is queued, the ring has no room for a packet, or the file ends. Frames of a restarted track stay in the ring
    /// until the next mix, so `queued` alone can let a packet overflow it.
    fn feed_bgm(&mut self) -> Result<(), String> {
        let Some(bgm) = &mut self.bgm else {
            return Ok(());
        };
        let size = u64::from(bgm.entry.size);
        while self.feeder.queued(Channel::Bgm) < RATE as usize
            && self.feeder.free(Channel::Bgm) >= codec::MAX_PACKET_FRAMES
        {
            match bgm
                .stream
                .decode_packet()
                .map_err(|error| error.to_string())?
            {
                Decoded::Packet(format, samples) => {
                    let (format, samples) = bgm.resampler.process(format, samples);
                    self.feeder
                        .push(Channel::Bgm, format, samples)
                        .map_err(|error| error.to_string())?;
                    if self.feeder.closed(Channel::Bgm) {
                        self.bgm = None;
                        return Ok(());
                    }
                }
                Decoded::Ended => {
                    if let Some(format) = bgm.stream.format() {
                        let format = codec::Pcm {
                            rate: RATE,
                            ..format
                        };
                        self.feeder
                            .push(Channel::Bgm, format, bgm.resampler.finish())
                            .map_err(|error| error.to_string())?;
                    }
                    self.feeder.end(Channel::Bgm);
                    self.bgm = None;
                    return Ok(());
                }
                Decoded::Starved if bgm.read < size => {
                    let len = BGM_CHUNK.min(bgm.entry.read_len() - bgm.read);
                    let chunk = self.vfs.read(
                        bgm.entry,
                        bgm.read,
                        usize::try_from(len).map_err(|error| error.to_string())?,
                    )?;
                    let real = usize::try_from(len.min(size - bgm.read))
                        .map_err(|error| error.to_string())?;
                    bgm.read += len;
                    bgm.stream.push(&chunk[..real]);
                    if bgm.read >= size {
                        bgm.stream.finish();
                    }
                }
                Decoded::Starved => return Err("BGM ends mid-packet".to_owned()),
            }
        }
        Ok(())
    }

    /// Pushes as much of each pending sound as its ring takes, ending the channel once all of it is in.
    fn feed_pending(&mut self) -> Result<(), String> {
        for pending in &mut self.pending {
            let width = usize::from(pending.format.channels);
            let room = self.feeder.free(pending.channel) * width;
            let end = (pending.pushed + room).min(pending.samples.len());
            self.feeder
                .push(
                    pending.channel,
                    pending.format,
                    &pending.samples[pending.pushed..end],
                )
                .map_err(|error| error.to_string())?;
            pending.pushed = end;
            if end == pending.samples.len() {
                self.feeder.end(pending.channel);
            }
        }
        self.pending
            .retain(|pending| pending.pushed < pending.samples.len());
        Ok(())
    }

    /// Finishes the WAV header and prints the run's sound summary.
    pub fn finish(mut self) -> Result<(), String> {
        let data_bytes = u32::try_from(self.frames * 4).map_err(|error| error.to_string())?;
        self.wav
            .seek(SeekFrom::Start(0))
            .map_err(|error| error.to_string())?;
        self.wav
            .write_all(&wav_header(data_bytes))
            .map_err(|error| error.to_string())?;
        self.wav.flush().map_err(|error| error.to_string())?;
        self.events.flush().map_err(|error| error.to_string())?;
        for path in &self.missing {
            println!("sound missing: {path}");
        }
        println!(
            "audio.wav: {} frames at {RATE} Hz, {} underrun frames, {} sound files missing",
            self.frames,
            self.feeder.underruns(),
            self.missing.len()
        );
        Ok(())
    }
}

/// A voice `v_xx1234` lives in `data/voice/xx/`.
fn voice_path(name: &str) -> Option<String> {
    let folder = name.get(2..4)?;
    Some(format!("data/voice/{folder}/{name}.ogg"))
}

fn whole(vfs: &Vfs<Archives>, entry: Entry) -> Result<Vec<u8>, String> {
    let len = usize::try_from(entry.read_len()).map_err(|error| error.to_string())?;
    let mut file = vfs.read(entry, 0, len)?;
    file.truncate(entry.size as usize);
    Ok(file)
}

/// A 44-byte WAV header for 16-bit stereo PCM at [`RATE`].
fn wav_header(data_bytes: u32) -> [u8; 44] {
    let mut header = [0; 44];
    header[0..4].copy_from_slice(b"RIFF");
    header[4..8].copy_from_slice(&(data_bytes + 36).to_le_bytes());
    header[8..16].copy_from_slice(b"WAVEfmt ");
    header[16..20].copy_from_slice(&16_u32.to_le_bytes());
    header[20..22].copy_from_slice(&1_u16.to_le_bytes());
    header[22..24].copy_from_slice(&2_u16.to_le_bytes());
    header[24..28].copy_from_slice(&RATE.to_le_bytes());
    header[28..32].copy_from_slice(&(RATE * 4).to_le_bytes());
    header[32..34].copy_from_slice(&4_u16.to_le_bytes());
    header[34..36].copy_from_slice(&16_u16.to_le_bytes());
    header[36..40].copy_from_slice(b"data");
    header[40..44].copy_from_slice(&data_bytes.to_le_bytes());
    header
}
