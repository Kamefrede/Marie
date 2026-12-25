#![cfg(target_os = "vita")]

mod alloc;
mod audio_out;
mod audiodec;
mod clib;
mod clock;
mod gxm;
mod heap_lock;
mod ime;
mod input;
mod jpeg;
mod memory;
mod message;
mod movie;
mod power;
#[cfg(feature = "shacccg")]
mod shacccg;
mod storage;
mod thread;

use core::ffi::c_int;
use core::fmt;

pub use alloc::{LoggingAlloc, heap_split, least_free_block, site};
pub use audio_out::AudioOut;
pub use audiodec::{AudioCodec, AudioDecoder};
pub use clib::{decode_png, decode_webp, decode_webp_into};
pub use clock::local_seconds;
pub use gxm::{
    DrawProbe, Filter, ProgramsId, QuadId, Renderer, TexelFormat, TextureId, TextureMemory,
    flipped_at,
};
pub use heap_lock::place_background_thread;
pub use ime::Keyboard;
pub use input::{Buttons, Controls, Touch, circle_confirms};
pub use jpeg::{Mjpeg, ProbeMemory, ProbeOutcome, probe as probe_jpeg};
pub use memory::{
    Free, free_memory, set_texture_budget, take_wanted_texture_bytes, texture_block_bytes,
    texture_stats, tidy_texture_blocks,
};
pub use message::Message;
pub use movie::{AudioFormat, AudioReport, Movie, PlayerState, SoundRoute, VideoFrame};
pub use power::{keep_awake, listen_for_resumes, take_left, take_resumed};
#[cfg(feature = "shacccg")]
pub use shacccg::{ShaderCompiler, Stage};
pub use storage::{Archives, SceIo, file_size};
pub use thread::{place_current_thread, probe_thread};

use vitasdk_sys::{
    sceClibPrintf, sceDisplayGetVcount, sceDisplayWaitVblankStart, sceKernelExitProcess,
    sceKernelGetProcessTimeWide,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The call returned the negative `code`.
    Sce { call: &'static str, code: i32 },
    /// The input or a returned object was unusable.
    Invalid(&'static str),
    /// libshacccg's diagnostics.
    #[cfg(feature = "shacccg")]
    Compile(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sce { call, code } => write!(f, "{call} returned {:#010x}", code.cast_unsigned()),
            Self::Invalid(what) => f.write_str(what),
            #[cfg(feature = "shacccg")]
            Self::Compile(diagnostics) => write!(f, "shader compile failed: {diagnostics}"),
        }
    }
}

const fn check(call: &'static str, code: c_int) -> Result<c_int, Error> {
    if code < 0 {
        Err(Error::Sce { call, code })
    } else {
        Ok(code)
    }
}

pub fn log(line: &str) {
    let len = c_int::try_from(line.len()).unwrap_or(c_int::MAX);
    // SAFETY: "%.*s\n" reads exactly `len` bytes from `line`, which outlives the call.
    unsafe { sceClibPrintf(c"%.*s\n".as_ptr(), len, line.as_ptr()) };
}

pub fn wait_vblank() {
    // SAFETY: no arguments, no preconditions.
    unsafe { sceDisplayWaitVblankStart() };
}

#[must_use]
pub fn vcount() -> i32 {
    // SAFETY: no arguments, no preconditions.
    unsafe { sceDisplayGetVcount() }
}

#[must_use]
pub fn process_time_us() -> u64 {
    // SAFETY: no arguments, no preconditions.
    unsafe { sceKernelGetProcessTimeWide() }
}

pub fn exit_process() -> ! {
    // SAFETY: no preconditions; the call does not return.
    unsafe { sceKernelExitProcess(0) };
    unreachable!("sceKernelExitProcess returned")
}
