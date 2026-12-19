//! The global allocator: the system's, plus a TTY line when an allocation fails, since std's own report goes to a
//! stderr nothing on the Vita shows.

use core::alloc::{GlobalAlloc, Layout};
use std::alloc::System;

use vitasdk_sys::sceClibPrintf;

pub struct LoggingAlloc;

fn report(ptr: *mut u8, layout: Layout) -> *mut u8 {
    if ptr.is_null() {
        // SAFETY: "%u %u" reads two unsigned ints, which follow; nothing here allocates.
        unsafe {
            sceClibPrintf(
                c"marie: allocation of %u bytes (align %u) failed\n".as_ptr(),
                layout.size(),
                layout.align(),
            );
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
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: as `dealloc`.
        let moved = unsafe { System.realloc(ptr, layout, new_size) };
        // SAFETY: `layout.align()` was valid for the old block and the size is what the caller asked for.
        report(moved, unsafe {
            Layout::from_size_align_unchecked(new_size, layout.align())
        })
    }
}
