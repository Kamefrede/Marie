//! The mixer: one stereo output fed by four channels (BGM, sound effects, voice, system voice), each with its own
//! volume and fade. The platform pushes decoded PCM into a channel and pulls mixed grains out. The mixer does no I/O,
//! starts no threads and reads no clock: a channel's position is the number of frames mixed since it started.

use std::collections::VecDeque;
use std::fmt;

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
    /// The PCM's sample rate differs from the output's. The mixer does not resample: every game file seen so far is
    /// 44.1 kHz, and the output runs at that rate.
    Rate { pcm: u32, output: u32 },
    /// Only mono and stereo PCM is mixed.
    Channels(u16),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rate { pcm, output } => write!(f, "audio: {pcm} Hz PCM into a {output} Hz mixer"),
            Self::Channels(count) => write!(f, "audio: {count}-channel PCM"),
        }
    }
}

impl std::error::Error for Error {}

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

#[derive(Debug)]
struct Track {
    /// Interleaved stereo samples waiting to be mixed.
    queue: VecDeque<i16>,
    /// The track was started and more samples may come.
    open: bool,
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
            queue: VecDeque::new(),
            open: false,
            position: 0,
            gain: 1.0,
            target: 1.0,
            step: 0.0,
            fade_left: 0,
        }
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

/// Mixes up to four channels into interleaved stereo 16-bit frames at one sample rate.
#[derive(Debug)]
pub struct Mixer {
    rate: u32,
    tracks: [Track; 4],
    underruns: u64,
}

impl Mixer {
    #[must_use]
    pub const fn new(rate: u32) -> Self {
        Self {
            rate,
            tracks: [Track::new(), Track::new(), Track::new(), Track::new()],
            underruns: 0,
        }
    }

    #[must_use]
    pub const fn rate(&self) -> u32 {
        self.rate
    }

    /// Starts `channel` from position 0, dropping what it was playing. Its volume carries over.
    pub fn start(&mut self, channel: Channel) {
        let track = self.track_mut(channel);
        track.queue.clear();
        track.open = true;
        track.position = 0;
    }

    /// Appends decoded PCM to `channel`. Mono is spread to both sides.
    ///
    /// # Errors
    ///
    /// When `format` is not this mixer's rate, or not mono or stereo.
    pub fn push(
        &mut self,
        channel: Channel,
        format: codec::Pcm,
        samples: &[i16],
    ) -> Result<(), Error> {
        if format.rate != self.rate {
            return Err(Error::Rate {
                pcm: format.rate,
                output: self.rate,
            });
        }
        let track = self.track_mut(channel);
        match format.channels {
            1 => track
                .queue
                .extend(samples.iter().flat_map(|&sample| [sample, sample])),
            2 => track.queue.extend(samples),
            count => return Err(Error::Channels(count)),
        }
        Ok(())
    }

    /// Marks `channel`'s PCM complete: once its queue runs out it stops, with no underrun counted.
    pub const fn end(&mut self, channel: Channel) {
        self.track_mut(channel).open = false;
    }

    /// Stops `channel` now.
    pub fn stop(&mut self, channel: Channel) {
        let track = self.track_mut(channel);
        track.queue.clear();
        track.open = false;
    }

    /// Moves `channel`'s volume to `volume` (linear, 1 = full) over `frames` output frames, in a straight line.
    pub const fn fade(&mut self, channel: Channel, volume: f32, frames: u32) {
        let track = self.track_mut(channel);
        track.target = volume;
        track.fade_left = frames;
        if frames == 0 {
            track.gain = volume;
            return;
        }
        // Lossy only past 2^24 frames (six minutes), where a step's rounding is inaudible.
        #[expect(clippy::cast_precision_loss, reason = "see above")]
        let frames = frames as f32;
        track.step = (volume - track.gain) / frames;
    }

    /// Frames of `channel` mixed since it started.
    #[must_use]
    pub const fn position(&self, channel: Channel) -> u64 {
        self.track(channel).position
    }

    /// Frames of `channel` pushed and not yet mixed, so a feeder can keep a channel ahead.
    #[must_use]
    pub const fn queued(&self, channel: Channel) -> usize {
        self.track(channel).queue.len() / 2
    }

    /// True while `channel` has samples left or more may come.
    #[must_use]
    pub const fn is_playing(&self, channel: Channel) -> bool {
        let track = self.track(channel);
        track.open || !track.queue.is_empty()
    }

    /// Output frames where an open channel had no samples ready, since the mixer was made.
    #[must_use]
    pub const fn underruns(&self) -> u64 {
        self.underruns
    }

    /// Fills `out` (interleaved stereo) with the next `out.len() / 2` frames of the mix. Sums clamp to 16 bits.
    pub fn mix(&mut self, out: &mut [i16]) {
        for frame in out.as_chunks_mut::<2>().0 {
            let mut sum = [0_i32; 2];
            let mut starved = false;
            for track in &mut self.tracks {
                track.step_gain();
                if track.queue.len() < 2 {
                    starved |= track.open;
                    continue;
                }
                for side in &mut sum {
                    let sample = track.queue.pop_front().unwrap_or_default();
                    *side += scale(sample, track.gain);
                }
                track.position += 1;
            }
            self.underruns += u64::from(starved);
            for (slot, side) in frame.iter_mut().zip(sum) {
                *slot = i16::try_from(side.clamp(i32::from(i16::MIN), i32::from(i16::MAX)))
                    .unwrap_or_default();
            }
        }
    }

    const fn track(&self, channel: Channel) -> &Track {
        &self.tracks[channel as usize]
    }

    const fn track_mut(&mut self, channel: Channel) -> &mut Track {
        &mut self.tracks[channel as usize]
    }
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
        let mut mixer = Mixer::new(RATE);
        mixer.start(Channel::Voice);
        mixer
            .push(Channel::Voice, STEREO, &[1, -1, 32_767, -32_768, 7, 9])
            .unwrap();
        mixer.end(Channel::Voice);
        assert_eq!(mix(&mut mixer, 4), [1, -1, 32_767, -32_768, 7, 9, 0, 0]);
        assert_eq!(mixer.position(Channel::Voice), 3);
        assert!(!mixer.is_playing(Channel::Voice));
        assert_eq!(mixer.underruns(), 0);
    }

    #[test]
    fn mono_spreads_to_both_sides() {
        let mut mixer = Mixer::new(RATE);
        mixer.start(Channel::Se);
        mixer.push(Channel::Se, MONO, &[5, -6]).unwrap();
        assert_eq!(mix(&mut mixer, 2), [5, 5, -6, -6]);
    }

    #[test]
    fn channels_sum_and_clamp() {
        let mut mixer = Mixer::new(RATE);
        for channel in CHANNELS {
            mixer.start(channel);
        }
        mixer
            .push(Channel::Bgm, STEREO, &[30_000, -30_000, 100, 100])
            .unwrap();
        mixer
            .push(Channel::Se, STEREO, &[10_000, -10_000, 20, -20])
            .unwrap();
        mixer.push(Channel::Voice, MONO, &[1, 3]).unwrap();
        assert_eq!(mix(&mut mixer, 2), [32_767, -32_768, 123, 83]);
    }

    #[test]
    fn volume_scales_and_rounds() {
        let mut mixer = Mixer::new(RATE);
        mixer.start(Channel::Bgm);
        mixer.fade(Channel::Bgm, 0.5, 0);
        mixer
            .push(Channel::Bgm, STEREO, &[1_000, -1_000, 3, -3])
            .unwrap();
        assert_eq!(mix(&mut mixer, 2), [500, -500, 2, -2]);
    }

    #[test]
    fn a_fade_ramps_linearly_and_lands_on_its_target() {
        let mut mixer = Mixer::new(RATE);
        mixer.start(Channel::Bgm);
        mixer.push(Channel::Bgm, MONO, &[10_000; 6]).unwrap();
        mixer.fade(Channel::Bgm, 0.0, 4);
        let left: Vec<i16> = mix(&mut mixer, 6).into_iter().step_by(2).collect();
        assert_eq!(left, [7_500, 5_000, 2_500, 0, 0, 0]);

        mixer.push(Channel::Bgm, MONO, &[10_000; 2]).unwrap();
        mixer.fade(Channel::Bgm, 1.0, 2);
        let left: Vec<i16> = mix(&mut mixer, 2).into_iter().step_by(2).collect();
        assert_eq!(left, [5_000, 10_000]);
    }

    #[test]
    fn an_open_channel_that_runs_dry_counts_underruns() {
        let mut mixer = Mixer::new(RATE);
        mixer.start(Channel::Bgm);
        mixer.push(Channel::Bgm, MONO, &[1]).unwrap();
        mix(&mut mixer, 3);
        assert_eq!(mixer.underruns(), 2);
        mixer.end(Channel::Bgm);
        mix(&mut mixer, 3);
        assert_eq!(mixer.underruns(), 2);
    }

    #[test]
    fn start_restarts_and_stop_silences() {
        let mut mixer = Mixer::new(RATE);
        mixer.start(Channel::Voice);
        mixer.push(Channel::Voice, MONO, &[4, 4, 4]).unwrap();
        mix(&mut mixer, 2);
        mixer.start(Channel::Voice);
        assert_eq!(mixer.position(Channel::Voice), 0);
        assert_eq!(mixer.queued(Channel::Voice), 0);
        mixer.push(Channel::Voice, MONO, &[8]).unwrap();
        mixer.stop(Channel::Voice);
        assert_eq!(mix(&mut mixer, 1), [0, 0]);
        assert!(!mixer.is_playing(Channel::Voice));
    }

    #[test]
    fn pcm_at_another_rate_or_layout_is_refused() {
        let mut mixer = Mixer::new(RATE);
        let other = codec::Pcm {
            rate: 48_000,
            channels: 2,
        };
        assert_eq!(
            mixer.push(Channel::Bgm, other, &[0, 0]),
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
            mixer.push(Channel::Bgm, surround, &[0; 6]),
            Err(Error::Channels(6))
        );
    }

    #[test]
    fn fade_time_is_taken_as_seconds() {
        assert_eq!(fade_frames(5.0, RATE), 220_500);
        assert_eq!(fade_frames(-1.0, RATE), 0);
    }
}
