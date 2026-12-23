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

/// `picture`'s exact tiles as GXM samples them, one per slot of the picture's BC pack.
///
/// Each tile of [`cut`] that is not [`is_empty`], in order: both levels as swizzled A8B8G8R8, each tile 16-byte
/// aligned. Returns the bytes and each tile's offset and level-0 width and height.
#[must_use]
pub fn exact_tiles(picture: &Level) -> (Vec<u8>, Vec<(usize, u32, u32)>) {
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
    use super::{swizzle_blocks, unswizzle_blocks};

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
