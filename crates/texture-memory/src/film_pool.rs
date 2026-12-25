//! The memory films play from: physically contiguous blocks taken at boot and shared out here.
//!
//! The Vita's decoder runs from physically contiguous main memory alone. Its addresses are the pictures' too, which
//! could leave a film no range if the kernel were asked at each film. Each block is one of the kernel's own: given a
//! part of a larger one, the decoder ends the film without a frame.

use std::sync::{Mutex, MutexGuard, PoisonError};

const MIB: usize = 1 << 20;

const FILM: [usize; 3] = [4 * MIB, MIB, 15 * MIB];

pub const FILM_BLOCKS: [usize; 4] = [4 * MIB, 4 * MIB, MIB, 15 * MIB];

#[derive(Clone, Copy)]
struct Taken {
    film: u32,
    shown: bool,
}

type Blocks = [Option<Taken>; FILM_BLOCKS.len()];

#[derive(Default)]
pub struct FilmPool {
    blocks: Mutex<Blocks>,
}

impl FilmPool {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            blocks: Mutex::new([None; FILM_BLOCKS.len()]),
        }
    }

    #[must_use]
    pub fn has_room(&self) -> bool {
        let mut blocks = *self.lock();
        FILM.iter()
            .all(|&size| place(&mut blocks, 0, size).is_some())
    }

    #[must_use]
    pub fn free_bytes(&self) -> usize {
        let blocks = *self.lock();
        let free = FILM_BLOCKS.iter().zip(blocks);
        free.filter(|(_, taken)| taken.is_none())
            .map(|(size, _)| size)
            .sum()
    }

    #[must_use]
    pub fn take(&self, film: u32, size: usize) -> Option<usize> {
        place(&mut self.lock(), film, size)
    }

    /// The block stays until [`FilmPool::forget`].
    pub fn show(&self, block: usize) {
        let mut blocks = self.lock();
        if let Some(taken) = &mut blocks[block] {
            taken.shown = true;
        }
    }

    pub fn give(&self, block: usize) {
        self.lock()[block].take_if(|taken| !taken.shown);
    }

    pub fn close(&self, film: u32) {
        for block in self.lock().iter_mut() {
            block.take_if(|taken| taken.film == film && !taken.shown);
        }
    }

    pub fn forget(&self, film: u32) {
        for block in self.lock().iter_mut() {
            block.take_if(|taken| taken.film == film);
        }
    }

    fn lock(&self) -> MutexGuard<'_, Blocks> {
        self.blocks.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn place(blocks: &mut Blocks, film: u32, size: usize) -> Option<usize> {
    let block = (0..FILM_BLOCKS.len())
        .filter(|&block| blocks[block].is_none() && FILM_BLOCKS[block] >= size)
        .min_by_key(|&block| FILM_BLOCKS[block])?;
    blocks[block] = Some(Taken { film, shown: false });
    Some(block)
}
