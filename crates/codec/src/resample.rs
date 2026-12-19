//! Sample-rate conversion for decoded PCM, so a file at any rate plays at the mixer's.
//!
//! A polyphase windowed-sinc filter at the exact rational ratio, shaped after `FFmpeg`'s `swresample` defaults: 32
//! taps widened by the cutoff when downsampling, a cutoff at 0.97 of the lower Nyquist, a Kaiser window with beta 9.
//! Each phase is normalised to unit DC gain. PCM already at the output rate passes through untouched.

use crate::Pcm;

const TAPS: f64 = 32.0;
const CUTOFF: f64 = 0.97;
const KAISER_BETA: f64 = 9.0;

/// Converts one file's packets, in order, to the output rate. [`Self::reset`] readies it for the next file.
pub struct Resampler {
    output: u32,
    plan: Option<Plan>,
    /// Interleaved input not yet fully used, starting at input frame `dropped`, after `center` primed zero frames.
    input: Vec<i16>,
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

    /// Converts one packet of interleaved `samples` in `format` to the output rate. At the output rate the samples
    /// come back as they are; otherwise the frames the filter can finish so far.
    pub fn process<'a>(&'a mut self, format: Pcm, samples: &'a [i16]) -> (Pcm, &'a [i16]) {
        let output = Pcm {
            rate: self.output,
            channels: format.channels,
        };
        if format.rate == self.output {
            return (format, samples);
        }
        if self.plan.as_ref().is_none_or(|plan| plan.from != format) {
            self.plan = Some(Plan::new(format, self.output));
        }
        let Some(plan) = &self.plan else {
            return (output, &[]);
        };
        if self.received == 0 {
            self.input
                .resize(plan.center() * usize::from(format.channels), 0);
        }
        self.input.extend_from_slice(samples);
        self.received += (samples.len() / usize::from(format.channels)) as u64;
        self.run(u64::MAX);
        (output, &self.out)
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
            .resize(self.input.len() + plan.taps * channels, 0);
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
                    .map(|(&coefficient, &sample)| coefficient * f32::from(sample))
                    .sum();
                #[expect(
                    clippy::cast_possible_truncation,
                    reason = "rounded and clamped to i16"
                )]
                let sample = sum.round().clamp(f32::from(i16::MIN), f32::from(i16::MAX)) as i16;
                self.out.push(sample);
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
        let mut coefficients = Vec::new();
        for phase in 0..up {
            let fraction = f64::from(phase) / f64::from(up);
            let raw: Vec<f64> = (0..taps)
                .map(|tap| {
                    let x = f64::from(tap) - center - fraction;
                    sinc(x * factor) * kaiser(x / half)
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

/// The Kaiser window at `x` in -1..=1, zero outside.
fn kaiser(x: f64) -> f64 {
    if x.abs() > 1.0 {
        return 0.0;
    }
    bessel_i0(KAISER_BETA * x.mul_add(-x, 1.0).sqrt()) / bessel_i0(KAISER_BETA)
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

    fn resample(resampler: &mut Resampler, format: Pcm, input: &[i16], packet: usize) -> Vec<i16> {
        let mut out = Vec::new();
        for chunk in input.chunks(packet * usize::from(format.channels)) {
            out.extend_from_slice(resampler.process(format, chunk).1);
        }
        out.extend_from_slice(resampler.finish());
        out
    }

    #[test]
    fn pcm_at_the_output_rate_passes_through() {
        let mut resampler = Resampler::new(RATE);
        let format = Pcm {
            rate: RATE,
            channels: 2,
        };
        let (pcm, samples) = resampler.process(format, &[1, -2, 3, -4]);
        assert_eq!((pcm, samples), (format, &[1, -2, 3, -4][..]));
        assert_eq!(resampler.finish(), &[] as &[i16]);
    }

    #[test]
    fn forty_eight_khz_keeps_length_and_level_whatever_the_packet_size() {
        let format = Pcm {
            rate: 48_000,
            channels: 2,
        };
        let input = vec![1_000_i16; 48_000 * 2];
        let whole = resample(&mut Resampler::new(RATE), format, &input, 48_000);
        assert_eq!(whole.len(), 44_100 * 2);
        let mut resampler = Resampler::new(RATE);
        let first = resample(&mut resampler, format, &input, 517);
        assert_eq!(first, whole);
        resampler.reset();
        assert_eq!(resample(&mut resampler, format, &input, 4_096), whole);
        // Away from the edges, where the primed zeros and the tail's zeros reach in, DC passes unchanged.
        assert!(
            whole[100..whole.len() - 100]
                .iter()
                .all(|&sample| sample == 1_000)
        );
    }

    #[test]
    fn a_tone_below_the_cutoff_keeps_its_level() {
        let format = Pcm {
            rate: 48_000,
            channels: 1,
        };
        let tone: Vec<i16> = (0..48_000)
            .map(|n| {
                let phase = 2.0 * std::f64::consts::PI * 1_000.0 * f64::from(n) / 48_000.0;
                #[expect(clippy::cast_possible_truncation, reason = "within i16")]
                let sample = (phase.sin() * 16_000.0).round() as i16;
                sample
            })
            .collect();
        let out = resample(&mut Resampler::new(RATE), format, &tone, 1_000);
        for (n, &sample) in out.iter().enumerate().skip(100).take(40_000) {
            #[expect(clippy::cast_precision_loss, reason = "small index")]
            let phase = 2.0 * std::f64::consts::PI * 1_000.0 * n as f64 / 44_100.0;
            let expected = phase.sin() * 16_000.0;
            assert!((f64::from(sample) - expected).abs() <= 3.0, "frame {n}");
        }
    }
}
