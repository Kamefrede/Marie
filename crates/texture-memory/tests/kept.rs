//! A block a texture gives up serves the next one of its size, and is the first thing to go when room runs out.

use std::cell::{Cell, RefCell};

use texture_memory::{
    CDRAM_FLOOR, KEPT, KEPT_FLOOR, Kernel, MAIN_FLOOR, Pool, RETURNED_A_FRAME, TextureMemory,
};

const MIB: usize = 1 << 20;
/// A picture tile's filtered copy, as the slow frames baked them: about 96 KiB.
const COPY: usize = 96 << 10;

type Held = (Pool, usize);

/// Counts the calls. `addresses` is the most main memory it gives, whatever is free.
struct Fake {
    free: RefCell<[usize; 2]>,
    addresses: usize,
    made: Cell<usize>,
    released: Cell<usize>,
}

impl Fake {
    const fn new(main: usize, cdram: usize) -> Self {
        Self {
            free: RefCell::new([main, cdram]),
            addresses: usize::MAX,
            made: Cell::new(0),
            released: Cell::new(0),
        }
    }
}

impl Kernel for Fake {
    type Block = Held;
    type Error = u32;

    fn free(&self, pool: Pool) -> usize {
        self.free.borrow()[pool as usize]
    }

    fn allocate(&self, pool: Pool, bytes: usize) -> Result<Held, u32> {
        if pool == Pool::Main && bytes > self.addresses {
            return Err(0x8002_4804);
        }
        self.free.borrow_mut()[pool as usize] -= bytes;
        self.made.set(self.made.get() + 1);
        Ok((pool, bytes))
    }

    fn release(&self, (pool, bytes): Held) {
        self.free.borrow_mut()[pool as usize] += bytes;
        self.released.set(self.released.get() + 1);
    }
}

fn give(memory: &TextureMemory<Held>, block: Held) {
    memory.give(block.0, block.1, block);
}

/// `count` textures of `bytes`, made and given up again.
fn keep(memory: &TextureMemory<Held>, kernel: &Fake, count: usize, bytes: usize) {
    let blocks: Vec<Held> = (0..count)
        .map(|_| memory.take_spare(kernel, bytes).unwrap().0)
        .collect();
    for block in blocks {
        give(memory, block);
    }
}

#[test]
fn a_pages_copies_take_the_last_pages_blocks_without_the_kernel() {
    let memory = TextureMemory::new(192 * MIB);
    let kernel = Fake::new(250 * MIB, 112 * MIB);
    keep(&memory, &kernel, 35, COPY);
    memory.tidy(&kernel);
    assert_eq!((kernel.made.get(), kernel.released.get()), (35, 0));
    let stats = memory.stats();
    assert_eq!((stats.main, stats.blocks), (0, 0), "no texture's");
    assert_eq!(stats.main_kept, 35 * COPY);

    for _ in 0..35 {
        assert_eq!(memory.take(&kernel, COPY).unwrap().0, (Pool::Main, COPY));
    }
    assert_eq!((kernel.made.get(), kernel.released.get()), (35, 0));
    let stats = memory.stats();
    assert_eq!((stats.main, stats.blocks), (35 * COPY, 35));
    assert_eq!((stats.main_kept, stats.reused), (0, 35));
}

#[test]
fn what_is_kept_past_the_bound_goes_back_a_little_a_frame() {
    let memory = TextureMemory::new(192 * MIB);
    let kernel = Fake::new(250 * MIB, 112 * MIB);
    keep(&memory, &kernel, 160, MIB);
    assert_eq!(
        kernel.released.get(),
        0,
        "the frame that frees them asks nothing of the kernel"
    );
    let mut frames = 0;
    while memory.stats().main_kept > KEPT {
        let before = memory.stats().main_kept;
        memory.tidy(&kernel);
        assert_eq!(before - memory.stats().main_kept, RETURNED_A_FRAME);
        frames += 1;
    }
    assert_eq!(frames, (160 * MIB - KEPT) / RETURNED_A_FRAME);
    memory.tidy(&kernel);
    assert_eq!(memory.stats().main_kept, KEPT);
}

/// Blocks each larger than a frame's share still go, one a frame.
#[test]
fn a_block_past_a_frames_share_goes_alone() {
    let memory = TextureMemory::new(192 * MIB);
    let kernel = Fake::new(250 * MIB, 112 * MIB);
    keep(&memory, &kernel, 5, 12 * MIB);
    for gone in 1..=3 {
        memory.tidy(&kernel);
        assert_eq!(kernel.released.get(), gone);
    }
    memory.tidy(&kernel);
    assert_eq!(kernel.released.get(), 3);
}

/// `Vita3K`, 07-skip-normal: with the big blocks spared, 55 textures took a kept block and 746 blocks went back.
#[test]
fn pictures_blocks_go_back_before_the_copies() {
    let memory = TextureMemory::new(192 * MIB);
    let kernel = Fake::new(250 * MIB, 112 * MIB);
    keep(&memory, &kernel, 35, COPY);
    keep(&memory, &kernel, 9, 5 * MIB);
    while memory.stats().main_kept > KEPT {
        memory.tidy(&kernel);
    }
    assert_eq!(kernel.released.get(), 4, "pictures alone");
    let made = kernel.made.get();
    keep(&memory, &kernel, 35, COPY);
    assert_eq!(kernel.made.get(), made);
}

#[test]
fn kept_blocks_go_before_the_budget_refuses_a_texture() {
    let memory = TextureMemory::new(16 * MIB);
    let kernel = Fake::new(250 * MIB, CDRAM_FLOOR);
    keep(&memory, &kernel, 16, MIB);
    assert_eq!(
        memory.take_spare(&kernel, 3 * MIB).unwrap().0,
        (Pool::Main, 3 * MIB)
    );
    assert_eq!(kernel.released.get(), 3, "no more than it needs");
    let stats = memory.stats();
    assert_eq!(stats.main + stats.main_kept, 16 * MIB);
    assert_eq!((stats.returned, stats.failed), (3, 0));
}

#[test]
fn kept_blocks_go_before_the_floor_refuses_a_texture() {
    let memory = TextureMemory::new(usize::MAX);
    let kernel = Fake::new(MAIN_FLOOR + 8 * MIB, CDRAM_FLOOR);
    keep(&memory, &kernel, 8, MIB);
    assert!(memory.take_spare(&kernel, 8 * MIB).is_ok());
    assert_eq!(kernel.free(Pool::Main), MAIN_FLOOR);
}

/// With no range of addresses for a block, the kernel refuses it though memory is free: the kept ones hold the ranges.
#[test]
fn kept_blocks_go_when_the_kernel_refuses_a_texture() {
    let memory = TextureMemory::new(usize::MAX);
    let mut kernel = Fake::new(250 * MIB, CDRAM_FLOOR);
    keep(&memory, &kernel, 8, MIB);
    kernel.addresses = 2 * MIB;
    assert!(memory.take_spare(&kernel, 3 * MIB).is_err());
    assert_eq!(kernel.released.get(), 8);
    assert_eq!(
        memory.stats().main_refused,
        1,
        "one refusal, whatever was tried"
    );
}

/// Another part of the program took memory: what is kept makes up for it, before anything else asks.
#[test]
fn kept_blocks_leave_the_floor_free() {
    let memory = TextureMemory::new(usize::MAX);
    let kernel = Fake::new(MAIN_FLOOR + 20 * MIB, CDRAM_FLOOR);
    keep(&memory, &kernel, 20, MIB);
    kernel.free.borrow_mut()[Pool::Main as usize] -= 6 * MIB;
    memory.tidy(&kernel);
    assert_eq!(kernel.released.get(), 4, "a frame returns no more");
    memory.tidy(&kernel);
    memory.tidy(&kernel);
    assert_eq!(kernel.free(Pool::Main), MAIN_FLOOR);
    assert_eq!(kernel.released.get(), 6);
}

#[test]
fn kept_blocks_leave_more_of_cdram_free_than_textures_must() {
    let memory = TextureMemory::new(0);
    let kernel = Fake::new(250 * MIB, KEPT_FLOOR + 10 * MIB);
    keep(&memory, &kernel, 20, MIB);
    for _ in 0..3 {
        memory.tidy(&kernel);
    }
    assert_eq!(kernel.free(Pool::Cdram), KEPT_FLOOR);
    assert_eq!(memory.stats().cdram_kept, 10 * MIB);
}

/// Both pools short, and more kept than the bound: one frame's share, and none of it twice.
#[test]
fn a_frame_returns_its_share_whatever_asks_for_it() {
    let memory = TextureMemory::new(30 * MIB);
    let kernel = Fake::new(MAIN_FLOOR + 30 * MIB, CDRAM_FLOOR + 30 * MIB);
    keep(&memory, &kernel, 60, MIB);
    *kernel.free.borrow_mut() = [MAIN_FLOOR - 3 * MIB, CDRAM_FLOOR];
    let mut frames = 0;
    while kernel.free(Pool::Main) < KEPT_FLOOR
        || kernel.free(Pool::Cdram) < KEPT_FLOOR
        || memory.stats().main_kept + memory.stats().cdram_kept > KEPT
    {
        memory.tidy(&kernel);
        frames += 1;
        assert!(kernel.released.get() <= frames * RETURNED_A_FRAME / MIB);
    }
    assert_eq!(frames, 7);
}
