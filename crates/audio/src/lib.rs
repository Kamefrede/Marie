//! The mixer: one stereo output fed by four channels (BGM, sound effects, voice, system voice), each with its own
//! volume and fade. The platform pushes decoded PCM into a channel through a [`Feeder`] and pulls mixed grains out of
//! the [`Mixer`]. Each channel's PCM waits in a fixed ring, so sound memory is set when the mixer is made. The mixer
//! does no I/O, starts no threads and reads no clock: a channel's position is the number of frames mixed since it
//! started.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering, fence};

/// The sound kinds the script addresses, one mixer channel each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    Bgm,
    Se,
    Voice,
    SystemVoice,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// The PCM's sample rate differs from the output's. The mixer does not resample: `codec` decodes at the output
    /// rate.
    Rate { pcm: u32, output: u32 },
    /// Only mono and stereo PCM is mixed.
    Channels(u16),
    /// This many frames do not fit in the channel's ring now.
    Full(usize),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rate { pcm, output } => write!(f, "audio: {pcm} Hz PCM into a {output} Hz mixer"),
            Self::Channels(count) => write!(f, "audio: {count}-channel PCM"),
            Self::Full(frames) => write!(f, "audio: {frames} frames overflow the ring"),
        }
    }
}

impl std::error::Error for Error {}

/// Converts a duration in milliseconds to output frames.
#[must_use]
pub fn millis_frames(ms: u32, rate: u32) -> u32 {
    let frames = u64::from(ms) * u64::from(rate) / 1000;
    u32::try_from(frames).unwrap_or(u32::MAX)
}

/// Converts a script `fade-time` to output frames.
///
/// **Assumption**: the unit is seconds and the ramp is linear in gain. Neither is read from the PC engine yet: the
/// UTF-16 `fade-time` string at file offset 0x365280 in `malie_fabula.exe` has not been followed to its use. Seconds
/// fits the one call seen in the PC boot trace (`volume=0.3 fade-time=5`).
#[must_use]
pub fn fade_frames(fade_time: f32, rate: u32) -> u32 {
    let frames = (f64::from(fade_time.max(0.0)) * f64::from(rate)).round();
    // The cast saturates; a fade of more than a day at any rate is no fade the script asks for.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "rounded, non-negative, saturating"
    )]
    let frames = frames as u32;
    frames
}

/// Frames each channel's ring holds: about 1.49 s at 44.1 kHz, 256 KiB of packed stereo frames. A power of two, so a
/// position maps to its slot with a mask.
pub const RING_FRAMES: usize = 1 << 16;

/// One channel's state shared by the feeder and the mixer. The PCM ring is single-producer, single-consumer: the
/// feeder alone moves `tail`, the mixer alone moves `head`. Positions count frames and wrap.
#[derive(Debug)]
struct Lane {
    /// Stereo frames, left in the low 16 bits.
    slots: Box<[AtomicU32]>,
    head: AtomicUsize,
    tail: AtomicUsize,
    /// Bumped after `begin` and `open` change on start or stop, so the mixer drops what came before `begin`.
    generation: AtomicU32,
    begin: AtomicUsize,
    /// More samples may come. Cleared on end and stop.
    open: AtomicBool,
    /// Set on start: the mixer neither plays nor counts the channel until the feeder has queued its first samples.
    held: AtomicBool,
    /// A sequence lock over `target` and `fade_frames`: odd while the feeder writes them.
    fade_sequence: AtomicU32,
    target: AtomicU32,
    fade_frames: AtomicU32,
}

impl Lane {
    fn new() -> Self {
        Self {
            slots: (0..RING_FRAMES).map(|_| AtomicU32::new(0)).collect(),
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
            generation: AtomicU32::new(0),
            begin: AtomicUsize::new(0),
            open: AtomicBool::new(false),
            held: AtomicBool::new(false),
            fade_sequence: AtomicU32::new(0),
            target: AtomicU32::new(1.0_f32.to_bits()),
            fade_frames: AtomicU32::new(0),
        }
    }

    /// Frames between the mixer and the tail, stale ones included: the slots the feeder may not overwrite.
    fn used(&self) -> usize {
        let tail = self.tail.load(Ordering::Relaxed);
        tail.wrapping_sub(self.head.load(Ordering::Acquire))
    }

    /// Frames the channel will still play. Until the mixer takes up a start or stop, what lies before `begin` is
    /// stale and does not count.
    fn queued(&self) -> usize {
        let tail = self.tail.load(Ordering::Relaxed);
        let since_begin = tail.wrapping_sub(self.begin.load(Ordering::Relaxed));
        self.used().min(since_begin)
    }

    /// Moves the mixer to the current tail: `open` true starts the channel held, false stops it.
    fn restart(&self, open: bool) {
        self.begin
            .store(self.tail.load(Ordering::Relaxed), Ordering::Relaxed);
        self.open.store(open, Ordering::Relaxed);
        self.held.store(open, Ordering::Relaxed);
        self.generation.fetch_add(1, Ordering::Release);
    }
}

#[derive(Debug)]
struct Shared {
    rate: u32,
    lanes: [Lane; 4],
    underruns: AtomicU64,
    /// Per channel: output frames where it was open and empty.
    starved: [AtomicU64; 4],
}

/// Makes a mixer and the feeder that fills it. Each may live on its own thread: they share no lock, and neither
/// allocates after this call.
#[must_use]
pub fn mixer(rate: u32) -> (Feeder, Mixer) {
    let shared = Arc::new(Shared {
        rate,
        lanes: [Lane::new(), Lane::new(), Lane::new(), Lane::new()],
        underruns: AtomicU64::new(0),
        starved: [const { AtomicU64::new(0) }; 4],
    });
    let mixer = Mixer {
        shared: Arc::clone(&shared),
        tracks: [Track::new(), Track::new(), Track::new(), Track::new()],
    };
    (
        Feeder {
            shared,
            fading_out: [None; 4],
        },
        mixer,
    )
}

/// The decoding side: starts, fills, ends and fades channels. Its writes take `&mut self`, so one thread feeds.
#[derive(Debug)]
pub struct Feeder {
    shared: Arc<Shared>,
    /// Per channel during a fade-out: the frames the channel still takes before it ends.
    fading_out: [Option<usize>; 4],
}

impl Feeder {
    #[must_use]
    pub fn rate(&self) -> u32 {
        self.shared.rate
    }

    /// Starts `channel` from position 0, dropping what it was playing. Its volume carries over. The channel stays
    /// silent, and counts no underrun, until [`Self::play`] or [`Self::end`]: a file's start is not a dry run.
    pub fn start(&mut self, channel: Channel) {
        self.fading_out[channel as usize] = None;
        self.lane(channel).restart(true);
    }

    /// Lets the mixer play a started `channel` from what is queued. Call it once a fill pass has queued the file's
    /// first samples. On a playing channel it does nothing.
    pub fn play(&mut self, channel: Channel) {
        self.lane(channel).held.store(false, Ordering::Release);
    }

    /// Appends decoded PCM to `channel`. Mono is spread to both sides. During a fade-out, frames past its end are
    /// dropped, and the channel ends with the fade's last frame.
    ///
    /// # Errors
    ///
    /// When `format` is not this mixer's rate, or not mono or stereo, or the frames do not fit in [`Self::free`].
    pub fn push(
        &mut self,
        channel: Channel,
        format: codec::Pcm,
        samples: &[i16],
    ) -> Result<(), Error> {
        if format.rate != self.shared.rate {
            return Err(Error::Rate {
                pcm: format.rate,
                output: self.shared.rate,
            });
        }
        let frames = match format.channels {
            1 | 2 => samples.len() / usize::from(format.channels),
            count => return Err(Error::Channels(count)),
        };
        if frames > self.free(channel) {
            return Err(Error::Full(frames));
        }
        let mut taken = frames;
        if let Some(left) = &mut self.fading_out[channel as usize] {
            taken = frames.min(*left);
            *left -= taken;
        }
        let samples = &samples[..taken * usize::from(format.channels)];
        let lane = self.lane(channel);
        let mut tail = lane.tail.load(Ordering::Relaxed);
        for frame in samples.chunks_exact(usize::from(format.channels)) {
            let [left, right] = match *frame {
                [mono] => [mono, mono],
                [left, right] => [left, right],
                _ => unreachable!("chunks of 1 or 2"),
            };
            let packed = u32::from(left.cast_unsigned()) | u32::from(right.cast_unsigned()) << 16;
            lane.slots[tail & (RING_FRAMES - 1)].store(packed, Ordering::Relaxed);
            tail = tail.wrapping_add(1);
        }
        lane.tail.store(tail, Ordering::Release);
        if self.fading_out[channel as usize] == Some(0) {
            self.end(channel);
        }
        Ok(())
    }

    /// Marks `channel`'s PCM complete and plays it: once its queue runs out it stops, with no underrun counted.
    pub fn end(&mut self, channel: Channel) {
        let lane = self.lane(channel);
        lane.open.store(false, Ordering::Release);
        lane.held.store(false, Ordering::Release);
    }

    /// Stops `channel` now.
    pub fn stop(&mut self, channel: Channel) {
        self.fading_out[channel as usize] = None;
        self.lane(channel).restart(false);
    }

    /// Fades `channel` to silence over `frames` output frames, then ends it: it takes only the frames the fade
    /// still needs beyond its queue. Frames already queued past the fade play at volume 0.
    pub fn fade_out(&mut self, channel: Channel, frames: u32) {
        self.fade(channel, 0.0, frames);
        let fade = usize::try_from(frames).unwrap_or(usize::MAX);
        let left = fade.saturating_sub(self.queued(channel));
        self.fading_out[channel as usize] = Some(left);
        if left == 0 {
            self.end(channel);
        }
    }

    /// Whether `channel` takes no more PCM: it ended, was stopped, or finished its fade-out. Its decoder can go.
    #[must_use]
    pub fn closed(&self, channel: Channel) -> bool {
        !self.lane(channel).open.load(Ordering::Relaxed)
    }

    /// Moves `channel`'s volume to `volume` (linear, 1 = full) over `frames` output frames, in a straight line.
    pub fn fade(&mut self, channel: Channel, volume: f32, frames: u32) {
        let lane = self.lane(channel);
        lane.fade_sequence.fetch_add(1, Ordering::Relaxed);
        fence(Ordering::Release);
        lane.target.store(volume.to_bits(), Ordering::Relaxed);
        lane.fade_frames.store(frames, Ordering::Relaxed);
        lane.fade_sequence.fetch_add(1, Ordering::Release);
    }

    /// Frames of `channel` pushed and not yet mixed, so a feeder can keep a channel ahead.
    #[must_use]
    pub fn queued(&self, channel: Channel) -> usize {
        self.lane(channel).queued()
    }

    /// Frames `channel`'s ring can take now.
    #[must_use]
    pub fn free(&self, channel: Channel) -> usize {
        RING_FRAMES - self.lane(channel).used()
    }

    /// Output frames where an open channel had no samples ready, since the mixer was made.
    #[must_use]
    pub fn underruns(&self) -> u64 {
        self.shared.underruns.load(Ordering::Relaxed)
    }

    /// A handle that reads the underrun count from another thread.
    #[must_use]
    pub fn meter(&self) -> Meter {
        Meter {
            shared: Arc::clone(&self.shared),
        }
    }

    fn lane(&self, channel: Channel) -> &Lane {
        &self.shared.lanes[channel as usize]
    }
}

/// Reads the mixer's underrun count from any thread.
#[derive(Clone, Debug)]
pub struct Meter {
    shared: Arc<Shared>,
}

impl Meter {
    /// Output frames where an open channel had no samples ready, since the mixer was made.
    #[must_use]
    pub fn underruns(&self) -> u64 {
        self.shared.underruns.load(Ordering::Relaxed)
    }

    /// Output frames where `channel` was open and had no samples ready, since the mixer was made.
    #[must_use]
    pub fn starved(&self, channel: Channel) -> u64 {
        self.shared.starved[channel as usize].load(Ordering::Relaxed)
    }

    /// Frames of `channel` pushed and not yet mixed.
    #[must_use]
    pub fn queued(&self, channel: Channel) -> usize {
        self.shared.lanes[channel as usize].queued()
    }
}

/// The mixer's own view of a channel.
#[derive(Debug)]
struct Track {
    generation: u32,
    fade_sequence: u32,
    /// Frames mixed since the track started.
    position: u64,
    gain: f32,
    target: f32,
    /// Gain added per frame while `fade_left` frames of a fade remain.
    step: f32,
    fade_left: u32,
}

impl Track {
    const fn new() -> Self {
        Self {
            generation: 0,
            fade_sequence: 0,
            position: 0,
            gain: 1.0,
            target: 1.0,
            step: 0.0,
            fade_left: 0,
        }
    }

    /// Takes up a fade the feeder finished writing since the last grain.
    fn sync_fade(&mut self, lane: &Lane) {
        let sequence = lane.fade_sequence.load(Ordering::Acquire);
        if sequence == self.fade_sequence || sequence % 2 == 1 {
            return;
        }
        let target = f32::from_bits(lane.target.load(Ordering::Relaxed));
        let frames = lane.fade_frames.load(Ordering::Relaxed);
        fence(Ordering::Acquire);
        if lane.fade_sequence.load(Ordering::Relaxed) != sequence {
            return;
        }
        self.fade_sequence = sequence;
        self.target = target;
        self.fade_left = frames;
        if frames == 0 {
            self.gain = target;
            return;
        }
        // Lossy only past 2^24 frames (six minutes), where a step's rounding is inaudible.
        #[expect(clippy::cast_precision_loss, reason = "see above")]
        let frames = frames as f32;
        self.step = (target - self.gain) / frames;
    }

    fn step_gain(&mut self) {
        if self.fade_left == 0 {
            return;
        }
        self.fade_left -= 1;
        self.gain = if self.fade_left == 0 {
            self.target
        } else {
            self.gain + self.step
        };
    }
}

/// The output side: mixes up to four channels into interleaved stereo 16-bit frames at one sample rate.
#[derive(Debug)]
pub struct Mixer {
    shared: Arc<Shared>,
    tracks: [Track; 4],
}

impl Mixer {
    #[must_use]
    pub fn rate(&self) -> u32 {
        self.shared.rate
    }

    /// Frames of `channel` mixed since it started.
    #[must_use]
    pub const fn position(&self, channel: Channel) -> u64 {
        self.tracks[channel as usize].position
    }

    /// Fills `out` (interleaved stereo) with the next `out.len() / 2` frames of the mix. Sums clamp to 16 bits.
    pub fn mix(&mut self, out: &mut [i16]) {
        let mut sums = [[0_i32; 2]; 1024];
        let mut underruns = 0;
        for chunk in out.chunks_mut(sums.len() * 2) {
            let frames = chunk.len() / 2;
            let sums = &mut sums[..frames];
            sums.fill([0; 2]);
            let mut starved = [false; 1024];
            for ((track, lane), count) in self
                .tracks
                .iter_mut()
                .zip(&self.shared.lanes)
                .zip(&self.shared.starved)
            {
                let dry = mix_track(track, lane, sums, &mut starved[..frames]);
                if dry > 0 {
                    count.fetch_add(dry as u64, Ordering::Relaxed);
                }
            }
            underruns += starved[..frames].iter().filter(|&&starved| starved).count();
            for (frame, sum) in chunk.as_chunks_mut::<2>().0.iter_mut().zip(sums.iter()) {
                for (slot, side) in frame.iter_mut().zip(sum) {
                    *slot = i16::try_from((*side).clamp(i32::from(i16::MIN), i32::from(i16::MAX)))
                        .unwrap_or_default();
                }
            }
        }
        self.shared
            .underruns
            .fetch_add(underruns as u64, Ordering::Relaxed);
    }
}

/// Adds one channel's next `sums.len()` frames to `sums`, marking frames where it was open but empty, and returns
/// how many there were.
fn mix_track(track: &mut Track, lane: &Lane, sums: &mut [[i32; 2]], starved: &mut [bool]) -> usize {
    let generation = lane.generation.load(Ordering::Acquire);
    let mut head = if generation == track.generation {
        lane.head.load(Ordering::Relaxed)
    } else {
        track.generation = generation;
        track.position = 0;
        lane.begin.load(Ordering::Relaxed)
    };
    track.sync_fade(lane);
    if lane.held.load(Ordering::Acquire) {
        for _ in 0..sums.len() {
            track.step_gain();
        }
        lane.head.store(head, Ordering::Release);
        return 0;
    }
    let open = lane.open.load(Ordering::Acquire);
    let tail = lane.tail.load(Ordering::Acquire);
    let mut dry = 0;
    for (sum, starved) in sums.iter_mut().zip(starved) {
        track.step_gain();
        if head == tail {
            *starved |= open;
            dry += usize::from(open);
            continue;
        }
        let packed = lane.slots[head & (RING_FRAMES - 1)].load(Ordering::Relaxed);
        head = head.wrapping_add(1);
        #[expect(clippy::cast_possible_truncation, reason = "unpacks two 16-bit halves")]
        let sides = [packed as u16, (packed >> 16) as u16];
        for (side, sample) in sum.iter_mut().zip(sides) {
            *side += scale(sample.cast_signed(), track.gain);
        }
        track.position += 1;
    }
    lane.head.store(head, Ordering::Release);
    dry
}

/// `sample * gain`, rounded. At gain 1 the sample passes through unchanged.
fn scale(sample: i16, gain: f32) -> i32 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "|sample * gain| stays far inside i32 for any sane gain"
    )]
    let scaled = (f32::from(sample) * gain).round() as i32;
    scaled
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHANNELS: [Channel; 4] = [
        Channel::Bgm,
        Channel::Se,
        Channel::Voice,
        Channel::SystemVoice,
    ];

    const RATE: u32 = 44_100;
    const MONO: codec::Pcm = codec::Pcm {
        rate: RATE,
        channels: 1,
    };
    const STEREO: codec::Pcm = codec::Pcm {
        rate: RATE,
        channels: 2,
    };

    fn mix(mixer: &mut Mixer, frames: usize) -> Vec<i16> {
        let mut out = vec![0; frames * 2];
        mixer.mix(&mut out);
        out
    }

    #[test]
    fn one_channel_at_full_volume_passes_through_exactly() {
        let (mut feeder, mut mixer) = mixer(RATE);
        feeder.start(Channel::Voice);
        feeder
            .push(Channel::Voice, STEREO, &[1, -1, 32_767, -32_768, 7, 9])
            .unwrap();
        feeder.end(Channel::Voice);
        assert_eq!(mix(&mut mixer, 4), [1, -1, 32_767, -32_768, 7, 9, 0, 0]);
        assert_eq!(mixer.position(Channel::Voice), 3);
        assert_eq!(feeder.underruns(), 0);
    }

    #[test]
    fn mono_spreads_to_both_sides() {
        let (mut feeder, mut mixer) = mixer(RATE);
        feeder.start(Channel::Se);
        feeder.push(Channel::Se, MONO, &[5, -6]).unwrap();
        feeder.play(Channel::Se);
        assert_eq!(mix(&mut mixer, 2), [5, 5, -6, -6]);
    }

    #[test]
    fn channels_sum_and_clamp() {
        let (mut feeder, mut mixer) = mixer(RATE);
        for channel in CHANNELS {
            feeder.start(channel);
        }
        feeder
            .push(Channel::Bgm, STEREO, &[30_000, -30_000, 100, 100])
            .unwrap();
        feeder
            .push(Channel::Se, STEREO, &[10_000, -10_000, 20, -20])
            .unwrap();
        feeder.push(Channel::Voice, MONO, &[1, 3]).unwrap();
        for channel in CHANNELS {
            feeder.play(channel);
        }
        assert_eq!(mix(&mut mixer, 2), [32_767, -32_768, 123, 83]);
    }

    #[test]
    fn volume_scales_and_rounds() {
        let (mut feeder, mut mixer) = mixer(RATE);
        feeder.start(Channel::Bgm);
        feeder.fade(Channel::Bgm, 0.5, 0);
        feeder
            .push(Channel::Bgm, STEREO, &[1_000, -1_000, 3, -3])
            .unwrap();
        feeder.play(Channel::Bgm);
        assert_eq!(mix(&mut mixer, 2), [500, -500, 2, -2]);
    }

    #[test]
    fn a_fade_out_takes_only_the_frames_it_needs_then_ends_the_channel() {
        let (mut feeder, mut mixer) = mixer(RATE);
        feeder.start(Channel::Bgm);
        feeder.push(Channel::Bgm, MONO, &[1000; 2]).unwrap();
        feeder.fade_out(Channel::Bgm, 4);
        assert!(!feeder.closed(Channel::Bgm));
        feeder.push(Channel::Bgm, MONO, &[1000; 10]).unwrap();
        assert!(feeder.closed(Channel::Bgm));
        assert_eq!(feeder.queued(Channel::Bgm), 4);
        let left: Vec<i16> = mix(&mut mixer, 6).chunks(2).map(|frame| frame[0]).collect();
        assert_eq!(left, [750, 500, 250, 0, 0, 0]);
        assert_eq!(feeder.underruns(), 0);
        feeder.start(Channel::Bgm);
        feeder.push(Channel::Bgm, MONO, &[1000; 3]).unwrap();
        assert_eq!(feeder.queued(Channel::Bgm), 3);
        assert!(!feeder.closed(Channel::Bgm));
    }

    #[test]
    fn a_fade_out_shorter_than_the_queue_ends_the_channel_at_once() {
        let (mut feeder, _mixer) = mixer(RATE);
        feeder.start(Channel::Bgm);
        feeder.push(Channel::Bgm, MONO, &[1000; 8]).unwrap();
        feeder.fade_out(Channel::Bgm, 4);
        assert!(feeder.closed(Channel::Bgm));
        feeder.push(Channel::Bgm, MONO, &[1000; 8]).unwrap();
        assert_eq!(feeder.queued(Channel::Bgm), 8);
    }

    #[test]
    fn a_fade_ramps_linearly_and_lands_on_its_target() {
        let (mut feeder, mut mixer) = mixer(RATE);
        feeder.start(Channel::Bgm);
        feeder.push(Channel::Bgm, MONO, &[10_000; 6]).unwrap();
        feeder.play(Channel::Bgm);
        feeder.fade(Channel::Bgm, 0.0, 4);
        let left: Vec<i16> = mix(&mut mixer, 6).into_iter().step_by(2).collect();
        assert_eq!(left, [7_500, 5_000, 2_500, 0, 0, 0]);

        feeder.push(Channel::Bgm, MONO, &[10_000; 2]).unwrap();
        feeder.fade(Channel::Bgm, 1.0, 2);
        let left: Vec<i16> = mix(&mut mixer, 2).into_iter().step_by(2).collect();
        assert_eq!(left, [5_000, 10_000]);
    }

    #[test]
    fn an_open_channel_that_runs_dry_counts_underruns() {
        let (mut feeder, mut mixer) = mixer(RATE);
        feeder.start(Channel::Bgm);
        feeder.push(Channel::Bgm, MONO, &[1]).unwrap();
        feeder.play(Channel::Bgm);
        mix(&mut mixer, 3);
        assert_eq!(feeder.underruns(), 2);
        assert_eq!(feeder.meter().starved(Channel::Bgm), 2);
        assert_eq!(feeder.meter().starved(Channel::Voice), 0);
        feeder.end(Channel::Bgm);
        mix(&mut mixer, 3);
        assert_eq!(feeder.underruns(), 2);
    }

    #[test]
    fn start_restarts_and_stop_silences() {
        let (mut feeder, mut mixer) = mixer(RATE);
        feeder.start(Channel::Voice);
        feeder.push(Channel::Voice, MONO, &[4, 4, 4]).unwrap();
        feeder.play(Channel::Voice);
        mix(&mut mixer, 2);
        feeder.start(Channel::Voice);
        feeder.push(Channel::Voice, MONO, &[6]).unwrap();
        feeder.play(Channel::Voice);
        assert_eq!(mix(&mut mixer, 1), [6, 6]);
        assert_eq!(mixer.position(Channel::Voice), 1);
        assert_eq!(feeder.queued(Channel::Voice), 0);
        feeder.push(Channel::Voice, MONO, &[8]).unwrap();
        feeder.stop(Channel::Voice);
        assert_eq!(mix(&mut mixer, 1), [0, 0]);
        assert_eq!(feeder.underruns(), 0);
    }

    #[test]
    fn a_grain_between_start_and_the_first_push_plays_and_counts_nothing() {
        let (mut feeder, mut mixer) = mixer(RATE);
        feeder.start(Channel::Voice);
        assert_eq!(mix(&mut mixer, 512), vec![0; 1024]);
        assert_eq!(mixer.position(Channel::Voice), 0);
        assert_eq!(feeder.underruns(), 0);
        assert!(!feeder.closed(Channel::Voice));
        feeder.push(Channel::Voice, MONO, &[7, 8]).unwrap();
        feeder.play(Channel::Voice);
        assert_eq!(mix(&mut mixer, 2), [7, 7, 8, 8]);
        assert_eq!(mixer.position(Channel::Voice), 2);
    }

    #[test]
    fn a_short_first_packet_waits_for_the_fill_pass_and_counts_nothing() {
        let (mut feeder, mut mixer) = mixer(RATE);
        feeder.start(Channel::Bgm);
        feeder.push(Channel::Bgm, MONO, &[1; 128]).unwrap();
        assert_eq!(mix(&mut mixer, 512), vec![0; 1024]);
        assert_eq!(feeder.queued(Channel::Bgm), 128);
        feeder.push(Channel::Bgm, MONO, &[2; 512]).unwrap();
        feeder.play(Channel::Bgm);
        let left: Vec<i16> = mix(&mut mixer, 512).into_iter().step_by(2).collect();
        assert_eq!(left[0], 1);
        assert_eq!(left[128], 2);
        assert_eq!(feeder.underruns(), 0);
    }

    #[test]
    fn a_file_that_ends_in_its_first_fill_pass_plays() {
        let (mut feeder, mut mixer) = mixer(RATE);
        feeder.start(Channel::Se);
        feeder.push(Channel::Se, MONO, &[3]).unwrap();
        feeder.end(Channel::Se);
        assert_eq!(mix(&mut mixer, 2), [3, 3, 0, 0]);
        assert_eq!(feeder.underruns(), 0);
    }

    #[test]
    fn pcm_at_another_rate_or_layout_is_refused() {
        let (mut feeder, _mixer) = mixer(RATE);
        let other = codec::Pcm {
            rate: 48_000,
            channels: 2,
        };
        assert_eq!(
            feeder.push(Channel::Bgm, other, &[0, 0]),
            Err(Error::Rate {
                pcm: 48_000,
                output: RATE
            })
        );
        let surround = codec::Pcm {
            rate: RATE,
            channels: 6,
        };
        assert_eq!(
            feeder.push(Channel::Bgm, surround, &[0; 6]),
            Err(Error::Channels(6))
        );
    }

    #[test]
    fn a_restart_counts_only_the_new_file_as_queued() {
        let (mut feeder, mut mixer) = mixer(RATE);
        feeder.start(Channel::Voice);
        feeder.push(Channel::Voice, MONO, &[1; 10]).unwrap();
        feeder.stop(Channel::Voice);
        feeder.start(Channel::Voice);
        feeder.push(Channel::Voice, MONO, &[2; 3]).unwrap();
        feeder.play(Channel::Voice);
        assert_eq!(feeder.queued(Channel::Voice), 3);
        assert_eq!(feeder.free(Channel::Voice), RING_FRAMES - 13);
        assert_eq!(mix(&mut mixer, 2), [2, 2, 2, 2]);
        assert_eq!(feeder.queued(Channel::Voice), 1);
        assert_eq!(feeder.free(Channel::Voice), RING_FRAMES - 1);
    }

    #[test]
    fn the_ring_refuses_what_does_not_fit_and_wraps_around() {
        let (mut feeder, mut mixer) = mixer(RATE);
        feeder.start(Channel::Bgm);
        let full = vec![1; RING_FRAMES * 2];
        feeder.push(Channel::Bgm, STEREO, &full).unwrap();
        feeder.play(Channel::Bgm);
        assert_eq!(feeder.free(Channel::Bgm), 0);
        assert_eq!(feeder.push(Channel::Bgm, MONO, &[2]), Err(Error::Full(1)));
        mix(&mut mixer, RING_FRAMES - 1);
        feeder.push(Channel::Bgm, MONO, &[2, 3]).unwrap();
        assert_eq!(mix(&mut mixer, 4), [1, 1, 2, 2, 3, 3, 0, 0]);
        assert_eq!(feeder.underruns(), 1);
    }

    #[test]
    fn a_feeder_thread_and_a_mixer_thread_pass_every_sample_in_order() {
        let (mut feeder, mut mixer) = mixer(RATE);
        let total: i16 = 30_000;
        feeder.start(Channel::Bgm);
        let producer = std::thread::spawn(move || {
            let mut next = 0;
            while next < total {
                let end = (next + 100).min(total);
                let packet: Vec<i16> = (next..end).collect();
                if feeder.free(Channel::Bgm) < packet.len() {
                    std::thread::yield_now();
                    continue;
                }
                feeder.push(Channel::Bgm, MONO, &packet).unwrap();
                feeder.play(Channel::Bgm);
                next = end;
            }
            feeder.end(Channel::Bgm);
            feeder
        });
        let mut heard: Vec<i16> = Vec::new();
        while heard.len() < usize::from(total.cast_unsigned()) {
            let out = mix(&mut mixer, 64);
            let position = usize::try_from(mixer.position(Channel::Bgm)).unwrap();
            heard.extend(out.iter().step_by(2).take(position - heard.len()));
        }
        let feeder = producer.join().unwrap();
        assert!(heard.iter().copied().eq(0..total));
        assert_eq!(
            mixer.position(Channel::Bgm),
            u64::from(total.cast_unsigned())
        );
        drop(feeder);
    }

    #[test]
    fn fade_time_is_taken_as_seconds() {
        assert_eq!(fade_frames(5.0, RATE), 220_500);
        assert_eq!(fade_frames(-1.0, RATE), 0);
    }
}
