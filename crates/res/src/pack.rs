//! Reads a picture pack in one pass: each tile is LZ4-inflated as soon as its whole block has arrived.
//!
//! A tile inflates into a cached buffer and is then copied, because texture memory is uncached on the Vita and LZ4
//! reads back what it wrote.

use format::pack::{Pack, Tile};

use crate::Storage;
use format::libp::Entry;

/// GXM wants 16-byte aligned texels.
const TEXTURE_ALIGN: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placed {
    pub offset: usize,
    pub tile: Tile,
}

pub struct PackLoad {
    waiting: Vec<u8>,
    waiting_from: usize,
    len: usize,
    pack: Option<Pack>,
    placed: Vec<Placed>,
    memory_used: usize,
    tile: Vec<u8>,
}

impl PackLoad {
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

    pub fn push(&mut self, chunk: &[u8], memory: &mut [u8]) -> Result<usize, String> {
        self.inflate(chunk, memory, true)
    }

    /// As [`PackLoad::push`], but each tile inflates in place in `memory`, which is slow on uncached memory. Only the
    /// art benchmark calls it, to measure the difference.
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

    #[must_use]
    pub fn placed(&self) -> &[Placed] {
        &self.placed
    }
}

/// Files read as they are, with no cipher: `Entry::archive` names the file, as [`Storage`] numbers them, and
/// `Entry::offset` is 0.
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
