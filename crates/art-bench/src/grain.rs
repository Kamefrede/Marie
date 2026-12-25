//! The CPU cost of one mixer grain with the decoding that feeds it. Every decoding lane plays the same Ogg Vorbis
//! file.

use std::borrow::Cow;

use audio::{Channel, Clip, Fed, Feeder, Mixer, Streamed, Volumes};
use codec::{Decoded, Pcm, VorbisStream};

pub const GRAIN: usize = 512;
pub const RATE: u32 = 44_100;
/// Files are read in chunks: whole tracks for every lane do not fit in memory.
const CHUNK: usize = 16 * 1024;
const ONE_SHOTS: usize = 4;
const ASIDE_FADE: u32 = u32::MAX / 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Load {
    Music,
    Full,
}

impl Load {
    pub fn parse(word: &str) -> Result<Self, String> {
        match word {
            "music" => Ok(Self::Music),
            "full" => Ok(Self::Full),
            _ => Err(format!("grain load {word} is not music or full")),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Cost {
    pub decode_us: u64,
    pub mix_us: u64,
}

pub struct Grains<'a> {
    ogg: &'a [u8],
    feeder: Feeder,
    mixer: Mixer,
    lanes: Vec<Streamed>,
    shots: bool,
    out: Vec<i16>,
}

impl<'a> Grains<'a> {
    /// Each lane starts with a grain queued, so the first timed grain decodes as a steady one does.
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

    #[must_use]
    pub fn samples(&self) -> &[i16] {
        &self.out
    }

    #[must_use]
    pub fn underruns(&self) -> u64 {
        self.feeder.underruns()
    }

    fn open(&mut self, channel: Channel) -> Result<(), String> {
        let mut lane = Streamed::new(channel, self.ogg.len() as u64, true, RATE);
        self.feeder.start(channel);
        fill(&mut self.feeder, &mut lane, self.ogg)?;
        self.feeder.play(channel);
        self.lanes.push(lane);
        Ok(())
    }
}

fn fill(feeder: &mut Feeder, lane: &mut Streamed, ogg: &[u8]) -> Result<(), String> {
    let fed = lane.feed(feeder, GRAIN, |offset| {
        let start = usize::try_from(offset).map_err(|error| error.to_string())?;
        Ok(Cow::Borrowed(&ogg[start..ogg.len().min(start + CHUNK)]))
    })?;
    if fed == Fed::Hollow {
        return Err("the file holds no samples".to_owned());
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
