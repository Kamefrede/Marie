//! One picture level to a pack and back: BC1/BC3 encode, GXM swizzle, LZ4.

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
        let translucent = tile
            .texels
            .as_chunks::<4>()
            .0
            .iter()
            .any(|texel| texel[3] != 255);
        let format = if translucent {
            BlockFormat::Bc3
        } else {
            BlockFormat::Bc1
        };
        let compressed = lz4_flex::block::compress(&swizzled_blocks(tile, format));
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

fn swizzled_blocks(tile: &Rgba, format: BlockFormat) -> Vec<u8> {
    let (width, height) = (usize::from(tile.width), usize::from(tile.height));
    let codec = codec(format);
    let mut linear = vec![0; codec.compressed_size(width, height)];
    codec.compress(&tile.texels, width, height, PARAMS, &mut linear);
    swizzle_blocks(
        &linear,
        format.block_bytes(),
        width.div_ceil(4),
        height.div_ceil(4),
    )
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

/// A tile as texpresso alone turns it back into texels: encode with [`PARAMS`], decode, no pack in between. A pack
/// round trip must give these bytes exactly.
#[must_use]
pub fn reference(tile: &Rgba) -> Vec<u8> {
    let (width, height) = (usize::from(tile.width), usize::from(tile.height));
    let translucent = tile
        .texels
        .as_chunks::<4>()
        .0
        .iter()
        .any(|texel| texel[3] != 255);
    let codec = codec(if translucent {
        BlockFormat::Bc3
    } else {
        BlockFormat::Bc1
    });
    let mut blocks = vec![0; codec.compressed_size(width, height)];
    codec.compress(&tile.texels, width, height, PARAMS, &mut blocks);
    let mut texels = vec![0; tile.texels.len()];
    codec.decompress(&blocks, width, height, &mut texels);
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
    use super::{Rgba, decode, encode, reference, swizzle_blocks, unswizzle_blocks};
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
