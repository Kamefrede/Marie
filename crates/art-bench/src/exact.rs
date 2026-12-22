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
    #[cfg(test)]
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

    /// Fills `row` with picture row `y` from column `x` on, `row.len() / 4` texels, columns clamped into the picture:
    /// at most one span per source cell, and the edge texel repeated past either side.
    fn copy_row(&self, x: i64, y: u32, row: &mut [u8]) {
        let last = i64::from(self.width) - 1;
        let end = x + i64::try_from(row.len() / 4).unwrap_or(0);
        let first = x.clamp(0, last);
        let stop = end.clamp(0, last + 1).max(first + 1);
        let before = usize::try_from(first - x).unwrap_or(0);
        let mut at = before * 4;
        let mut column = u32::try_from(first).unwrap_or(0);
        let stop = u32::try_from(stop).unwrap_or(0);
        while column < stop {
            let span = (SOURCE - column % SOURCE).min(stop - column);
            let bytes = (span * 4) as usize;
            let cell = (y / SOURCE * self.cols + column / SOURCE) as usize;
            let out = &mut row[at..at + bytes];
            match self.tiles.get(cell) {
                Some(Some(tile)) => {
                    let from = ((y % SOURCE * SOURCE + column % SOURCE) * 4) as usize;
                    out.copy_from_slice(&tile[from..from + bytes]);
                }
                _ => out.fill(0),
            }
            at += bytes;
            column += span;
        }
        let (head, rest) = row.split_at_mut(before * 4);
        let edge: [u8; 4] = rest[..4].try_into().unwrap_or([0; 4]);
        for texel in head.as_chunks_mut::<4>().0 {
            *texel = edge;
        }
        let filled = at;
        let (done, tail) = row.split_at_mut(filled);
        let edge: [u8; 4] = done[filled - 4..].try_into().unwrap_or([0; 4]);
        for texel in tail.as_chunks_mut::<4>().0 {
            *texel = edge;
        }
    }
}

/// A tile's working rows in cached memory, reused from tile to tile.
pub struct Scratch {
    level0: Vec<u8>,
    level1: Vec<u8>,
    tile: Vec<u8>,
}

impl Default for Scratch {
    fn default() -> Self {
        Self {
            level0: vec![0; (TILE * TILE * 4) as usize],
            level1: vec![0; ((TILE / 2) * (TILE / 2) * 4) as usize],
            tile: vec![0; TILE_BYTES],
        }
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

/// A tile to cut: its index in [`origins`]' order and its content top-left.
pub type Placed = (usize, (u32, u32));

/// A picture's tiles not yet cut.
pub struct Uncut(Vec<Placed>);

impl Uncut {
    #[must_use]
    pub fn new(width: u32, height: u32) -> Self {
        Self(origins(width, height).into_iter().enumerate().collect())
    }

    #[must_use]
    pub const fn len(&self) -> usize {
        self.0.len()
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Takes the tiles whose source cells have all landed (`landed(cell)`; a transparent cell has always landed), with
    /// their index in [`origins`]' order, and counts the decoded source tiles (`Some` in `sources`) the tiles left still
    /// need: those that must stay held.
    pub fn take_ready(
        &mut self,
        sources: &Sources,
        landed: impl Fn(usize) -> bool,
    ) -> (Vec<Placed>, usize) {
        let mut ready = Vec::new();
        let mut held = std::collections::BTreeSet::new();
        self.0.retain(|&(index, (x, y))| {
            let needs = needs(sources, x, y);
            if needs.iter().all(|&cell| landed(cell)) {
                ready.push((index, (x, y)));
                return false;
            }
            held.extend(
                needs
                    .into_iter()
                    .filter(|&cell| sources.tiles[cell].is_some()),
            );
            true
        });
        (ready, held.len())
    }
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

/// The tile at content top-left (`x`, `y`), [`TILE_BYTES`] long: both levels in GXM's swizzled texel order (Morton,
/// y in the lowest bit), A8B8G8R8 bytes.
///
/// Rows are gathered and both levels swizzled in cached `scratch`; the caller copies the result into texture memory
/// front to back in one pass, as that memory may be uncached, where scattered writes are slow.
pub fn cut_tile<'s>(sources: &Sources, x: u32, y: u32, scratch: &'s mut Scratch) -> &'s [u8] {
    let origin = [
        i64::from(x) - i64::from(BORDER),
        i64::from(y) - i64::from(BORDER),
    ];
    let last_row = i64::from(sources.height) - 1;
    for (v, row) in (0..).zip(scratch.level0.as_chunks_mut::<{ (TILE * 4) as usize }>().0) {
        let picture_row = u32::try_from((origin[1] + v).clamp(0, last_row)).unwrap_or(0);
        sources.copy_row(origin[0], picture_row, row);
    }
    box_rows(sources, origin, &scratch.level0, &mut scratch.level1);
    let (level0, level1) = scratch.tile.split_at_mut((TILE * TILE * 4) as usize);
    swizzle(&scratch.level0, TILE, level0);
    swizzle(&scratch.level1, TILE / 2, level1);
    &scratch.tile
}

/// The tile's 2x2 box level from its level 0 rows, as `codec::tiles::cut` takes it from the whole picture's box level.
///
/// Where the box level's coordinate is inside it, its two picture rows and columns are level 0's rows and columns
/// `2v`, `2v + 1` (the tile's origin is even). Past the box level's edge, `cut` clamps to the edge texel, which is the
/// nearest unclamped one: those rows and columns are copies.
fn box_rows(sources: &Sources, origin: [i64; 2], level0: &[u8], level1: &mut [u8]) {
    let side = TILE / 2;
    let inside = |at: i64, picture: u32| {
        let last = i64::from((picture / 2).max(1)) - 1;
        let first = usize::try_from(-at / 2).unwrap_or(0).min(side as usize - 1);
        let end = usize::try_from(last - at / 2 + 1)
            .unwrap_or(0)
            .clamp(first + 1, side as usize);
        (first, end)
    };
    let (u_first, u_end) = inside(origin[0], sources.width);
    let (v_first, v_end) = inside(origin[1], sources.height);
    let pitch0 = (TILE * 4) as usize;
    let pitch1 = (side * 4) as usize;
    for v in v_first..v_end {
        let top = &level0[2 * v * pitch0..(2 * v + 1) * pitch0];
        let bottom = &level0[(2 * v + 1) * pitch0..(2 * v + 2) * pitch0];
        let row = &mut level1[v * pitch1..(v + 1) * pitch1];
        for u in u_first..u_end {
            for channel in 0..4 {
                let left = 8 * u + channel;
                let sum = u32::from(top[left])
                    + u32::from(top[left + 4])
                    + u32::from(bottom[left])
                    + u32::from(bottom[left + 4]);
                row[4 * u + channel] = u8::try_from((sum + 2) / 4).unwrap_or(u8::MAX);
            }
        }
        let first: [u8; 4] = row[4 * u_first..4 * u_first + 4]
            .try_into()
            .unwrap_or([0; 4]);
        for texel in row[..4 * u_first].as_chunks_mut::<4>().0 {
            *texel = first;
        }
        let last: [u8; 4] = row[4 * u_end - 4..4 * u_end].try_into().unwrap_or([0; 4]);
        for texel in row[4 * u_end..].as_chunks_mut::<4>().0 {
            *texel = last;
        }
    }
    let (above, rest) = level1.split_at_mut(v_first * pitch1);
    for row in above.chunks_exact_mut(pitch1) {
        row.copy_from_slice(&rest[..pitch1]);
    }
    let (filled, below) = level1.split_at_mut(v_end * pitch1);
    let edge = &filled[(v_end - 1) * pitch1..];
    for row in below.chunks_exact_mut(pitch1) {
        row.copy_from_slice(edge);
    }
}

/// Swizzles the `side`-square row-major `rows` into `out` by 8x8 blocks: each block is 64 consecutive texels of
/// GXM's order, so `out` fills front to back.
fn swizzle(rows: &[u8], side: u32, out: &mut [u8]) {
    const BLOCK: usize = 8;
    let spread = |at: usize| (0..8).fold(0, |wide, bit| wide | ((at >> bit) & 1) << (2 * bit));
    let inner: [usize; BLOCK * BLOCK] =
        std::array::from_fn(|at| spread(at / BLOCK) | spread(at % BLOCK) << 1);
    let side = side as usize;
    for block_v in (0..side).step_by(BLOCK) {
        for block_u in (0..side).step_by(BLOCK) {
            let base = spread(block_v) | spread(block_u) << 1;
            for (offset, &at) in inner.iter().enumerate() {
                let (v, u) = (block_v + offset / BLOCK, block_u + offset % BLOCK);
                let from = (v * side + u) * 4;
                let to = (base + at) * 4;
                out[to..to + 4].copy_from_slice(&rows[from..from + 4]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use codec::tiles::{Level, cut};

    /// Pictures of 1602x1200 (`bg_13a`'s size), odd sides and one smaller than a tile, whose texels all differ, with
    /// one transparent cell where the grid has more than one.
    #[test]
    fn tiles_equal_the_cut_of_the_joined_picture() {
        for (width, height, cols, rows) in [(1602, 1200, 7, 5), (1601, 1199, 7, 5), (253, 5, 1, 1)]
        {
            check(width, height, cols, rows);
        }
    }

    fn check(width: u32, height: u32, cols: u32, rows: u32) {
        let value = |x: u32, y: u32, channel: u32| {
            u8::try_from((x * 7 + y * 13 + channel * 101) % 251).unwrap()
        };
        let empty = if cols * rows > 1 {
            cols * rows / 2
        } else {
            u32::MAX
        };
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
        let mut scratch = Scratch::default();
        for tile in &cut {
            assert!(needs(&sources, tile.x, tile.y).len() <= 4);
            let out = cut_tile(&sources, tile.x, tile.y, &mut scratch);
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
        cut_as_cells_land(&sources, cols, &mut scratch);
    }

    /// Lands the cells one by one in row-major order, the order the tile files are read, and cuts each tile as soon as
    /// its cells are in: each equals its cut from every cell, every tile is cut once, and at most a row of cells and
    /// two more stay held.
    fn cut_as_cells_land(all: &Sources, cols: u32, scratch: &mut Scratch) {
        let mut uncut = Uncut::new(all.width, all.height);
        let mut landed = 0;
        let mut partial = Sources {
            width: all.width,
            height: all.height,
            cols,
            tiles: vec![None; all.tiles.len()],
        };
        let mut cut = vec![false; uncut.len()];
        let origins = origins(all.width, all.height);
        while landed < all.tiles.len() {
            partial.tiles[landed] = all.tiles[landed];
            landed += 1;
            let (ready, held) = uncut.take_ready(&partial, |cell| cell < landed);
            assert!(held <= cols as usize + 2, "{held} cells held");
            for (index, (x, y)) in ready {
                assert_eq!(origins[index], (x, y));
                assert!(!cut[index]);
                cut[index] = true;
                let early = cut_tile(&partial, x, y, scratch).to_vec();
                assert_eq!(early, cut_tile(all, x, y, scratch), "tile ({x}, {y})");
            }
        }
        assert!(uncut.is_empty() && cut.iter().all(|&done| done));
    }
}
