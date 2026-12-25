use std::borrow::Cow;

use codec::{Decoded, VorbisStream};

use crate::{Channel, Feeder};

pub struct Streamed {
    pub channel: Channel,
    pub looping: bool,
    stream: VorbisStream,
    size: u64,
    read: u64,
}

#[must_use]
pub const fn feed_step(rate: u32) -> usize {
    rate as usize / 10
}

/// How many [`feed_step`]s a playing channel has queued before a file starts. One is too few: on the Vita an effect
/// can take longer than that to open.
const START_STEPS: usize = 2;

/// Which of `streams`, each a channel and whether it plays yet, to feed next, and up to how many queued frames.
///
/// A playing channel that could run dry while a file starts comes first ([`START_STEPS`]), then a file still to start,
/// then the emptiest channel. None when each has a second queued or no room for a packet.
#[must_use]
pub fn next_feed(
    feeder: &Feeder,
    streams: impl IntoIterator<Item = (Channel, bool)>,
) -> Option<(usize, usize)> {
    let step = feed_step(feeder.rate());
    let ahead = feeder.rate() as usize;
    streams
        .into_iter()
        .enumerate()
        .map(|(index, (channel, plays))| (index, channel, plays, feeder.queued(channel)))
        .filter(|&(_, channel, _, queued)| {
            queued < ahead && feeder.free(channel) >= codec::MAX_PACKET_FRAMES
        })
        .min_by_key(|&(_, _, plays, queued)| {
            let urgency = match (plays, queued < START_STEPS * step) {
                (true, true) => 0,
                (false, _) => 1,
                (true, false) => 2,
            };
            (urgency, queued)
        })
        .map(|(index, _, plays, queued)| {
            let target = if plays { queued + step } else { step };
            (index, target.min(ahead))
        })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fed {
    Queued,
    /// The ring has no room for a packet and less than the target is queued: files replaced since the last mix still
    /// hold it. A channel started now would run dry.
    Full,
    Ended,
    Hollow,
}

impl Streamed {
    #[must_use]
    pub fn new(channel: Channel, size: u64, looping: bool, rate: u32) -> Self {
        Self {
            channel,
            looping,
            stream: VorbisStream::new(rate),
            size,
            read: 0,
        }
    }

    pub fn restart(&mut self, size: u64, looping: bool) {
        self.stream.restart();
        self.size = size;
        self.read = 0;
        self.looping = looping;
    }

    pub fn close(&mut self) {
        self.stream.restart();
    }

    /// Decodes until `target` frames are queued, the ring has no room for a packet, or the file ends. `chunk(offset)`
    /// gives the file's next bytes from `offset`; bytes past the file's size are read but not decoded. Frames of a
    /// restarted channel stay in the ring until the next mix, so `queued` alone could let a packet overflow it.
    pub fn feed<'a>(
        &mut self,
        feeder: &mut Feeder,
        target: usize,
        mut chunk: impl FnMut(u64) -> Result<Cow<'a, [u8]>, String>,
    ) -> Result<Fed, String> {
        while feeder.queued(self.channel) < target
            && feeder.free(self.channel) >= codec::MAX_PACKET_FRAMES
        {
            match self
                .stream
                .decode_packet()
                .map_err(|error| error.to_string())?
            {
                Decoded::Packet(format, samples) => {
                    feeder
                        .push(self.channel, format, samples)
                        .map_err(|error| error.to_string())?;
                    if feeder.closed(self.channel) {
                        self.close();
                        return Ok(Fed::Ended);
                    }
                }
                Decoded::Ended => {
                    let rewound = self.looping && self.stream.rewind();
                    if rewound {
                        self.read = 0;
                        continue;
                    }
                    feeder.end(self.channel);
                    self.close();
                    return Ok(if self.looping {
                        Fed::Hollow
                    } else {
                        Fed::Ended
                    });
                }
                Decoded::Starved if self.read < self.size => {
                    let bytes = chunk(self.read)?;
                    if bytes.is_empty() {
                        return Err("a chunk read gave no bytes".to_owned());
                    }
                    let real = usize::try_from(self.size - self.read)
                        .map_or(bytes.len(), |left| left.min(bytes.len()));
                    self.stream.push(&bytes[..real]);
                    self.read += bytes.len() as u64;
                    if self.read >= self.size {
                        self.stream.finish();
                    }
                }
                Decoded::Starved => return Err("the file ends mid-packet".to_owned()),
            }
        }
        Ok(if feeder.queued(self.channel) < target {
            Fed::Full
        } else {
            Fed::Queued
        })
    }
}
