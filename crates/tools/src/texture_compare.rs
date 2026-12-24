//! `texture-compare`: each candidate texture format's decoded texels against the source, per picture, for the Vita's
//! picture packs.
//!
//! Every non-empty tile of a picture's `codec::tiles` cut is encoded both levels in each candidate, decoded as the GPU
//! (and, for the colour-space candidates, a small shader) would, and level 0's shown texels compared with the source.
//! Opaque tiles compare R, G, B; translucent ones compare premultiplied R, G, B and A, which is what blending shows.
//! Memory is both levels' bytes; LZ4 is both levels compressed in one block, block formats swizzled as packs store them.

use std::fmt::Write as _;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use codec::tiles::{self, BORDER, Level};
use format::pack::BlockFormat;
use install::level;
use texpresso::Format;

const OPAQUE: [&str; 9] = [
    "bc1",
    "bc1-refined",
    "ycocg-bc3",
    "bc4y-bc1cocg",
    "bc4y-bc5cocg",
    "rgb565",
    "rgb565-dither",
    "rgba8",
    "rgba8-delta",
];
const ALPHA: [&str; 7] = [
    "bc3",
    "rgba4444-dither",
    "rgba5551-dither",
    "bc4y-bc5cocg-bc4a",
    "rgba8",
    "bc3-refined",
    "rgba8-delta",
];

#[derive(Default, Clone, Copy)]
struct Stats {
    values: u64,
    off4: u64,
    off10: u64,
    max: u32,
    sum: f64,
    sse: f64,
    memory: u64,
    lz4: u64,
    tiles: u64,
}

impl Stats {
    fn add(&mut self, other: &Self) {
        self.values += other.values;
        self.off4 += other.off4;
        self.off10 += other.off10;
        self.max = self.max.max(other.max);
        self.sum += other.sum;
        self.sse += other.sse;
        self.memory += other.memory;
        self.lz4 += other.lz4;
        self.tiles += other.tiles;
    }
}

/// Writes one CSV line per picture, class and candidate to `out`.
///
/// # Errors
/// When the archives, a picture or `out` cannot be read or written.
pub fn run(steam: &Path, data4: &Path, list: &Path, out: &Path) -> Result<(), String> {
    let vfs = install::mount(steam, data4)?;
    let pictures: Vec<String> = std::fs::read_to_string(list)
        .map_err(|error| format!("{}: {error}", list.display()))?
        .lines()
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect();
    let next = AtomicUsize::new(0);
    let lines = Mutex::new(Vec::new());
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get().min(8));
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let n = next.fetch_add(1, Ordering::Relaxed);
                    let Some(dzi) = pictures.get(n) else { break };
                    let job = install::Job {
                        dzi: dzi.clone(),
                        level: 0,
                        blur: None,
                    };
                    let line = install::source_picture(&vfs, &job).map_or_else(
                        |error| {
                            format!(
                                "# {dzi}: {error}
"
                            )
                        },
                        |picture| picture_lines(dzi, &picture),
                    );
                    lines
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .push((n, line));
                }
            });
        }
    });
    let mut lines = lines
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    lines.sort_by_key(|(n, _)| *n);
    let mut text = String::from(
        "picture,width,height,class,candidate,tiles,values,off4,off10,max,sse,memory,lz4,sum\n",
    );
    for (_, line) in lines {
        text.push_str(&line);
    }
    std::fs::write(out, text).map_err(|error| format!("{}: {error}", out.display()))
}

fn picture_lines(dzi: &str, picture: &Level) -> String {
    let mut opaque = [Stats::default(); OPAQUE.len()];
    let mut alpha = [Stats::default(); ALPHA.len()];
    for tile in tiles::cut(picture) {
        if level::is_empty(&tile.levels[0]) {
            continue;
        }
        let shown = tile.shown;
        if level::format_of(&tile.levels[0]) == BlockFormat::Bc1 {
            for (name, stats) in OPAQUE.iter().zip(&mut opaque) {
                if let Some((decoded, memory, lz4)) = encode_opaque(name, &tile.levels) {
                    let mut tile_stats = compare(&tile.levels[0], &decoded, shown, false);
                    tile_stats.memory = memory;
                    tile_stats.lz4 = lz4;
                    stats.add(&tile_stats);
                }
            }
        } else {
            for (name, stats) in ALPHA.iter().zip(&mut alpha) {
                let (decoded, memory, lz4) = encode_alpha(name, &tile.levels);
                let mut tile_stats = compare(&tile.levels[0], &decoded, shown, true);
                tile_stats.memory = memory;
                tile_stats.lz4 = lz4;
                stats.add(&tile_stats);
            }
        }
    }
    let mut text = String::new();
    for (class, names, stats) in [
        ("opaque", &OPAQUE[..], &opaque[..]),
        ("alpha", &ALPHA[..], &alpha[..]),
    ] {
        for (name, s) in names.iter().zip(stats) {
            if s.tiles == 0 {
                continue;
            }
            let _ = writeln!(
                text,
                "{dzi},{},{},{class},{name},{},{},{},{},{},{:.0},{},{},{:.0}",
                picture.width,
                picture.height,
                s.tiles,
                s.values,
                s.off4,
                s.off10,
                s.max,
                s.sse,
                s.memory,
                s.lz4,
                s.sum
            );
        }
    }
    text
}

/// Level 0's shown texels of `decoded` against `source`.
fn compare(source: &Level, decoded: &Level, shown: [u32; 2], premultiply: bool) -> Stats {
    let mut stats = Stats {
        tiles: 1,
        ..Stats::default()
    };
    let width = source.width as usize;
    for y in BORDER..BORDER + shown[1] {
        for x in BORDER..BORDER + shown[0] {
            let at = (y as usize * width + x as usize) * 4;
            let a = &source.rgba[at..at + 4];
            let b = &decoded.rgba[at..at + 4];
            let channels = if premultiply { 4 } else { 3 };
            for c in 0..channels {
                let (va, vb) = if premultiply && c < 3 {
                    (
                        f64::from(a[c]) * f64::from(a[3]) / 255.0,
                        f64::from(b[c]) * f64::from(b[3]) / 255.0,
                    )
                } else {
                    (f64::from(a[c]), f64::from(b[c]))
                };
                let off = (va - vb).abs().round();
                stats.values += 1;
                stats.sum += (va - vb).abs();
                stats.sse = (va - vb).mul_add(va - vb, stats.sse);
                if off >= 4.0 {
                    stats.off4 += 1;
                }
                if off >= 10.0 {
                    stats.off10 += 1;
                }
                // off is a rounded value in 0..=255.
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let off = off as u32;
                stats.max = stats.max.max(off);
            }
        }
    }
    stats
}

/// `(decoded level 0, memory bytes of both levels, LZ4 bytes of both levels)`; `None` for an unknown name.
fn encode_opaque(name: &str, levels: &[Level; 2]) -> Option<(Level, u64, u64)> {
    let encoded: Vec<(Vec<u8>, Level)> = match name {
        "bc1" => levels
            .iter()
            .map(|l| bc(l, Format::Bc1, &level::level_blocks(l, BlockFormat::Bc1)))
            .collect(),
        "bc1-refined" => levels
            .iter()
            .map(|l| {
                let mut blocks = level::level_blocks(l, BlockFormat::Bc1);
                refine(l, &mut blocks, Format::Bc1);
                bc(l, Format::Bc1, &blocks)
            })
            .collect(),
        "ycocg-bc3" => levels.iter().map(ycocg_bc3).collect(),
        "bc4y-bc1cocg" => levels
            .iter()
            .map(|l| ycocg_split(l, Format::Bc1, false))
            .collect(),
        "bc4y-bc5cocg" => levels
            .iter()
            .map(|l| ycocg_split(l, Format::Bc5, false))
            .collect(),
        "rgb565" => levels
            .iter()
            .map(|l| texels(l, [5, 6, 5, 0], false))
            .collect(),
        "rgb565-dither" => levels
            .iter()
            .map(|l| texels(l, [5, 6, 5, 0], true))
            .collect(),
        "rgba8" => levels
            .iter()
            .map(|l| texels(l, [8, 8, 8, 8], false))
            .collect(),
        "rgba8-delta" => levels.iter().map(delta).collect(),
        _ => return None,
    };
    Some(finish(encoded))
}

fn encode_alpha(name: &str, levels: &[Level; 2]) -> (Level, u64, u64) {
    let encoded: Vec<(Vec<u8>, Level)> = match name {
        "bc3" => levels
            .iter()
            .map(|l| bc(l, Format::Bc3, &level::level_blocks(l, BlockFormat::Bc3)))
            .collect(),
        "bc3-refined" => levels
            .iter()
            .map(|l| {
                let mut blocks = level::level_blocks(l, BlockFormat::Bc3);
                refine(l, &mut blocks, Format::Bc3);
                bc(l, Format::Bc3, &blocks)
            })
            .collect(),
        "rgba4444-dither" => levels
            .iter()
            .map(|l| texels(l, [4, 4, 4, 4], true))
            .collect(),
        "rgba5551-dither" => levels
            .iter()
            .map(|l| texels(l, [5, 5, 5, 1], true))
            .collect(),
        "bc4y-bc5cocg-bc4a" => levels
            .iter()
            .map(|l| ycocg_split(l, Format::Bc5, true))
            .collect(),
        "rgba8-delta" => levels.iter().map(delta).collect(),
        _ => levels
            .iter()
            .map(|l| texels(l, [8, 8, 8, 8], false))
            .collect(),
    };
    finish(encoded)
}

fn finish(encoded: Vec<(Vec<u8>, Level)>) -> (Level, u64, u64) {
    let memory = encoded.iter().map(|(bytes, _)| bytes.len() as u64).sum();
    let joined: Vec<u8> = encoded
        .iter()
        .flat_map(|(bytes, _)| bytes.iter().copied())
        .collect();
    let lz4 = lz4_flex::block::compress(&joined).len() as u64;
    let level_0 = encoded.into_iter().next().map_or(
        Level {
            width: 0,
            height: 0,
            rgba: Vec::new(),
        },
        |(_, level)| level,
    );
    (level_0, memory, lz4)
}

fn blank(level: &Level) -> Level {
    Level {
        width: level.width,
        height: level.height,
        rgba: vec![0; level.rgba.len()],
    }
}

/// Swizzled blocks and their decode.
fn bc(level: &Level, format: Format, linear: &[u8]) -> (Vec<u8>, Level) {
    let (w, h) = (level.width as usize, level.height as usize);
    let mut decoded = blank(level);
    format.decompress(linear, w, h, &mut decoded.rgba);
    let swizzled =
        codec::tiles::swizzle_blocks(linear, format.block_size(), w.div_ceil(4), h.div_ceil(4));
    (swizzled, decoded)
}

fn compress(rgba: &[u8], w: usize, h: usize, format: Format) -> Vec<u8> {
    let mut out = vec![0; format.compressed_size(w, h)];
    format.compress(rgba, w, h, level::PARAMS, &mut out);
    out
}

/// Endpoint hill climb on each BC1 colour block (at `colour` within blocks of `block_bytes`): every endpoint channel
/// one step up or down, indices re-chosen as the decoder's palette fits best, kept while the block's squared error
/// falls. Alpha weighs nothing here: a translucent tile's colour error is compared premultiplied, so the climb may
/// trade a little there; it is the measure of how far cluster fit sits from a local optimum.
fn refine(level: &Level, blocks: &mut [u8], format: Format) {
    let block_bytes = format.block_size();
    let colour = block_bytes - 8;
    let (w, h) = (level.width as usize, level.height as usize);
    let columns = w.div_ceil(4);
    for (n, block) in blocks.chunks_exact_mut(block_bytes).enumerate() {
        let (left, top) = ((n % columns) * 4, (n / columns) * 4);
        let mut texels = [[0i32; 3]; 16];
        for (i, texel) in texels.iter_mut().enumerate() {
            let (x, y) = ((left + i % 4).min(w - 1), (top + i / 4).min(h - 1));
            let at = (y * w + x) * 4;
            *texel = [0, 1, 2].map(|c| i32::from(level.rgba[at + c]));
        }
        let colour_block = &mut block[colour..colour + 8];
        let mut ends = [
            u16::from_le_bytes([colour_block[0], colour_block[1]]),
            u16::from_le_bytes([colour_block[2], colour_block[3]]),
        ];
        let (mut best, mut indices) = fit(format, ends, &texels);
        for _ in 0..64 {
            let mut improved = false;
            for e in 0..2 {
                for (shift, bits) in [(11u16, 5u16), (5, 6), (0, 5)] {
                    let mask = (1u16 << bits) - 1;
                    for step in [-1i32, 1] {
                        let value = i32::from((ends[e] >> shift) & mask) + step;
                        if value < 0 || value > i32::from(mask) {
                            continue;
                        }
                        let mut trial = ends;
                        // value is within 0..=mask, a u16.
                        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                        let value = value as u16;
                        trial[e] = (trial[e] & !(mask << shift)) | (value << shift);
                        let (error, trial_indices) = fit(format, trial, &texels);
                        if error < best {
                            (best, indices, ends) = (error, trial_indices, trial);
                            improved = true;
                        }
                    }
                }
            }
            if !improved {
                break;
            }
        }
        colour_block[..2].copy_from_slice(&ends[0].to_le_bytes());
        colour_block[2..4].copy_from_slice(&ends[1].to_le_bytes());
        colour_block[4..8].copy_from_slice(&indices.to_le_bytes());
    }
}

/// The squared error and best indices of `ends` for `texels`, through texpresso's own palette.
fn fit(format: Format, ends: [u16; 2], texels: &[[i32; 3]; 16]) -> (i64, u32) {
    let mut probe = [0u8; 16];
    let colour = format.block_size() - 8;
    probe[colour..colour + 2].copy_from_slice(&ends[0].to_le_bytes());
    probe[colour + 2..colour + 4].copy_from_slice(&ends[1].to_le_bytes());
    probe[colour + 4] = 0b1110_0100;
    let palette = format.decompress_block(&probe[..format.block_size()]);
    let mut error = 0i64;
    let mut indices = 0u32;
    for (i, texel) in texels.iter().enumerate() {
        let (index, distance) = (0..4u32)
            .map(|p| {
                let colour = palette[p as usize];
                let d: i64 = (0..3)
                    .map(|c| i64::from(texel[c] - i32::from(colour[c])).pow(2))
                    .sum();
                (p, d)
            })
            .min_by_key(|&(_, d)| d)
            .unwrap_or((0, 0));
        error += distance;
        indices |= index << (2 * i);
    }
    (error, indices)
}

/// Y, Co, Cg (`YCoCg`), each in 0..=255 with chroma offset by 128.
fn to_ycocg(rgb: [u8; 3]) -> [f32; 3] {
    let [r, g, b] = rgb.map(f32::from);
    [
        (2.0f32.mul_add(g, r) + b) / 4.0,
        (r - b) / 2.0 + 128.0,
        (2.0f32.mul_add(g, -r) - b) / 4.0 + 128.0,
    ]
}

/// The shader's way back: RGB from Y, Co, Cg, rounded to 8 bits as the render target stores it.
fn from_ycocg(y: u8, co: u8, cg: u8) -> [u8; 3] {
    let (y, co, cg) = (f32::from(y), f32::from(co) - 128.0, f32::from(cg) - 128.0);
    [y + co - cg, y + cg, y - co - cg].map(byte)
}

// Clamped to 0..=255 before the cast.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
const fn byte(value: f32) -> u8 {
    value.round().clamp(0.0, 255.0) as u8
}

/// `YCoCg` in BC3: Co, Cg in the colour block, Y in the alpha block (8 bits a texel).
fn ycocg_bc3(level: &Level) -> (Vec<u8>, Level) {
    let (w, h) = (level.width as usize, level.height as usize);
    let mut packed = vec![0; level.rgba.len()];
    for (from, to) in level
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(packed.as_chunks_mut::<4>().0.iter_mut())
    {
        let [y, co, cg] = to_ycocg([from[0], from[1], from[2]]);
        to.copy_from_slice(&[byte(co), byte(cg), 0, byte(y)]);
    }
    let linear = compress(&packed, w, h, Format::Bc3);
    let mut raw = blank(level);
    Format::Bc3.decompress(&linear, w, h, &mut raw.rgba);
    let mut decoded = blank(level);
    for (from, to) in raw
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(decoded.rgba.as_chunks_mut::<4>().0.iter_mut())
    {
        let rgb = from_ycocg(from[3], from[0], from[1]);
        to.copy_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
    }
    let swizzled = codec::tiles::swizzle_blocks(&linear, 16, w.div_ceil(4), h.div_ceil(4));
    (swizzled, decoded)
}

/// Y in BC4, Co and Cg in `chroma` (BC1's red and green, or BC5), and with `alpha` A in a second BC4: two or three
/// textures, one shader.
fn ycocg_split(level: &Level, chroma: Format, alpha: bool) -> (Vec<u8>, Level) {
    let (w, h) = (level.width as usize, level.height as usize);
    let mut luma = vec![0; level.rgba.len()];
    let mut colour = vec![0; level.rgba.len()];
    let mut alphas = vec![0; level.rgba.len()];
    for (n, from) in level.rgba.as_chunks::<4>().0.iter().enumerate() {
        let [y, co, cg] = to_ycocg([from[0], from[1], from[2]]);
        luma[n * 4] = byte(y);
        luma[n * 4 + 3] = 255;
        colour[n * 4..n * 4 + 4].copy_from_slice(&[byte(co), byte(cg), 0, 255]);
        alphas[n * 4] = from[3];
        alphas[n * 4 + 3] = 255;
    }
    let mut textures = vec![
        (compress(&luma, w, h, Format::Bc4), Format::Bc4),
        (compress(&colour, w, h, chroma), chroma),
    ];
    if alpha {
        textures.push((compress(&alphas, w, h, Format::Bc4), Format::Bc4));
    }
    let decode = |(linear, format): &(Vec<u8>, Format)| {
        let mut out = vec![0; level.rgba.len()];
        format.decompress(linear, w, h, &mut out);
        out
    };
    let decoded_textures: Vec<Vec<u8>> = textures.iter().map(decode).collect();
    let mut decoded = blank(level);
    for (n, to) in decoded.rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let rgb = from_ycocg(
            decoded_textures[0][n * 4],
            decoded_textures[1][n * 4],
            decoded_textures[1][n * 4 + 1],
        );
        let a = if alpha {
            decoded_textures[2][n * 4]
        } else {
            255
        };
        to.copy_from_slice(&[rgb[0], rgb[1], rgb[2], a]);
    }
    let bytes = textures
        .iter()
        .flat_map(|(linear, format)| {
            codec::tiles::swizzle_blocks(linear, format.block_size(), w.div_ceil(4), h.div_ceil(4))
        })
        .collect();
    (bytes, decoded)
}

/// Uncompressed texels at `bits` per channel (0 drops the channel as opaque), with an ordered 4x4 dither when
/// `dither`; the GPU widens each channel by bit replication.
fn texels(level: &Level, bits: [u32; 4], dither: bool) -> (Vec<u8>, Level) {
    const BAYER: [f32; 16] = [
        0.0, 8.0, 2.0, 10.0, 12.0, 4.0, 14.0, 6.0, 3.0, 11.0, 1.0, 9.0, 15.0, 7.0, 13.0, 5.0,
    ];
    let w = level.width as usize;
    let mut decoded = blank(level);
    for (n, (from, to)) in level
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(decoded.rgba.as_chunks_mut::<4>().0.iter_mut())
        .enumerate()
    {
        let threshold = if dither {
            (BAYER[(n / w % 4) * 4 + n % w % 4] + 0.5) / 16.0 - 0.5
        } else {
            0.0
        };
        for c in 0..4 {
            if bits[c] == 0 {
                to[c] = 255;
                continue;
            }
            #[allow(clippy::cast_precision_loss)]
            let top = ((1u32 << bits[c]) - 1) as f32;
            let level_value = (f32::from(from[c]) * top / 255.0 + threshold)
                .round()
                .clamp(0.0, top);
            to[c] = byte(level_value * 255.0 / top);
        }
    }
    let bytes_per_texel = bits.iter().sum::<u32>().div_ceil(8) as usize;
    let mut bytes = Vec::with_capacity(decoded.rgba.len() / 4 * bytes_per_texel);
    for texel in decoded.rgba.as_chunks::<4>().0 {
        let mut word = 0u32;
        for c in (0..4).filter(|&c| bits[c] > 0) {
            word = (word << bits[c]) | (u32::from(texel[c]) >> (8 - bits[c]));
        }
        bytes.extend_from_slice(&word.to_le_bytes()[..bytes_per_texel]);
    }
    (bytes, decoded)
}

/// RGBA8 stored as each byte minus the same channel of the texel to its left (wrapping), as PNG's Sub filter: exact
/// texels, the bytes LZ4 sees differ. Memory counts the RGBA8 texture the inflate writes, not the stored deltas.
fn delta(level: &Level) -> (Vec<u8>, Level) {
    let w = level.width as usize * 4;
    let mut stored = level.rgba.clone();
    for row in stored.chunks_exact_mut(w) {
        for x in (4..w).rev() {
            row[x] = row[x].wrapping_sub(row[x - 4]);
        }
    }
    (stored, level.clone())
}
