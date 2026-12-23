//! The window's sound: the mix goes to the system's sound device through a short ring. A frame mixes what the device
//! took since the last, so the sound follows the device's clock and neither runs dry nor piles up beside the picture's.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use cpal::traits::{DeviceTrait as _, HostTrait as _, StreamTrait as _};
use cpal::{BufferSize, Device, ErrorKind, Stream, StreamConfig, SupportedBufferSize};

/// The rate sound devices run at.
pub const RATE: u32 = 48_000;
const CHANNELS: u16 = 2;
/// One engine frame's sound, in sample frames.
const FRAME: usize = RATE as usize / 30;
/// The most the ring holds, in sample frames.
const RING: usize = 2 * FRAME;
/// What the device is asked to take at a time, in sample frames.
const PERIOD: u32 = RATE / 60;

/// The mix the device has not taken yet, interleaved.
#[derive(Default)]
struct Ring {
    samples: VecDeque<i16>,
    /// Whether the device found too little since the last push.
    short: bool,
}

impl Ring {
    /// A ring full of silence: what sounds while the first frame is made.
    fn new() -> Self {
        Self {
            samples: vec![0; RING * usize::from(CHANNELS)].into(),
            short: false,
        }
    }

    fn room(&self) -> usize {
        RING - self.samples.len() / usize::from(CHANNELS)
    }

    /// Fills `out`, silence where the ring holds too little.
    fn pull(&mut self, out: &mut [f32]) {
        for slot in out {
            let sample = self.samples.pop_front();
            self.short |= sample.is_none();
            *slot = f32::from(sample.unwrap_or(0)) / 32_768.0;
        }
    }
}

/// The sound device, or silence without one.
pub struct Output {
    ring: Arc<Mutex<Ring>>,
    /// The device stopped for good.
    lost: Arc<AtomicBool>,
    /// The device's stream, which sounds until it drops.
    stream: Option<Stream>,
    /// Whether the last push found the ring short: a run of short frames is one underrun.
    was_short: bool,
}

impl Output {
    /// The system's own sound device. Without one the game plays on in silence.
    pub fn open() -> Self {
        Self::on(cpal::default_host().default_output_device())
    }

    fn on(device: Option<Device>) -> Self {
        let ring = Arc::new(Mutex::new(Ring::new()));
        let lost = Arc::new(AtomicBool::new(false));
        let stream = device
            .ok_or_else(|| "none found".to_owned())
            .and_then(|device| stream(&device, &ring, &lost))
            .map_err(|error| println!("no sound device, playing without sound: {error}"))
            .ok();
        Self {
            ring,
            lost,
            stream,
            was_short: false,
        }
    }

    /// The sample frames to mix this engine frame. In silence the mix still runs, for the script waits on its voices.
    pub fn wants(&self) -> usize {
        if self.stream.is_none() {
            return FRAME;
        }
        lock(&self.ring).room()
    }

    /// Hands the device `mix`, the [`Self::wants`] sample frames asked for.
    pub fn push(&mut self, mix: &[i16]) {
        if self.lost.load(Ordering::Relaxed) {
            // cpal goes on polling a dead device, which ALSA may abort on.
            self.stream = None;
        }
        if self.stream.is_none() {
            return;
        }
        let short = {
            let mut ring = lock(&self.ring);
            ring.samples.extend(mix);
            std::mem::take(&mut ring.short)
        };
        if short && !self.was_short {
            println!("sound underrun: silence until the next frame");
        }
        self.was_short = short;
    }
}

fn lock(ring: &Mutex<Ring>) -> MutexGuard<'_, Ring> {
    ring.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Starts `device` on `ring`.
fn stream(
    device: &Device,
    ring: &Arc<Mutex<Ring>>,
    lost: &Arc<AtomicBool>,
) -> Result<Stream, String> {
    let config = StreamConfig {
        channels: CHANNELS,
        sample_rate: RATE,
        buffer_size: period(device)?,
    };
    let (ring, lost) = (Arc::clone(ring), Arc::clone(lost));
    let stream = device
        .build_output_stream(
            config,
            move |out: &mut [f32], _| lock(&ring).pull(out),
            move |error| match error.kind() {
                // The first runs dry in the device's own buffer; none of the three stops the stream.
                ErrorKind::Xrun | ErrorKind::DeviceChanged | ErrorKind::RealtimeDenied => {}
                _ => {
                    if !lost.swap(true, Ordering::Relaxed) {
                        println!("sound device lost, playing on without sound: {error}");
                    }
                }
            },
            None,
        )
        .map_err(|error| error.to_string())?;
    stream.play().map_err(|error| error.to_string())?;
    Ok(stream)
}

/// [`PERIOD`], or the nearest the device takes.
fn period(device: &Device) -> Result<BufferSize, String> {
    let config = device
        .supported_output_configs()
        .map_err(|error| error.to_string())?
        .find(|config| {
            config.channels() == CHANNELS
                && (config.min_sample_rate()..=config.max_sample_rate()).contains(&RATE)
        })
        .ok_or_else(|| format!("it takes no stereo at {RATE} Hz"))?;
    Ok(match *config.buffer_size() {
        SupportedBufferSize::Range { min, max } => BufferSize::Fixed(PERIOD.clamp(min, max)),
        SupportedBufferSize::Unknown => BufferSize::Default,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heard(ring: &mut Ring, frames: usize) -> Vec<f32> {
        let mut out = vec![1.0; frames * usize::from(CHANNELS)];
        ring.pull(&mut out);
        out
    }

    #[test]
    fn a_device_hears_the_mix_in_order_and_silence_once_it_runs_out() {
        let mut ring = Ring::new();
        assert_eq!(ring.room(), 0, "the first frame has two frames of silence");
        assert_eq!(heard(&mut ring, RING), vec![0.0; RING * 2]);
        assert!(!ring.short);

        ring.samples.extend([16_384, -32_768, 8_192, 0]);
        assert_eq!(ring.room(), RING - 2);
        assert_eq!(heard(&mut ring, 3), [0.5, -1.0, 0.25, 0.0, 0.0, 0.0]);
        assert!(ring.short);
        assert_eq!(ring.room(), RING);
    }

    #[test]
    fn a_device_running_fast_or_slow_is_kept_fed_for_ten_minutes() {
        for taken in [FRAME - 8, FRAME, FRAME + 8] {
            let mut ring = Ring::new();
            for _ in 0..18_000 {
                heard(&mut ring, taken / 2);
                heard(&mut ring, taken - taken / 2);
                let room = ring.room();
                ring.samples.extend(vec![1_i16; room * 2]);
            }
            assert!(!ring.short, "{taken} sample frames an engine frame");
        }
    }

    #[test]
    fn without_a_device_every_frame_still_mixes() {
        let mut output = Output::on(None);
        for _ in 0..4 {
            assert_eq!(output.wants(), FRAME);
            output.push(&[0; FRAME * 2]);
        }
    }

    /// ALSA's `null` device takes all it is given at once and sounds nothing.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_device_takes_what_is_pushed_and_asks_for_more() {
        let host = cpal::default_host();
        let null = cpal::DeviceId::new(host.id(), "null");
        let mut output = Output::on(host.device_by_id(&null));
        assert!(output.stream.is_some(), "alsa's null device opens");
        for _ in 0..3 {
            let started = std::time::Instant::now();
            while output.wants() == 0 {
                assert!(started.elapsed().as_secs() < 5, "the device takes nothing");
                std::thread::yield_now();
            }
            output.push(&vec![0; output.wants() * 2]);
        }
        assert!(!output.lost.load(Ordering::Relaxed));

        output.lost.store(true, Ordering::Relaxed);
        output.push(&[]);
        assert!(output.stream.is_none(), "a lost device is let go");
        assert_eq!(output.wants(), FRAME, "the mix runs on without it");
    }
}
