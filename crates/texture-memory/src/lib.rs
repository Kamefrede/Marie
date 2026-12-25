//! Which of the Vita's memories a texture's block comes from, and what happens when none has room.
//!
//! Main memory comes first, up to a budget; then video memory (CDRAM), which the GPU reads as well. Each keeps a floor
//! free for films, the thumbnail and the system. With neither, a load asks for room and waits: the frame thread evicts
//! the pictures longest undrawn, and the load tries again as their blocks go.
//!
//! The uncached main-memory blocks share 256 MiB of addresses, films' frames among them, and a block starts on a
//! multiple of the largest power of two in its size, up to 1 MiB. So the kernel can refuse one with physical memory
//! free (0x80024804, no address range): the reason the policy tries CDRAM on a refusal, not only past the budget.
//!
//! A new block costs some 16 ms a MiB (the kernel's allocation and GXM's map; session 4) and a freed one 0.5 to 0.7. So
//! a block a texture gives up is kept, still mapped, for the next texture of its size. Kept blocks count against the
//! budget and the floors like the textures' own, and go back to the kernel before a load is refused room.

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
/// CDRAM a texture never takes: the thumbnail's surfaces and the system's. Films have their own pool ([`FilmPool`]).
pub const CDRAM_FLOOR: usize = 12 << 20;
/// The kept blocks' bytes that stay kept: three pages' filtered copies (3 to 15 MB a page, session 4). More goes back to
/// the kernel, [`RETURNED_A_FRAME`] a frame.
pub const KEPT: usize = 32 << 20;
/// What kept blocks leave free of either pool: more than a texture must of CDRAM.
pub const KEPT_FLOOR: usize = 32 << 20;
/// Some 2 to 3 ms of the frame that returns them.
pub const RETURNED_A_FRAME: usize = 4 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pool {
    Main,
    Cdram,
}

impl Pool {
    /// The bytes the kernel takes for a block of `bytes`: whole 4 KiB pages of main memory, whole 256 KiB of CDRAM.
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

/// The system calls the policy rests on.
pub trait Kernel {
    type Block;
    type Error;

    /// The free bytes of `pool`.
    fn free(&self, pool: Pool) -> usize;

    /// A block of `bytes`, a size [`Pool::block_bytes`] returned.
    ///
    /// # Errors
    /// The kernel's refusal.
    fn allocate(&self, pool: Pool, bytes: usize) -> Result<Self::Block, Self::Error>;

    /// Gives `block` back to the system.
    fn release(&self, block: Self::Block);
}

/// Why no block was made: the kernel's last refusal, or `None` when the budget and the floors left nothing to ask for.
#[derive(Debug, PartialEq, Eq)]
pub struct NoRoom<E>(pub Option<E>);

/// What the textures hold, in the kernel's bytes, and the run's peaks and refusals. A kept block is no texture's: it is
/// in `main_kept` or `cdram_kept`, and in none of the other counts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub main: usize,
    pub cdram: usize,
    pub blocks: usize,
    pub main_peak: usize,
    pub cdram_peak: usize,
    pub blocks_peak: usize,
    /// Main-memory blocks the kernel refused within the budget and the floor.
    pub main_refused: usize,
    /// Times a load waited for evictions.
    pub waits: usize,
    /// Textures that got no memory at all.
    pub failed: usize,
    pub main_kept: usize,
    pub cdram_kept: usize,
    /// Textures that took a kept block, with no kernel call.
    pub reused: usize,
    /// Kept blocks given back to the kernel.
    pub returned: usize,
}

struct Kept<B> {
    pool: Pool,
    bytes: usize,
    block: B,
}

/// Whether a block can be asked of the kernel.
enum Room {
    /// Its bytes are counted.
    Reserved,
    /// It fits once this many kept bytes go back.
    Behind(usize),
    None,
}

struct Account<B> {
    budget: usize,
    stats: Stats,
    /// The bytes of the blocks the kernel is making now, by pool: its free count may not show them yet.
    making: [usize; 2],
    /// The bytes waiting loads asked the frame thread to evict, until [`TextureMemory::take_wanted`].
    wanted: usize,
    /// Counts the blocks given back and those made, so a waiting load tries again only after one.
    given: u64,
    /// No thread or GPU uses these.
    kept: Vec<Kept<B>>,
}

/// The account of every texture block, shared by the threads that make and free them.
pub struct TextureMemory<B> {
    account: Mutex<Account<B>>,
    freed: Condvar,
}

impl<B> TextureMemory<B> {
    /// `budget`: the most main memory textures take, never passed.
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

    /// A block of at least `bytes` and its pool, without waiting. A refusal asks the frame thread for room, so the
    /// caller's next try can succeed.
    ///
    /// # Errors
    /// [`NoRoom`] when neither pool gives a block.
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

    /// As [`TextureMemory::take`], for a copy the picture can do without: a refusal evicts nothing and is no failure.
    ///
    /// # Errors
    /// [`NoRoom`] when neither pool gives a block.
    pub fn take_spare<K: Kernel<Block = B>>(
        &self,
        kernel: &K,
        bytes: usize,
    ) -> Result<(B, Pool), NoRoom<K::Error>> {
        self.make(kernel, bytes)
    }

    /// As [`TextureMemory::take`], waiting up to `patience` for the frame thread to evict pictures. Never call it on
    /// the frame thread.
    ///
    /// # Errors
    /// [`NoRoom`] when no block could be made in that time.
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

    /// Asks the frame thread for `bytes` and waits up to `left` until a block came or went since `given`: whether one did.
    fn wait_for_room(&self, bytes: usize, given: u64, first: bool, left: Duration) -> bool {
        let mut account = self.lock();
        account.stats.waits += usize::from(first);
        // A block that came back since the refusal, or is on its way to the kernel, is tried first: asking all the same
        // would evict one picture too many.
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

    /// The bytes loads want evicted since the last call.
    pub fn take_wanted(&self) -> usize {
        std::mem::take(&mut self.lock().wanted)
    }

    /// Keeps the block of `bytes`, as the kernel counted them, that a texture gave up. The GPU no longer reads it.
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

    /// Returns to the kernel what a pool lacks to [`KEPT_FLOOR`], then what is kept past [`KEPT`]: [`RETURNED_A_FRAME`] in
    /// all. A texture or another part's block that cannot wait gives back what it needs itself. For the frame thread,
    /// once a frame.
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

    /// Returns every kept block to the kernel.
    pub fn give_back_all<K: Kernel<Block = B>>(&self, kernel: &K) {
        let kept = std::mem::take(&mut self.lock().kept);
        self.release(kernel, kept);
    }

    /// Returns kept blocks of `pool` until `bytes` went back: the bytes that did.
    fn give_back<K: Kernel<Block = B>>(&self, kernel: &K, pool: Pool, bytes: usize) -> usize {
        let blocks = self.lock().take_kept(pool, bytes);
        let returned = blocks.iter().map(|kept| kept.bytes).sum();
        self.release(kernel, blocks);
        returned
    }

    /// The bytes count as kept until the kernel has them, so no other thread takes them for free before.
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

    /// A kept block, or a new one, made with the account unlocked: the kernel takes about 17 ms a MiB (session 4: 12 MB
    /// held the frame thread, which asks the account each frame, for 11 vblanks).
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

    /// A new block of `pool`. Kept ones go back first where they take its room, or its addresses.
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
                    // A load refused meanwhile may have counted these bytes twice: it tries again.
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
    /// Counts a block of `bytes` in `pool` as made, when the budget, the floor and the blocks being made leave it room.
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

    /// Whether a kept block is on its way to the kernel: counted still, and in no thread's reach.
    fn returning(&self) -> bool {
        let kept: usize = self.kept.iter().map(|kept| kept.bytes).sum();
        self.stats.main_kept + self.stats.cdram_kept > kept
    }

    /// The kept block of the size the kernel would make for `bytes`, now a texture's: no larger one, so what a picture
    /// takes stays what the pictures' own budget counts.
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

    /// Kept blocks of `pool` that hold `bytes` together, or all of them: the smallest one that is enough, else the
    /// largest first, so the many small blocks the frame thread's bakes take stay longest.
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

    /// The kept blocks this frame returns: the largest first, until `bytes` are reached. A picture's block seldom
    /// fits another; the bakes' small ones do.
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
