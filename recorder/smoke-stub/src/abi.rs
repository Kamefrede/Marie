//! The stub's surface towards the recorder: the two hook targets, found by symbol at build time, and the imports
//! the proxy forwards (`VERSION.dll`) or patches (`WINMM.dll!timeGetTime`).
#![allow(unsafe_code)]

use std::os::windows::ffi::OsStrExt;
use std::path::Path;

#[unsafe(no_mangle)]
#[inline(never)]
pub const extern "cdecl" fn smoke_target_cdecl(x: u32) -> u32 {
    std::hint::black_box(x).wrapping_add(1)
}

#[unsafe(no_mangle)]
#[inline(never)]
pub const extern "stdcall" fn smoke_target_stdcall(a: u32, b: u32) -> u32 {
    std::hint::black_box(a).wrapping_mul(b)
}

#[link(name = "version")]
unsafe extern "system" {
    fn GetFileVersionInfoSizeW(filename: *const u16, handle: *mut u32) -> u32;
}

#[link(name = "winmm")]
unsafe extern "system" {
    fn timeGetTime() -> u32;
}

pub fn file_version_info_size(path: &Path) -> u32 {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut handle = 0;
    // SAFETY: `wide` is a NUL-terminated UTF-16 path that outlives the call, and `handle` is a valid out pointer.
    unsafe { GetFileVersionInfoSizeW(wide.as_ptr(), &raw mut handle) }
}

pub fn time_get_time() -> u32 {
    // SAFETY: timeGetTime takes no arguments and has no preconditions.
    unsafe { timeGetTime() }
}
