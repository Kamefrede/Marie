//! Safe wrappers over the Vita system calls the probe needs, declared here instead of through a binding crate.
#![cfg(target_os = "vita")]

mod gxm;
mod memory;
mod shacccg;

use core::ffi::{c_char, c_int};
use core::fmt;

pub use gxm::{ProgramsId, QuadId, Renderer, TextureId};
pub use shacccg::{ShaderCompiler, Stage};

unsafe extern "C" {
    fn sceDisplayWaitVblankStart() -> c_int;
    fn sceClibPrintf(format: *const c_char, ...) -> c_int;
}

/// Why a platform call failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// An SCE call returned this negative code, printed in hex as the SDK documents them.
    Sce { call: &'static str, code: i32 },
    /// The input or a returned object was unusable.
    Invalid(&'static str),
    /// libshacccg rejected a shader, with its diagnostics.
    Compile(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sce { call, code } => write!(f, "{call} returned {:#010x}", code.cast_unsigned()),
            Self::Invalid(what) => f.write_str(what),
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

/// Writes one line to the system log (`sceClibPrintf`), which `Vita3K` shows as a TTY line.
pub fn log(line: &str) {
    let len = c_int::try_from(line.len()).unwrap_or(c_int::MAX);
    // SAFETY: "%.*s\n" reads exactly `len` bytes from `line`, which outlives the call.
    unsafe { sceClibPrintf(c"%.*s\n".as_ptr(), len, line.as_ptr()) };
}

/// Blocks until the next vertical blank.
pub fn wait_vblank() {
    // SAFETY: no arguments, no preconditions.
    unsafe { sceDisplayWaitVblankStart() };
}
