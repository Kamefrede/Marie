//! A picture cut into the tiles the renderers sample (row 74, design B).
//!
//! Each tile holds [`CONTENT`] texels of the picture and a [`BORDER`] of its neighbours, and carries a second level cut from the whole picture's 2x2 box level.
//!
//! The PC samples one whole-picture texture of two levels, the second a 2x2 box of the first, trilinear by LOD. A
//! tile's bilinear tap reaches one texel past its content on level 0, and one level-1 texel (two level-0 texels) on
//! level 1, so a 2-texel border makes every tile sample as the whole picture does. [`CONTENT`] is even, so each
//! tile's level 1 lines up with the whole picture's.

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
    let source = |x: u32, y: u32, channel: usize| {
        let (x, y) = (x.min(level.width - 1), y.min(level.height - 1));
        u32::from(level.rgba[(y * level.width + x) as usize * 4 + channel])
    };
    let rgba = (0..height)
        .flat_map(|y| (0..width).map(move |x| (x, y)))
        .flat_map(|(x, y)| {
            std::array::from_fn::<u8, 4, _>(|channel| {
                let sum = source(2 * x, 2 * y, channel)
                    + source(2 * x + 1, 2 * y, channel)
                    + source(2 * x, 2 * y + 1, channel)
                    + source(2 * x + 1, 2 * y + 1, channel);
                u8::try_from((sum + 2) / 4).unwrap_or(u8::MAX)
            })
        })
        .collect();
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

/// `picture`'s exact tiles as GXM samples them, one per slot of the picture's BC pack.
///
/// Each tile of [`cut`] that is not [`is_empty`], in order: both levels as swizzled A8B8G8R8, each tile 16-byte
/// aligned. Returns the bytes and each tile's offset and level-0 width and height.
#[must_use]
pub fn exact_tiles(picture: &Level) -> (Vec<u8>, Vec<ExactTile>) {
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

/// A DZI source cell's side and pitch in texels.
pub const SOURCE: u32 = 256;

/// [`exact_tiles`] of a `width` x `height` picture straight from its DZI source cells, written into `out`, without
/// joining the whole picture.
///
/// `cell(n)` decodes source cell `n` (row-major, `cols` per row, [`SOURCE`] texels apart; `None` is a cell with no
/// file, which is transparent). Each cell is decoded once, when the first tile that reads it is cut, and dropped once
/// the last one is: about a row of cells and two more are held at once. Returns each tile's offset in `out` and level-0 size, and
/// the most cells held at once.
///
/// # Errors
/// When a cell fails to decode, or the tiles do not fit `out`.
pub fn exact_tiles_into(
    width: u32,
    height: u32,
    cols: u32,
    mut cell: impl FnMut(usize) -> Result<Option<Level>, String>,
    out: &mut [u8],
) -> Result<(Vec<ExactTile>, usize), String> {
    let rows = height.div_ceil(SOURCE);
    let tile_side = |content: u32| (content + 2 * BORDER).next_power_of_two().max(8);
    // The source cells a tile reads, on one axis: its level 0's texels, clamped into the picture. Level 1's box reads
    // the same texels.
    let reads = |at: u32, side: u32| {
        let size = tile_side((side - at).min(CONTENT));
        let first = at.saturating_sub(BORDER) / SOURCE;
        let last = (at + size - BORDER - 1).min(side - 1) / SOURCE;
        first..=last
    };
    let origins: Vec<(u32, u32)> = (0..height)
        .step_by(CONTENT as usize)
        .flat_map(|y| (0..width).step_by(CONTENT as usize).map(move |x| (x, y)))
        .collect();
    let needs = |(x, y): (u32, u32)| {
        reads(y, height)
            .flat_map(move |row| reads(x, width).map(move |column| (row * cols + column) as usize))
    };
    let mut readers = vec![0_usize; (cols * rows) as usize];
    for &origin in &origins {
        for n in needs(origin) {
            readers[n] += 1;
        }
    }
    let mut cells: Vec<Option<Level>> = vec![None; (cols * rows) as usize];
    let mut decoded = vec![false; cells.len()];
    let mut most_held = 0;
    let mut layouts = Vec::new();
    let mut at = 0;
    for &(x, y) in &origins {
        for n in needs((x, y)) {
            if !decoded[n] {
                decoded[n] = true;
                cells[n] = cell(n)?;
            }
        }
        most_held = most_held.max(cells.iter().flatten().count());
        let texel = |x: i64, y: i64| source_texel(&cells, cols, [width, height], x, y);
        let boxed = [(width / 2).max(1), (height / 2).max(1)];
        let box_texel = |x: i64, y: i64| -> [u8; 4] {
            let (x, y) = (
                x.clamp(0, i64::from(boxed[0]) - 1),
                y.clamp(0, i64::from(boxed[1]) - 1),
            );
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
        let size = [
            tile_side((width - x).min(CONTENT)),
            tile_side((height - y).min(CONTENT)),
        ];
        let origin = [
            i64::from(x) - i64::from(BORDER),
            i64::from(y) - i64::from(BORDER),
        ];
        let level0 = sampled(size, origin, &texel);
        let half = size.map(|side| side / 2);
        let level1 = sampled(half, origin.map(|at| at / 2), &box_texel);
        for n in needs((x, y)) {
            readers[n] -= 1;
            if readers[n] == 0 {
                cells[n] = None;
            }
        }
        if level0.iter().skip(3).step_by(4).all(|&alpha| alpha == 0) {
            continue;
        }
        layouts.push((at, size[0], size[1]));
        for (rgba, [columns, rows]) in [(level0, size), (level1, half)] {
            let swizzled = swizzle_blocks(&rgba, 4, columns as usize, rows as usize);
            out.get_mut(at..at + swizzled.len())
                .ok_or("the exact tiles do not fit their texture memory")?
                .copy_from_slice(&swizzled);
            at += swizzled.len();
        }
        at = at.next_multiple_of(16);
    }
    Ok((layouts, most_held))
}

/// Picture texel (`x`, `y`) from its decoded source `cells`, each coordinate clamped into the `size` picture.
fn source_texel(cells: &[Option<Level>], cols: u32, size: [u32; 2], x: i64, y: i64) -> [u8; 4] {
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

/// The `size` texels `sample` gives from `origin`, rows packed.
fn sampled(size: [u32; 2], origin: [i64; 2], sample: &dyn Fn(i64, i64) -> [u8; 4]) -> Vec<u8> {
    let mut rgba = Vec::with_capacity(size[0] as usize * size[1] as usize * 4);
    for row in 0..size[1] {
        for column in 0..size[0] {
            rgba.extend(sample(
                origin[0] + i64::from(column),
                origin[1] + i64::from(row),
            ));
        }
    }
    rgba
}

/// Lays out `columns` x `rows` blocks (or RGBA8 texels) of `block_bytes`, rows packed, swizzled as GXM reads them.
///
/// They sit in the power-of-two grid that holds them; the padding blocks are zero. Real GXM samples block
/// formats only swizzled.
#[must_use]
pub fn swizzle_blocks(linear: &[u8], block_bytes: usize, columns: usize, rows: usize) -> Vec<u8> {
    let (stored_columns, stored_rows) = (columns.next_power_of_two(), rows.next_power_of_two());
    let mut swizzled = vec![0; stored_columns * stored_rows * block_bytes];
    for (n, block) in linear.chunks_exact(block_bytes).enumerate() {
        let at =
            swizzled_index(n % columns, n / columns, stored_columns, stored_rows) * block_bytes;
        swizzled[at..at + block_bytes].copy_from_slice(block);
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
    use super::{Level, SOURCE, exact_tiles, exact_tiles_into, swizzle_blocks, unswizzle_blocks};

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
            let mut decoded = 0;
            let cell = |n: usize| -> Result<Option<Level>, String> {
                decoded += 1;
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
            let mut out = vec![0; expected.len()];
            let (layouts, most_held) =
                exact_tiles_into(width, height, cols, cell, &mut out).unwrap();
            assert_eq!(layouts, expected_layouts, "{width}x{height}");
            assert!(out == expected, "{width}x{height}: the texels differ");
            assert!(
                most_held <= 2 * cols as usize,
                "{width}x{height}: {most_held} cells held"
            );
            assert_eq!(
                decoded,
                (cols * height.div_ceil(SOURCE)) as usize,
                "each cell decodes once"
            );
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
