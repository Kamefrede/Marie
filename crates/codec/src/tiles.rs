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
