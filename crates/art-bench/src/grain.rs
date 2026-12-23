//! The CPU cost of one mixer grain with the decoding that feeds it (rows 46 and 77).
//!
//! vita-app's audio decode thread and mixer thread run here on one thread, so a grain's decoding and mixing are
//! timed together.
//!
//! Every decoding lane plays the same Ogg Vorbis file. Voices and effects are shorter files of the same codec, most of
//! them mono, so a stereo music file is the dearer case. The four one-shots are clips of the file's first second.

use audio::{Channel, Clip, Feeder, Mixer, Volumes};
use codec::{Decoded, Pcm, VorbisStream};

/// vita-app's grain and port rate (crates/vita-app/src/sound.rs).
pub const GRAIN: usize = 512;
pub const RATE: u32 = 44_100;
/// What vita-app's decode thread reads from a file at a time: whole tracks for every lane do not fit in memory.
const CHUNK: usize = 16 * 1024;
const ONE_SHOTS: usize = 4;
/// Long enough that the track set aside never ends inside a step.
const ASIDE_FADE: u32 = u32::MAX / 2;

/// What plays during the step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Load {
    /// One music track.
    Music,
    /// The heaviest the engine plays: a track fading under a new one, a voice and four one-shots.
    Full,
}

impl Load {
    /// # Errors
    ///
    /// When `word` is neither `music` nor `full`.
    pub fn parse(word: &str) -> Result<Self, String> {
        match word {
            "music" => Ok(Self::Music),
            "full" => Ok(Self::Full),
            _ => Err(format!("grain load {word} is not music or full")),
        }
    }
}

/// One grain's cost in microseconds.
#[derive(Clone, Copy, Debug)]
pub struct Cost {
    pub decode_us: u64,
    pub mix_us: u64,
}

struct Lane {
    channel: Channel,
    stream: VorbisStream,
    /// Bytes of the file handed to `stream` so far.
    read: usize,
}

pub struct Grains<'a> {
    ogg: &'a [u8],
    feeder: Feeder,
    mixer: Mixer,
    lanes: Vec<Lane>,
    shots: bool,
    out: Vec<i16>,
}

impl<'a> Grains<'a> {
    /// Starts `load`'s lanes on `ogg`, each with a grain queued, so the first timed grain decodes as a steady one does.
    ///
    /// # Errors
    ///
    /// When `ogg` does not decode at [`RATE`].
    pub fn new(ogg: &'a [u8], load: Load) -> Result<Self, String> {
        let clips = match load {
            Load::Music => Vec::new(),
            Load::Full => {
                let (format, samples) = first_second(ogg)?;
                (0..ONE_SHOTS)
                    .map(|_| {
                        Clip::new(audio::ClipKind::System, format, samples.clone(), RATE)
                            .map_err(|error| error.to_string())
                    })
                    .collect::<Result<_, _>>()?
            }
        };
        let (feeder, mixer) = audio::mixer(RATE, clips, Volumes::PC);
        let mut grains = Self {
            ogg,
            feeder,
            mixer,
            lanes: Vec::new(),
            shots: load == Load::Full,
            out: vec![0; GRAIN * 2],
        };
        grains.open(Channel::Bgm)?;
        if load == Load::Full {
            grains.feeder.fade_out(Channel::Bgm, ASIDE_FADE);
            if !grains.feeder.set_music_aside("aside") {
                return Err("the first track was not set aside".to_owned());
            }
            grains.lanes[0].channel = Channel::FadingBgm;
            grains.open(Channel::Bgm)?;
            grains.open(Channel::Voice)?;
        }
        Ok(grains)
    }

    /// Decodes what each lane needs for the next grain, then mixes it.
    ///
    /// # Errors
    ///
    /// When a lane's decoding fails.
    pub fn grain(&mut self, mut clock_us: impl FnMut() -> u64) -> Result<Cost, String> {
        let t0 = clock_us();
        for lane in &mut self.lanes {
            fill(&mut self.feeder, lane, self.ogg)?;
        }
        if self.shots {
            for index in self.mixer.one_shots()..ONE_SHOTS {
                self.feeder
                    .one_shot(index)
                    .map_err(|error| error.to_string())?;
            }
        }
        let t1 = clock_us();
        self.mixer.mix(&mut self.out);
        let t2 = clock_us();
        Ok(Cost {
            decode_us: t1 - t0,
            mix_us: t2 - t1,
        })
    }

    /// The last grain's mixed stereo frames.
    #[must_use]
    pub fn samples(&self) -> &[i16] {
        &self.out
    }

    /// Output frames where an open lane had nothing ready.
    #[must_use]
    pub fn underruns(&self) -> u64 {
        self.feeder.underruns()
    }

    fn open(&mut self, channel: Channel) -> Result<(), String> {
        let mut lane = Lane {
            channel,
            stream: VorbisStream::new(RATE),
            read: 0,
        };
        self.feeder.start(channel);
        fill(&mut self.feeder, &mut lane, self.ogg)?;
        self.feeder.play(channel);
        self.lanes.push(lane);
        Ok(())
    }
}

/// Keeps `lane` a grain ahead of the mixer, restarting the file at its end as music loops.
fn fill(feeder: &mut Feeder, lane: &mut Lane, ogg: &[u8]) -> Result<(), String> {
    while feeder.queued(lane.channel) < GRAIN {
        match lane
            .stream
            .decode_packet()
            .map_err(|error| error.to_string())?
        {
            Decoded::Packet(format, samples) => {
                feeder
                    .push(lane.channel, format, samples)
                    .map_err(|error| error.to_string())?;
            }
            Decoded::Ended => {
                if !lane.stream.rewind() {
                    return Err("the file holds no samples".to_owned());
                }
                lane.read = 0;
            }
            Decoded::Starved => push_chunk(&mut lane.stream, &mut lane.read, ogg)?,
        }
    }
    Ok(())
}

fn push_chunk(stream: &mut VorbisStream, read: &mut usize, ogg: &[u8]) -> Result<(), String> {
    if *read == ogg.len() {
        return Err("the file ends mid-packet".to_owned());
    }
    let end = ogg.len().min(*read + CHUNK);
    stream.push(&ogg[*read..end]);
    *read = end;
    if end == ogg.len() {
        stream.finish();
    }
    Ok(())
}

/// Up to the file's first second, decoded once: decoding a whole track would take the Vita longer than the step.
fn first_second(ogg: &[u8]) -> Result<(Pcm, Vec<i16>), String> {
    let mut stream = VorbisStream::new(RATE);
    let mut read = 0;
    let mut samples = Vec::new();
    let mut format = None;
    loop {
        match stream.decode_packet().map_err(|error| error.to_string())? {
            Decoded::Packet(pcm, packet) => {
                samples.extend_from_slice(packet);
                format = Some(pcm);
                if samples.len() >= RATE as usize * usize::from(pcm.channels) {
                    break;
                }
            }
            Decoded::Starved => push_chunk(&mut stream, &mut read, ogg)?,
            Decoded::Ended => break,
        }
    }
    let format = format.ok_or("the file holds no samples")?;
    Ok((format, samples))
}
