//! The C heap's lock, held so that no thread of a middling priority can keep the frame thread waiting for it.
//!
//! The Vita's scheduler is strict and newlib's lock lends no priority. A background thread cut off while it holds the
//! lock would block the frame thread's next allocation, so it holds the lock at [`HOLDER_PRIORITY`].

use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering::Relaxed};

/// Just below the frame thread's 96, so a holder on the frame thread's own core never runs before it.
pub const HOLDER_PRIORITY: i32 = 97;

const BACKGROUND_THREADS: usize = 3;

pub trait Threads {
    fn current(&self) -> i32;
    fn set_priority(&self, priority: i32);
    fn lock(&self);
    fn unlock(&self);
}

struct Background {
    thread: AtomicI32,
    priority: AtomicI32,
}

pub struct HeapLock {
    background: [Background; BACKGROUND_THREADS],
    /// How often the holder has the lock. Written by the holder alone.
    depth: AtomicUsize,
}

impl HeapLock {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            background: [const {
                Background {
                    thread: AtomicI32::new(0),
                    priority: AtomicI32::new(0),
                }
            }; BACKGROUND_THREADS],
            depth: AtomicUsize::new(0),
        }
    }

    /// `thread` is the calling one, which runs at `priority` until it ends with the app. Returns whether there was a
    /// slot for it.
    pub fn add_background(&self, thread: i32, priority: i32) -> bool {
        self.background.iter().any(|slot| {
            let free = slot.thread.compare_exchange(0, thread, Relaxed, Relaxed);
            if free.is_ok() {
                slot.priority.store(priority, Relaxed);
            }
            free.is_ok()
        })
    }

    pub fn lock(&self, threads: &impl Threads) {
        if self.background_priority(threads).is_some() {
            threads.set_priority(HOLDER_PRIORITY);
        }
        threads.lock();
        self.depth.fetch_add(1, Relaxed);
    }

    pub fn unlock(&self, threads: &impl Threads) {
        let last = self.depth.fetch_sub(1, Relaxed) == 1;
        threads.unlock();
        if last && let Some(priority) = self.background_priority(threads) {
            threads.set_priority(priority);
        }
    }

    fn background_priority(&self, threads: &impl Threads) -> Option<i32> {
        let thread = threads.current();
        let slot = self
            .background
            .iter()
            .find(|slot| slot.thread.load(Relaxed) == thread)?;
        Some(slot.priority.load(Relaxed))
    }
}

impl Default for HeapLock {
    fn default() -> Self {
        Self::new()
    }
}
