//! The policy against a kernel that refuses: main memory, then CDRAM, then the evictions the frame thread makes.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{Mutex, mpsc};
use std::time::Duration;

use texture_memory::{CDRAM_FLOOR, Kernel, MAIN_FLOOR, NoRoom, Pool, TextureMemory};

const MIB: usize = 1 << 20;
const PATIENT: Duration = Duration::from_secs(20);

type Held = (Pool, usize);

/// Pools of free bytes; `no_range` refuses main memory whatever is free, as the Vita does without an address range.
struct Fake {
    main: AtomicUsize,
    cdram: AtomicUsize,
    no_range: AtomicBool,
}

impl Fake {
    const fn new(main: usize, cdram: usize) -> Self {
        Self {
            main: AtomicUsize::new(main),
            cdram: AtomicUsize::new(cdram),
            no_range: AtomicBool::new(false),
        }
    }

    const fn pool(&self, pool: Pool) -> &AtomicUsize {
        match pool {
            Pool::Main => &self.main,
            Pool::Cdram => &self.cdram,
        }
    }

    fn release(&self, memory: &TextureMemory<Held>, pool: Pool, bytes: usize) {
        memory.give(pool, bytes, (pool, bytes));
        memory.give_back_all(self);
    }
}

impl Kernel for Fake {
    type Block = Held;
    type Error = u32;

    fn free(&self, pool: Pool) -> usize {
        self.pool(pool).load(SeqCst)
    }

    fn allocate(&self, pool: Pool, bytes: usize) -> Result<Held, u32> {
        if pool == Pool::Main && self.no_range.load(SeqCst) {
            return Err(0x8002_4804);
        }
        self.pool(pool).fetch_sub(bytes, SeqCst);
        Ok((pool, bytes))
    }

    fn release(&self, (pool, bytes): Held) {
        self.pool(pool).fetch_add(bytes, SeqCst);
    }
}

#[test]
fn a_texture_past_the_budget_or_without_an_address_range_takes_cdram() {
    let memory = TextureMemory::new(4 * MIB);
    let kernel = Fake::new(200 * MIB, 112 * MIB);
    // One byte takes a page: the account holds what the kernel takes.
    assert_eq!(
        memory.take(&kernel, 1),
        Ok(((Pool::Main, 4096), Pool::Main))
    );
    assert_eq!(memory.stats().main, 4096);
    assert_eq!(
        memory.take(&kernel, 4 * MIB),
        Ok(((Pool::Cdram, 4 * MIB), Pool::Cdram)),
        "4 MiB more pass the budget"
    );
    kernel.no_range.store(true, SeqCst);
    assert_eq!(
        memory.take(&kernel, 1),
        Ok(((Pool::Cdram, 256 * 1024), Pool::Cdram))
    );
    let stats = memory.stats();
    assert_eq!((stats.main_refused, stats.failed), (1, 0));
    assert_eq!((stats.main, stats.blocks), (4096, 3));
}

#[test]
fn both_floors_stay_free() {
    let memory = TextureMemory::new(usize::MAX);
    let kernel = Fake::new(MAIN_FLOOR + 5 * MIB, CDRAM_FLOOR + 3 * MIB);
    let mut taken = 0;
    while memory.take_spare(&kernel, MIB).is_ok() {
        taken += 1;
    }
    assert_eq!(taken, 8);
    assert_eq!(kernel.free(Pool::Main), MAIN_FLOOR);
    assert_eq!(kernel.free(Pool::Cdram), CDRAM_FLOOR);
    assert_eq!(memory.take_wanted(), 0, "a spare copy evicts nothing");
}

#[test]
fn a_load_waits_for_the_evictions_it_asked_for() {
    let memory = TextureMemory::new(8 * MIB);
    let kernel = Fake::new(200 * MIB, CDRAM_FLOOR);
    for _ in 0..8 {
        assert!(memory.take(&kernel, MIB).is_ok());
    }
    std::thread::scope(|scope| {
        let load = scope.spawn(|| memory.take_waiting(&kernel, 3 * MIB, PATIENT));
        let mut evicted = 0;
        while !load.is_finished() {
            // The frame thread frees one picture a frame, whatever was asked, so the load tries again more than once.
            if memory.take_wanted() > 0 {
                kernel.release(&memory, Pool::Main, MIB);
                evicted += 1;
            }
            std::thread::yield_now();
        }
        assert_eq!(
            load.join().ok(),
            Some(Ok(((Pool::Main, 3 * MIB), Pool::Main)))
        );
        assert_eq!(evicted, 3);
    });
    let stats = memory.stats();
    assert_eq!((stats.waits, stats.failed), (1, 0));
    assert_eq!(stats.main_peak, 8 * MIB, "never over the budget");
}

#[test]
fn a_load_nothing_makes_room_for_fails_and_succeeds_when_asked_again() {
    let memory = TextureMemory::new(usize::MAX);
    let kernel = Fake::new(200 * MIB, CDRAM_FLOOR);
    kernel.no_range.store(true, SeqCst);
    assert_eq!(
        memory.take_waiting(&kernel, MIB, Duration::from_millis(20)),
        Err(NoRoom(Some(0x8002_4804)))
    );
    assert_eq!(memory.stats().failed, 1);
    kernel.no_range.store(false, SeqCst);
    assert!(memory.take_waiting(&kernel, MIB, PATIENT).is_ok());
}

/// A kernel that takes until the test lets it go, as the Vita's does for a background's 12 MB.
struct Slow {
    asked: mpsc::Sender<()>,
    done: Mutex<mpsc::Receiver<()>>,
}

impl Kernel for Slow {
    type Block = ();
    type Error = ();

    fn free(&self, pool: Pool) -> usize {
        match pool {
            Pool::Main => MAIN_FLOOR + 5 * MIB,
            Pool::Cdram => 0,
        }
    }

    fn allocate(&self, _: Pool, _: usize) -> Result<(), ()> {
        self.asked.send(()).map_err(drop)?;
        self.done.lock().map_err(drop)?.recv().map_err(drop)
    }

    fn release(&self, (): ()) {}
}

/// While the kernel makes a worker's block, the frame thread's calls return and the block's bytes are not given twice.
#[test]
fn a_block_being_made_holds_no_other_thread() {
    let (asked, was_asked) = mpsc::channel();
    let (finish, done) = mpsc::channel();
    let kernel = Slow {
        asked,
        done: Mutex::new(done),
    };
    let textures = TextureMemory::new(usize::MAX);
    std::thread::scope(|scope| {
        let worker = scope.spawn(|| textures.take_spare(&kernel, 4 * MIB));
        was_asked.recv().unwrap();
        // With the account locked through the kernel's call, these three wait for `finish` for good.
        assert_eq!(textures.take_wanted(), 0);
        assert_eq!(textures.stats().main, 4 * MIB);
        assert_eq!(textures.stats().blocks, 0);
        assert!(textures.take_spare(&kernel, 2 * MIB).is_err());
        finish.send(()).unwrap();
        assert_eq!(worker.join().unwrap(), Ok(((), Pool::Main)));
    });
    assert_eq!(textures.stats().blocks, 1);
}
