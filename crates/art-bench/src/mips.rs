//! The `mips` step's test picture, for the GPU cost of softening a minified picture and of each tile format.
//!
//! Colours are constant over 8x8 texel cells of a tile, each exactly a 565 colour, so every format holds both levels
//! without loss and gives the same frame.

pub const WIDTH: u32 = 1600;
pub const HEIGHT: u32 = 1200;
pub const TILE: u32 = 256;
const CONTENT: u32 = 252;
const BORDER: u32 = 2;
const CELL: usize = 8;
const COLUMNS: u32 = WIDTH.div_ceil(CONTENT);
const ROWS: u32 = HEIGHT.div_ceil(CONTENT);
pub const TILES: usize = (COLUMNS * ROWS) as usize;
const SCALE: f32 = 960.0 / 1600.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variant {
    Bilinear,
    Trilinear,
    Taps,
    /// Trilinear over a red level 0 and a green level 1: the frame's green is the weight the hardware gives level 1.
    Levels,
}

impl Variant {
    pub fn parse(name: &str) -> Result<Self, String> {
        match name {
            "bilinear" => Ok(Self::Bilinear),
            "trilinear" => Ok(Self::Trilinear),
            "taps" => Ok(Self::Taps),
            "levels" => Ok(Self::Levels),
            _ => Err(format!("unknown mips variant {name}")),
        }
    }

    #[must_use]
    pub const fn levels(self) -> u32 {
        match self {
            Self::Bilinear | Self::Taps => 1,
            Self::Trilinear | Self::Levels => 2,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Bc1,
    Bc3,
    Rgba8,
}

impl Format {
    pub fn parse(name: &str) -> Result<Self, String> {
        match name {
            "bc1" => Ok(Self::Bc1),
            "bc3" => Ok(Self::Bc3),
            "rgba8" => Ok(Self::Rgba8),
            _ => Err(format!("unknown tile format {name}")),
        }
    }

    const fn level_bytes(self, side: usize) -> usize {
        match self {
            Self::Bc1 => (side / 4) * (side / 4) * 8,
            Self::Bc3 => (side / 4) * (side / 4) * 16,
            Self::Rgba8 => side * side * 4,
        }
    }

    #[must_use]
    pub const fn tile_bytes(self) -> usize {
        self.level_bytes(TILE as usize) + self.level_bytes(TILE as usize / 2)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tile {
    pub offset: usize,
    pub vertices: [[f32; 4]; 4],
}

pub fn build(variant: Variant, format: Format, memory: &mut [u8]) -> Result<Vec<Tile>, String> {
    let tile_bytes = format.tile_bytes();
    if memory.len() < TILES * tile_bytes {
        return Err(format!(
            "mips needs {} B of texture memory",
            TILES * tile_bytes
        ));
    }
    let mut tiles = Vec::with_capacity(TILES);
    for row in 0..ROWS {
        for column in 0..COLUMNS {
            let index = tiles.len();
            let offset = index * tile_bytes;
            let (level0, level1) =
                memory[offset..offset + tile_bytes].split_at_mut(format.level_bytes(TILE as usize));
            let colour = |x: usize, y: usize, level: usize| match variant {
                Variant::Levels if level == 0 => 0xf800,
                Variant::Levels => 0x07e0,
                _ => cell_colour(index, x / CELL, y / CELL),
            };
            fill(format, level0, TILE as usize, |x, y| colour(x, y, 0));
            fill(format, level1, TILE as usize / 2, |x, y| {
                colour(x * 2, y * 2, 1)
            });
            tiles.push(Tile {
                offset,
                vertices: quad(column, row),
            });
        }
    }
    Ok(tiles)
}

/// A line is `x0 y0 x1 y1 u0 v0 u1 v1`: the top-left and bottom-right corners in normalised device coordinates and the
/// texture coordinates they sample. Blank lines and lines starting with `#` are skipped.
pub fn parse_quads(text: &str) -> Result<Vec<[[f32; 4]; 4]>, String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| {
            let numbers = line
                .split_whitespace()
                .map(str::parse::<f32>)
                .collect::<Result<Vec<f32>, _>>()
                .map_err(|error| format!("quad line {line}: {error}"))?;
            let [x0, y0, x1, y1, u0, v0, u1, v1] = numbers[..] else {
                return Err(format!("quad line {line}: not eight numbers"));
            };
            Ok([
                [x0, y0, u0, v0],
                [x0, y1, u0, v1],
                [x1, y0, u1, v0],
                [x1, y1, u1, v1],
            ])
        })
        .collect()
}

fn cell_colour(tile: usize, x: usize, y: usize) -> u16 {
    let red = (x * 7 + y * 3 + tile) % 32;
    let green = (x * 5 + y * 11) % 64;
    let blue = (x ^ y) % 32;
    u16::try_from(red << 11 | green << 5 | blue).unwrap_or(0)
}

/// A block takes its top-left texel's colour: colours are constant over cells of at least 4x4 texels.
fn fill(format: Format, level: &mut [u8], side: usize, colour: impl Fn(usize, usize) -> u16) {
    let units = match format {
        Format::Bc1 | Format::Bc3 => side / 4,
        Format::Rgba8 => side,
    };
    let unit_bytes = format.level_bytes(side) / (units * units);
    for y in 0..units {
        for x in 0..units {
            let at = morton(x, y) * unit_bytes;
            let unit = &mut level[at..at + unit_bytes];
            match format {
                Format::Bc1 => unit.copy_from_slice(&bc1_block(colour(x * 4, y * 4))),
                Format::Bc3 => {
                    // Both alpha endpoints 255 and every index 0: opaque, then the BC1 colour block.
                    unit[..8].copy_from_slice(&[255, 255, 0, 0, 0, 0, 0, 0]);
                    unit[8..].copy_from_slice(&bc1_block(colour(x * 4, y * 4)));
                }
                Format::Rgba8 => unit.copy_from_slice(&rgba8(colour(x, y))),
            }
        }
    }
}

const fn bc1_block(colour: u16) -> [u8; 8] {
    let [low, high] = colour.to_le_bytes();
    [low, high, low, high, 0, 0, 0, 0]
}

/// Widened as the GPU widens BC1 endpoints (bits repeated), in GXM's A8B8G8R8 byte order.
fn rgba8(colour: u16) -> [u8; 4] {
    let widen = |value: u16, bits: u32| {
        let wide = value << (8 - bits) | value >> (2 * bits - 8);
        u8::try_from(wide).unwrap_or(u8::MAX)
    };
    [
        widen(colour >> 11, 5),
        widen(colour >> 5 & 0x3f, 6),
        widen(colour & 0x1f, 5),
        255,
    ]
}

/// Morton order, y in the lowest bit.
pub(crate) fn morton(x: usize, y: usize) -> usize {
    (0..16).fold(0, |index, bit| {
        index | ((y >> bit) & 1) << (2 * bit) | ((x >> bit) & 1) << (2 * bit + 1)
    })
}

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
    use super::{Format, TILES, Variant, build, morton, parse_quads, rgba8};

    #[test]
    fn quads_read_as_triangle_strips() {
        let quads = parse_quads("# frame\n-1 1 0 0 0.25 0.5 0.75 1\n\n").unwrap();
        assert_eq!(
            quads,
            vec![[
                [-1.0, 1.0, 0.25, 0.5],
                [-1.0, 0.0, 0.25, 1.0],
                [0.0, 1.0, 0.75, 0.5],
                [0.0, 0.0, 0.75, 1.0],
            ]]
        );
        assert!(parse_quads("1 2 3").is_err());
    }

    #[test]
    fn tiles_cover_the_picture_in_order() {
        let tile_bytes = Format::Bc1.tile_bytes();
        let mut memory = vec![0; TILES * tile_bytes];
        let tiles = build(Variant::Trilinear, Format::Bc1, &mut memory).unwrap();
        assert_eq!(tiles.len(), 35);
        assert_eq!(tiles[34].offset, 34 * tile_bytes);
        let last = tiles[34].vertices[3];
        assert!((last[0] - 1.0).abs() < 1e-6, "right edge at {}", last[0]);
        assert!((last[2] - 90.0 / 256.0).abs() < 1e-6, "u {}", last[2]);
    }

    #[test]
    fn levels_variant_stores_red_then_green() {
        let mut memory = vec![0; TILES * Format::Bc1.tile_bytes()];
        build(Variant::Levels, Format::Bc1, &mut memory).unwrap();
        assert_eq!(&memory[..2], &0xf800_u16.to_le_bytes());
        assert_eq!(&memory[32768..32770], &0x07e0_u16.to_le_bytes());
    }

    #[test]
    fn every_format_holds_the_same_levels() {
        let tile_bytes = Format::Rgba8.tile_bytes();
        assert_eq!(tile_bytes, 256 * 256 * 4 + 128 * 128 * 4);
        let mut memory = vec![0; TILES * tile_bytes];
        build(Variant::Levels, Format::Rgba8, &mut memory).unwrap();
        assert_eq!(&memory[..4], &[255, 0, 0, 255]);
        assert_eq!(&memory[256 * 256 * 4..256 * 256 * 4 + 4], &[0, 255, 0, 255]);
        let mut memory = vec![0; TILES * Format::Bc3.tile_bytes()];
        build(Variant::Levels, Format::Bc3, &mut memory).unwrap();
        assert_eq!(&memory[..10], &[255, 255, 0, 0, 0, 0, 0, 0, 0x00, 0xf8]);
    }

    #[test]
    fn rgba8_widens_565_by_repeating_bits() {
        assert_eq!(rgba8(0xffff), [255, 255, 255, 255]);
        assert_eq!(rgba8(16 << 11 | 32 << 5 | 1), [0x84, 0x82, 0x08, 255]);
    }

    #[test]
    fn morton_puts_y_in_the_lowest_bit() {
        assert_eq!(morton(0, 1), 1);
        assert_eq!(morton(1, 0), 2);
        assert_eq!(morton(3, 3), 15);
    }

    #[test]
    fn the_sessions_frame_reads_as_64_quads() {
        let quads = parse_quads(include_str!("../data/frame-20214.txt")).unwrap();
        assert_eq!(quads.len(), 64);
    }
}
