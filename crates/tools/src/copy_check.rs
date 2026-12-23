//! `copy-check FILE...`: a Vita run's baked filter copy (`copy-<picture>.bin`, vita-app's `dump-copies.txt`) against
//! its picture's texels decoded here and mapped as the PC maps them: inv per channel, col by `Filter::table` at the
//! PC's luminance. Prints, per level, the texels compared and how many differ by 1 and by more.

use std::fs;

use codec::tiles::unswizzle_blocks;
use gfx::Filter;
use texpresso::Format;

pub fn run(paths: &[String]) -> Result<(), String> {
    for path in paths {
        let bytes = fs::read(path).map_err(|error| format!("{path}: {error}"))?;
        let line_end = bytes
            .iter()
            .position(|&byte| byte == b'\n')
            .ok_or("no header line")?;
        let header = std::str::from_utf8(&bytes[..line_end]).map_err(|error| error.to_string())?;
        let fields: Vec<&str> = header.split(' ').collect();
        let number = |index: usize| -> Result<u32, String> {
            fields
                .get(index)
                .ok_or("short header")?
                .parse()
                .map_err(|error| format!("{header}: {error}"))
        };
        let byte = |index: usize| {
            number(index).and_then(|value| u8::try_from(value).map_err(|error| error.to_string()))
        };
        let (levels, width, height) = (number(1)?, number(2)?, number(3)?);
        let filter = match fields.get(4) {
            Some(&"inv") => Filter::Inv { weight: byte(5)? },
            Some(&"col") => Filter::Col {
                weight: byte(5)?,
                hls: [byte(6)?, byte(7)?, byte(8)?],
            },
            _ => return Err(format!("{header}: unknown filter")),
        };
        let format = match fields[0] {
            "Bc1" => Some(Format::Bc1),
            "Bc3" => Some(Format::Bc3),
            "A8B8G8R8Swizzled" => None,
            other => return Err(format!("{other}: not a swizzled format")),
        };
        let table = filter.table();
        let source_total: usize = (0..levels)
            .map(|level| stored_bytes(format, (width >> level).max(1), (height >> level).max(1)))
            .sum();
        let (mut source, mut copy) = bytes[line_end + 1..]
            .split_at_checked(source_total)
            .ok_or("shorter than its picture")?;
        println!("{path}: {header}");
        for level in 0..levels {
            let (level_width, level_height) = ((width >> level).max(1), (height >> level).max(1));
            let (w, h) = (level_width as usize, level_height as usize);
            let source_bytes = stored_bytes(format, level_width, level_height);
            let copy_bytes = w * h * 4;
            let decoded = decode(format, &source[..source_bytes], w, h);
            // Vita3K writes a swizzled colour surface back in rows; the Vita would write it swizzled.
            let copied = if std::env::var_os("COPY_CHECK_SWIZZLED").is_some() {
                unswizzle_blocks(&copy[..copy_bytes], 4, w, h)
            } else {
                copy[..copy_bytes].to_vec()
            };
            (source, copy) = (&source[source_bytes..], &copy[copy_bytes..]);
            let (mut off_by_one, mut off_more, mut worst, mut unexplained) = (0, 0, 0, 0);
            for (texel, baked) in decoded
                .as_chunks::<4>()
                .0
                .iter()
                .zip(copied.as_chunks::<4>().0)
            {
                let expected = map(filter, &table, *texel);
                let difference = expected
                    .iter()
                    .zip(baked)
                    .map(|(&a, &b)| a.abs_diff(b))
                    .max()
                    .unwrap_or(0);
                worst = worst.max(difference);
                match difference {
                    0 => {}
                    1 => off_by_one += 1,
                    _ => off_more += 1,
                }
                if difference > 0 && !decode_step(filter, &table, *texel, *baked) {
                    unexplained += 1;
                    if std::env::var_os("COPY_CHECK_SAMPLES").is_some() && unexplained <= 6 {
                        println!("  source {texel:?} expected {expected:?} baked {baked:?}");
                    }
                }
            }
            println!(
                "level {level} {w}x{h}: {} texels, {off_by_one} off by 1, {off_more} off by more, worst {worst}, {unexplained} not one decode step away",
                w * h
            );
        }
    }
    Ok(())
}

/// The bytes a swizzled `width` x `height` level takes: its power-of-two grid of blocks or texels.
fn stored_bytes(format: Option<Format>, width: u32, height: u32) -> usize {
    format.map_or_else(
        || width.next_power_of_two() as usize * height.next_power_of_two() as usize * 4,
        |format| {
            let columns = width.div_ceil(4).next_power_of_two() as usize;
            let rows = height.div_ceil(4).next_power_of_two() as usize;
            columns * rows * format.block_size()
        },
    )
}

fn decode(format: Option<Format>, stored: &[u8], width: usize, height: usize) -> Vec<u8> {
    let Some(format) = format else {
        return unswizzle_blocks(stored, 4, width, height);
    };
    let linear = unswizzle_blocks(
        stored,
        format.block_size(),
        width.div_ceil(4),
        height.div_ceil(4),
    );
    let mut rgba = vec![0; width * height * 4];
    format.decompress(&linear, width, height, &mut rgba);
    rgba
}

/// Whether `baked` is `texel` mapped after a decoder rounding each channel one step otherwise (`Vita3K`'s BC
/// decode against texpresso's).
fn decode_step(
    filter: Filter,
    table: &[gfx::Rgba; 256],
    texel: gfx::Rgba,
    baked: gfx::Rgba,
) -> bool {
    (0..81).any(|steps: i32| {
        let shifted: [u8; 4] = std::array::from_fn(|index| {
            let step = (steps / 3_i32.pow(u32::try_from(index).unwrap_or(0))) % 3 - 1;
            u8::try_from((i32::from(texel[index]) + step).clamp(0, 255)).unwrap_or(0)
        });
        map(filter, table, shifted) == baked
    })
}

/// The render-wgpu `filtered` program's sum, in integers.
fn map(filter: Filter, table: &[gfx::Rgba; 256], texel: gfx::Rgba) -> gfx::Rgba {
    let [red, green, blue, alpha] = texel.map(i32::from);
    let colour = [red, green, blue];
    let (weight, target) = match filter {
        Filter::Inv { weight } => (weight, colour.map(|channel| 255 - channel)),
        Filter::Col { weight, .. } => {
            let hundreds = 298 * red + 586 * green + 114 * blue;
            let ones = 912 * red + 611 * green + 478 * blue;
            let thousands = hundreds / 1000;
            let rest = (hundreds - 1000 * thousands) * 1000 + ones;
            let luminance = thousands + i32::from(rest >= 1_000_000);
            let entry = table[usize::try_from(luminance).unwrap_or(0).min(255)];
            (weight, [entry[0], entry[1], entry[2]].map(i32::from))
        }
    };
    let weight = i32::from(weight);
    let mixed: [i32; 3] =
        std::array::from_fn(|index| colour[index] + (target[index] - colour[index]) * weight / 255);
    let [red, green, blue] = mixed.map(|channel| u8::try_from(channel.clamp(0, 255)).unwrap_or(0));
    [red, green, blue, u8::try_from(alpha).unwrap_or(0)]
}
