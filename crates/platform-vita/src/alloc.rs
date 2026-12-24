//! The global allocator: the system's, plus a TTY line when an allocation fails, since std's own report goes to a
//! stderr nothing on the Vita shows, a TTY line per allocation of 1 MiB or more with
//! the site [`site`] named, and live bytes split by size.

use core::alloc::{GlobalAlloc, Layout};
use core::ffi::{CStr, c_char};
use std::alloc::System;
use std::sync::atomic::{AtomicI32, AtomicPtr, AtomicUsize, Ordering};

use vitasdk_sys::{sceClibPrintf, sceKernelGetThreadId};

use crate::memory::largest_free_block;

pub struct LoggingAlloc;

/// Allocations of at least this many bytes count as large: decoded pictures, rings, whole files. newlib's `mallinfo`
/// gives the heap's total only; the split says which sizes hold it.
const LARGE: usize = 256 << 10;

/// Allocations of at least this many bytes are logged as they happen, so the TTY says which sizes fill the heap.
const LOGGED: usize = 1 << 20;

/// The small allocations' classes: up to 1 KiB, 16 KiB and 64 KiB, then the rest below [`LARGE`].
const CLASSES: [usize; 3] = [1 << 10, 16 << 10, 64 << 10];

static SMALL_BYTES: [AtomicUsize; 4] = [const { AtomicUsize::new(0) }; 4];
static LARGE_BYTES: AtomicUsize = AtomicUsize::new(0);
static LARGE_COUNT: AtomicUsize = AtomicUsize::new(0);

/// The least [`largest_free_block`] was after an allocation of [`LARGE`] bytes or more.
static LEAST_FREE_BLOCK: AtomicUsize = AtomicUsize::new(usize::MAX);

pub fn least_free_block() -> usize {
    LEAST_FREE_BLOCK.load(Ordering::Relaxed)
}

/// Live bytes in small allocations by class ([`CLASSES`]), in large ones, and the number of large ones.
pub fn heap_split() -> ([usize; 4], usize, usize) {
    (
        SMALL_BYTES
            .each_ref()
            .map(|class| class.load(Ordering::Relaxed)),
        LARGE_BYTES.load(Ordering::Relaxed),
        LARGE_COUNT.load(Ordering::Relaxed),
    )
}

/// Per thread, the site its allocations come from, named in the 1 MiB log. A fixed table, since the allocator may not
/// allocate; a thread past the table's end logs no site.
static SITE_THREADS: [AtomicI32; 8] = [const { AtomicI32::new(0) }; 8];
static SITES: [AtomicPtr<c_char>; 8] = [const { AtomicPtr::new(core::ptr::null_mut()) }; 8];

/// Names the site of the current thread's next allocations in the 1 MiB log.
pub fn site(tag: &'static CStr) {
    // SAFETY: takes no arguments and only reads the calling thread's id.
    let thread = unsafe { sceKernelGetThreadId() };
    let Some(index) = SITE_THREADS
        .iter()
        .position(|slot| slot.load(Ordering::Relaxed) == thread)
        .or_else(|| {
            SITE_THREADS.iter().position(|slot| {
                slot.compare_exchange(0, thread, Ordering::Relaxed, Ordering::Relaxed)
                    .is_ok()
            })
        })
    else {
        return;
    };
    SITES[index].store(tag.as_ptr().cast_mut(), Ordering::Relaxed);
}

fn current_site() -> *const c_char {
    // SAFETY: takes no arguments and only reads the calling thread's id.
    let thread = unsafe { sceKernelGetThreadId() };
    SITE_THREADS
        .iter()
        .position(|slot| slot.load(Ordering::Relaxed) == thread)
        .map(|index| SITES[index].load(Ordering::Relaxed).cast_const())
        .filter(|site| !site.is_null())
        .unwrap_or(c"-".as_ptr())
}

fn count(size: usize, added: bool) {
    let (bytes, blocks) = if size >= LARGE {
        (&LARGE_BYTES, 1)
    } else {
        let class = CLASSES.iter().filter(|&&class| size > class).count();
        (&SMALL_BYTES[class], 0)
    };
    if added {
        bytes.fetch_add(size, Ordering::Relaxed);
        LARGE_COUNT.fetch_add(blocks, Ordering::Relaxed);
    } else {
        bytes.fetch_sub(size, Ordering::Relaxed);
        LARGE_COUNT.fetch_sub(blocks, Ordering::Relaxed);
    }
}

fn report(ptr: *mut u8, layout: Layout) -> *mut u8 {
    if ptr.is_null() {
        let (small, large, large_count) = heap_split();
        // SAFETY: "%u" reads unsigned ints, five of which follow; nothing here allocates.
        unsafe {
            sceClibPrintf(
                c"marie: allocation of %u bytes (align %u) failed; live small %u, large %u in %u blocks\n".as_ptr(),
                layout.size(),
                layout.align(),
                small.iter().sum::<usize>(),
                large,
                large_count,
            );
        }
    } else {
        count(layout.size(), true);
        if layout.size() >= LARGE {
            LEAST_FREE_BLOCK.fetch_min(largest_free_block(), Ordering::Relaxed);
        }
        if layout.size() >= LOGGED {
            let (_, large, large_count) = heap_split();
            let site = current_site();
            // SAFETY: "%u" reads unsigned ints and "%s" a C string, as follow; nothing here allocates.
            unsafe {
                sceClibPrintf(
                    c"marie: large allocation %u bytes at %s; live large %u in %u blocks\n"
                        .as_ptr(),
                    layout.size(),
                    site,
                    large,
                    large_count,
                );
            }
        }
    }
    ptr
}

// SAFETY: every call forwards to `System` with the caller's arguments unchanged.
unsafe impl GlobalAlloc for LoggingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller upholds `GlobalAlloc::alloc`'s contract, which `System` shares.
        report(unsafe { System.alloc(layout) }, layout)
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: as `alloc`.
        report(unsafe { System.alloc_zeroed(layout) }, layout)
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: as `alloc`; `ptr` came from `System` through this allocator.
        unsafe { System.dealloc(ptr, layout) };
        count(layout.size(), false);
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: as `dealloc`.
        let moved = unsafe { System.realloc(ptr, layout, new_size) };
        if !moved.is_null() {
            count(layout.size(), false);
        }
        // SAFETY: `layout.align()` was valid for the old block and the size is what the caller asked for.
        report(moved, unsafe {
            Layout::from_size_align_unchecked(new_size, layout.align())
        })
    }
}
