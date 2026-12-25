use std::sync::LazyLock;

pub use codec::tiles::is_empty;
use codec::tiles::{self, CONTENT, Level, swizzle_blocks, unswizzle_blocks};
use format::pack::{BlockFormat, EMPTY, Pack, Tile};
use texpresso::{COLOUR_WEIGHTS_UNIFORM, Params};

/// `ClusterFit` with uniform weights gives a lower error than the perceptual weights at the same speed.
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

#[must_use]
pub fn tile_format(level: &Level, exact: bool) -> BlockFormat {
    if exact {
        BlockFormat::Rgba8
    } else {
        format_of(level)
    }
}

/// Level 1 is a box of level 0's texels, so level 0 decides for both.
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

/// GPUs and decoders round BC1's interpolated colours differently. This picks, per channel, the endpoints whose worst
/// decode is closest to `rgb`.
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

/// A search per flat block would make an install 30 times slower.
static FLAT_CHANNELS: LazyLock<[[(u16, u16); 256]; 2]> = LazyLock::new(|| {
    [5, 6].map(|bits| {
        let mut table = [(0, 0); 256];
        for value in 0..=u8::MAX {
            table[usize::from(value)] = flat_channel(value, bits);
        }
        table
    })
});

/// Near equals far when the endpoint alone is closest.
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

/// As texpresso truncates it, as an exact decoder rounds it, then as NVIDIA and AMD approximate it.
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

#[cfg(test)]
mod tests {
    use super::{decode, encode, flat_channel, format_of, level_blocks, reference, third};
    use codec::tiles::{self, Level};
    use format::pack::{BlockFormat, EMPTY, Pack};

    fn byte(value: usize) -> u8 {
        u8::try_from(value % 256).unwrap()
    }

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
    fn exact_tiles_equal_the_exact_pack_slot_for_slot() {
        let picture = picture();
        let (file, _) = encode(&picture, true).unwrap();
        let pack = Pack::parse(&file, file.len()).unwrap();
        let kept: Vec<bool> = pack.grid.iter().map(|&slot| slot != EMPTY).collect();
        let mut bytes = vec![0; 1 << 20];
        let (cut, layouts) = tiles::ExactCut::new(
            [picture.width, picture.height],
            picture.width.div_ceil(tiles::SOURCE),
            &kept,
            bytes.len(),
        )
        .unwrap();
        cut.run_joined(&picture, |at, tile| {
            bytes[at..at + tile.len()].copy_from_slice(tile);
            Ok(())
        })
        .unwrap();

        assert!(pack.grid.contains(&EMPTY), "the fixture has an empty tile");
        assert_eq!(layouts.len(), pack.tiles.len());
        for (slot, (tile, &(offset, width, height))) in pack.tiles.iter().zip(&layouts).enumerate()
        {
            assert_eq!(tile.format, BlockFormat::Rgba8);
            assert_eq!(
                (u32::from(tile.width), u32::from(tile.height)),
                (width, height)
            );
            assert!(offset.is_multiple_of(16));
            let start = tile.offset as usize;
            let stored = lz4_flex::block::decompress(
                &file[start..start + tile.compressed_len as usize],
                tile.texture_len(),
            )
            .unwrap();
            assert!(
                bytes[offset..offset + stored.len()] == stored[..],
                "slot {slot} differs"
            );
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

    /// 251 in 5 bits is 2 off in one decoder, and no pair of endpoints gets closer.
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
}
