//! The frame the art benchmark's `scene` step should draw, as raw 960x544 RGBA for `desktop compare-rgba`.

use std::fs;
use std::path::Path;

use codec::tiles::unswizzle_blocks;
use format::dzi::Dzi;

use crate::bench_prep::{SWS_FLAGS, ffmpeg};

const WIDTH: usize = 960;
const HEIGHT: usize = 544;
const TILE: usize = 256;

/// `ext` picks the decoder: `webp` the `codec` crate, `rgba` none, `bc` texpresso, anything else ffmpeg.
pub fn run(bench: &Path, dzi: &Path, level: usize, ext: &str, out: &Path) -> Result<(), String> {
    let text = fs::read(dzi).map_err(|error| format!("{}: {error}", dzi.display()))?;
    let dzi = Dzi::parse(&text).map_err(|error| format!("{}: {error}", dzi.display()))?;
    let grid = dzi
        .levels
        .get(level)
        .ok_or_else(|| format!("no level {level}"))?;
    let cols = grid.cols as usize;
    let mut frame = [0, 0, 0, 255].repeat(WIDTH * HEIGHT);
    for (cell, name) in grid.tiles.iter().enumerate() {
        let Some(name) = name else {
            continue;
        };
        let (left, top) = ((cell % cols) * TILE, (cell / cols) * TILE);
        if left >= WIDTH || top >= HEIGHT {
            continue;
        }
        let file = bench
            .join("pictures")
            .join(name.replace('\\', "/"))
            .with_extension(ext);
        let (width, rgba) = decode(&file, ext)?;
        for (row, texels) in rgba.chunks_exact(width * 4).enumerate() {
            let y = top + row;
            if y >= HEIGHT {
                break;
            }
            for (column, texel) in texels.as_chunks::<4>().0.iter().enumerate() {
                let x = left + column;
                if x >= WIDTH {
                    break;
                }
                let alpha = u32::from(texel[3]);
                let pixel = &mut frame[(y * WIDTH + x) * 4..][..3];
                for (to, &from) in pixel.iter_mut().zip(texel) {
                    *to = u8::try_from((u32::from(from) * alpha + 127) / 255).unwrap_or(u8::MAX);
                }
            }
        }
    }
    fs::write(out, frame).map_err(|error| format!("{}: {error}", out.display()))
}

fn decode(file: &Path, ext: &str) -> Result<(usize, Vec<u8>), String> {
    let bytes = || fs::read(file).map_err(|error| format!("{}: {error}", file.display()));
    match ext {
        "webp" => {
            let mut rgba = Vec::new();
            let image = codec::decode_webp(&bytes()?, &mut rgba)
                .map_err(|error| format!("{}: {error}", file.display()))?;
            Ok((image.width as usize, rgba))
        }
        "rgba" => Ok((TILE, bytes()?)),
        "bc" => decode_bc(&bytes()?)
            .ok_or_else(|| format!("{}: not a bench-prep BC tile", file.display())),
        _ => {
            let path = file
                .to_str()
                .ok_or_else(|| format!("{}: not UTF-8", file.display()))?;
            let rgba = ffmpeg(&[
                "-i",
                path,
                "-f",
                "rawvideo",
                "-sws_flags",
                SWS_FLAGS,
                "-pix_fmt",
                "rgba",
                "-",
            ])?;
            Ok((TILE, rgba))
        }
    }
}

/// Width and height as little-endian u16s, then swizzled BC1 or BC3 blocks, told apart by their size.
fn decode_bc(file: &[u8]) -> Option<(usize, Vec<u8>)> {
    let (size, swizzled) = file.split_at_checked(4)?;
    let width = usize::from(u16::from_le_bytes([size[0], size[1]]));
    let height = usize::from(u16::from_le_bytes([size[2], size[3]]));
    let (columns, rows) = (width.div_ceil(4), height.div_ceil(4));
    let (stored_width, stored_height) = (
        columns.next_power_of_two() * 4,
        rows.next_power_of_two() * 4,
    );
    let format = [texpresso::Format::Bc1, texpresso::Format::Bc3]
        .into_iter()
        .find(|format| format.compressed_size(stored_width, stored_height) == swizzled.len())?;
    let blocks = unswizzle_blocks(swizzled, format.compressed_size(4, 4), columns, rows);
    let mut rgba = vec![0; width * height * 4];
    format.decompress(&blocks, width, height, &mut rgba);
    Some((width, rgba))
}
