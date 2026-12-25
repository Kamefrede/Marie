//! A picture cut into the tiles the renderers sample (row 74, design B).
//!
//! Each tile holds [`CONTENT`] texels of the picture and a [`BORDER`] of its neighbours, and carries a second level cut from the whole picture's 2x2 box level.
//!
//! The PC samples one whole-picture texture of two levels, the second a 2x2 box of the first, trilinear by LOD. A
//! tile's bilinear tap reaches one texel past its content on level 0, and one level-1 texel (two level-0 texels) on
//! level 1, so a 2-texel border makes every tile sample as the whole picture does. [`CONTENT`] is even, so each
//! tile's level 1 lines up with the whole picture's.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// Texels per tile side, border included.
pub const TILE: u32 = 256;
/// Texels of the neighbours on each side of a tile.
pub const BORDER: u32 = 2;
/// Texels of the picture per tile side.
pub const CONTENT: u32 = TILE - 2 * BORDER;

/// RGBA8 texels, rows packed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Level {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// One tile: its content's top-left in the picture, the content's size, and its two levels. Level 0's texel
/// (`BORDER`, `BORDER`) is picture texel (`x`, `y`); level 1 is half level 0's size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tile {
    pub x: u32,
    pub y: u32,
    pub shown: [u32; 2],
    pub levels: [Level; 2],
}

/// The 2x2 box of `level`, each value rounded half up: the PC's second level (picture-mips, picture-softness). An odd
/// last row or column is dropped.
#[must_use]
pub fn box_level(level: &Level) -> Level {
    let (width, height) = ((level.width / 2).max(1), (level.height / 2).max(1));
    let row_bytes = level.width as usize * 4;
    let row = |y: u32| {
        let at = y.min(level.height - 1) as usize * row_bytes;
        &level.rgba[at..at + row_bytes]
    };
    let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
    for y in 0..height {
        let (upper, lower) = (row(2 * y), row(2 * y + 1));
        // A picture one texel wide has no pairs: its texel counts twice.
        let pairs = upper.chunks(8).zip(lower.chunks(8)).take(width as usize);
        for (upper, lower) in pairs {
            let right = upper.len() - 4;
            for channel in 0..4 {
                let sum = [
                    upper[channel],
                    upper[right + channel],
                    lower[channel],
                    lower[right + channel],
                ]
                .map(u32::from)
                .iter()
                .sum::<u32>();
                rgba.push(u8::try_from((sum + 2) / 4).unwrap_or(u8::MAX));
            }
        }
    }
    Level {
        width,
        height,
        rgba,
    }
}

/// A `width` x `height` RGBA picture as the PC stores one it uploads whole, such as a save slot's thumbnail.
///
/// The PC's `0x5367f0` makes a texture of power-of-two sides and 2 levels (`0x536821`), each row padded with its last
/// texel (`0x53692a`); level 1 is the 2x2 box.
///
/// The PC leaves the rows past the picture unwritten (its row loop ends at `0x536bd8`), and their content is unread;
/// here they repeat the last row, as clamp-to-edge sampling of the picture reads them.
///
/// # Errors
/// When `rgba` is not `width` x `height` RGBA texels, or the picture is empty.
pub fn whole(width: u32, height: u32, rgba: &[u8]) -> Result<[Level; 2], String> {
    let row_bytes = width as usize * 4;
    if width == 0 || height == 0 || rgba.len() != row_bytes * height as usize {
        return Err(format!(
            "{} bytes are not a {width}x{height} RGBA picture",
            rgba.len()
        ));
    }
    let (padded_width, padded_height) = (width.next_power_of_two(), height.next_power_of_two());
    let mut texels = Vec::with_capacity(padded_width as usize * padded_height as usize * 4);
    for row in rgba.chunks_exact(row_bytes) {
        texels.extend_from_slice(row);
        let last = &row[row_bytes - 4..];
        for _ in width..padded_width {
            texels.extend_from_slice(last);
        }
    }
    let padded_row = padded_width as usize * 4;
    let last_row = texels.len() - padded_row;
    for _ in height..padded_height {
        texels.extend_from_within(last_row..last_row + padded_row);
    }
    let level = Level {
        width: padded_width,
        height: padded_height,
        rgba: texels,
    };
    let boxed = box_level(&level);
    Ok([level, boxed])
}

/// `picture` cut into tiles, row-major.
///
/// A tile's side is the smallest power of two that holds its content and both
/// borders, at least 8 so both levels hold whole 4x4 blocks; texels past the picture's edge repeat its edge texel, as
/// clamp-to-edge sampling of the whole picture reads them.
#[must_use]
pub fn cut(picture: &Level) -> Vec<Tile> {
    let boxed = box_level(picture);
    let mut tiles = Vec::new();
    for y in (0..picture.height).step_by(CONTENT as usize) {
        for x in (0..picture.width).step_by(CONTENT as usize) {
            let shown = [
                (picture.width - x).min(CONTENT),
                (picture.height - y).min(CONTENT),
            ];
            let [width, height] = shown.map(|side| (side + 2 * BORDER).next_power_of_two().max(8));
            let origin = [
                i64::from(x) - i64::from(BORDER),
                i64::from(y) - i64::from(BORDER),
            ];
            let levels = [
                window(picture, origin, [width, height]),
                window(&boxed, origin.map(|at| at / 2), [width / 2, height / 2]),
            ];
            tiles.push(Tile {
                x,
                y,
                shown,
                levels,
            });
        }
    }
    tiles
}

/// The `size` texels of `level` from `origin`, each coordinate clamped into the level.
fn window(level: &Level, origin: [i64; 2], size: [u32; 2]) -> Level {
    let clamp = |at: i64, side: u32| usize::try_from(at.clamp(0, i64::from(side) - 1)).unwrap_or(0);
    let mut rgba = Vec::with_capacity(size[0] as usize * size[1] as usize * 4);
    for row in 0..size[1] {
        let y = clamp(origin[1] + i64::from(row), level.height);
        for column in 0..size[0] {
            let x = clamp(origin[0] + i64::from(column), level.width);
            let at = (y * level.width as usize + x) * 4;
            rgba.extend_from_slice(&level.rgba[at..at + 4]);
        }
    }
    Level {
        width: size[0],
        height: size[1],
        rgba,
    }
}

/// No texel of `level` shows: the tile draws nothing, as a DZI cell with no file.
#[must_use]
pub fn is_empty(level: &Level) -> bool {
    level
        .rgba
        .iter()
        .skip(3)
        .step_by(4)
        .all(|&alpha| alpha == 0)
}

/// An exact tile's offset in its texture memory and its level 0's width and height.
pub type ExactTile = (usize, u32, u32);

/// A DZI source cell's side and pitch in texels.
pub const SOURCE: u32 = 256;

/// A decoded source cell and how many tiles still read it.
struct Cell {
    readers: usize,
    level: Option<Arc<Level>>,
    decoded: bool,
}

/// A tile left to cut: its picture texel origin and its offset in the texture memory.
type ToCut = ((u32, u32), usize);

/// A picture's exact tiles as GXM samples them, cut by as many threads as call [`ExactCut::run`].
///
/// One for each slot of the picture's BC pack: each tile of [`cut`] that is not [`is_empty`], in order, both levels as
/// swizzled A8B8G8R8, each tile 16-byte aligned.
///
/// Each source cell (row-major, `cols` per row, [`SOURCE`] texels apart) is decoded once, when the first tile that
/// reads it is cut, and dropped once the last one is: about a row of cells and two more per thread are held at once.
pub struct ExactCut {
    size: [u32; 2],
    cols: u32,
    cells: Vec<Mutex<Cell>>,
    left: Mutex<std::vec::IntoIter<ToCut>>,
    held: AtomicUsize,
    most_held: AtomicUsize,
}

impl ExactCut {
    /// The cut of a `width` x `height` picture into `bytes` bytes of texture memory. `kept` says for each tile of [`cut`], in order, whether the
    /// picture's BC pack holds it: one with no visible texel has no slot. Returns the cut and each kept tile's offset in
    /// the memory and level-0 size.
    ///
    /// # Errors
    /// When `kept` is not one per tile, or the tiles do not fit `bytes`.
    pub fn new(
        [width, height]: [u32; 2],
        cols: u32,
        kept: &[bool],
        bytes: usize,
    ) -> Result<(Self, Vec<ExactTile>), String> {
        let origins: Vec<(u32, u32)> = (0..height)
            .step_by(CONTENT as usize)
            .flat_map(|y| (0..width).step_by(CONTENT as usize).map(move |x| (x, y)))
            .collect();
        if origins.len() != kept.len() {
            return Err("the exact tiles differ from the pack's grid".to_owned());
        }
        let mut readers = vec![0_usize; (cols * height.div_ceil(SOURCE)) as usize];
        let (mut left, mut layouts, mut at) = (Vec::new(), Vec::new(), 0);
        for (&origin, _) in origins.iter().zip(kept).filter(|(_, kept)| **kept) {
            for n in needs(origin, [width, height], cols) {
                readers[n] += 1;
            }
            let [columns, rows] = level0_size(origin, [width, height]);
            let texels = columns as usize * rows as usize;
            left.push((origin, at));
            layouts.push((at, columns, rows));
            at += (texels * 4 + texels).next_multiple_of(16);
        }
        if at > bytes {
            return Err("the exact tiles do not fit their texture memory".to_owned());
        }
        let cells = readers
            .into_iter()
            .map(|readers| {
                Mutex::new(Cell {
                    readers,
                    level: None,
                    decoded: false,
                })
            })
            .collect();
        let cut = Self {
            size: [width, height],
            cols,
            cells,
            left: Mutex::new(left.into_iter()),
            held: AtomicUsize::new(0),
            most_held: AtomicUsize::new(0),
        };
        Ok((cut, layouts))
    }

    /// Cuts tiles until none is left; any number of threads may run it at once. `cell(n)` decodes source cell `n`;
    /// `None` is a cell with no file, which is transparent. `put` takes each tile's offset and its bytes, both levels as
    /// swizzled A8B8G8R8.
    ///
    /// # Errors
    /// When a cell fails to decode or `put` fails.
    pub fn run(
        &self,
        mut cell: impl FnMut(usize) -> Result<Option<Level>, String>,
        mut put: impl FnMut(usize, &[u8]) -> Result<(), String>,
    ) -> Result<(), String> {
        // One buffer for every tile: a new one each, on three threads at once, left the Vita's heap in pieces.
        let mut tile = Vec::new();
        while let Some((origin, at)) = next(&self.left)? {
            let mut cells = vec![None; self.cells.len()];
            for n in needs(origin, self.size, self.cols) {
                let mut held = self.cells[n].lock().map_err(|error| error.to_string())?;
                if !held.decoded {
                    held.level = cell(n)?.map(Arc::new);
                    held.decoded = true;
                    if held.level.is_some() {
                        let now = self.held.fetch_add(1, Ordering::Relaxed) + 1;
                        self.most_held.fetch_max(now, Ordering::Relaxed);
                    }
                }
                cells[n].clone_from(&held.level);
            }
            cut_exact(&cells, self.cols, self.size, origin, &mut tile);
            drop(cells);
            put(at, &tile)?;
            for n in needs(origin, self.size, self.cols) {
                let mut held = self.cells[n].lock().map_err(|error| error.to_string())?;
                held.readers -= 1;
                if held.readers == 0 && held.level.take().is_some() {
                    self.held.fetch_sub(1, Ordering::Relaxed);
                }
            }
        }
        Ok(())
    }

    /// [`ExactCut::run`] on a `picture` that is joined already, as one blurred across its cells is.
    ///
    /// # Errors
    /// When `put` fails.
    pub fn run_joined(
        &self,
        picture: &Level,
        put: impl FnMut(usize, &[u8]) -> Result<(), String>,
    ) -> Result<(), String> {
        let cell = |n: usize| {
            let n = u32::try_from(n).map_err(|error| error.to_string())?;
            let [x, y] = [n % self.cols, n / self.cols].map(|at| at * SOURCE);
            let size = [picture.width - x, picture.height - y].map(|left| left.min(SOURCE));
            Ok(Some(window(picture, [x, y].map(i64::from), size)))
        };
        self.run(cell, put)
    }

    /// The most source cells held at once.
    #[must_use]
    pub fn most_held(&self) -> usize {
        self.most_held.load(Ordering::Relaxed)
    }
}

fn next(left: &Mutex<std::vec::IntoIter<ToCut>>) -> Result<Option<ToCut>, String> {
    Ok(left.lock().map_err(|error| error.to_string())?.next())
}

/// The level-0 size of the tile whose content starts at picture texel `origin`.
fn level0_size((x, y): (u32, u32), [width, height]: [u32; 2]) -> [u32; 2] {
    [width - x, height - y].map(|left| (left.min(CONTENT) + 2 * BORDER).next_power_of_two().max(8))
}

/// The source cells the tile at `origin` reads: its level 0's texels, clamped into the picture. Level 1's box reads the
/// same texels.
fn needs(origin: (u32, u32), size: [u32; 2], cols: u32) -> impl Iterator<Item = usize> {
    let [columns, rows] = level0_size(origin, size);
    let reads = |at: u32, tile: u32, side: u32| {
        at.saturating_sub(BORDER) / SOURCE..=(at + tile - BORDER - 1).min(side - 1) / SOURCE
    };
    let across = reads(origin.0, columns, size[0]);
    reads(origin.1, rows, size[1]).flat_map(move |row| {
        across
            .clone()
            .map(move |column| (row * cols + column) as usize)
    })
}

/// Cuts the tile at `origin` from `cells` into `tile`, replacing its contents: both levels as swizzled A8B8G8R8.
fn cut_exact(
    cells: &[Option<Arc<Level>>],
    cols: u32,
    picture: [u32; 2],
    (x, y): (u32, u32),
    tile: &mut Vec<u8>,
) {
    let texel = |x: i64, y: i64| source_texel(cells, cols, picture, x, y);
    let boxed = picture.map(|side| i64::from((side / 2).max(1)));
    let box_texel = |x: i64, y: i64| -> [u8; 4] {
        let (x, y) = (x.clamp(0, boxed[0] - 1), y.clamp(0, boxed[1] - 1));
        let corners = [
            texel(2 * x, 2 * y),
            texel(2 * x + 1, 2 * y),
            texel(2 * x, 2 * y + 1),
            texel(2 * x + 1, 2 * y + 1),
        ];
        std::array::from_fn(|channel| {
            let sum: u32 = corners
                .iter()
                .map(|corner| u32::from(corner[channel]))
                .sum();
            u8::try_from((sum + 2) / 4).unwrap_or(u8::MAX)
        })
    };
    let size = level0_size((x, y), picture);
    let origin = [x, y].map(|at| i64::from(at) - i64::from(BORDER));
    let half = size.map(|side| side / 2);
    let level0_bytes = size[0] as usize * size[1] as usize * 4;
    tile.clear();
    tile.resize(level0_bytes + level0_bytes / 4, 0);
    let (level0, level1) = tile.split_at_mut(level0_bytes);
    sample_swizzled(level0, size, origin, texel);
    sample_swizzled(level1, half, origin.map(|at| at / 2), box_texel);
}

/// Picture texel (`x`, `y`) from its decoded source `cells`, each coordinate clamped into the `size` picture.
fn source_texel(
    cells: &[Option<Arc<Level>>],
    cols: u32,
    size: [u32; 2],
    x: i64,
    y: i64,
) -> [u8; 4] {
    let clamp = |at: i64, side: u32| u32::try_from(at.clamp(0, i64::from(side) - 1)).unwrap_or(0);
    let (x, y) = (clamp(x, size[0]), clamp(y, size[1]));
    let Some(Some(source)) = cells.get((y / SOURCE * cols + x / SOURCE) as usize) else {
        return [0; 4];
    };
    let (u, v) = (x % SOURCE, y % SOURCE);
    if u >= source.width || v >= source.height {
        return [0; 4];
    }
    let at = (v * source.width + u) as usize * 4;
    [
        source.rgba[at],
        source.rgba[at + 1],
        source.rgba[at + 2],
        source.rgba[at + 3],
    ]
}

/// Writes the `size` texels `sample` gives from `origin` into `level`, swizzled. Both sides are powers of two.
fn sample_swizzled(
    level: &mut [u8],
    size: [u32; 2],
    origin: [i64; 2],
    sample: impl Fn(i64, i64) -> [u8; 4],
) {
    let texels = level.as_chunks_mut::<4>().0;
    let [columns, rows] = size.map(|side| side as usize);
    for (row, y) in (0..rows).zip(origin[1]..) {
        for (column, x) in (0..columns).zip(origin[0]..) {
            texels[swizzled_index(column, row, columns, rows)] = sample(x, y);
        }
    }
}

/// Lays out `columns` x `rows` blocks (or RGBA8 texels) of `block_bytes`, rows packed, swizzled as GXM reads them.
///
/// They sit in the power-of-two grid that holds them; the padding blocks are zero. Real GXM samples block
/// formats only swizzled.
#[must_use]
pub fn swizzle_blocks(linear: &[u8], block_bytes: usize, columns: usize, rows: usize) -> Vec<u8> {
    let (stored_columns, stored_rows) = (columns.next_power_of_two(), rows.next_power_of_two());
    let mut swizzled = vec![0; stored_columns * stored_rows * block_bytes];
    // x and y fill separate bits of the index, so each column's and each row's part is worked out once.
    let across: Vec<usize> = (0..columns)
        .map(|x| swizzled_index(x, 0, stored_columns, stored_rows) * block_bytes)
        .collect();
    for (y, row) in linear.chunks(columns * block_bytes).enumerate() {
        let down = swizzled_index(0, y, stored_columns, stored_rows) * block_bytes;
        for (block, x) in row.chunks_exact(block_bytes).zip(&across) {
            let at = x + down;
            swizzled[at..at + block_bytes].copy_from_slice(block);
        }
    }
    swizzled
}

/// The `columns` x `rows` blocks, rows packed, that [`swizzle_blocks`] laid out in `swizzled`.
#[must_use]
pub fn unswizzle_blocks(
    swizzled: &[u8],
    block_bytes: usize,
    columns: usize,
    rows: usize,
) -> Vec<u8> {
    let (stored_columns, stored_rows) = (columns.next_power_of_two(), rows.next_power_of_two());
    let mut linear = Vec::with_capacity(columns * rows * block_bytes);
    for y in 0..rows {
        for x in 0..columns {
            let at = swizzled_index(x, y, stored_columns, stored_rows) * block_bytes;
            linear.extend_from_slice(&swizzled[at..at + block_bytes]);
        }
    }
    linear
}

/// Where block (`x`, `y`) sits in a swizzled power-of-two grid: Morton order, y in the lowest bit, over squares of
/// the shorter side, which follow one another along the longer side. `Vita3K`'s `encode_morton`, applied in block
/// units as its `resolve_z_order_compressed_image` does (vita3k/renderer/src/texture/format.cpp).
const fn swizzled_index(x: usize, y: usize, columns: usize, rows: usize) -> usize {
    let square = if columns < rows { columns } else { rows };
    let k = square.trailing_zeros();
    let mut index = ((x | y) >> k) << (2 * k);
    let mut bit = 0;
    while bit < k {
        index |= ((y >> bit) & 1) << (2 * bit);
        index |= ((x >> bit) & 1) << (2 * bit + 1);
        bit += 1;
    }
    index
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::{
        ExactCut, ExactTile, Level, SOURCE, cut, is_empty, swizzle_blocks, unswizzle_blocks,
    };

    /// The tiles [`ExactCut`] makes, from the whole picture: their bytes, and each one's offset and level-0 size.
    fn exact_tiles(picture: &Level) -> (Vec<u8>, Vec<ExactTile>) {
        let mut bytes = Vec::new();
        let mut layouts = Vec::new();
        for tile in cut(picture)
            .iter()
            .filter(|tile| !is_empty(&tile.levels[0]))
        {
            let [level0, _] = &tile.levels;
            layouts.push((bytes.len(), level0.width, level0.height));
            for level in &tile.levels {
                bytes.extend(swizzle_blocks(
                    &level.rgba,
                    4,
                    level.width as usize,
                    level.height as usize,
                ));
            }
            bytes.resize(bytes.len().next_multiple_of(16), 0);
        }
        (bytes, layouts)
    }

    #[test]
    fn exact_tiles_from_source_cells_equal_the_joined_picture_s() {
        for (width, height) in [(1280, 720), (517, 1031), (9, 3), (256, 512)] {
            let texel = |x: u32, y: u32| -> [u8; 4] {
                if x < SOURCE && y < SOURCE && width > 300 {
                    return [0; 4];
                }
                let alpha = if x < 300 && y < 260 {
                    0
                } else {
                    u8::try_from((x * 7 + y) % 256).unwrap_or(0)
                };
                let byte = |value: u32| u8::try_from(value % 256).unwrap_or(0);
                [byte(x), byte(y), byte(x ^ y), alpha]
            };
            let rgba = (0..height)
                .flat_map(|y| (0..width).flat_map(move |x| texel(x, y)))
                .collect();
            let picture = Level {
                width,
                height,
                rgba,
            };
            let (expected, expected_layouts) = exact_tiles(&picture);

            let cols = width.div_ceil(SOURCE);
            let decoded = AtomicUsize::new(0);
            let cell = |n: usize| -> Result<Option<Level>, String> {
                decoded.fetch_add(1, Ordering::Relaxed);
                let n = u32::try_from(n).unwrap();
                let (column, row) = (n % cols, n / cols);
                let (x0, y0) = (column * SOURCE, row * SOURCE);
                if (x0, y0) == (0, 0) && width > 300 {
                    return Ok(None);
                }
                let size = [(width - x0).min(SOURCE), (height - y0).min(SOURCE)];
                let rgba = (y0..y0 + size[1])
                    .flat_map(|y| (x0..x0 + size[0]).flat_map(move |x| texel(x, y)))
                    .collect();
                Ok(Some(Level {
                    width: size[0],
                    height: size[1],
                    rgba,
                }))
            };
            let kept: Vec<bool> = cut(&picture)
                .iter()
                .map(|tile| !is_empty(&tile.levels[0]))
                .collect();
            let mut joined = vec![0; expected.len()];
            let (exact, _) = ExactCut::new([width, height], cols, &kept, expected.len()).unwrap();
            exact
                .run_joined(&picture, |at, tile| {
                    joined[at..at + tile.len()].copy_from_slice(tile);
                    Ok(())
                })
                .unwrap();
            assert!(joined == expected, "{width}x{height} joined");
            for threads in [1, 3] {
                decoded.store(0, Ordering::Relaxed);
                let out = Mutex::new(vec![0; expected.len()]);
                let (exact, layouts) =
                    ExactCut::new([width, height], cols, &kept, expected.len()).unwrap();
                let put = |at: usize, tile: &[u8]| -> Result<(), String> {
                    out.lock().unwrap()[at..at + tile.len()].copy_from_slice(tile);
                    Ok(())
                };
                std::thread::scope(|scope| {
                    for _ in 0..threads {
                        scope.spawn(|| exact.run(cell, put).unwrap());
                    }
                });
                let out = out.into_inner().unwrap();
                let most_held = exact.most_held();
                assert_eq!(layouts, expected_layouts, "{width}x{height}");
                assert!(out == expected, "{width}x{height}: the texels differ");
                assert!(
                    most_held <= 2 * (cols as usize + threads),
                    "{width}x{height}: {most_held} cells held by {threads} threads"
                );
                assert!(
                    decoded.load(Ordering::Relaxed) <= (cols * height.div_ceil(SOURCE)) as usize,
                    "each cell decodes once"
                );
            }
        }
    }

    #[test]
    fn swizzled_blocks_round_trip() {
        for (columns, rows) in [(64, 64), (64, 9), (5, 64), (1, 1), (3, 7)] {
            let linear: Vec<u8> = (0..columns * rows * 2)
                .map(|n| u8::try_from(n % 251).unwrap_or(0))
                .collect();
            let swizzled = swizzle_blocks(&linear, 2, columns, rows);
            assert_eq!(
                swizzled.len(),
                columns.next_power_of_two() * rows.next_power_of_two() * 2
            );
            assert_eq!(unswizzle_blocks(&swizzled, 2, columns, rows), linear);
        }
    }

    #[test]
    fn swizzled_order_matches_gxm() {
        let linear: Vec<u8> = (0..8).collect();
        assert_eq!(swizzle_blocks(&linear, 1, 4, 2), [0, 4, 1, 5, 2, 6, 3, 7]);
        assert_eq!(swizzle_blocks(&linear, 1, 2, 4), [0, 2, 1, 3, 4, 6, 5, 7]);
    }
}
