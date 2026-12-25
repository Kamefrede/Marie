//! The heap's lock on a core that runs its highest thread alone, as the Vita's do.

use std::cell::Cell;

use texture_memory::{HOLDER_PRIORITY, HeapLock, Threads};

const FRAME: i32 = 1;
const EXACT: i32 = 2;
const FRAME_PRIORITY: i32 = 96;
const DECODE_PRIORITY: i32 = 160;
const EXACT_PRIORITY: i32 = 190;
/// What an allocation holds the lock for.
const HELD_US: u64 = 5;
/// The decode worker's stretch without an allocation, as frame 3116 waited.
const DECODE_US: u64 = 651_000;

/// Core 2, with the exact worker on it, and the lock. The decode worker's job comes the moment the lock is taken.
struct Core {
    current: Cell<i32>,
    priority: Cell<i32>,
    priority_calls: Cell<usize>,
    now: Cell<u64>,
    decode_left: Cell<u64>,
    depth: Cell<usize>,
    taken_at: Cell<u64>,
    longest_held: Cell<u64>,
}

impl Core {
    const fn new(current: i32, priority: i32) -> Self {
        Self {
            current: Cell::new(current),
            priority: Cell::new(priority),
            priority_calls: Cell::new(0),
            now: Cell::new(0),
            decode_left: Cell::new(0),
            depth: Cell::new(0),
            taken_at: Cell::new(0),
            longest_held: Cell::new(0),
        }
    }

    /// The current thread's `us` of work, after the decode worker's where that outranks it.
    fn run(&self, us: u64) {
        if self.priority.get() > DECODE_PRIORITY {
            self.now.set(self.now.get() + self.decode_left.take());
        }
        self.now.set(self.now.get() + us);
    }
}

impl Threads for Core {
    fn current(&self) -> i32 {
        self.current.get()
    }

    fn set_priority(&self, priority: i32) {
        self.priority_calls.set(self.priority_calls.get() + 1);
        self.priority.set(priority);
    }

    fn lock(&self) {
        if self.depth.get() == 0 {
            self.taken_at.set(self.now.get());
            self.decode_left.set(DECODE_US);
        }
        self.depth.set(self.depth.get() + 1);
    }

    fn unlock(&self) {
        self.depth.set(self.depth.get() - 1);
        if self.depth.get() == 0 {
            let held = self.now.get() - self.taken_at.get();
            self.longest_held.set(self.longest_held.get().max(held));
        }
    }
}

fn allocate(heap: &HeapLock, core: &Core) {
    heap.lock(core);
    core.run(HELD_US);
    heap.unlock(core);
}

/// The frame thread, on another core, waits at most for as long as the lock is held.
#[test]
fn the_decode_worker_never_runs_while_the_exact_worker_holds_the_heap() {
    let core = Core::new(EXACT, EXACT_PRIORITY);
    let heap = HeapLock::new();
    allocate(&heap, &core);
    assert_eq!(
        core.longest_held.get(),
        DECODE_US + HELD_US,
        "the case: a holder nobody knows for a background thread"
    );

    let core = Core::new(EXACT, EXACT_PRIORITY);
    assert!(heap.add_background(EXACT, EXACT_PRIORITY));
    for _ in 0..100 {
        allocate(&heap, &core);
        assert_eq!(core.priority.get(), EXACT_PRIORITY);
        core.run(HELD_US);
        assert_eq!(core.decode_left.get(), 0, "the decode worker's turn comes");
    }
    assert_eq!(core.longest_held.get(), HELD_US);
}

/// newlib's `realloc` allocates with the lock held.
#[test]
fn an_allocation_within_another_keeps_the_holders_priority() {
    let core = Core::new(EXACT, EXACT_PRIORITY);
    let heap = HeapLock::new();
    assert!(heap.add_background(EXACT, EXACT_PRIORITY));
    heap.lock(&core);
    allocate(&heap, &core);
    assert_eq!(core.priority.get(), HOLDER_PRIORITY);
    core.run(HELD_US);
    heap.unlock(&core);
    assert_eq!(core.longest_held.get(), 2 * HELD_US);
    assert_eq!(core.priority.get(), EXACT_PRIORITY);
}

#[test]
fn no_other_thread_pays_for_a_priority_change() {
    let core = Core::new(FRAME, FRAME_PRIORITY);
    let heap = HeapLock::new();
    assert!(heap.add_background(EXACT, EXACT_PRIORITY));
    allocate(&heap, &core);
    assert_eq!(core.priority_calls.get(), 0);
}
