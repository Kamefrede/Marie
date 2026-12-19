//! One `sceAudioOut` port the mixer thread feeds in fixed grains of interleaved stereo 16-bit frames.

use core::ffi::c_int;

use vitasdk_sys::{
    SCE_AUDIO_OUT_MODE_STEREO, SCE_AUDIO_OUT_PORT_TYPE_BGM, sceAudioOutOpenPort, sceAudioOutOutput,
    sceAudioOutReleasePort,
};

use crate::{Error, check};

/// An open stereo port. Output blocks until the previous grain has played.
pub struct AudioOut {
    port: c_int,
    grain: usize,
}

impl AudioOut {
    /// Opens the BGM-type port, the one that takes rates other than 48 kHz, at `rate` with `grain` frames per output.
    ///
    /// # Errors
    /// When `sceAudioOutOpenPort` refuses the grain or the rate.
    pub fn open(grain: usize, rate: u32) -> Result<Self, Error> {
        let frames = c_int::try_from(grain).map_err(|_| Error::Invalid("grain too large"))?;
        let rate = c_int::try_from(rate).map_err(|_| Error::Invalid("rate too large"))?;
        // SAFETY: plain values; the port is released in Drop.
        let port = check("sceAudioOutOpenPort", unsafe {
            sceAudioOutOpenPort(
                SCE_AUDIO_OUT_PORT_TYPE_BGM,
                frames,
                rate,
                SCE_AUDIO_OUT_MODE_STEREO,
            )
        })?;
        Ok(Self { port, grain })
    }

    /// Queues one grain and blocks until the port takes it.
    ///
    /// # Errors
    /// When `samples` is not one grain of stereo frames, or `sceAudioOutOutput` fails.
    pub fn output(&self, samples: &[i16]) -> Result<(), Error> {
        if samples.len() != self.grain * 2 {
            return Err(Error::Invalid("audio output is not one stereo grain"));
        }
        // SAFETY: `samples` holds exactly one grain of stereo frames and outlives the call, which copies it out
        // before it returns.
        check("sceAudioOutOutput", unsafe {
            sceAudioOutOutput(self.port, samples.as_ptr().cast())
        })?;
        Ok(())
    }
}

impl Drop for AudioOut {
    fn drop(&mut self) {
        // SAFETY: the port was opened in `open` and is released once, here.
        unsafe { sceAudioOutReleasePort(self.port) };
    }
}
