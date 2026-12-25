use core::ffi::{c_int, c_void};

use vitasdk_sys::{
    SceSize, sceKernelChangeThreadCpuAffinityMask, sceKernelChangeThreadPriority,
    sceKernelCreateThread, sceKernelDeleteThread, sceKernelGetThreadCpuAffinityMask,
    sceKernelGetThreadCurrentPriority, sceKernelGetThreadId, sceKernelStartThread,
    sceKernelWaitThreadEnd,
};

use crate::{Error, check};

const STACK_SIZE: u32 = 16 * 1024;
const EXIT_STATUS: c_int = 0x5a;

const unsafe extern "C" fn probe_entry(_args: SceSize, _argp: *mut c_void) -> c_int {
    EXIT_STATUS
}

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

/// Returns the mask and priority the kernel reports afterwards.
pub fn place_current_thread(affinity_mask: i32, priority: i32) -> Result<(i32, i32), Error> {
    // SAFETY: no arguments, no preconditions.
    let thread = check("sceKernelGetThreadId", unsafe { sceKernelGetThreadId() })?;
    // SAFETY: `thread` is the calling thread, alive for the whole call.
    check("sceKernelChangeThreadCpuAffinityMask", unsafe {
        sceKernelChangeThreadCpuAffinityMask(thread, affinity_mask)
    })?;
    // SAFETY: as above.
    check("sceKernelChangeThreadPriority", unsafe {
        sceKernelChangeThreadPriority(thread, priority)
    })?;
    // SAFETY: as above.
    let mask = check("sceKernelGetThreadCpuAffinityMask", unsafe {
        sceKernelGetThreadCpuAffinityMask(thread)
    })?;
    // SAFETY: no arguments, no preconditions.
    let current = check("sceKernelGetThreadCurrentPriority", unsafe {
        sceKernelGetThreadCurrentPriority()
    })?;
    Ok((mask, current))
}

/// pthread-embedded's `struct sem_t_`.
#[repr(C)]
struct Semaphore {
    value: c_int,
    lock: *mut c_void,
    kernel: c_int,
}

const EINVAL: c_int = 22;
const ERANGE: c_int = 34;
/// `_POSIX_SEM_VALUE_MAX`.
const MOST: c_int = 32_767;

unsafe extern "C" {
    fn pthread_mutex_lock(mutex: *mut *mut c_void) -> c_int;
    fn pthread_mutex_unlock(mutex: *mut *mut c_void) -> c_int;
    fn pte_osSemaphorePost(kernel: c_int, count: c_int) -> c_int;
    fn __errno() -> *mut c_int;
}

/// Replaces pthread-embedded's `sem_post`, which in older `VitaSDK`s signals the kernel's semaphore even when nobody
/// waits, so a condvar can lose a wake and a waiter sleeps for ever.
///
/// Delete it once the `VitaSDK` in use has the upstream fix. It must stand beside [`place_current_thread`], which
/// every app calls, so that the linker takes it before the library's.
///
/// # Safety
/// `sem` points to a semaphore `sem_init` made.
#[unsafe(no_mangle)]
unsafe extern "C" fn sem_post(sem: *mut *mut Semaphore) -> c_int {
    // SAFETY: the caller's `sem` is valid, and what it points to is only read or written with its own lock held.
    let result = unsafe { post(*sem) };
    if result == 0 {
        return 0;
    }
    // SAFETY: newlib's `errno` of this thread.
    unsafe { *__errno() = result };
    -1
}

/// # Safety
/// `semaphore` is null or one `sem_init` made and nobody destroyed.
unsafe fn post(semaphore: *mut Semaphore) -> c_int {
    if semaphore.is_null() {
        return EINVAL;
    }
    // SAFETY: the caller's `semaphore` is live; its value is touched between the lock and the unlock alone.
    unsafe {
        let locked = pthread_mutex_lock(&raw mut (*semaphore).lock);
        if locked != 0 {
            return locked;
        }
        let result = match (*semaphore).value {
            MOST.. => ERANGE,
            // A value under zero counts the threads that wait.
            value if value < 0 && pte_osSemaphorePost((*semaphore).kernel, 1) != 0 => EINVAL,
            value => {
                (*semaphore).value = value + 1;
                0
            }
        };
        pthread_mutex_unlock(&raw mut (*semaphore).lock);
        result
    }
}
