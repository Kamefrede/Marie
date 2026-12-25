use core::ffi::c_int;

use vitasdk_sys::{
    SCE_AUDIO_OUT_MODE_STEREO, SCE_AUDIO_OUT_PORT_TYPE_BGM, sceAudioOutOpenPort, sceAudioOutOutput,
    sceAudioOutReleasePort,
};

use crate::{Error, check};

/// Output blocks until the previous grain has played.
pub struct AudioOut {
    port: c_int,
    grain: usize,
}

impl AudioOut {
    /// The BGM port is the one that takes rates other than 48 kHz.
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

    pub fn output(&self, samples: &[i16]) -> Result<(), Error> {
        if samples.len() != self.grain * 2 {
            return Err(Error::Invalid("audio output is not one stereo grain"));
        }
        // SAFETY: `samples` holds exactly one grain of stereo frames, and the call copies it out before it returns.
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
