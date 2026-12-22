//! The `exact` step's CPU side (row 102): a picture's exact texels, from its decoded DZI source tiles straight to
//! swizzled RGBA8 tiles of both levels, without joining the whole picture.
//!
//! Source tiles are whole 256-texel cells at a 256 pitch (the `dzi_source_tiles_are_whole_256_texel_cells` test), so
//! a bordered tile reads at most 2x2 of them. Every tile is written 256 texels square with its 128-texel box level, as
//! the `mips` step draws them; `codec::tiles::cut` makes edge tiles smaller, and its texels are this tile's top-left.

use codec::tiles::{BORDER, CONTENT};

/// A source tile's side and pitch in texels.
pub const SOURCE: u32 = 256;
/// A source tile's RGBA8 bytes.
pub const SOURCE_BYTES: usize = (SOURCE * SOURCE * 4) as usize;
/// A written tile's side in texels.
pub const TILE: u32 = 256;
/// A written tile's bytes: level 0, then level 1 right after it, where GXM looks for it.
pub const TILE_BYTES: usize = (TILE * TILE * 4 + (TILE / 2) * (TILE / 2) * 4) as usize;

/// A picture's decoded source tiles, row-major on the DZI grid; `None` is a fully transparent cell.
pub struct Sources<'a> {
    pub width: u32,
    pub height: u32,
    pub cols: u32,
    pub tiles: Vec<Option<&'a [u8]>>,
}

impl Sources<'_> {
    /// Picture texel (`x`, `y`), each coordinate clamped into the picture.
    fn texel(&self, x: i64, y: i64) -> [u8; 4] {
        let clamp =
            |at: i64, side: u32| u32::try_from(at.clamp(0, i64::from(side) - 1)).unwrap_or(0);
        let (x, y) = (clamp(x, self.width), clamp(y, self.height));
        let cell = (y / SOURCE * self.cols + x / SOURCE) as usize;
        let Some(Some(tile)) = self.tiles.get(cell) else {
            return [0; 4];
        };
        let at = ((y % SOURCE * SOURCE + x % SOURCE) * 4) as usize;
        [tile[at], tile[at + 1], tile[at + 2], tile[at + 3]]
    }

    /// Texel (`x`, `y`) of the picture's 2x2 box level, as `codec::tiles::box_level` makes it.
    fn boxed(&self, x: i64, y: i64) -> [u8; 4] {
        let clamp = |at: i64, side: u32| at.clamp(0, i64::from((side / 2).max(1)) - 1);
        let (x, y) = (2 * clamp(x, self.width), 2 * clamp(y, self.height));
        let taps = [
            self.texel(x, y),
            self.texel(x + 1, y),
            self.texel(x, y + 1),
            self.texel(x + 1, y + 1),
        ];
        std::array::from_fn(|channel| {
            let sum: u32 = taps.iter().map(|tap| u32::from(tap[channel])).sum();
            u8::try_from((sum + 2) / 4).unwrap_or(u8::MAX)
        })
    }
}

/// Each tile's content top-left in the picture, row-major, as `codec::tiles::cut` steps.
#[must_use]
pub fn origins(width: u32, height: u32) -> Vec<(u32, u32)> {
    (0..height)
        .step_by(CONTENT as usize)
        .flat_map(|y| (0..width).step_by(CONTENT as usize).map(move |x| (x, y)))
        .collect()
}

/// The source cells, row-major, the tile at content top-left (`x`, `y`) reads.
#[must_use]
pub fn needs(sources: &Sources, x: u32, y: u32) -> Vec<usize> {
    let span = |at: u32, side: u32| {
        let first = at.saturating_sub(BORDER) / SOURCE;
        let last = (at + TILE - BORDER).min(side).saturating_sub(1) / SOURCE;
        first..=last
    };
    let rows = span(y, sources.height);
    span(x, sources.width)
        .flat_map(|column| {
            rows.clone()
                .map(move |row| (row * sources.cols + column) as usize)
        })
        .collect()
}

/// Writes the tile at content top-left (`x`, `y`) into `out`, [`TILE_BYTES`] long: both levels in GXM's swizzled
/// texel order (Morton, y in the lowest bit), A8B8G8R8 bytes.
pub fn write_tile(sources: &Sources, x: u32, y: u32, out: &mut [u8]) {
    let (level0, level1) = out.split_at_mut((TILE * TILE * 4) as usize);
    let origin = [
        i64::from(x) - i64::from(BORDER),
        i64::from(y) - i64::from(BORDER),
    ];
    write_level(level0, TILE, |u, v| {
        sources.texel(origin[0] + i64::from(u), origin[1] + i64::from(v))
    });
    write_level(level1, TILE / 2, |u, v| {
        sources.boxed(origin[0] / 2 + i64::from(u), origin[1] / 2 + i64::from(v))
    });
}

fn write_level(level: &mut [u8], side: u32, texel: impl Fn(u32, u32) -> [u8; 4]) {
    let spread: Vec<usize> = (0..side as usize)
        .map(|at| (0..8).fold(0, |wide, bit| wide | ((at >> bit) & 1) << (2 * bit)))
        .collect();
    for v in 0..side {
        for u in 0..side {
            let at = (spread[v as usize] | spread[u as usize] << 1) * 4;
            level[at..at + 4].copy_from_slice(&texel(u, v));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use codec::tiles::{Level, cut};

    /// A picture of 1602x1200 (`bg_13a`'s size, an odd-sized edge) whose texels all differ, on a 7x5 grid with one
    /// transparent cell.
    #[test]
    fn tiles_equal_the_cut_of_the_joined_picture() {
        let (width, height, cols, rows) = (1602, 1200, 7, 5);
        let value = |x: u32, y: u32, channel: u32| {
            u8::try_from((x * 7 + y * 13 + channel * 101) % 251).unwrap()
        };
        let empty = 9;
        let cells: Vec<Vec<u8>> = (0..cols * rows)
            .map(|cell| {
                let (column, row) = (cell % cols, cell / cols);
                (0..SOURCE * SOURCE * 4)
                    .map(|at| {
                        let (texel, channel) = (at / 4, at % 4);
                        let (x, y) = (
                            column * SOURCE + texel % SOURCE,
                            row * SOURCE + texel / SOURCE,
                        );
                        value(x, y, channel)
                    })
                    .collect()
            })
            .collect();
        let sources = Sources {
            width,
            height,
            cols,
            tiles: (0..)
                .zip(&cells)
                .map(|(cell, tile)| (cell != empty).then_some(tile.as_slice()))
                .collect(),
        };
        let mut picture = Level {
            width,
            height,
            rgba: Vec::new(),
        };
        for y in 0..height {
            for x in 0..width {
                picture.rgba.extend(sources.texel(x.into(), y.into()));
            }
        }
        let cut = cut(&picture);
        assert_eq!(
            origins(width, height),
            cut.iter().map(|tile| (tile.x, tile.y)).collect::<Vec<_>>()
        );
        let mut out = vec![0; TILE_BYTES];
        for tile in &cut {
            assert!(needs(&sources, tile.x, tile.y).len() <= 4);
            write_tile(&sources, tile.x, tile.y, &mut out);
            let (level0, level1) = out.split_at((TILE * TILE * 4) as usize);
            for (stored, side, want) in [
                (level0, TILE, &tile.levels[0]),
                (level1, TILE / 2, &tile.levels[1]),
            ] {
                let spread = |at: u32| {
                    (0..8).fold(0, |wide, bit| {
                        wide | ((at as usize >> bit) & 1) << (2 * bit)
                    })
                };
                for v in 0..want.height {
                    for u in 0..want.width {
                        let at = (spread(v) | spread(u) << 1) * 4;
                        let from = ((v * want.width + u) * 4) as usize;
                        assert_eq!(
                            stored[at..at + 4],
                            want.rgba[from..from + 4],
                            "tile ({}, {}) side {side} texel ({u}, {v})",
                            tile.x,
                            tile.y
                        );
                    }
                }
            }
        }
    }
}
