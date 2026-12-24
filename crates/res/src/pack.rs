//! Reading a picture pack (`format::pack`) in one pass: the bytes arrive in order, chunk by chunk, and each tile is
//! LZ4-inflated as soon as its whole block has arrived.
//!
//! A tile inflates into a cached buffer first, then is copied into texture memory in one sequential pass. Texture
//! memory is uncached on the Vita, and LZ4's match copies read back what they wrote: inflating there in place read
//! uncached memory once per match, 170-183 ms for a 70-tile pack on the hardware (session run 2). Mapping texture
//! memory cached instead would need a data-cache clean before the GPU reads it, and the Vita exports that clean to
//! kernel code only (`ksceKernelDcacheCleanRange`).

use format::pack::{Pack, Tile};

use crate::Storage;
use format::libp::Entry;

/// Where each tile's texture starts in texture memory: GXM wants 16-byte aligned texels.
const TEXTURE_ALIGN: usize = 16;

/// One tile inflated into texture memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placed {
    pub offset: usize,
    pub tile: Tile,
}

/// A pack being read: feed it the file's bytes in order with [`PackLoad::push`].
pub struct PackLoad {
    /// The bytes that have arrived and that no tile has used yet: a whole pack is up to 2.2 MiB, and the Vita's heap is
    /// small.
    waiting: Vec<u8>,
    /// Where in the file `waiting` starts.
    waiting_from: usize,
    len: usize,
    pack: Option<Pack>,
    placed: Vec<Placed>,
    memory_used: usize,
    /// The cached buffer each tile inflates into before its copy to texture memory, as long as the largest tile.
    tile: Vec<u8>,
}

impl PackLoad {
    /// A load of a pack file `len` bytes long.
    #[must_use]
    pub const fn new(len: usize) -> Self {
        Self {
            waiting: Vec::new(),
            waiting_from: 0,
            len,
            pack: None,
            placed: Vec::new(),
            memory_used: 0,
            tile: Vec::new(),
        }
    }

    /// Appends the file's next bytes, then inflates every tile whose LZ4 block is now whole into `memory`, after the
    /// tiles already placed. Returns how many tiles this chunk completed.
    ///
    /// # Errors
    /// When the bytes run past the file's length, the header is malformed, a tile does not fit `memory` or its
    /// block does not inflate to its texture's length.
    pub fn push(&mut self, chunk: &[u8], memory: &mut [u8]) -> Result<usize, String> {
        self.inflate(chunk, memory, true)
    }

    /// As [`PackLoad::push`], but each tile inflates in place in `memory`: the old product path, slow on uncached
    /// memory, kept so the art benchmark can measure it against the staged one.
    ///
    /// # Errors
    /// As [`PackLoad::push`].
    pub fn push_in_place(&mut self, chunk: &[u8], memory: &mut [u8]) -> Result<usize, String> {
        self.inflate(chunk, memory, false)
    }

    fn inflate(&mut self, chunk: &[u8], memory: &mut [u8], staged: bool) -> Result<usize, String> {
        let arrived = self.waiting_from + self.waiting.len() + chunk.len();
        if arrived > self.len {
            return Err("pack bytes past the file's length".to_owned());
        }
        self.waiting.extend_from_slice(chunk);
        if self.pack.is_none() {
            match Pack::parse(&self.waiting, self.len) {
                Ok(pack) => self.pack = Some(pack),
                Err(format::pack::Error::Truncated) if arrived < self.len => return Ok(0),
                Err(error) => return Err(error.to_string()),
            }
        }
        let Some(pack) = &self.pack else {
            return Ok(0);
        };
        let before = self.placed.len();
        for &tile in &pack.tiles[before..] {
            let start = (tile.offset as usize)
                .checked_sub(self.waiting_from)
                .ok_or("the pack's tiles are out of order")?;
            let Some(block) = self
                .waiting
                .get(start..start + tile.compressed_len as usize)
            else {
                break;
            };
            let offset = self.memory_used.next_multiple_of(TEXTURE_ALIGN);
            let texture = memory
                .get_mut(offset..offset + tile.texture_len())
                .ok_or("texture memory full")?;
            let target = if staged {
                if self.tile.len() < texture.len() {
                    self.tile.resize(texture.len(), 0);
                }
                &mut self.tile[..texture.len()]
            } else {
                &mut *texture
            };
            let inflated = lz4_flex::block::decompress_into(block, target)
                .map_err(|error| format!("tile {}: {error}", self.placed.len()))?;
            if inflated != texture.len() {
                return Err(format!(
                    "tile {} inflated to {inflated} of {} bytes",
                    self.placed.len(),
                    texture.len()
                ));
            }
            if staged {
                texture.copy_from_slice(&self.tile[..inflated]);
            }
            self.memory_used = offset + inflated;
            self.placed.push(Placed { offset, tile });
        }
        let used = pack
            .tiles
            .get(self.placed.len())
            .map_or(arrived, |next| next.offset as usize)
            .clamp(self.waiting_from, arrived);
        self.waiting.drain(..used - self.waiting_from);
        self.waiting_from = used;
        Ok(self.placed.len() - before)
    }

    /// Every tile is in texture memory.
    #[must_use]
    pub fn done(&self) -> bool {
        self.pack
            .as_ref()
            .is_some_and(|pack| pack.tiles.len() == self.placed.len())
    }

    #[must_use]
    pub const fn pack(&self) -> Option<&Pack> {
        self.pack.as_ref()
    }

    /// The tiles inflated so far, in the pack's tile order.
    #[must_use]
    pub fn placed(&self) -> &[Placed] {
        &self.placed
    }
}

/// Install-folder files read as they are, with no cipher: `Entry::archive` names the file, as [`Storage`] numbers
/// them, and `Entry::offset` is 0.
pub struct Plain<S>(pub S);

impl<S: Storage> crate::Source for Plain<S> {
    fn read(&self, entry: Entry, start: u64, len: usize) -> Result<Vec<u8>, String> {
        let left = u64::from(entry.size).saturating_sub(start);
        let len = len.min(usize::try_from(left).unwrap_or(usize::MAX));
        let mut bytes = vec![0; len];
        self.0
            .read_at(entry.archive, entry.offset + start, &mut bytes)?;
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use format::pack::{BlockFormat, EMPTY};

    use super::*;

    /// A two-tile pack of two levels each: a 4x4 BC1 tile (one block per level, 16 bytes) and an 8x4 BC3 tile (two
    /// blocks, then one: 48 bytes).
    fn sample() -> (Vec<u8>, Vec<Vec<u8>>) {
        let textures = vec![(1..=16).collect::<Vec<u8>>(), vec![7; 48]];
        let blocks: Vec<Vec<u8>> = textures
            .iter()
            .map(|texture| lz4_flex::block::compress(texture))
            .collect();
        let mut offset = Pack::header_len(2, 2, 2);
        let mut tiles = Vec::new();
        for ((width, format), block) in [(4, BlockFormat::Bc1), (8, BlockFormat::Bc3)]
            .into_iter()
            .zip(&blocks)
        {
            tiles.push(Tile {
                width,
                height: 4,
                format,
                offset: u32::try_from(offset).unwrap(),
                compressed_len: u32::try_from(block.len()).unwrap(),
            });
            offset += block.len();
        }
        let pack = Pack {
            cols: 2,
            rows: 2,
            grid: vec![0, 1, EMPTY, 0],
            tiles,
        };
        let mut file = pack.header();
        file.extend(blocks.concat());
        (file, textures)
    }

    type Push = fn(&mut PackLoad, &[u8], &mut [u8]) -> Result<usize, String>;

    #[test]
    fn tiles_inflate_as_their_blocks_arrive_whatever_the_chunk_size() {
        let (file, textures) = sample();
        let ways: [Push; 2] = [PackLoad::push, PackLoad::push_in_place];
        for (push, chunk) in ways
            .into_iter()
            .flat_map(|push| [1, 7, 64, file.len()].map(|chunk| (push, chunk)))
        {
            let mut memory = vec![0; 256];
            let mut load = PackLoad::new(file.len());
            let mut completed = 0;
            for bytes in file.chunks(chunk) {
                completed += push(&mut load, bytes, &mut memory).unwrap();
            }
            assert!(load.done());
            assert_eq!(completed, 2);
            let placed = load.placed();
            assert_eq!((placed[0].offset, placed[1].offset), (0, 16));
            assert_eq!(&memory[..16], textures[0].as_slice());
            assert_eq!(&memory[16..64], textures[1].as_slice());
            assert_eq!(load.pack().unwrap().grid, [0, 1, EMPTY, 0]);
        }
    }

    #[test]
    fn a_load_keeps_only_the_bytes_no_tile_has_used() {
        let (file, _) = sample();
        let second = Pack::header_len(2, 2, 2)
            + lz4_flex::block::compress(&(1..=16).collect::<Vec<u8>>()).len();
        let mut memory = vec![0; 256];
        let mut load = PackLoad::new(file.len());
        load.push(&file[..=second], &mut memory).unwrap();
        assert_eq!(load.waiting, file[second..=second]);
        load.push(&file[second + 1..], &mut memory).unwrap();
        assert!(load.done());
        assert_eq!(load.waiting, []);
    }

    #[test]
    fn a_tile_past_texture_memory_is_an_error() {
        let (file, _) = sample();
        let mut memory = vec![0; 20];
        let mut load = PackLoad::new(file.len());
        assert_eq!(
            load.push(&file, &mut memory),
            Err("texture memory full".to_owned())
        );
    }
}
