//! Which of the Vita's memories a texture's block comes from, and what happens when none has room.
//!
//! Main memory comes first, up to a budget; then video memory (CDRAM), which the GPU reads as well. Each keeps a floor
//! free for films, the thumbnail and the system. With neither, a load asks for room and waits: the frame thread evicts
//! the pictures longest undrawn, and the load tries again as their blocks go.
//!
//! The uncached main-memory blocks share 256 MiB of addresses, films' frames among them, and a block starts on a
//! multiple of the largest power of two in its size, up to 1 MiB. So the kernel can refuse one with physical memory
//! free (0x80024804, no address range): the reason the policy tries CDRAM on a refusal, not only past the budget.

mod film_pool;
mod id_table;

use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

pub use film_pool::{FILM_BLOCKS, FilmPool};
pub use id_table::IdTable;

/// Main memory a texture never takes: films' heaps, thread stacks and the system's libraries need it.
pub const MAIN_FLOOR: usize = 32 << 20;
/// CDRAM a texture never takes: the thumbnail's surfaces and the system's. Films have their own pool ([`FilmPool`]).
pub const CDRAM_FLOOR: usize = 12 << 20;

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
}

/// Why no block was made: the kernel's last refusal, or `None` when the budget and the floors left nothing to ask for.
#[derive(Debug, PartialEq, Eq)]
pub struct NoRoom<E>(pub Option<E>);

/// What the textures hold, in the kernel's bytes, and the run's peaks and refusals.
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
}

struct Account {
    budget: usize,
    stats: Stats,
    /// The bytes of the blocks the kernel is making now, by pool: its free count may not show them yet.
    making: [usize; 2],
    /// The bytes waiting loads asked the frame thread to evict, until [`TextureMemory::take_wanted`].
    wanted: usize,
    /// Counts the blocks given back and those made, so a waiting load tries again only after one.
    given: u64,
}

/// The account of every texture block, shared by the threads that make and free them.
pub struct TextureMemory {
    account: Mutex<Account>,
    freed: Condvar,
}

impl TextureMemory {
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
                },
                making: [0; 2],
                wanted: 0,
                given: 0,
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
    pub fn take<K: Kernel>(
        &self,
        kernel: &K,
        bytes: usize,
    ) -> Result<(K::Block, Pool), NoRoom<K::Error>> {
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
    pub fn take_spare<K: Kernel>(
        &self,
        kernel: &K,
        bytes: usize,
    ) -> Result<(K::Block, Pool), NoRoom<K::Error>> {
        self.make(kernel, bytes)
    }

    /// As [`TextureMemory::take`], waiting up to `patience` for the frame thread to evict pictures. Never call it on
    /// the frame thread.
    ///
    /// # Errors
    /// [`NoRoom`] when no block could be made in that time.
    pub fn take_waiting<K: Kernel>(
        &self,
        kernel: &K,
        bytes: usize,
        patience: Duration,
    ) -> Result<(K::Block, Pool), NoRoom<K::Error>> {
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
        account.wanted = account.wanted.max(Pool::Main.block_bytes(bytes));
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

    /// Gives a freed block of `bytes`, as the kernel counted them, back to the account.
    pub fn give(&self, pool: Pool, bytes: usize) {
        let mut account = self.lock();
        *account.held(pool) -= bytes;
        account.stats.blocks -= 1;
        account.given += 1;
        drop(account);
        self.freed.notify_all();
    }

    /// Makes a block with the account unlocked: the kernel takes about 17 ms a MiB (session 4: 12 MB held the frame
    /// thread, which asks the account each frame, for 11 vblanks).
    fn make<K: Kernel>(
        &self,
        kernel: &K,
        bytes: usize,
    ) -> Result<(K::Block, Pool), NoRoom<K::Error>> {
        let mut refusal = None;
        for pool in [Pool::Main, Pool::Cdram] {
            let bytes = pool.block_bytes(bytes);
            if !self.lock().reserve(kernel, pool, bytes) {
                continue;
            }
            let made = kernel.allocate(pool, bytes);
            let mut account = self.lock();
            account.making[pool as usize] -= bytes;
            match made {
                Ok(block) => {
                    // A load refused meanwhile may have counted these bytes twice: it tries again.
                    account.given += 1;
                    let stats = &mut account.stats;
                    stats.blocks += 1;
                    stats.main_peak = stats.main_peak.max(stats.main);
                    stats.cdram_peak = stats.cdram_peak.max(stats.cdram);
                    stats.blocks_peak = stats.blocks_peak.max(stats.blocks);
                    drop(account);
                    self.freed.notify_all();
                    return Ok((block, pool));
                }
                Err(error) => {
                    *account.held(pool) -= bytes;
                    if pool == Pool::Main {
                        account.stats.main_refused += 1;
                    }
                    drop(account);
                    refusal = Some(error);
                }
            }
        }
        Err(NoRoom(refusal))
    }

    fn lock(&self) -> MutexGuard<'_, Account> {
        self.account.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Account {
    /// Counts a block of `bytes` in `pool` as made, when the budget, the floor and the blocks being made leave it room.
    fn reserve<K: Kernel>(&mut self, kernel: &K, pool: Pool, bytes: usize) -> bool {
        if pool == Pool::Main && self.stats.main + bytes > self.budget {
            return false;
        }
        if kernel.free(pool) < bytes + pool.floor() + self.making[pool as usize] {
            return false;
        }
        *self.held(pool) += bytes;
        self.making[pool as usize] += bytes;
        true
    }

    const fn held(&mut self, pool: Pool) -> &mut usize {
        match pool {
            Pool::Main => &mut self.stats.main,
            Pool::Cdram => &mut self.stats.cdram,
        }
    }
}
