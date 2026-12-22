//! The `mips` step's test picture, for the GPU cost of the PC's picture softening under each design (row 74).
//!
//! A generated 1600x1200 picture, cut as the re-cut packs would be: 256-texel BC1 tiles of 252
//! content texels and a 2-texel border, each tile followed by its 128-texel box level. Drawn at 960/1600, LOD
//! log2(1600 / 960), the Vita's minification of a full-width picture.
//!
//! Colours are constant over 8x8 texel cells of a tile, each exactly a 565 colour, so BC1 holds both levels without
//! loss and the box level is the level-0 cell's colour: the frame depends on the filtering alone.

pub const WIDTH: u32 = 1600;
pub const HEIGHT: u32 = 1200;
pub const TILE: u32 = 256;
const CONTENT: u32 = 252;
const BORDER: u32 = 2;
const CELL: usize = 8;
const BLOCK_BYTES: usize = 8;
const LEVEL0_BYTES: usize = (TILE as usize / 4).pow(2) * BLOCK_BYTES;
const LEVEL1_BYTES: usize = (TILE as usize / 8).pow(2) * BLOCK_BYTES;
/// One tile's texture: level 0, then level 1 right after it, where GXM looks for it.
pub const TILE_BYTES: usize = LEVEL0_BYTES + LEVEL1_BYTES;
const COLUMNS: u32 = WIDTH.div_ceil(CONTENT);
const ROWS: u32 = HEIGHT.div_ceil(CONTENT);
pub const TILES: usize = (COLUMNS * ROWS) as usize;
const SCALE: f32 = 960.0 / 1600.0;

/// How the picture is filtered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variant {
    /// Today: level 0 only, bilinear.
    Bilinear,
    /// Design B: the stored box level, trilinear in the sampler.
    Trilinear,
    /// Design C: level 0 only, level 1 made in the shader from four bilinear taps.
    Taps,
    /// Design B's sampler state over a red level 0 and a green level 1: the frame's green is the weight the
    /// hardware gives level 1.
    Levels,
}

impl Variant {
    /// # Errors
    /// For a name other than `bilinear`, `trilinear`, `taps` or `levels`.
    pub fn parse(name: &str) -> Result<Self, String> {
        match name {
            "bilinear" => Ok(Self::Bilinear),
            "trilinear" => Ok(Self::Trilinear),
            "taps" => Ok(Self::Taps),
            "levels" => Ok(Self::Levels),
            _ => Err(format!("unknown mips variant {name}")),
        }
    }

    /// The mip levels the sampler reads.
    #[must_use]
    pub const fn levels(self) -> u32 {
        match self {
            Self::Bilinear | Self::Taps => 1,
            Self::Trilinear | Self::Levels => 2,
        }
    }
}

/// A tile's texture memory offset and its quad, (x, y, u, v) in normalised device coordinates, as `Renderer::quad`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tile {
    pub offset: usize,
    pub vertices: [[f32; 4]; 4],
}

/// Fills `memory`, `TILES * TILE_BYTES` long, with every tile's swizzled BC1 levels and returns the tiles.
///
/// # Errors
/// When `memory` is too short.
pub fn build(variant: Variant, memory: &mut [u8]) -> Result<Vec<Tile>, String> {
    if memory.len() < TILES * TILE_BYTES {
        return Err(format!(
            "mips needs {} B of texture memory",
            TILES * TILE_BYTES
        ));
    }
    let mut tiles = Vec::with_capacity(TILES);
    for row in 0..ROWS {
        for column in 0..COLUMNS {
            let index = tiles.len();
            let offset = index * TILE_BYTES;
            let (level0, level1) = memory[offset..offset + TILE_BYTES].split_at_mut(LEVEL0_BYTES);
            let colour = |x: usize, y: usize, level: usize| match variant {
                Variant::Levels if level == 0 => 0xf800,
                Variant::Levels => 0x07e0,
                _ => cell_colour(index, x / CELL, y / CELL),
            };
            fill(level0, TILE as usize / 4, |x, y| colour(x * 4, y * 4, 0));
            fill(level1, TILE as usize / 8, |x, y| colour(x * 8, y * 8, 1));
            tiles.push(Tile {
                offset,
                vertices: quad(column, row),
            });
        }
    }
    Ok(tiles)
}

/// A 565 colour that differs sharply from its neighbours', so filtering shows.
fn cell_colour(tile: usize, x: usize, y: usize) -> u16 {
    let red = (x * 7 + y * 3 + tile) % 32;
    let green = (x * 5 + y * 11) % 64;
    let blue = (x ^ y) % 32;
    u16::try_from(red << 11 | green << 5 | blue).unwrap_or(0)
}

/// Writes a `side` x `side` grid of one-colour BC1 blocks, `colour(x, y)` by block, in GXM's swizzled order.
fn fill(blocks: &mut [u8], side: usize, colour: impl Fn(usize, usize) -> u16) {
    for y in 0..side {
        for x in 0..side {
            let [low, high] = colour(x, y).to_le_bytes();
            let at = morton(x, y) * BLOCK_BYTES;
            // Both endpoints the colour and every index 0: the block is that colour exactly.
            blocks[at..at + BLOCK_BYTES].copy_from_slice(&[low, high, low, high, 0, 0, 0, 0]);
        }
    }
}

/// Where block (`x`, `y`) sits in a square power-of-two swizzled grid: Morton order, y in the lowest bit, as
/// `install::level::swizzle_blocks` lays out pack tiles.
pub(crate) fn morton(x: usize, y: usize) -> usize {
    (0..16).fold(0, |index, bit| {
        index | ((y >> bit) & 1) << (2 * bit) | ((x >> bit) & 1) << (2 * bit + 1)
    })
}

/// The tile's content texels drawn where they fall in the picture, scaled to 960/1600 from the frame's top-left.
fn quad(column: u32, row: u32) -> [[f32; 4]; 4] {
    let left = column * CONTENT;
    let top = row * CONTENT;
    let right = (left + CONTENT).min(WIDTH);
    let bottom = (top + CONTENT).min(HEIGHT);
    let x = |picture: u32| to_f32(picture) * SCALE / 480.0 - 1.0;
    let y = |picture: u32| 1.0 - to_f32(picture) * SCALE / 272.0;
    let u = |picture: u32, origin: u32| to_f32(picture - origin + BORDER) / to_f32(TILE);
    [
        [x(left), y(top), u(left, left), u(top, top)],
        [x(left), y(bottom), u(left, left), u(bottom, top)],
        [x(right), y(top), u(right, left), u(top, top)],
        [x(right), y(bottom), u(right, left), u(bottom, top)],
    ]
}

#[expect(
    clippy::cast_precision_loss,
    reason = "picture coordinates are far below 2^24"
)]
const fn to_f32(value: u32) -> f32 {
    value as f32
}

#[cfg(test)]
mod tests {
    use super::{TILE_BYTES, TILES, Variant, build, morton};

    #[test]
    fn tiles_cover_the_picture_in_order() {
        let mut memory = vec![0; TILES * TILE_BYTES];
        let tiles = build(Variant::Trilinear, &mut memory).unwrap();
        assert_eq!(tiles.len(), 35);
        assert_eq!(tiles[34].offset, 34 * TILE_BYTES);
        let last = tiles[34].vertices[3];
        assert!((last[0] - 1.0).abs() < 1e-6, "right edge at {}", last[0]);
        assert!((last[2] - 90.0 / 256.0).abs() < 1e-6, "u {}", last[2]);
    }

    #[test]
    fn levels_variant_stores_red_then_green() {
        let mut memory = vec![0; TILES * TILE_BYTES];
        build(Variant::Levels, &mut memory).unwrap();
        assert_eq!(&memory[..2], &0xf800_u16.to_le_bytes());
        assert_eq!(&memory[32768..32770], &0x07e0_u16.to_le_bytes());
    }

    #[test]
    fn morton_puts_y_in_the_lowest_bit() {
        assert_eq!(morton(0, 1), 1);
        assert_eq!(morton(1, 0), 2);
        assert_eq!(morton(3, 3), 15);
    }
}
