//! The memory films play from: one physically contiguous block taken at boot and shared out here.
//!
//! The Vita's decoder runs from physically contiguous main memory alone, and those addresses are the pictures' too: with
//! the kernel asked at each film, a story's pictures left no 15 MiB of addresses though the pool itself was free. A
//! closed film keeps only the block its last frame shows from, so the next one fits beside it.

use std::sync::{Mutex, MutexGuard, PoisonError};

const MIB: usize = 1 << 20;

/// What a film takes on the Vita: its five output frames, the sound's decoder and the picture's.
const FILM: [usize; 3] = [4 * MIB, MIB, 15 * MIB];

/// The pool: a film, and the frames the one before it still shows.
pub const FILM_POOL: usize = 24 * MIB;

/// Blocks this large lie at the pool's end, the others at its start: a kept frame block then never splits their room.
const LARGE: usize = 8 * MIB;

#[derive(Clone)]
struct Block {
    offset: usize,
    size: usize,
    film: u32,
    /// The GPU draws a frame in it.
    shown: bool,
}

#[derive(Default)]
pub struct FilmPool {
    blocks: Mutex<Vec<Block>>,
}

impl FilmPool {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            blocks: Mutex::new(Vec::new()),
        }
    }

    /// Whether a whole film fits beside what the closed ones still show.
    #[must_use]
    pub fn has_room(&self) -> bool {
        let mut blocks = self.lock().clone();
        FILM.iter()
            .all(|&size| place(&mut blocks, 0, size).is_some())
    }

    #[must_use]
    pub fn free_bytes(&self) -> usize {
        FILM_POOL - self.lock().iter().map(|block| block.size).sum::<usize>()
    }

    /// The offset of a block of `size` bytes for `film`, on a whole MiB.
    #[must_use]
    pub fn take(&self, film: u32, size: usize) -> Option<usize> {
        place(&mut self.lock(), film, size)
    }

    /// The GPU draws the frame at `offset`: its block stays until [`FilmPool::forget`].
    pub fn show(&self, offset: usize) {
        for block in self.lock().iter_mut() {
            block.shown |= (block.offset..block.offset + block.size).contains(&offset);
        }
    }

    /// The player freed the block at `offset`.
    pub fn give(&self, offset: usize) {
        self.lock()
            .retain(|block| block.shown || block.offset != offset);
    }

    /// The player of `film` is closed: what no frame shows from is free, blocks the player never gave back included.
    pub fn close(&self, film: u32) {
        self.lock()
            .retain(|block| block.shown || block.film != film);
    }

    /// Nothing draws `film` any more.
    pub fn forget(&self, film: u32) {
        self.lock().retain(|block| block.film != film);
    }

    fn lock(&self) -> MutexGuard<'_, Vec<Block>> {
        self.blocks.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Puts a block of `size` in the first gap that holds it, from the pool's end for a [`LARGE`] one.
fn place(blocks: &mut Vec<Block>, film: u32, size: usize) -> Option<usize> {
    let size = size.next_multiple_of(MIB);
    let fits = |offset: &usize| {
        blocks
            .iter()
            .all(|block| offset + size <= block.offset || block.offset + block.size <= *offset)
    };
    let last = FILM_POOL.checked_sub(size)? / MIB;
    let mut offsets = (0..=last).map(|at| at * MIB);
    let offset = if size >= LARGE {
        offsets.rfind(fits)
    } else {
        offsets.find(fits)
    }?;
    blocks.push(Block {
        offset,
        size,
        film,
        shown: false,
    });
    Some(offset)
}
