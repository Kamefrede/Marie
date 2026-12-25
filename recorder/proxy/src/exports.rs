//! Every `VERSION.dll` function is a forwarder in `exports.def`, so `DllMain` is the only code export.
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
