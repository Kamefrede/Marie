//! The DLL's one code export, `DllMain`. The three `VERSION.dll` functions are forwarders in `exports.def`: the
//! loader resolves them straight to the system DLL, so none of our code runs for them.
#![allow(unsafe_code)]

use core::ffi::c_void;

const DLL_PROCESS_ATTACH: u32 = 1;

#[unsafe(no_mangle)]
#[allow(non_snake_case)]
extern "system" fn DllMain(_instance: *mut c_void, reason: u32, _reserved: *mut c_void) -> i32 {
    if reason == DLL_PROCESS_ATTACH {
        crate::attach();
    }
    1
}
