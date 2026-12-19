//! The global allocator: the system's, plus a TTY line when an allocation fails, since std's own report goes to a
//! stderr nothing on the Vita shows, a TTY line per allocation of 1 MiB or more, and live bytes split by size.

use core::alloc::{GlobalAlloc, Layout};
use std::alloc::System;
use std::sync::atomic::{AtomicUsize, Ordering};

use vitasdk_sys::sceClibPrintf;

pub struct LoggingAlloc;

/// Allocations of at least this many bytes count as large: decoded pictures, rings, whole files. newlib's `mallinfo`
/// gives the heap's total only; the split says which sizes hold it.
const LARGE: usize = 256 << 10;

/// Allocations of at least this many bytes are logged as they happen, so the TTY says which sizes fill the heap.
const LOGGED: usize = 1 << 20;

static SMALL_BYTES: AtomicUsize = AtomicUsize::new(0);
static LARGE_BYTES: AtomicUsize = AtomicUsize::new(0);
static LARGE_COUNT: AtomicUsize = AtomicUsize::new(0);

/// Live bytes in small allocations, in large ones, and the number of large ones.
pub fn heap_split() -> (usize, usize, usize) {
    (
        SMALL_BYTES.load(Ordering::Relaxed),
        LARGE_BYTES.load(Ordering::Relaxed),
        LARGE_COUNT.load(Ordering::Relaxed),
    )
}

fn count(size: usize, added: bool) {
    let (bytes, blocks) = if size >= LARGE {
        (&LARGE_BYTES, 1)
    } else {
        (&SMALL_BYTES, 0)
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
                small,
                large,
                large_count,
            );
        }
    } else {
        count(layout.size(), true);
        if layout.size() >= LOGGED {
            let (_, large, large_count) = heap_split();
            // SAFETY: "%u" reads unsigned ints, three of which follow; nothing here allocates.
            unsafe {
                sceClibPrintf(
                    c"marie: large allocation %u bytes; live large %u in %u blocks\n".as_ptr(),
                    layout.size(),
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
