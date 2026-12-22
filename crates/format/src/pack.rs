//! The Vita picture pack: one DZI picture level in one file.
//!
//! Its tiles are `codec::tiles`' bordered tiles, each two levels of swizzled BC1/BC3 blocks or RGBA8 texels, level 1 right after level
//! 0, the pair LZ4-compressed as one block, which the engine reads in one pass. Little-endian
//! throughout; the layout is in `research/picture-pack.md`.

use std::fmt;

pub const MAGIC: [u8; 4] = *b"MPAK";
/// Version 3 adds RGBA8 tiles for the screens' pictures; version 2 held bordered tiles with a box level (row 74),
/// version 1 the DZI's own tiles.
pub const VERSION: u16 = 3;
/// A grid slot whose DZI cell names no file: a fully transparent tile.
pub const EMPTY: u16 = u16::MAX;
const HEADER_LEN: usize = 12;
const RECORD_LEN: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockFormat {
    /// Opaque tiles: 8 bytes per 4x4 block.
    Bc1,
    /// Tiles with any translucent texel: 16 bytes per 4x4 block.
    Bc3,
    /// The source's own texels, 4 bytes each: every picture under `data/screen/`, whose translucent UI art BC3
    /// visibly damages (`research/screens.md`).
    Rgba8,
}

impl BlockFormat {
    #[must_use]
    pub const fn block_bytes(self) -> usize {
        match self {
            Self::Bc1 => 8,
            Self::Bc3 => 16,
            Self::Rgba8 => 4,
        }
    }

    /// Texels per block side: GXM swizzles BC formats by 4x4 block and RGBA8 by texel.
    #[must_use]
    pub const fn block_side(self) -> usize {
        match self {
            Self::Bc1 | Self::Bc3 => 4,
            Self::Rgba8 => 1,
        }
    }

    const fn code(self) -> u8 {
        match self {
            Self::Bc1 => 1,
            Self::Bc3 => 3,
            Self::Rgba8 => 4,
        }
    }
}

/// One stored tile: its size in pixels, its block format and where its LZ4 block sits in the pack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tile {
    pub width: u16,
    pub height: u16,
    pub format: BlockFormat,
    /// From the start of the pack file.
    pub offset: u32,
    pub compressed_len: u32,
}

impl Tile {
    /// Mip levels per tile: the picture and its box level.
    pub const LEVELS: u32 = 2;

    /// The swizzled `level`'s size in blocks: its block grid rounded up to powers of two, as GXM samples it.
    #[must_use]
    pub const fn stored_blocks(&self, level: usize) -> (usize, usize) {
        let side = self.format.block_side();
        (
            ((self.width as usize) >> level)
                .div_ceil(side)
                .next_power_of_two(),
            ((self.height as usize) >> level)
                .div_ceil(side)
                .next_power_of_two(),
        )
    }

    /// The swizzled `level`'s bytes, padding included.
    #[must_use]
    pub const fn level_len(&self, level: usize) -> usize {
        let (columns, rows) = self.stored_blocks(level);
        columns * rows * self.format.block_bytes()
    }

    /// The tile's bytes after LZ4: every level, one after another.
    #[must_use]
    pub const fn texture_len(&self) -> usize {
        let mut len = 0;
        let mut level = 0;
        while level < Self::LEVELS as usize {
            len += self.level_len(level);
            level += 1;
        }
        len
    }
}

/// A pack's header: the level's tile grid and the stored tiles, in the order their LZ4 blocks follow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pack {
    pub cols: u16,
    pub rows: u16,
    /// Row-major, `cols * rows` slots, each a [`Pack::tiles`] index or [`EMPTY`]. A DZI that names one file in two
    /// cells stores it once.
    pub grid: Vec<u16>,
    pub tiles: Vec<Tile>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Truncated,
    NotAPack,
    Version(u16),
    BadFormat(u8),
    /// A grid slot names a tile past the tile table.
    BadSlot(u16),
    /// A tile's LZ4 block runs past the end of the file.
    BadRange(usize),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => write!(f, "pack header truncated"),
            Self::NotAPack => write!(f, "not a picture pack"),
            Self::Version(version) => write!(
                f,
                "pack version {version}, expected {VERSION}: install the game again with this build's vita-install"
            ),
            Self::BadFormat(code) => write!(f, "unknown block format {code}"),
            Self::BadSlot(slot) => write!(f, "grid slot names tile {slot}, past the tile table"),
            Self::BadRange(tile) => write!(f, "tile {tile} runs past the end of the pack"),
        }
    }
}

impl std::error::Error for Error {}

impl Pack {
    /// The header's length in bytes: where the first LZ4 block may start.
    #[must_use]
    pub const fn header_len(cols: u16, rows: u16, tiles: usize) -> usize {
        HEADER_LEN + cols as usize * rows as usize * 2 + tiles * RECORD_LEN
    }

    /// Parses the header of `file`, which holds at least the header; `file_len` is the whole pack's length, so every
    /// tile's block is checked to lie inside it.
    ///
    /// # Errors
    /// When the bytes are not a version-[`VERSION`] pack, or a slot or block range points outside it.
    pub fn parse(file: &[u8], file_len: usize) -> Result<Self, Error> {
        let mut at = 0;
        let mut take = |len: usize| {
            let bytes = file.get(at..at + len).ok_or(Error::Truncated)?;
            at += len;
            Ok(bytes)
        };
        let u16_at = |bytes: &[u8], at: usize| u16::from_le_bytes([bytes[at], bytes[at + 1]]);
        let u32_at = |bytes: &[u8], at: usize| {
            u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
        };

        let header = take(HEADER_LEN)?;
        if header[..4] != MAGIC {
            return Err(Error::NotAPack);
        }
        let version = u16_at(header, 4);
        if version != VERSION {
            return Err(Error::Version(version));
        }
        let (cols, rows, count) = (u16_at(header, 6), u16_at(header, 8), u16_at(header, 10));
        let slots = take(usize::from(cols) * usize::from(rows) * 2)?;
        let grid: Vec<u16> = slots
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&slot| u16::from_le_bytes(slot))
            .collect();
        if let Some(&slot) = grid.iter().find(|&&slot| slot != EMPTY && slot >= count) {
            return Err(Error::BadSlot(slot));
        }
        let mut tiles = Vec::with_capacity(usize::from(count));
        for n in 0..usize::from(count) {
            let record = take(RECORD_LEN)?;
            let format = match record[4] {
                1 => BlockFormat::Bc1,
                3 => BlockFormat::Bc3,
                4 => BlockFormat::Rgba8,
                code => return Err(Error::BadFormat(code)),
            };
            let tile = Tile {
                width: u16_at(record, 0),
                height: u16_at(record, 2),
                format,
                offset: u32_at(record, 8),
                compressed_len: u32_at(record, 12),
            };
            let end = tile.offset as usize + tile.compressed_len as usize;
            if end > file_len {
                return Err(Error::BadRange(n));
            }
            tiles.push(tile);
        }
        Ok(Self {
            cols,
            rows,
            grid,
            tiles,
        })
    }

    /// The header bytes; the caller appends each tile's LZ4 block at its `offset`.
    ///
    /// # Panics
    /// When the tile table does not fit a `u16` count, which a DZI level never reaches.
    #[must_use]
    pub fn header(&self) -> Vec<u8> {
        let count = u16::try_from(self.tiles.len()).expect("over 65,535 tiles in one level");
        let mut bytes =
            Vec::with_capacity(Self::header_len(self.cols, self.rows, self.tiles.len()));
        bytes.extend(MAGIC);
        for field in [VERSION, self.cols, self.rows, count] {
            bytes.extend(field.to_le_bytes());
        }
        for slot in &self.grid {
            bytes.extend(slot.to_le_bytes());
        }
        for tile in &self.tiles {
            bytes.extend(tile.width.to_le_bytes());
            bytes.extend(tile.height.to_le_bytes());
            bytes.extend([tile.format.code(), 0, 0, 0]);
            bytes.extend(tile.offset.to_le_bytes());
            bytes.extend(tile.compressed_len.to_le_bytes());
            let texture_len = u32::try_from(tile.texture_len()).expect("tile over 4 GiB");
            bytes.extend(texture_len.to_le_bytes());
        }
        bytes
    }
}

#[cfg(test)]
mod tests {
    use super::{BlockFormat, EMPTY, Error, Pack, Tile};

    fn sample() -> Pack {
        let header_len = Pack::header_len(3, 1, 2);
        let tile = |format, offset: usize, compressed_len| Tile {
            width: 256,
            height: 176,
            format,
            offset: u32::try_from(offset).unwrap(),
            compressed_len,
        };
        Pack {
            cols: 3,
            rows: 1,
            grid: vec![0, EMPTY, 1],
            tiles: vec![
                tile(BlockFormat::Bc1, header_len, 10),
                tile(BlockFormat::Bc3, header_len + 10, 7),
            ],
        }
    }

    #[test]
    fn header_round_trips() {
        let pack = sample();
        let header = pack.header();
        assert_eq!(header.len(), Pack::header_len(3, 1, 2));
        assert_eq!(Pack::parse(&header, header.len() + 17), Ok(pack));
    }

    #[test]
    fn stored_size_pads_to_powers_of_two() {
        let tile = sample().tiles[1];
        assert_eq!(tile.stored_blocks(0), (64, 64));
        assert_eq!(tile.stored_blocks(1), (32, 32));
        assert_eq!(tile.texture_len(), (64 * 64 + 32 * 32) * 16);
        let exact = Tile {
            format: BlockFormat::Rgba8,
            ..tile
        };
        assert_eq!(exact.stored_blocks(0), (256, 256));
        assert_eq!(exact.texture_len(), (256 * 256 + 128 * 128) * 4);
    }

    #[test]
    fn rejects_blocks_past_the_end_and_foreign_versions() {
        let header = sample().header();
        assert_eq!(
            Pack::parse(&header, header.len() + 16),
            Err(Error::BadRange(1))
        );
        let mut old = header;
        old[4] = 2;
        assert_eq!(Pack::parse(&old, usize::MAX), Err(Error::Version(2)));
        assert!(Error::Version(2).to_string().contains("vita-install"));
    }
}
