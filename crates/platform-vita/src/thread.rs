//! Kernel threads created with an explicit core affinity mask and priority.

use core::ffi::{c_int, c_void};

use vitasdk_sys::{
    SceSize, sceKernelCreateThread, sceKernelDeleteThread, sceKernelStartThread,
    sceKernelWaitThreadEnd,
};

use crate::{Error, check};

const STACK_SIZE: u32 = 16 * 1024;
const EXIT_STATUS: c_int = 0x5a;

const unsafe extern "C" fn probe_entry(_args: SceSize, _argp: *mut c_void) -> c_int {
    EXIT_STATUS
}

/// Creates a thread with `affinity_mask` and `priority`, runs it to its end and deletes it.
///
/// # Errors
/// The first SCE call that fails, or [`Error::Invalid`] when the thread ended with another status.
pub fn probe_thread(affinity_mask: i32, priority: i32) -> Result<(), Error> {
    // SAFETY: the name is a NUL-terminated literal, the entry matches SceKernelThreadEntry, and a null option
    // pointer means "no options".
    let thread = check("sceKernelCreateThread", unsafe {
        sceKernelCreateThread(
            c"art-bench probe".as_ptr(),
            Some(probe_entry),
            priority,
            STACK_SIZE,
            0,
            affinity_mask,
            core::ptr::null(),
        )
    })?;
    let ran = run(thread);
    // SAFETY: `thread` was created above, has ended or never started, and is deleted once.
    let deleted = check("sceKernelDeleteThread", unsafe {
        sceKernelDeleteThread(thread)
    });
    ran?;
    deleted.map(drop)
}

fn run(thread: c_int) -> Result<(), Error> {
    // SAFETY: `thread` is a live thread id; the entry reads no arguments.
    check("sceKernelStartThread", unsafe {
        sceKernelStartThread(thread, 0, core::ptr::null_mut())
    })?;
    let mut status: c_int = 0;
    // SAFETY: `status` is a valid out-pointer and a null timeout waits without limit.
    check("sceKernelWaitThreadEnd", unsafe {
        sceKernelWaitThreadEnd(thread, &raw mut status, core::ptr::null_mut())
    })?;
    if status == EXIT_STATUS {
        Ok(())
    } else {
        Err(Error::Invalid(
            "the probe thread ended with an unexpected status",
        ))
    }
}
