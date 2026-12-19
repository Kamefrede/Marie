//! Writes the art benchmark's inputs and a quality report, one JSON object per line in `quality.jsonl`:
//! a `source` line per original file (its desktop decode time) and a `converted` line per derived file (its size,
//! PSNR and maximum error against the decoded original).
//!
//! `ImageMagick` encodes the JPEGs and texpresso the BC1/BC3 tiles, ffmpeg the rest and every decode back except BC's;
//! the originals decode through the `codec` crate, as the engine does.

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use serde_json::json;

/// libjpeg qualities, encoded by `ImageMagick`: ffmpeg's MJPEG encoder writes the MPEG-1 intra matrix times a scale,
/// never libjpeg's quality tables.
const JPEG_QUALITIES: [u32; 2] = [90, 95];
/// ffmpeg's colour conversions: bilinear chroma resampling with exact rounding. Its default conversion of a WebP
/// tile to RGBA lands 43 dB from libwebp's; this one lands 56 dB away, so it barely colours the JPEG figures.
pub const SWS_FLAGS: &str = "bilinear+accurate_rnd+full_chroma_int+full_chroma_inp";
/// AAC and MP3 bitrate per channel, in kbit/s.
const KBPS_PER_CHANNEL: u32 = 96;
/// H.264 High 3.1 at the source's size, 30 fps CFR, AAC-LC stereo: the encode `research/vita-port-lessons.md`
/// "Movies" records. 800x600 needs level 3.1.
const H264_ARGS: [&str; 22] = [
    "-c:v",
    "libx264",
    "-preset",
    "slow",
    "-crf",
    "20",
    "-profile:v",
    "high",
    "-level:v",
    "3.1",
    "-pix_fmt",
    "yuv420p",
    "-fps_mode",
    "cfr",
    "-r",
    "30",
    "-g",
    "60",
    "-bf",
    "2",
    "-maxrate",
    "4M",
];
const AAC_ARGS: [&str; 6] = ["-c:a", "aac", "-b:a", "128k", "-ac", "2"];
/// How far a decoded AAC or MP3 stream may lag the original: encoder delay plus decoder priming.
const MAX_AUDIO_LAG: usize = 4096;

pub fn run(out: &Path, inputs: &[PathBuf]) -> Result<(), String> {
    fs::create_dir_all(out).map_err(|error| format!("{}: {error}", out.display()))?;
    let report_path = out.join("quality.jsonl");
    let mut report = fs::File::create(&report_path)
        .map_err(|error| format!("{}: {error}", report_path.display()))?;
    for input in inputs {
        let lines = match input.extension().and_then(|extension| extension.to_str()) {
            Some("dzi") => picture(out, input)?,
            Some("ogg") => audio(out, input)?,
            Some("webm") => movie(out, input)?,
            _ => {
                return Err(format!("{}: not a .dzi, .ogg or .webm", input.display()));
            }
        };
        for line in lines {
            writeln!(report, "{line}")
                .map_err(|error| format!("{}: {error}", report_path.display()))?;
        }
    }
    Ok(())
}

fn picture(out: &Path, dzi: &Path) -> Result<Vec<serde_json::Value>, String> {
    let text = fs::read_to_string(dzi).map_err(|error| format!("{}: {error}", dzi.display()))?;
    let dir = dzi.parent().unwrap_or_else(|| Path::new("."));
    let name = stem(dzi);
    let mut lines = Vec::new();
    for (level, tile) in tile_names(&text).map_err(|error| format!("{}: {error}", dzi.display()))? {
        // A DZI lists every grid cell; cells left empty in the picture have no file.
        let Some(source) = ["webp", "png"]
            .iter()
            .map(|extension| {
                dir.join("tex")
                    .join(tile.replace('\\', "/"))
                    .with_extension(extension)
            })
            .find(|path| path.is_file())
        else {
            continue;
        };
        let tile_dir = out.join("pictures").join(&name).join(level.to_string());
        fs::create_dir_all(&tile_dir)
            .map_err(|error| format!("{}: {error}", tile_dir.display()))?;
        let tile_stem = stem(&source);
        let label = format!("pictures/{name}/{level}/{tile_stem}");
        let file = fs::read(&source).map_err(|error| format!("{}: {error}", source.display()))?;
        let extension = source
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or_default();
        let original = tile_dir.join(format!("{tile_stem}.{extension}"));
        fs::write(&original, &file).map_err(|error| format!("{}: {error}", original.display()))?;

        let mut rgba = Vec::new();
        let started = Instant::now();
        let image = match extension {
            "png" => codec::decode_png(&file, &mut rgba),
            _ => codec::decode_webp(&file, &mut rgba),
        }
        .map_err(|error| format!("{}: {error}", source.display()))?;
        let decode_us = started.elapsed().as_micros();
        let raw = tile_dir.join(format!("{tile_stem}.rgba"));
        fs::write(&raw, &rgba).map_err(|error| format!("{}: {error}", raw.display()))?;
        let translucent = rgba.as_chunks::<4>().0.iter().any(|pixel| pixel[3] != 255);
        lines.push(json!({
            "kind": "source", "file": format!("{label}.{extension}"), "bytes": file.len(),
            "width": image.width, "height": image.height, "translucent": translucent,
            "decoder": format!("codec::{extension}"), "decode_us": decode_us,
            "raw_file": format!("{label}.rgba"), "raw_bytes": rgba.len(),
        }));
        let reference = ffmpeg(&[
            "-i",
            path_arg(&original)?,
            "-f",
            "rawvideo",
            "-sws_flags",
            SWS_FLAGS,
            "-pix_fmt",
            "rgba",
            "-",
        ])?;
        let (psnr, max_error) = rgb_error(&rgba, &reference)?;
        lines.push(json!({
            "kind": "crosscheck", "file": format!("{label}.{extension}"), "against": "ffmpeg",
            "psnr_db": psnr, "max_error": max_error,
        }));

        for quality in JPEG_QUALITIES {
            lines.push(jpeg(
                &raw, &tile_dir, &tile_stem, &label, image, &rgba, quality,
            )?);
        }
        lines.push(block_compressed(
            &tile_dir,
            &tile_stem,
            &label,
            image,
            &rgba,
            translucent,
        )?);
    }
    Ok(lines)
}

/// Writes `<tile>.q<quality>.jpg` from the decoded tile with `ImageMagick`, at 4:2:0 (sceJpeg takes up to 4:2:2) and
/// alpha dropped, and measures it decoded back through ffmpeg.
fn jpeg(
    raw: &Path,
    tile_dir: &Path,
    tile_stem: &str,
    label: &str,
    image: codec::Image,
    rgba: &[u8],
    quality: u32,
) -> Result<serde_json::Value, String> {
    let jpeg = tile_dir.join(format!("{tile_stem}.q{quality}.jpg"));
    run_quietly(
        "magick",
        &[
            "-size",
            &format!("{}x{}", image.width, image.height),
            "-depth",
            "8",
            &format!("rgba:{}", path_arg(raw)?),
            "-alpha",
            "off",
            "-sampling-factor",
            "4:2:0",
            "-quality",
            &quality.to_string(),
            path_arg(&jpeg)?,
        ],
    )?;
    let file = fs::read(&jpeg).map_err(|error| format!("{}: {error}", jpeg.display()))?;
    let back = ffmpeg(&[
        "-i",
        path_arg(&jpeg)?,
        "-f",
        "rawvideo",
        "-sws_flags",
        SWS_FLAGS,
        "-pix_fmt",
        "rgba",
        "-",
    ])?;
    let (psnr, max_error) = rgb_error(rgba, &back)?;
    Ok(json!({
        "kind": "converted", "file": format!("{label}.q{quality}.jpg"), "bytes": file.len(),
        "encoder": "imagemagick", "quality": quality, "sampling": "4:2:0",
        "luma_dqt_zigzag_first8": luma_dqt_first8(&file), "psnr_db": psnr, "max_error": max_error,
        "alpha_lost": rgba.as_chunks::<4>().0.iter().any(|pixel| pixel[3] != 255),
    }))
}

/// The first eight entries, in file (zigzag) order, of the 8-bit DQT table 0, or `None` when there is none.
fn luma_dqt_first8(jpeg: &[u8]) -> Option<Vec<u8>> {
    let mut at = 2;
    while at + 4 <= jpeg.len() && jpeg[at] == 0xFF {
        let marker = jpeg[at + 1];
        let len = usize::from(u16::from_be_bytes([jpeg[at + 2], jpeg[at + 3]]));
        let body = jpeg.get(at + 4..at + 2 + len)?;
        if marker == 0xDB && body.first() == Some(&0) {
            return body.get(1..9).map(<[u8]>::to_vec);
        }
        if marker == 0xDA {
            return None;
        }
        at += 2 + len;
    }
    None
}

/// Writes `<tile>.bc`: the width and height as little-endian u16s, then the tile as BC3 when it has any translucent
/// texel and BC1 otherwise, its blocks swizzled by [`swizzle_blocks`], so the block count and the file size give the
/// format. Measures it decoded back.
fn block_compressed(
    tile_dir: &Path,
    tile_stem: &str,
    label: &str,
    image: codec::Image,
    rgba: &[u8],
    translucent: bool,
) -> Result<serde_json::Value, String> {
    let (width, height) = (image.width as usize, image.height as usize);
    let format = if translucent {
        texpresso::Format::Bc3
    } else {
        texpresso::Format::Bc1
    };
    let mut blocks = vec![0; format.compressed_size(width, height)];
    let started = Instant::now();
    format.compress(
        rgba,
        width,
        height,
        texpresso::Params::default(),
        &mut blocks,
    );
    let encode_ms = started.elapsed().as_millis();
    let mut back = vec![0; rgba.len()];
    format.decompress(&blocks, width, height, &mut back);
    let (psnr, max_error) = rgb_error(rgba, &back)?;
    let alpha_max_error = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(back.as_chunks::<4>().0)
        .map(|(a, b)| a[3].abs_diff(b[3]))
        .max()
        .unwrap_or(0);
    let bc = tile_dir.join(format!("{tile_stem}.bc"));
    let mut file = Vec::with_capacity(4 + blocks.len());
    for size in [image.width, image.height] {
        let size = u16::try_from(size).map_err(|_| format!("{label}: tile over 65535 px"))?;
        file.extend(size.to_le_bytes());
    }
    file.extend(swizzle_blocks(
        &blocks,
        format.compressed_size(4, 4),
        width.div_ceil(4),
        height.div_ceil(4),
    ));
    fs::write(&bc, &file).map_err(|error| format!("{}: {error}", bc.display()))?;
    Ok(json!({
        "kind": "converted", "file": format!("{label}.bc"), "bytes": file.len(),
        "encoder": "texpresso", "format": format!("{format:?}"), "encode_ms": encode_ms,
        "psnr_db": psnr, "max_error": max_error, "alpha_max_error": alpha_max_error,
    }))
}

/// Lays out `columns` x `rows` blocks of `block_bytes`, rows packed, swizzled in the power-of-two grid that holds
/// them, as a GXM swizzled texture of that size reads them; the padding blocks are zero. Real GXM samples block
/// formats only swizzled.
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

/// Each tile path in a DZI, with its level: `DZI`, `width,height`, the level count, then per level its
/// `columns,rows` line followed by one line of comma-separated tile paths per row.
fn tile_names(text: &str) -> Result<Vec<(usize, String)>, String> {
    let mut lines = text.lines().map(str::trim);
    if lines.next() != Some("DZI") {
        return Err("not a DZI".to_owned());
    }
    let _size = lines.next();
    let levels: usize = lines
        .next()
        .and_then(|line| line.parse().ok())
        .ok_or("no level count")?;
    let mut tiles = Vec::new();
    for level in 0..levels {
        let grid = lines.next().ok_or("grid line missing")?;
        let rows: usize = grid
            .split(',')
            .nth(1)
            .and_then(|rows| rows.parse().ok())
            .ok_or("grid line malformed")?;
        for _ in 0..rows {
            let row = lines.next().ok_or("tile row missing")?;
            tiles.extend(
                row.split(',')
                    .filter(|name| !name.is_empty())
                    .map(|name| (level, name.to_owned())),
            );
        }
    }
    Ok(tiles)
}

fn audio(out: &Path, ogg: &Path) -> Result<Vec<serde_json::Value>, String> {
    let file = fs::read(ogg).map_err(|error| format!("{}: {error}", ogg.display()))?;
    let audio_dir = out.join("audio");
    fs::create_dir_all(&audio_dir).map_err(|error| format!("{}: {error}", audio_dir.display()))?;
    let name = stem(ogg);
    let original = audio_dir.join(format!("{name}.ogg"));
    fs::write(&original, &file).map_err(|error| format!("{}: {error}", original.display()))?;

    let mut pcm = Vec::new();
    let started = Instant::now();
    let format = codec::decode_vorbis(&file, |samples| pcm.extend_from_slice(samples))
        .map_err(|error| format!("{}: {error}", ogg.display()))?;
    let decode_us = started.elapsed().as_micros();
    let mut lines = vec![json!({
        "kind": "source", "file": format!("audio/{name}.ogg"), "bytes": file.len(), "rate": format.rate,
        "channels": format.channels, "samples": pcm.len(), "decoder": "codec::vorbis", "decode_us": decode_us,
    })];
    let channels = format.channels.to_string();
    let rate = format.rate.to_string();
    let reference = s16(&ffmpeg(&[
        "-i",
        path_arg(&original)?,
        "-f",
        "s16le",
        "-ac",
        &channels,
        "-ar",
        &rate,
        "-",
    ])?);
    let (psnr, max_error) = pcm_error(&pcm, &reference);
    lines.push(json!({
        "kind": "crosscheck", "file": format!("audio/{name}.ogg"), "against": "ffmpeg", "psnr_db": psnr,
        "max_error": max_error, "samples": reference.len(),
    }));

    let bitrate = format!("{}k", KBPS_PER_CHANNEL * u32::from(format.channels));
    // ADTS AAC and tagless MP3: SceAudiodec takes bare frames, and a Xing or ID3 header is not one.
    for (extension, encoder_args) in [
        ("aac", ["-c:a", "aac", "-f", "adts"].as_slice()),
        (
            "mp3",
            [
                "-c:a",
                "libmp3lame",
                "-id3v2_version",
                "0",
                "-write_xing",
                "0",
                "-f",
                "mp3",
            ]
            .as_slice(),
        ),
    ] {
        let converted = audio_dir.join(format!("{name}.{extension}"));
        let mut args = vec!["-i", path_arg(&original)?, "-b:a", &bitrate];
        args.extend_from_slice(encoder_args);
        args.push(path_arg(&converted)?);
        ffmpeg(&args)?;
        let back = s16(&ffmpeg(&[
            "-i",
            path_arg(&converted)?,
            "-f",
            "s16le",
            "-ac",
            &channels,
            "-ar",
            &rate,
            "-",
        ])?);
        let channel_count = usize::from(format.channels);
        let lag = best_lag(&pcm, &back, channel_count);
        let (psnr, max_error) = pcm_error(&pcm, &back[lag * channel_count..]);
        lines.push(json!({
            "kind": "converted", "file": format!("audio/{name}.{extension}"), "bytes": file_len(&converted)?,
            "bitrate": bitrate, "lag_frames": lag, "psnr_db": psnr, "max_error": max_error,
            "frames_decoded": back.len() / channel_count, "frames_original": pcm.len() / channel_count,
        }));
    }
    Ok(lines)
}

/// Converts a `WebM` to H.264 MP4. A movie with audio keeps it as AAC. A silent movie gets two files: video only,
/// and with a silent AAC track, because whether `SceAvPlayer` plays a video-only MP4 is what the benchmark asks.
fn movie(out: &Path, webm: &Path) -> Result<Vec<serde_json::Value>, String> {
    let movie_dir = out.join("movies");
    fs::create_dir_all(&movie_dir).map_err(|error| format!("{}: {error}", movie_dir.display()))?;
    let name = stem(webm);
    let source = path_arg(webm)?;
    let has_audio = !ffprobe(&[
        "-select_streams",
        "a",
        "-show_entries",
        "stream=index",
        source,
    ])?
    .trim()
    .is_empty();
    let duration = ffprobe(&["-show_entries", "format=duration", source])?;
    let duration = duration.trim();
    let mut lines = vec![json!({
        "kind": "source", "file": format!("movies/{name}.webm"), "bytes": file_len(webm)?,
        "has_audio": has_audio, "duration_s": duration,
    })];
    let mut variants = vec![(format!("{name}.mp4"), has_audio, false)];
    if !has_audio {
        variants.push((format!("{name}.silent-aac.mp4"), true, true));
    }
    for (file, audio, silent_track) in variants {
        let converted = movie_dir.join(&file);
        let mut args = vec!["-i", source];
        if silent_track {
            // -shortest with -fps_mode cfr never ends, so -t ends the silent track at the movie's length.
            args.extend(["-f", "lavfi", "-i", "anullsrc=r=44100:cl=stereo"]);
            args.extend(["-map", "0:v", "-map", "1:a", "-t", duration]);
        }
        args.extend(H264_ARGS);
        if audio {
            args.extend(AAC_ARGS);
        } else {
            args.push("-an");
        }
        args.extend(["-movflags", "+faststart", path_arg(&converted)?]);
        ffmpeg(&args)?;
        let streams = ffprobe(&[
            "-show_entries",
            "stream=codec_name,width,height,nb_frames",
            "-of",
            "compact",
            path_arg(&converted)?,
        ])?;
        lines.push(json!({
            "kind": "converted", "file": format!("movies/{file}"), "bytes": file_len(&converted)?,
            "audio": if silent_track { "silent aac" } else if audio { "aac" } else { "none" },
            "streams": streams.lines().collect::<Vec<_>>(),
        }));
    }
    Ok(lines)
}

/// Runs ffprobe with plain, keyless output and returns its standard output.
fn ffprobe(args: &[&str]) -> Result<String, String> {
    let output = Command::new("ffprobe")
        .args(["-v", "error", "-of", "default=noprint_wrappers=1:nokey=1"])
        .args(args)
        .output()
        .map_err(|error| format!("ffprobe: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "ffprobe {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn s16(bytes: &[u8]) -> Vec<i16> {
    bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&pair| i16::from_le_bytes(pair))
        .collect()
}

/// The lag, in frames, at which `decoded` best matches `original` over their first second.
fn best_lag(original: &[i16], decoded: &[i16], channels: usize) -> usize {
    let window = (44_100 * channels).min(original.len());
    (0..=MAX_AUDIO_LAG)
        .take_while(|lag| lag * channels + window <= decoded.len())
        .min_by_key(|lag| {
            let shifted = &decoded[lag * channels..lag * channels + window];
            original[..window]
                .iter()
                .zip(shifted)
                .map(|(&a, &b)| (i64::from(a) - i64::from(b)).unsigned_abs().pow(2))
                .sum::<u64>()
        })
        .unwrap_or(0)
}

/// PSNR in dB (peak 32767) and the largest sample difference over the frames both streams hold.
fn pcm_error(original: &[i16], decoded: &[i16]) -> (f64, u32) {
    let pairs = original
        .iter()
        .zip(decoded)
        .map(|(&a, &b)| (i32::from(a) - i32::from(b)).unsigned_abs());
    error_stats(pairs, 32_767.0)
}

/// PSNR in dB (peak 255) and the largest channel difference over the colour channels, alpha ignored.
fn rgb_error(original: &[u8], decoded: &[u8]) -> Result<(f64, u32), String> {
    if original.len() != decoded.len() {
        return Err(format!(
            "decoded JPEG is {} bytes, the original {}",
            decoded.len(),
            original.len()
        ));
    }
    let pairs = original
        .as_chunks::<4>()
        .0
        .iter()
        .zip(decoded.as_chunks::<4>().0)
        .flat_map(|(a, b)| (0..3).map(move |channel| u32::from(a[channel].abs_diff(b[channel]))));
    Ok(error_stats(pairs, 255.0))
}

fn error_stats(differences: impl Iterator<Item = u32>, peak: f64) -> (f64, u32) {
    let (mut squares, mut count, mut max_error) = (0.0, 0.0, 0);
    for difference in differences {
        squares += f64::from(difference).powi(2);
        count += 1.0;
        max_error = max_error.max(difference);
    }
    let mse = squares / count;
    (10.0 * (peak * peak / mse).log10(), max_error)
}

/// Runs ffmpeg quietly, overwriting outputs, and returns its standard output.
pub fn ffmpeg(args: &[&str]) -> Result<Vec<u8>, String> {
    let mut quiet = vec!["-v", "error", "-nostdin", "-y"];
    quiet.extend_from_slice(args);
    run_quietly("ffmpeg", &quiet)
}

/// Runs a host command and returns its standard output, or its standard error when it fails.
fn run_quietly(program: &str, args: &[&str]) -> Result<Vec<u8>, String> {
    let output = Command::new(program)
        .args(args)
        .output()
        .map_err(|error| format!("{program}: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "{program} {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(output.stdout)
}

fn path_arg(path: &Path) -> Result<&str, String> {
    path.to_str()
        .ok_or_else(|| format!("{}: not UTF-8", path.display()))
}

fn file_len(path: &Path) -> Result<u64, String> {
    Ok(fs::metadata(path)
        .map_err(|error| format!("{}: {error}", path.display()))?
        .len())
}

fn stem(path: &Path) -> String {
    path.file_stem()
        .map_or_else(String::new, |stem| stem.to_string_lossy().into_owned())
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
