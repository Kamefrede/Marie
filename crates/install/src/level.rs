//! One picture level to a pack and back: BC1/BC3 encode, GXM swizzle, LZ4.

use std::sync::LazyLock;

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

/// A decoded source tile: RGBA8, rows packed.
pub struct Rgba {
    pub width: u16,
    pub height: u16,
    pub texels: Vec<u8>,
}

const fn codec(format: BlockFormat) -> texpresso::Format {
    match format {
        BlockFormat::Bc1 => texpresso::Format::Bc1,
        BlockFormat::Bc3 => texpresso::Format::Bc3,
    }
}

/// The level's pack: BC3 for a tile with any translucent texel, BC1 otherwise, LZ4 blocks in tile order.
///
/// # Errors
/// When the pack would pass 4 GiB.
pub fn encode(cols: u16, rows: u16, grid: Vec<u16>, tiles: &[Rgba]) -> Result<Vec<u8>, String> {
    let mut offset = Pack::header_len(cols, rows, tiles.len());
    let mut records = Vec::with_capacity(tiles.len());
    let mut blocks = Vec::with_capacity(tiles.len());
    for tile in tiles {
        let (format, linear) = tile_blocks(tile);
        let swizzled = swizzle_blocks(
            &linear,
            format.block_bytes(),
            usize::from(tile.width).div_ceil(4),
            usize::from(tile.height).div_ceil(4),
        );
        let compressed = lz4_flex::block::compress(&swizzled);
        let record = Tile {
            width: tile.width,
            height: tile.height,
            format,
            offset: u32::try_from(offset).map_err(|_| "pack over 4 GiB")?,
            compressed_len: u32::try_from(compressed.len()).map_err(|_| "tile over 4 GiB")?,
        };
        offset += compressed.len();
        records.push(record);
        blocks.push(compressed);
    }
    let mut file = Pack {
        cols,
        rows,
        grid,
        tiles: records,
    }
    .header();
    file.reserve(offset - file.len());
    for block in blocks {
        file.extend(block);
    }
    Ok(file)
}

/// The tile's blocks, rows packed: BC3 when any texel is translucent, BC1 otherwise. Texpresso encodes them, then
/// each block of one colour gets [`flat_colour`]'s encoding.
#[must_use]
pub fn tile_blocks(tile: &Rgba) -> (BlockFormat, Vec<u8>) {
    let (width, height) = (usize::from(tile.width), usize::from(tile.height));
    let texels = tile.texels.as_chunks::<4>().0;
    let format = if texels.iter().any(|texel| texel[3] != 255) {
        BlockFormat::Bc3
    } else {
        BlockFormat::Bc1
    };
    let codec = codec(format);
    let mut linear = vec![0; codec.compressed_size(width, height)];
    codec.compress(&tile.texels, width, height, PARAMS, &mut linear);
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
    (format, linear)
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

/// What the GPU will sample from a pack: each grid slot's tile, BC-decoded to RGBA8, or `None` for an empty slot.
///
/// # Errors
/// When the pack is malformed or a tile's LZ4 block does not inflate to its texture size.
pub fn decode(file: &[u8]) -> Result<Vec<Option<Rgba>>, String> {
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
            let (width, height) = (usize::from(tile.width), usize::from(tile.height));
            let linear = unswizzle_blocks(
                &swizzled,
                tile.format.block_bytes(),
                width.div_ceil(4),
                height.div_ceil(4),
            );
            let mut texels = vec![0; width * height * 4];
            codec(tile.format).decompress(&linear, width, height, &mut texels);
            Ok(texels)
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(pack
        .grid
        .iter()
        .map(|&slot| {
            (slot != EMPTY).then(|| {
                let tile = &pack.tiles[usize::from(slot)];
                Rgba {
                    width: tile.width,
                    height: tile.height,
                    texels: tiles[usize::from(slot)].clone(),
                }
            })
        })
        .collect())
}

/// A tile as [`tile_blocks`] encodes it and texpresso decodes it, no pack in between. A pack round trip must give these
/// bytes exactly.
#[must_use]
pub fn reference(tile: &Rgba) -> Vec<u8> {
    let (format, linear) = tile_blocks(tile);
    let mut texels = vec![0; tile.texels.len()];
    codec(format).decompress(
        &linear,
        usize::from(tile.width),
        usize::from(tile.height),
        &mut texels,
    );
    texels
}

/// Lays out `columns` x `rows` blocks of `block_bytes`, rows packed, swizzled as GXM reads them.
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
        Rgba, decode, encode, flat_channel, reference, swizzle_blocks, third, tile_blocks,
        unswizzle_blocks,
    };
    use format::pack::EMPTY;

    fn byte(value: usize) -> u8 {
        u8::try_from(value % 256).unwrap()
    }

    fn gradient(width: u16, height: u16, alpha: impl Fn(usize) -> u8) -> Rgba {
        let texels = (0..usize::from(width) * usize::from(height))
            .flat_map(|n| {
                let (x, y) = (n % usize::from(width), n / usize::from(width));
                [byte(x * 7), byte(y * 5), byte((x ^ y) * 3), alpha(n)]
            })
            .collect();
        Rgba {
            width,
            height,
            texels,
        }
    }

    #[test]
    fn pack_decodes_to_what_texpresso_decodes() {
        let opaque = gradient(256, 176, |_| 255);
        let translucent = gradient(37, 70, byte);
        let file = encode(3, 1, vec![1, EMPTY, 0], &[opaque, translucent]).unwrap();
        let slots = decode(&file).unwrap();
        let expected = [
            Some(reference(&gradient(37, 70, byte))),
            None,
            Some(reference(&gradient(256, 176, |_| 255))),
        ];
        assert_eq!(slots.len(), 3);
        for (slot, expected) in slots.iter().zip(expected) {
            assert_eq!(slot.as_ref().map(|tile| tile.texels.clone()), expected);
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
                    let tile = Rgba {
                        width: 4,
                        height: 4,
                        texels: [rgb[0], rgb[1], rgb[2], alpha].repeat(16),
                    };
                    let (_, block) = tile_blocks(&tile);
                    let truncated = reference(&tile);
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
