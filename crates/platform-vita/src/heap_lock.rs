//! newlib's `mlock.c`, whose lock becomes a [`HeapLock`]. The C libraries allocate past Rust's allocator, so the lock
//! itself is the one place that sees every thread. All four of its functions are here: the linker then leaves
//! newlib's object out.

use core::ffi::c_void;

use texture_memory::{HeapLock, Threads};
use vitasdk_sys::{
    SCE_KERNEL_MUTEX_ATTR_RECURSIVE, SceKernelLwMutexWork, sceKernelChangeThreadPriority,
    sceKernelCreateLwMutex, sceKernelDeleteLwMutex, sceKernelGetThreadId, sceKernelLockLwMutex,
    sceKernelUnlockLwMutex,
};

use crate::{Error, check, place_current_thread};

static mut MUTEX: SceKernelLwMutexWork = SceKernelLwMutexWork { data: [0; 4] };
static HEAP: HeapLock = HeapLock::new();

struct Kernel;

impl Threads for Kernel {
    fn current(&self) -> i32 {
        // SAFETY: no arguments, no preconditions.
        unsafe { sceKernelGetThreadId() }
    }

    fn set_priority(&self, priority: i32) {
        // SAFETY: the thread is the calling one. A refusal leaves its priority, which newlib's own lock never changes.
        unsafe { sceKernelChangeThreadPriority(sceKernelGetThreadId(), priority) };
    }

    fn lock(&self) {
        // SAFETY: the kernel guards the mutex, made before the first allocation; a null timeout waits without limit.
        unsafe { sceKernelLockLwMutex(&raw mut MUTEX, 1, core::ptr::null_mut()) };
    }

    fn unlock(&self) {
        // SAFETY: as `lock`, and the calling thread holds it.
        unsafe { sceKernelUnlockLwMutex(&raw mut MUTEX, 1) };
    }
}

/// Places the calling thread as [`place_current_thread`] does, for as long as the app runs: one that must hold no other up,
/// whatever outranks it on its core.
///
/// # Errors
/// The first SCE call that fails, or more such threads than [`HeapLock`] has slots.
pub fn place_background_thread(affinity_mask: i32, priority: i32) -> Result<(), Error> {
    place_current_thread(affinity_mask, priority)?;
    if HEAP.add_background(Kernel.current(), priority) {
        Ok(())
    } else {
        Err(Error::Invalid("too many background threads"))
    }
}

/// newlib calls it as the app starts, before any allocation.
#[unsafe(no_mangle)]
extern "C" fn _init_vita_malloc() {
    // SAFETY: the name is a NUL-terminated literal, and the mutex is made once, before any thread uses it.
    let made = check("sceKernelCreateLwMutex", unsafe {
        sceKernelCreateLwMutex(
            &raw mut MUTEX,
            c"malloc".as_ptr(),
            SCE_KERNEL_MUTEX_ATTR_RECURSIVE,
            0,
            core::ptr::null(),
        )
    });
    // As newlib's: nothing can report it this early, and every lock would then fail alike.
    drop(made);
}

/// newlib calls it as the app ends.
#[unsafe(no_mangle)]
extern "C" fn _free_vita_malloc() {
    // SAFETY: the app's last use of the mutex.
    unsafe { sceKernelDeleteLwMutex(&raw mut MUTEX) };
}

#[unsafe(no_mangle)]
extern "C" fn __malloc_lock(_reent: *mut c_void) {
    HEAP.lock(&Kernel);
}

#[unsafe(no_mangle)]
extern "C" fn __malloc_unlock(_reent: *mut c_void) {
    HEAP.unlock(&Kernel);
}
