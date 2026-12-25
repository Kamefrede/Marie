//! Which of the Vita's memories a texture's block comes from, and what happens when none has room.
//!
//! Main memory comes first, up to a budget, then video memory (CDRAM), which the GPU reads as well. With neither, a
//! load waits for the frame thread to evict pictures.
//!
//! The uncached main-memory blocks share 256 MiB of addresses, and a block starts on a multiple of the largest power
//! of two in its size, up to 1 MiB. So the kernel can refuse one with physical memory free, and a refusal tries CDRAM
//! too.
//!
//! A new block costs some 16 ms a MiB, so a block a texture gives up is kept, still mapped, for the next texture of
//! its size.

mod film_pool;
mod heap_lock;
mod id_table;

use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

pub use film_pool::{FILM_BLOCKS, FilmPool};
pub use heap_lock::{HOLDER_PRIORITY, HeapLock, Threads};
pub use id_table::IdTable;

/// Main memory a texture never takes: films' heaps, thread stacks and the system's libraries need it.
pub const MAIN_FLOOR: usize = 32 << 20;
/// CDRAM a texture never takes: the thumbnail's surfaces and the system need it.
pub const CDRAM_FLOOR: usize = 12 << 20;
pub const KEPT: usize = 32 << 20;
pub const KEPT_FLOOR: usize = 32 << 20;
/// Returning this much takes some 2 to 3 ms of the frame.
pub const RETURNED_A_FRAME: usize = 4 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pool {
    Main,
    Cdram,
}

impl Pool {
    /// The kernel takes whole 4 KiB pages of main memory and whole 256 KiB of CDRAM.
    #[must_use]
    pub const fn block_bytes(self, bytes: usize) -> usize {
        bytes.next_multiple_of(match self {
            Self::Main => 4 << 10,
            Self::Cdram => 256 << 10,
        })
    }

    const fn floor(self) -> usize {
        match self {
            Self::Main => MAIN_FLOOR,
            Self::Cdram => CDRAM_FLOOR,
        }
    }
}

pub trait Kernel {
    type Block;
    type Error;

    fn free(&self, pool: Pool) -> usize;

    fn allocate(&self, pool: Pool, bytes: usize) -> Result<Self::Block, Self::Error>;

    fn release(&self, block: Self::Block);
}

/// The kernel's last refusal, or `None` when the budget and the floors left nothing to ask for.
#[derive(Debug, PartialEq, Eq)]
pub struct NoRoom<E>(pub Option<E>);

/// In bytes as the kernel rounds them. A kept block is one no texture uses, still mapped, and counts only in
/// `main_kept` or `cdram_kept`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub main: usize,
    pub cdram: usize,
    pub blocks: usize,
    pub main_peak: usize,
    pub cdram_peak: usize,
    pub blocks_peak: usize,
    pub main_refused: usize,
    pub waits: usize,
    pub failed: usize,
    pub main_kept: usize,
    pub cdram_kept: usize,
    pub reused: usize,
    pub returned: usize,
}

struct Kept<B> {
    pool: Pool,
    bytes: usize,
    block: B,
}

enum Room {
    Reserved,
    Behind(usize),
    None,
}

struct Account<B> {
    budget: usize,
    stats: Stats,
    /// The bytes of the blocks the kernel is making now, by pool: its free count may not show them yet.
    making: [usize; 2],
    wanted: usize,
    /// Counts the blocks given back and those made, so a waiting load tries again only after one.
    given: u64,
    kept: Vec<Kept<B>>,
}

pub struct TextureMemory<B> {
    account: Mutex<Account<B>>,
    freed: Condvar,
}

impl<B> TextureMemory<B> {
    #[must_use]
    pub const fn new(budget: usize) -> Self {
        Self {
            account: Mutex::new(Account {
                budget,
                stats: Stats {
                    main: 0,
                    cdram: 0,
                    blocks: 0,
                    main_peak: 0,
                    cdram_peak: 0,
                    blocks_peak: 0,
                    main_refused: 0,
                    waits: 0,
                    failed: 0,
                    main_kept: 0,
                    cdram_kept: 0,
                    reused: 0,
                    returned: 0,
                },
                making: [0; 2],
                wanted: 0,
                given: 0,
                kept: Vec::new(),
            }),
            freed: Condvar::new(),
        }
    }

    pub fn set_budget(&self, budget: usize) {
        self.lock().budget = budget;
    }

    pub fn stats(&self) -> Stats {
        self.lock().stats
    }

    /// Never waits. A refusal asks the frame thread for room, so the caller's next try can succeed.
    pub fn take<K: Kernel<Block = B>>(
        &self,
        kernel: &K,
        bytes: usize,
    ) -> Result<(B, Pool), NoRoom<K::Error>> {
        self.make(kernel, bytes).inspect_err(|_| {
            let mut account = self.lock();
            account.wanted += Pool::Main.block_bytes(bytes);
            account.stats.failed += 1;
        })
    }

    /// For a copy the picture can do without. A refusal evicts nothing and does not count as a failure.
    pub fn take_spare<K: Kernel<Block = B>>(
        &self,
        kernel: &K,
        bytes: usize,
    ) -> Result<(B, Pool), NoRoom<K::Error>> {
        self.make(kernel, bytes)
    }

    /// Waits up to `patience` for the frame thread to evict pictures. Never call it on the frame thread.
    pub fn take_waiting<K: Kernel<Block = B>>(
        &self,
        kernel: &K,
        bytes: usize,
        patience: Duration,
    ) -> Result<(B, Pool), NoRoom<K::Error>> {
        let until = Instant::now() + patience;
        let mut waited = false;
        loop {
            // Read before the try: a block given back during it is a reason to try again.
            let given = self.lock().given;
            let refused = match self.make(kernel, bytes) {
                Ok(taken) => return Ok(taken),
                Err(refused) => refused,
            };
            let left = until.saturating_duration_since(Instant::now());
            if !self.wait_for_room(bytes, given, !waited, left) {
                return Err(refused);
            }
            waited = true;
        }
    }

    fn wait_for_room(&self, bytes: usize, given: u64, first: bool, left: Duration) -> bool {
        let mut account = self.lock();
        account.stats.waits += usize::from(first);
        // A block that came back since the refusal, or is on its way to the kernel, is tried first. Asking for room
        // anyway would evict one picture too many.
        if account.given == given && !account.returning() {
            account.wanted = account.wanted.max(Pool::Main.block_bytes(bytes));
        }
        (account, _) = self
            .freed
            .wait_timeout_while(account, left, |account| account.given == given)
            .unwrap_or_else(PoisonError::into_inner);
        let moved = account.given != given;
        account.stats.failed += usize::from(!moved);
        drop(account);
        moved
    }

    pub fn take_wanted(&self) -> usize {
        std::mem::take(&mut self.lock().wanted)
    }

    /// `bytes` is the size the kernel rounded to. The GPU must no longer read the block.
    pub fn give(&self, pool: Pool, bytes: usize, block: B) {
        let mut account = self.lock();
        *account.held(pool) -= bytes;
        account.stats.blocks -= 1;
        *account.kept_bytes(pool) += bytes;
        account.kept.push(Kept { pool, bytes, block });
        account.given += 1;
        drop(account);
        self.freed.notify_all();
    }

    /// For the frame thread, once a frame. Returns kept blocks to the kernel, at most [`RETURNED_A_FRAME`]: first
    /// until each pool has [`KEPT_FLOOR`] free, then those past [`KEPT`].
    pub fn tidy<K: Kernel<Block = B>>(&self, kernel: &K) {
        let mut left = RETURNED_A_FRAME;
        for pool in [Pool::Main, Pool::Cdram] {
            if *self.lock().kept_bytes(pool) > 0 {
                let short = KEPT_FLOOR.saturating_sub(kernel.free(pool));
                left = left.saturating_sub(self.give_back(kernel, pool, short.min(left)));
            }
        }
        let spare = self.lock().take_spare_kept(left);
        self.release(kernel, spare);
    }

    pub fn give_back_all<K: Kernel<Block = B>>(&self, kernel: &K) {
        let kept = std::mem::take(&mut self.lock().kept);
        self.release(kernel, kept);
    }

    fn give_back<K: Kernel<Block = B>>(&self, kernel: &K, pool: Pool, bytes: usize) -> usize {
        let blocks = self.lock().take_kept(pool, bytes);
        let returned = blocks.iter().map(|kept| kept.bytes).sum();
        self.release(kernel, blocks);
        returned
    }

    /// The bytes count as kept until the kernel has them, so no other thread takes them for free too early.
    fn release<K: Kernel<Block = B>>(&self, kernel: &K, blocks: Vec<Kept<B>>) {
        if blocks.is_empty() {
            return;
        }
        for Kept { pool, bytes, block } in blocks {
            kernel.release(block);
            let mut account = self.lock();
            *account.kept_bytes(pool) -= bytes;
            account.stats.returned += 1;
            account.given += 1;
        }
        self.freed.notify_all();
    }

    /// The account is unlocked while the kernel makes a block, because that takes about 16 ms a MiB and the frame
    /// thread uses the account each frame.
    fn make<K: Kernel<Block = B>>(
        &self,
        kernel: &K,
        bytes: usize,
    ) -> Result<(B, Pool), NoRoom<K::Error>> {
        let kept = self.lock().reuse(bytes);
        if let Some(taken) = kept {
            return Ok(taken);
        }
        let mut refusal = None;
        for pool in [Pool::Main, Pool::Cdram] {
            match self.make_in(kernel, pool, pool.block_bytes(bytes)) {
                Ok(block) => return Ok((block, pool)),
                Err(NoRoom(None)) => {}
                Err(refused) => refusal = refused.0,
            }
        }
        Err(NoRoom(refusal))
    }

    /// Kept blocks go back to the kernel first when they take up the room or the addresses the new one needs.
    fn make_in<K: Kernel<Block = B>>(
        &self,
        kernel: &K,
        pool: Pool,
        bytes: usize,
    ) -> Result<B, NoRoom<K::Error>> {
        loop {
            let room = self.lock().reserve(kernel, pool, bytes);
            match room {
                Room::Reserved => {}
                Room::Behind(short) if self.give_back(kernel, pool, short) > 0 => continue,
                Room::Behind(_) | Room::None => return Err(NoRoom(None)),
            }
            let made = kernel.allocate(pool, bytes);
            let mut account = self.lock();
            account.making[pool as usize] -= bytes;
            let error = match made {
                Ok(block) => {
                    // A load refused meanwhile may have counted these bytes twice, so it must try again.
                    account.given += 1;
                    account.count_block();
                    drop(account);
                    self.freed.notify_all();
                    return Ok(block);
                }
                Err(error) => error,
            };
            *account.held(pool) -= bytes;
            drop(account);
            if self.give_back(kernel, pool, bytes) > 0 {
                continue;
            }
            if pool == Pool::Main {
                self.lock().stats.main_refused += 1;
            }
            return Err(NoRoom(Some(error)));
        }
    }

    fn lock(&self) -> MutexGuard<'_, Account<B>> {
        self.account.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl<B> Account<B> {
    fn reserve<K: Kernel>(&mut self, kernel: &K, pool: Pool, bytes: usize) -> Room {
        let kept = *self.kept_bytes(pool);
        if pool == Pool::Main && self.stats.main + bytes > self.budget {
            return Room::None;
        }
        let past_budget = match pool {
            Pool::Main => (self.stats.main + kept + bytes).saturating_sub(self.budget),
            Pool::Cdram => 0,
        };
        let needed = bytes + pool.floor() + self.making[pool as usize];
        let short = needed.saturating_sub(kernel.free(pool)).max(past_budget);
        if short > kept {
            return Room::None;
        }
        if short > 0 {
            return Room::Behind(short);
        }
        *self.held(pool) += bytes;
        self.making[pool as usize] += bytes;
        Room::Reserved
    }

    /// Whether a block is on its way to the kernel. Such a block still counts as kept, but no thread can take it.
    fn returning(&self) -> bool {
        let kept: usize = self.kept.iter().map(|kept| kept.bytes).sum();
        self.stats.main_kept + self.stats.cdram_kept > kept
    }

    /// Never returns a larger block, so what a picture takes stays what the residency counts for it.
    fn reuse(&mut self, bytes: usize) -> Option<(B, Pool)> {
        let at = [Pool::Main, Pool::Cdram].into_iter().find_map(|pool| {
            let bytes = pool.block_bytes(bytes);
            self.kept
                .iter()
                .position(|kept| kept.pool == pool && kept.bytes == bytes)
        })?;
        let Kept { pool, bytes, block } = self.kept.swap_remove(at);
        *self.kept_bytes(pool) -= bytes;
        *self.held(pool) += bytes;
        self.stats.reused += 1;
        self.count_block();
        Some((block, pool))
    }

    fn count_block(&mut self) {
        let stats = &mut self.stats;
        stats.blocks += 1;
        stats.main_peak = stats.main_peak.max(stats.main);
        stats.cdram_peak = stats.cdram_peak.max(stats.cdram);
        stats.blocks_peak = stats.blocks_peak.max(stats.blocks);
    }

    /// The smallest block that is enough, else the largest first, so that the many small blocks used for filtered
    /// copies are kept longest.
    fn take_kept(&mut self, pool: Pool, bytes: usize) -> Vec<Kept<B>> {
        let mut taken = Vec::new();
        let mut left = bytes;
        while left > 0 {
            let ours = || {
                let kept = self.kept.iter().enumerate();
                kept.filter(|(_, kept)| kept.pool == pool)
            };
            let enough = ours()
                .filter(|(_, kept)| kept.bytes >= left)
                .min_by_key(|(_, kept)| kept.bytes);
            let Some((at, _)) = enough.or_else(|| ours().max_by_key(|(_, kept)| kept.bytes)) else {
                break;
            };
            let kept = self.kept.swap_remove(at);
            left = left.saturating_sub(kept.bytes);
            taken.push(kept);
        }
        taken
    }

    /// The largest first, because a picture's block seldom fits another picture, while the small blocks of filtered
    /// copies are often reused.
    fn take_spare_kept(&mut self, bytes: usize) -> Vec<Kept<B>> {
        let mut taken: Vec<Kept<B>> = Vec::new();
        let mut kept_bytes = self.stats.main_kept + self.stats.cdram_kept;
        let mut returned = 0;
        while kept_bytes > KEPT && returned < bytes {
            let blocks = self.kept.iter().enumerate();
            let Some((at, _)) = blocks.max_by_key(|(_, kept)| kept.bytes) else {
                break;
            };
            let block = self.kept.swap_remove(at);
            returned += block.bytes;
            kept_bytes -= block.bytes;
            taken.push(block);
        }
        taken
    }

    const fn held(&mut self, pool: Pool) -> &mut usize {
        match pool {
            Pool::Main => &mut self.stats.main,
            Pool::Cdram => &mut self.stats.cdram,
        }
    }

    const fn kept_bytes(&mut self, pool: Pool) -> &mut usize {
        match pool {
            Pool::Main => &mut self.stats.main_kept,
            Pool::Cdram => &mut self.stats.cdram_kept,
        }
    }
}
