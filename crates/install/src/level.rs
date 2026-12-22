//! One picture level to a pack and back: `codec::tiles`' cut, BC1/BC3 encode or RGBA8 as it is, GXM swizzle, LZ4.

use std::sync::LazyLock;

use codec::tiles::{self, CONTENT, Level};
use format::pack::{BlockFormat, EMPTY, Pack, Tile};
use texpresso::{COLOUR_WEIGHTS_UNIFORM, Params};

/// `ClusterFit` with uniform channel weights.
///
/// On 210 sampled tiles it beat the default perceptual weights by 0.2 dB
/// mean PSNR and cut BC1's worst channel error from 97 to 77 at the same speed; `IterativeClusterFit` gained nothing
/// for 22 % more time, and `RangeFit` lost 2.3 dB (`research/picture-pack.md`).
pub const PARAMS: Params = Params {
    algorithm: texpresso::Algorithm::ClusterFit,
    weights: COLOUR_WEIGHTS_UNIFORM,
    weigh_colour_by_alpha: false,
};

const fn codec(format: BlockFormat) -> Option<texpresso::Format> {
    match format {
        BlockFormat::Bc1 => Some(texpresso::Format::Bc1),
        BlockFormat::Bc3 => Some(texpresso::Format::Bc3),
        BlockFormat::Rgba8 => None,
    }
}

/// The picture's pack and how many tiles it stores.
///
/// Its grid is the picture's `codec::tiles` cut, row-major. A tile whose level 0 is all alpha 0 is [`EMPTY`]; every other tile's two levels are swizzled one after the other into one LZ4 block, in
/// [`tile_format`].
///
/// # Errors
/// When the pack would pass 4 GiB or 65,535 columns, rows or tiles.
pub fn encode(picture: &Level, exact: bool) -> Result<(Vec<u8>, usize), String> {
    let cols = u16::try_from(picture.width.div_ceil(CONTENT)).map_err(|_| "over 65,535 columns")?;
    let rows = u16::try_from(picture.height.div_ceil(CONTENT)).map_err(|_| "over 65,535 rows")?;
    let cut = tiles::cut(picture);
    let mut grid = Vec::with_capacity(cut.len());
    let mut records = Vec::new();
    let mut blocks = Vec::new();
    let mut offset = 0;
    for tile in &cut {
        if is_empty(&tile.levels[0]) {
            grid.push(EMPTY);
            continue;
        }
        let format = tile_format(&tile.levels[0], exact);
        let side = format.block_side();
        let mut swizzled = Vec::new();
        for level in &tile.levels {
            let linear = level_blocks(level, format);
            swizzled.extend(swizzle_blocks(
                &linear,
                format.block_bytes(),
                (level.width as usize).div_ceil(side),
                (level.height as usize).div_ceil(side),
            ));
        }
        let compressed = lz4_flex::block::compress(&swizzled);
        let side = |value: u32| u16::try_from(value).map_err(|_| "tile over 65,535 px");
        grid.push(u16::try_from(records.len()).map_err(|_| "over 65,534 tiles in one pack")?);
        records.push(Tile {
            width: side(tile.levels[0].width)?,
            height: side(tile.levels[0].height)?,
            format,
            offset: u32::try_from(offset).map_err(|_| "pack over 4 GiB")?,
            compressed_len: u32::try_from(compressed.len()).map_err(|_| "tile over 4 GiB")?,
        });
        offset += compressed.len();
        blocks.push(compressed);
    }
    let header_len = Pack::header_len(cols, rows, records.len());
    for record in &mut records {
        record.offset =
            u32::try_from(header_len + record.offset as usize).map_err(|_| "pack over 4 GiB")?;
    }
    let stored = records.len();
    let mut file = Pack {
        cols,
        rows,
        grid,
        tiles: records,
    }
    .header();
    file.reserve(offset);
    for block in blocks {
        file.extend(block);
    }
    Ok((file, stored))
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

/// RGBA8 for an `exact` picture ([`crate::is_exact`]), else [`format_of`].
#[must_use]
pub fn tile_format(level: &Level, exact: bool) -> BlockFormat {
    if exact {
        BlockFormat::Rgba8
    } else {
        format_of(level)
    }
}

/// BC3 when any texel of `level` is translucent, BC1 otherwise. A tile's level 1 is a box of its level 0's texels, so
/// level 0 decides for both.
#[must_use]
pub fn format_of(level: &Level) -> BlockFormat {
    if level
        .rgba
        .iter()
        .skip(3)
        .step_by(4)
        .any(|&alpha| alpha != 255)
    {
        BlockFormat::Bc3
    } else {
        BlockFormat::Bc1
    }
}

/// `level`'s blocks in `format`, rows packed. Texpresso encodes them, then each block of one colour gets
/// [`flat_colour`]'s encoding.
#[must_use]
pub fn level_blocks(level: &Level, format: BlockFormat) -> Vec<u8> {
    let (width, height) = (level.width as usize, level.height as usize);
    let texels = level.rgba.as_chunks::<4>().0;
    let Some(codec) = codec(format) else {
        return level.rgba.clone();
    };
    let mut linear = vec![0; codec.compressed_size(width, height)];
    codec.compress(&level.rgba, width, height, PARAMS, &mut linear);
    let block_bytes = format.block_bytes();
    let columns = width.div_ceil(4);
    for (n, block) in linear.chunks_exact_mut(block_bytes).enumerate() {
        let (left, top) = ((n % columns) * 4, (n / columns) * 4);
        let mut rgbs = (top..height.min(top + 4)).flat_map(|y| {
            (left..width.min(left + 4)).map(move |x| {
                let [r, g, b, _] = texels[y * width + x];
                [r, g, b]
            })
        });
        let Some(first) = rgbs.next() else { continue };
        if rgbs.all(|rgb| rgb == first) {
            block[block_bytes - 8..].copy_from_slice(&flat_colour(first));
        }
    }
    linear
}

/// The BC1 colour block (also BC3's colour half) that every known decoder turns into a colour closest to `rgb`.
///
/// Decoders round the two interpolated colours differently: texpresso truncates (2a+b)/3, an exact decoder rounds it,
/// and NVIDIA and AMD GPUs use their own approximations (bc7enc's rgbcx, `interp_5_nv`, `interp_6_nv`,
/// `interp_5_6_amd`). texpresso's choice for one colour can be far-apart endpoints, which NVIDIA decodes up to 4 off.
/// So per channel this picks the endpoint pair whose worst decode is closest to the source; a tie keeps the pair the
/// decoders agree on most, then the repeated endpoint, then the nearer pair.
#[must_use]
pub fn flat_colour(rgb: [u8; 3]) -> [u8; 8] {
    let [five, six] = &*FLAT_CHANNELS;
    let [(r_near, r_far), (g_near, g_far), (b_near, b_far)] = [
        five[usize::from(rgb[0])],
        six[usize::from(rgb[1])],
        five[usize::from(rgb[2])],
    ];
    let near = (r_near << 11) | (g_near << 5) | b_near;
    let far = (r_far << 11) | (g_far << 5) | b_far;
    let (first, second, indices) = match near.cmp(&far) {
        std::cmp::Ordering::Equal => (near, far, 0),
        std::cmp::Ordering::Greater => (near, far, 0xaaaa_aaaa_u32),
        std::cmp::Ordering::Less => (far, near, 0xffff_ffff_u32),
    };
    let mut block = [0; 8];
    block[..2].copy_from_slice(&first.to_le_bytes());
    block[2..4].copy_from_slice(&second.to_le_bytes());
    block[4..].copy_from_slice(&indices.to_le_bytes());
    block
}

/// [`flat_channel`] for every value, 5-bit then 6-bit: a search per flat block made a pack's install 30x slower.
static FLAT_CHANNELS: LazyLock<[[(u16, u16); 256]; 2]> = LazyLock::new(|| {
    [5, 6].map(|bits| {
        let mut table = [(0, 0); 256];
        for value in 0..=u8::MAX {
            table[usize::from(value)] = flat_channel(value, bits);
        }
        table
    })
});

/// The `bits`-wide codes (near, far) whose colour a third of the way from near to far is closest to `value` in every
/// decoder; near equals far when the endpoint alone is closest.
fn flat_channel(value: u8, bits: u32) -> (u16, u16) {
    let codes = 0..1_u16 << bits;
    codes
        .clone()
        .flat_map(|near| codes.clone().map(move |far| (near, far)))
        .filter_map(|(near, far)| {
            let decoded = third(near, far, bits);
            let low = decoded.into_iter().min()?;
            let high = decoded.into_iter().max()?;
            let error = low
                .abs_diff(i32::from(value))
                .max(high.abs_diff(i32::from(value)));
            let spread = high - low;
            let order = (error, spread, near != far, near.abs_diff(far));
            Some((order, (near, far)))
        })
        .min()
        .map_or((0, 0), |(_, pair)| pair)
}

/// The colour a third of the way from code `near` to code `far` as texpresso truncates it, as an exact decoder rounds
/// it, then NVIDIA's and AMD's. Equal codes give the endpoint itself, as index 0 decodes it.
fn third(near: u16, far: u16, bits: u32) -> [i32; 4] {
    let expand = |code: u16| {
        let code = i32::from(code);
        if bits == 5 {
            (code << 3) | (code >> 2)
        } else {
            (code << 2) | (code >> 4)
        }
    };
    let (a, b) = (expand(near), expand(far));
    if near == far {
        return [a; 4];
    }
    let nvidia = if bits == 5 {
        (2 * i32::from(near) + i32::from(far)) * 22 / 8
    } else {
        let difference = b - a;
        (256 * a + difference / 4 + 128 + difference * 80) / 256
    };
    let amd = (a * 43 + b * 21 + 32) >> 6;
    [(2 * a + b) / 3, (2 * a + b + 1) / 3, nvidia, amd]
}

/// What the GPU will sample from a pack: each grid slot's two levels as RGBA8, or `None` for an empty slot.
///
/// # Errors
/// When the pack is malformed or a tile's LZ4 block does not inflate to its texture size.
pub fn decode(file: &[u8]) -> Result<Vec<Option<[Level; 2]>>, String> {
    let pack = Pack::parse(file, file.len()).map_err(|error| error.to_string())?;
    let tiles = pack
        .tiles
        .iter()
        .map(|tile| {
            let start = tile.offset as usize;
            let compressed = &file[start..start + tile.compressed_len as usize];
            let mut swizzled = vec![0; tile.texture_len()];
            let len = lz4_flex::block::decompress_into(compressed, &mut swizzled)
                .map_err(|error| error.to_string())?;
            if len != swizzled.len() {
                return Err(format!("tile inflates to {len} B, not {}", swizzled.len()));
            }
            let (level_0, level_1) = swizzled.split_at(tile.level_len(0));
            Ok([(0, level_0), (1, level_1)].map(|(level, swizzled)| {
                let width = (u32::from(tile.width) >> level).max(1);
                let height = (u32::from(tile.height) >> level).max(1);
                let side = tile.format.block_side();
                let linear = unswizzle_blocks(
                    swizzled,
                    tile.format.block_bytes(),
                    (width as usize).div_ceil(side),
                    (height as usize).div_ceil(side),
                );
                decompress(&linear, tile.format, width, height)
            }))
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(pack
        .grid
        .iter()
        .map(|&slot| (slot != EMPTY).then(|| tiles[usize::from(slot)].clone()))
        .collect())
}

/// A tile's levels as [`encode`] encodes them and texpresso decodes them, no pack in between. A pack round trip must
/// give these texels exactly.
#[must_use]
pub fn reference(levels: &[Level; 2], exact: bool) -> [Level; 2] {
    let format = tile_format(&levels[0], exact);
    levels.clone().map(|level| {
        decompress(
            &level_blocks(&level, format),
            format,
            level.width,
            level.height,
        )
    })
}

fn decompress(linear: &[u8], format: BlockFormat, width: u32, height: u32) -> Level {
    let mut rgba = vec![0; width as usize * height as usize * 4];
    match codec(format) {
        Some(codec) => codec.decompress(linear, width as usize, height as usize, &mut rgba),
        None => rgba.copy_from_slice(linear),
    }
    Level {
        width,
        height,
        rgba,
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
    use super::{
        decode, encode, flat_channel, format_of, level_blocks, reference, swizzle_blocks, third,
        unswizzle_blocks,
    };
    use codec::tiles::{self, Level};
    use format::pack::{BlockFormat, EMPTY, Pack};

    fn byte(value: usize) -> u8 {
        u8::try_from(value % 256).unwrap()
    }

    /// A 600x300 picture: a gradient, translucent inside its middle column of tiles, alpha 0 over its top-right tile
    /// and that tile's border.
    fn picture() -> Level {
        let (width, height) = (600, 300);
        let rgba = (0..width * height)
            .flat_map(|n| {
                let (x, y) = (n % width, n / width);
                let alpha = match (x, y) {
                    (500.., ..256) => 0,
                    (300..400, _) => byte(x + y),
                    _ => 255,
                };
                [byte(x * 7), byte(y * 5), byte((x ^ y) * 3), alpha]
            })
            .collect();
        Level {
            width: 600,
            height: 300,
            rgba,
        }
    }

    #[test]
    fn pack_decodes_both_levels_to_what_texpresso_decodes() {
        let picture = picture();
        let (file, stored) = encode(&picture, false).unwrap();
        let pack = Pack::parse(&file, file.len()).unwrap();
        assert_eq!((pack.cols, pack.rows, stored), (3, 2, 5));
        assert_eq!(pack.grid[2], EMPTY);
        let formats: Vec<_> = pack.tiles.iter().map(|tile| tile.format).collect();
        assert_eq!(
            formats,
            [
                BlockFormat::Bc1,
                BlockFormat::Bc3,
                BlockFormat::Bc1,
                BlockFormat::Bc3,
                BlockFormat::Bc3
            ]
        );
        let slots = decode(&file).unwrap();
        let cut = tiles::cut(&picture);
        assert_eq!(slots.len(), cut.len());
        for (slot, tile) in slots.iter().zip(&cut) {
            let expected = (tile.x, tile.y) != (504, 0);
            assert_eq!(
                slot.clone(),
                expected.then(|| reference(&tile.levels, false))
            );
        }
    }

    #[test]
    fn exact_pack_decodes_to_the_source_texels() {
        let picture = picture();
        let (file, stored) = encode(&picture, true).unwrap();
        let pack = Pack::parse(&file, file.len()).unwrap();
        assert_eq!(stored, 5);
        assert!(
            pack.tiles
                .iter()
                .all(|tile| tile.format == BlockFormat::Rgba8)
        );
        let slots = decode(&file).unwrap();
        for (slot, tile) in slots.iter().zip(&tiles::cut(&picture)) {
            let expected = (tile.x, tile.y) != (504, 0);
            assert_eq!(slot.clone(), expected.then(|| tile.levels.clone()));
        }
    }

    /// The first texel of a BC1 colour block in 4-colour mode, interpolating as an exact decoder: rounded thirds.
    fn rounded_first_texel(block: &[u8]) -> [u8; 3] {
        let first = u16::from_le_bytes([block[0], block[1]]);
        let second = u16::from_le_bytes([block[2], block[3]]);
        let expand = |colour: u16| {
            let (r, g, b) = (colour >> 11, (colour >> 5) & 63, colour & 31);
            [
                (r << 3) | (r >> 2),
                (g << 2) | (g >> 4),
                (b << 3) | (b >> 2),
            ]
        };
        let (c0, c1) = (expand(first), expand(second));
        let weight = match block[4] & 3 {
            0 => return c0.map(|value| u8::try_from(value).unwrap()),
            1 => return c1.map(|value| u8::try_from(value).unwrap()),
            2 => (2, 1),
            _ => (1, 2),
        };
        std::array::from_fn(|n| {
            let sum = weight.0 * c0[n] + weight.1 * c1[n];
            u8::try_from((sum + 1) / 3).unwrap()
        })
    }

    /// Every one-colour block is within 1 of its source in every decoder; 251 in 5 bits, which no pair gets closer to,
    /// is 2 off in one.
    #[test]
    fn flat_block_decodes_close_to_its_source_in_every_decoder() {
        for value in 0..=255 {
            let other = 255 - value;
            for rgb in [
                [value; 3],
                [value, other, value / 2],
                [other, value, other / 3],
            ] {
                for alpha in [255, 128] {
                    let level = Level {
                        width: 4,
                        height: 4,
                        rgba: [rgb[0], rgb[1], rgb[2], alpha].repeat(16),
                    };
                    let block = level_blocks(&level, format_of(&level));
                    let truncated = reference(&[level.clone(), level], false)[0].rgba.clone();
                    let rounded = rounded_first_texel(&block[block.len() - 8..]);
                    for ((&low, &high), &want) in truncated.iter().zip(&rounded).zip(&rgb) {
                        let error = low.abs_diff(want).max(high.abs_diff(want));
                        let limit = if want == 251 { 2 } else { 1 };
                        assert!(error <= limit, "{rgb:?}: {low} or {high}");
                    }
                }
            }
            for bits in [5, 6] {
                let (near, far) = flat_channel(value, bits);
                for got in third(near, far, bits) {
                    let error = got.abs_diff(i32::from(value));
                    let limit = if value == 251 { 2 } else { 1 };
                    assert!(error <= limit, "{value} in {bits} bits: {got}");
                }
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
