//! Sample-rate conversion for decoded PCM, so a file at any rate plays at the mixer's.
//!
//! The filter runs on the decoder's float samples and converts to 16 bits once, after it, as `FFmpeg` does: a decode
//! that overshoots full scale is clipped after filtering, not before. A polyphase windowed-sinc filter at the exact rational ratio, shaped after `FFmpeg`'s `swresample` defaults: 32
//! taps widened by the cutoff when downsampling, a cutoff at 0.97 of the lower Nyquist, a Kaiser window with beta 9.
//! Each phase is normalised to unit DC gain. PCM already at the output rate passes through untouched.

use symphonia::core::audio::conv::FromSample;

use crate::Pcm;

const TAPS: f64 = 32.0;
const CUTOFF: f64 = 0.97;
const KAISER_BETA: f64 = 9.0;

/// The rate to resample to for a port that plays `rate` real frames a second at the pace of the Vita's screen.
///
/// A film's sound then keeps to the story's clock there: two vblanks of a 60,000 / 1,001 Hz screen a frame, 0.1 % slower than 30 a second.
#[must_use]
pub const fn at_screen_pace(rate: u32) -> u32 {
    rate + rate / 1000
}

/// Converts one file's packets, in order, to the output rate. [`Self::reset`] readies it for the next file.
pub struct Resampler {
    output: u32,
    plan: Option<Plan>,
    /// Interleaved input not yet fully used, starting at input frame `dropped`, after `center` primed zero frames.
    input: Vec<f32>,
    dropped: u64,
    /// Input frames received since the file started.
    received: u64,
    /// Output frames produced since the file started.
    produced: u64,
    out: Vec<i16>,
}

struct Plan {
    from: Pcm,
    /// Output frames per `down` input frames, the ratio in lowest terms.
    up: u64,
    down: u64,
    taps: usize,
    /// `up` phases of `taps` coefficients each.
    coefficients: Vec<f32>,
}

impl Resampler {
    #[must_use]
    pub const fn new(output: u32) -> Self {
        Self {
            output,
            plan: None,
            input: Vec::new(),
            dropped: 0,
            received: 0,
            produced: 0,
            out: Vec::new(),
        }
    }

    /// Readies the resampler for a new file. The filter of the last rate is kept for the next file at that rate.
    pub fn reset(&mut self) {
        self.input.clear();
        self.dropped = 0;
        self.received = 0;
        self.produced = 0;
    }

    /// Converts one packet of interleaved float `samples` at `from`'s rate, returning the 16-bit frames the filter
    /// can finish so far.
    pub fn process(&mut self, from: Pcm, samples: &[f32]) -> &[i16] {
        if self.plan.as_ref().is_none_or(|plan| plan.from != from) {
            self.plan = Some(Plan::new(from, self.output));
        }
        let Some(plan) = &self.plan else {
            return &[];
        };
        if self.received == 0 {
            self.input
                .resize(plan.center() * usize::from(from.channels), 0.0);
        }
        self.input.extend_from_slice(samples);
        self.received += (samples.len() / usize::from(from.channels)) as u64;
        self.run(u64::MAX);
        &self.out
    }

    /// The frames the filter still holds at the end of the file, so the output lasts as long as the input.
    pub fn finish(&mut self) -> &[i16] {
        self.out.clear();
        let Some(plan) = &self.plan else {
            return &self.out;
        };
        if self.received == 0 || self.input.is_empty() {
            return &self.out;
        }
        let channels = usize::from(plan.from.channels);
        self.input
            .resize(self.input.len() + plan.taps * channels, 0.0);
        let total = (self.received * plan.up).div_ceil(plan.down);
        self.run(total);
        self.input.clear();
        &self.out
    }

    /// Writes every output frame below `limit` whose input is all there into `out`, then drops the input no later
    /// frame needs.
    fn run(&mut self, limit: u64) {
        self.out.clear();
        let Some(plan) = &self.plan else {
            return;
        };
        let channels = usize::from(plan.from.channels);
        let frames = self.input.len() / channels;
        while self.produced < limit {
            let step = self.produced * plan.down;
            let base = usize::try_from(step / plan.up - self.dropped).unwrap_or(usize::MAX);
            if base.saturating_add(plan.taps) > frames {
                break;
            }
            let phase = usize::try_from(step % plan.up).unwrap_or_default();
            let filter = &plan.coefficients[phase * plan.taps..(phase + 1) * plan.taps];
            let window = &self.input[base * channels..(base + plan.taps) * channels];
            for channel in 0..channels {
                let sum: f32 = filter
                    .iter()
                    .zip(window.iter().skip(channel).step_by(channels))
                    .map(|(&coefficient, &sample)| coefficient * sample)
                    .sum();
                self.out.push(i16::from_sample(sum));
            }
            self.produced += 1;
        }
        let keep_from = self.produced * plan.down / plan.up - self.dropped;
        let drop = usize::try_from(keep_from).unwrap_or_default().min(frames);
        self.input.drain(..drop * channels);
        self.dropped += drop as u64;
    }
}

impl Plan {
    fn new(from: Pcm, output: u32) -> Self {
        let divisor = gcd(from.rate, output);
        let (up, down) = (output / divisor, from.rate / divisor);
        let factor = (f64::from(output) / f64::from(from.rate)).min(1.0) * CUTOFF;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a small positive tap count"
        )]
        let taps = (TAPS / factor).ceil() as u32;
        let center = f64::from(taps / 2 - 1);
        let half = f64::from(taps) / 2.0;
        let peak = bessel_i0(KAISER_BETA);
        let mut coefficients = Vec::new();
        for phase in 0..up {
            let fraction = f64::from(phase) / f64::from(up);
            let raw: Vec<f64> = (0..taps)
                .map(|tap| {
                    let x = f64::from(tap) - center - fraction;
                    sinc(x * factor) * kaiser(x / half, peak)
                })
                .collect();
            let gain: f64 = raw.iter().sum();
            #[expect(clippy::cast_possible_truncation, reason = "f32 coefficients")]
            coefficients.extend(raw.iter().map(|&value| (value / gain) as f32));
        }
        Self {
            from,
            up: u64::from(up),
            down: u64::from(down),
            taps: usize::try_from(taps).unwrap_or_default(),
            coefficients,
        }
    }

    /// Zero frames primed before the input, so output frame 0 lines up with input frame 0.
    const fn center(&self) -> usize {
        self.taps / 2 - 1
    }
}

fn gcd(mut a: u32, mut b: u32) -> u32 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a.max(1)
}

fn sinc(x: f64) -> f64 {
    if x == 0.0 {
        return 1.0;
    }
    let angle = std::f64::consts::PI * x;
    angle.sin() / angle
}

/// The Kaiser window at `x` in -1..=1, zero outside. `peak` is [`bessel_i0`] of [`KAISER_BETA`].
fn kaiser(x: f64, peak: f64) -> f64 {
    if x.abs() > 1.0 {
        return 0.0;
    }
    bessel_i0(KAISER_BETA * x.mul_add(-x, 1.0).sqrt()) / peak
}

/// The modified Bessel function of the first kind, order 0, by its power series.
fn bessel_i0(x: f64) -> f64 {
    let mut sum = 1.0;
    let mut term = 1.0;
    let quarter = x * x / 4.0;
    for k in 1..50_u32 {
        term *= quarter / f64::from(k * k);
        sum += term;
        if term < sum * 1e-17 {
            break;
        }
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 44_100;
    const FROM: Pcm = Pcm {
        rate: 48_000,
        channels: 1,
    };

    fn resample(resampler: &mut Resampler, format: Pcm, input: &[f32], packet: usize) -> Vec<i16> {
        let mut out = Vec::new();
        for chunk in input.chunks(packet * usize::from(format.channels)) {
            out.extend_from_slice(resampler.process(format, chunk));
        }
        out.extend_from_slice(resampler.finish());
        out
    }

    fn tone(amplitude: f64) -> Vec<f32> {
        (0..48_000)
            .map(|n| {
                let phase = 2.0 * std::f64::consts::PI * 1_000.0 * f64::from(n) / 48_000.0;
                #[expect(clippy::cast_possible_truncation, reason = "f32 samples")]
                let sample = (phase.sin() * amplitude) as f32;
                sample
            })
            .collect()
    }

    #[test]
    fn forty_eight_khz_keeps_length_and_level_whatever_the_packet_size() {
        let format = Pcm {
            rate: 48_000,
            channels: 2,
        };
        let input = vec![1_000.0 / 32_768.0; 48_000 * 2];
        let whole = resample(&mut Resampler::new(RATE), format, &input, 48_000);
        assert_eq!(whole.len(), 44_100 * 2);
        let mut resampler = Resampler::new(RATE);
        let first = resample(&mut resampler, format, &input, 517);
        assert_eq!(first, whole);
        resampler.reset();
        assert_eq!(resample(&mut resampler, format, &input, 4_096), whole);
        // Away from the edges, where the primed zeros and the tail's zeros reach in, DC passes within the 16-bit
        // conversion's truncation.
        assert!(
            whole[100..whole.len() - 100]
                .iter()
                .all(|&sample| (999..=1_000).contains(&sample))
        );
    }

    #[test]
    fn a_tone_below_the_cutoff_keeps_its_level() {
        let out = resample(&mut Resampler::new(RATE), FROM, &tone(0.5), 1_000);
        for (n, &sample) in out.iter().enumerate().skip(100).take(40_000) {
            #[expect(clippy::cast_precision_loss, reason = "small index")]
            let phase = 2.0 * std::f64::consts::PI * 1_000.0 * n as f64 / 44_100.0;
            let expected = phase.sin() * 16_384.0;
            assert!((f64::from(sample) - expected).abs() <= 3.0, "frame {n}");
        }
    }

    /// The desktop window mixes at 48 kHz: the game's own files go up to it.
    #[test]
    fn a_44_1_khz_tone_keeps_its_length_and_level_at_48_khz() {
        let from = Pcm {
            rate: RATE,
            channels: 1,
        };
        let input: Vec<f32> = tone(0.5).into_iter().take(44_100).collect();
        let out = resample(&mut Resampler::new(48_000), from, &input, 1_000);
        assert_eq!(out.len(), 48_000);
        // `tone` read at 44.1 kHz sounds at 918.75 Hz.
        for (n, &sample) in out.iter().enumerate().skip(100).take(40_000) {
            #[expect(clippy::cast_precision_loss, reason = "small index")]
            let phase = 2.0 * std::f64::consts::PI * 918.75 * n as f64 / 48_000.0;
            let expected = phase.sin() * 16_384.0;
            assert!((f64::from(sample) - expected).abs() <= 3.0, "frame {n}");
        }
    }

    /// A decode past full scale is filtered as it is and clipped once, after: below the clip level the output follows
    /// the unclipped tone, where filtering a clipped copy would have smeared the clipped peaks into it.
    #[test]
    fn a_tone_past_full_scale_is_resampled_then_clipped() {
        let amplitude = 1.09;
        let out = resample(&mut Resampler::new(RATE), FROM, &tone(amplitude), 1_000);
        let clipped: Vec<f32> = tone(amplitude)
            .iter()
            .map(|sample| sample.clamp(-1.0, 1.0))
            .collect();
        let clip_first = resample(&mut Resampler::new(RATE), FROM, &clipped, 1_000);
        let mut differ = 0;
        for (n, (&sample, &early)) in out
            .iter()
            .zip(&clip_first)
            .enumerate()
            .skip(100)
            .take(40_000)
        {
            #[expect(clippy::cast_precision_loss, reason = "small index")]
            let phase = 2.0 * std::f64::consts::PI * 1_000.0 * n as f64 / 44_100.0;
            let expected = (phase.sin() * amplitude * 32_768.0).clamp(-32_768.0, 32_767.0);
            assert!((f64::from(sample) - expected).abs() <= 3.0, "frame {n}");
            if sample.abs_diff(early) > 4 {
                differ += 1;
            }
        }
        assert!(out.contains(&i16::MAX) && out.contains(&i16::MIN));
        assert!(differ > 1_000, "clip order changed {differ} frames");
    }
}
