use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use codec::tiles::{self, Level};
use format::frames;
use format::pack::BlockFormat;
use res::picture::{self, Kind};
use res::{Source as _, Storage, Vfs};

use crate::ogg_granules::count_granules;
use crate::packs::Packs;

/// The PC game's program names this movie, and no script or list does.
const CONFIG_PREVIEW: &str = "data/screen/config/preview.webm";

/// 800x600 needs level 3.1. The PC game reads the `WebM`'s levels as full range with chroma centred at 127.5, and the
/// Vita expands BT.709 video range, so the filter maps the levels between them.
pub const H264_ARGS: [&str; 24] = [
    "-vf",
    "lutyuv=y=round(16+val*219/255):u=round(128+(val-127.5)*224/255):v=round(128+(val-127.5)*224/255)",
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
pub const AAC_ARGS: [&str; 6] = ["-c:a", "aac", "-b:a", "128k", "-ac", "2"];

pub struct Encoder {
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
}

impl Encoder {
    #[must_use]
    pub fn works(&self) -> bool {
        let encoders = self.ffmpeg(&["-encoders"]);
        encoders.is_ok_and(|list| String::from_utf8_lossy(&list).contains("libx264"))
            && run_quietly(&self.ffprobe, &["-version"]).is_ok()
    }

    pub fn ffmpeg(&self, args: &[&str]) -> Result<Vec<u8>, String> {
        let mut quiet = vec!["-v", "error", "-nostdin", "-y"];
        quiet.extend_from_slice(args);
        run_quietly(&self.ffmpeg, &quiet)
    }

    pub fn ffprobe(&self, args: &[&str]) -> Result<String, String> {
        let mut quiet = vec!["-v", "error", "-of", "default=noprint_wrappers=1:nokey=1"];
        quiet.extend_from_slice(args);
        run_quietly(&self.ffprobe, &quiet).map(|out| String::from_utf8_lossy(&out).into_owned())
    }
}

fn run_quietly(program: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let output = Command::new(program)
        .args(args)
        .output()
        .map_err(|error| crate::io_error(program, &error))?;
    if !output.status.success() {
        return Err(format!(
            "{} {}: {}",
            program.display(),
            args.join(" "),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(output.stdout)
}

/// When `pictures` is empty: every movie the script or Extra can play, and the sound page's preview.
pub fn movie_paths(vfs: &Vfs<impl Storage>, pictures: &[String]) -> Result<Vec<String>, String> {
    if !pictures.is_empty() {
        let listed: BTreeSet<String> = pictures
            .iter()
            .filter(|path| {
                Path::new(path)
                    .extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("webm"))
            })
            .cloned()
            .collect();
        return Ok(listed.into_iter().collect());
    }
    let exec = crate::script(vfs)?;
    let mut paths = BTreeSet::new();
    let list = engine::extra::MOVIE_LIST;
    let entry = vfs
        .lookup(list)
        .ok_or_else(|| format!("{list}: not in the archives"))?;
    let len = usize::try_from(entry.read_len()).map_err(|_| format!("{list}: too large"))?;
    let gallery =
        engine::extra::Gallery::new("", &String::from_utf8_lossy(&vfs.read(entry, 0, len)?));
    for src in natives::movie_sources(&exec)?
        .into_iter()
        .chain(gallery.movies)
    {
        match picture::find(&src, |path| vfs.lookup(path).is_some()) {
            Some((path, Kind::Movie)) => paths.insert(path),
            _ => {
                return Err(format!(
                    "full-screen movie {src} is not a movie in the archives"
                ));
            }
        };
    }
    if vfs.lookup(CONFIG_PREVIEW).is_some() {
        paths.insert(CONFIG_PREVIEW.to_owned());
    }
    Ok(paths.into_iter().collect())
}

#[must_use]
pub fn name(path: &str, extension: &str) -> String {
    let stem = path.rsplit_once('.').map_or(path, |(stem, _)| stem);
    format!("{}.{extension}", stem.to_lowercase())
}

/// Only a probe tells whether a movie becomes an MP4 or a frames file, so the MP4's name covers both.
#[must_use]
pub fn names(path: &str) -> Vec<String> {
    let sound = (path == CONFIG_PREVIEW).then(|| name(path, "ogg"));
    std::iter::once(name(path, "mp4")).chain(sound).collect()
}

/// A short silent movie becomes frames, which the Vita shows as a picture.
///
/// Every other one becomes an H.264 `.mp4` for `SceAvPlayer`. The Config screen's preview becomes frames and an
/// `.ogg`, which the Vita mixes without a video player.
pub fn movies(
    encoder: &Encoder,
    vfs: &Vfs<impl Storage>,
    paths: &[String],
    folder: &Path,
    packs: &Packs,
    progress: impl Fn(crate::Progress),
) -> Result<String, String> {
    let started = Instant::now();
    let (mut converted, mut skipped, mut bytes) = (0, 0, 0);
    let mut short = Vec::new();
    let webm = folder.join("movie.webm.part");
    for (done, path) in paths.iter().enumerate() {
        progress(crate::Progress::at(
            done,
            converted,
            paths.len(),
            started.elapsed(),
        ));
        let [mp4, frames, ogg] = ["mp4", "frames", "ogg"].map(|extension| name(path, extension));
        for name in [&mp4, &frames, &ogg] {
            let old = folder.join(name);
            if !packs.holds(name) && old.is_file() {
                let file = fs::read(&old).map_err(|error| crate::io_error(&old, &error))?;
                packs.append(name, &file)?;
                crate::packs::remove(&old)?;
            }
        }
        let preview = path == CONFIG_PREVIEW;
        if packs.holds(&mp4) || (packs.holds(&frames) && (!preview || packs.holds(&ogg))) {
            skipped += 1;
            continue;
        }
        let entry = vfs
            .lookup(path)
            .ok_or_else(|| format!("{path}: not in the archives"))?;
        let len = usize::try_from(entry.read_len()).map_err(|_| format!("{path}: too large"))?;
        let bytes_read = vfs.read(entry, 0, len)?;
        fs::write(&webm, bytes_read).map_err(|error| crate::io_error(&webm, &error))?;
        let mut add = |name: &str, file: &[u8]| {
            bytes += file.len();
            packs.append(name, file)
        };
        let probe = probe(encoder, &webm)?;
        if preview || probe.is_short() {
            let scaled = preview.then_some(engine::config_screen::PREVIEW_BOX);
            let (line, file) = short_movie(encoder, &webm, &probe, scaled)?;
            short.push(format!("{path}: {line}"));
            if !packs.holds(&frames) {
                add(&frames, &file)?;
            }
            if preview && probe.audio {
                add(&ogg, &copy_sound(encoder, &webm)?)?;
            }
        } else {
            add(&mp4, &encode(encoder, &webm, probe.audio)?)?;
        }
        converted += 1;
    }
    crate::packs::remove(&webm)?;
    progress(crate::Progress::at(
        paths.len(),
        converted,
        paths.len(),
        started.elapsed(),
    ));
    short.push(format!(
        "movies: {converted} converted ({bytes} bytes), {} of them short as frames, {skipped} skipped as present, {:.1} s",
        short.len(),
        started.elapsed().as_secs_f64()
    ));
    Ok(short.join("\n"))
}

pub fn list_movies(
    encoder: &Encoder,
    vfs: &Vfs<impl Storage>,
    paths: &[String],
    out: &Path,
) -> Result<(), String> {
    fs::create_dir_all(out).map_err(|error| crate::io_error(out, &error))?;
    let webm = out.join("list.webm.part");
    for path in paths {
        let entry = vfs
            .lookup(path)
            .ok_or_else(|| format!("{path}: not in the archives"))?;
        let len = usize::try_from(entry.read_len()).map_err(|_| format!("{path}: too large"))?;
        let mut bytes = vfs.read(entry, 0, len)?;
        bytes.truncate(entry.size as usize);
        fs::write(&webm, bytes).map_err(|error| crate::io_error(&webm, &error))?;
        let probe = probe(encoder, &webm)?;
        println!(
            "{path} {} B, {} us, {} frames {}x{}, sound {}",
            entry.size,
            probe.length,
            probe.times.len(),
            probe.width,
            probe.height,
            if probe.audio { "yes" } else { "no" }
        );
    }
    fs::remove_file(&webm).map_err(|error| crate::io_error(&webm, &error))
}

struct Probe {
    width: u16,
    height: u16,
    /// The loop period in us: the stated duration, or the last packet's time plus a frame when that is later.
    length: u64,
    /// In us, in file order.
    times: Vec<u64>,
    audio: bool,
}

impl Probe {
    /// Frames carry no sound.
    const fn is_short(&self) -> bool {
        self.length <= frames::SHORT_US && !self.audio
    }
}

fn probe(encoder: &Encoder, webm: &Path) -> Result<Probe, String> {
    let source = utf8(webm)?;
    let audio = !encoder
        .ffprobe(&[
            "-select_streams",
            "a",
            "-show_entries",
            "stream=index",
            source,
        ])?
        .trim()
        .is_empty();
    let size = encoder.ffprobe(&[
        "-select_streams",
        "v:0",
        "-show_entries",
        "stream=width,height",
        source,
    ])?;
    let [width, height] = parse_lines::<u16>(&size)?[..] else {
        return Err(format!("{source}: no video size"));
    };
    let times = encoder
        .ffprobe(&[
            "-select_streams",
            "v:0",
            "-show_entries",
            "packet=pts_time",
            source,
        ])?
        .lines()
        .map(micros)
        .collect::<Result<Vec<_>, _>>()?;
    let last = *times
        .last()
        .ok_or_else(|| format!("{source}: no video packets"))?;
    let stated = micros(
        encoder
            .ffprobe(&["-show_entries", "format=duration", source])?
            .trim(),
    )?;
    let length = if stated > last {
        stated
    } else {
        last + 1_000_000 / scene::MOVIE_FPS
    };
    Ok(Probe {
        width,
        height,
        length,
        times,
        audio,
    })
}

fn parse_lines<T: std::str::FromStr>(text: &str) -> Result<Vec<T>, String> {
    text.lines()
        .map(|line| {
            line.trim()
                .parse()
                .map_err(|_| format!("{line}: not a number"))
        })
        .collect()
}

fn micros(seconds: &str) -> Result<u64, String> {
    let (whole, fraction) = seconds
        .trim()
        .split_once('.')
        .unwrap_or_else(|| (seconds.trim(), ""));
    let fraction = format!("{fraction:0<6}");
    let parse = |digits: &str| {
        digits
            .parse::<u64>()
            .map_err(|_| format!("{seconds}: not seconds"))
    };
    Ok(parse(whole)? * 1_000_000 + parse(&fraction[..6])?)
}

/// The rows the screen shows and at least 2 beyond each edge for bilinear sampling, in whole BC1 blocks.
fn kept_rows(width: usize, height: usize) -> usize {
    // The area's 540 rows, a whole number.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let area = scene::AREA_HEIGHT as usize;
    let shown = (area * width).div_ceil(960);
    (shown + 4).next_multiple_of(4).min(height)
}

fn decode_planes(encoder: &Encoder, webm: &Path) -> Result<Vec<u8>, String> {
    encoder.ffmpeg(&[
        "-i",
        utf8(webm)?,
        "-map",
        "0:v:0",
        "-fps_mode",
        "passthrough",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "yuv420p",
        "-",
    ])
}

const fn planes_len(width: usize, height: usize) -> usize {
    width * height + 2 * width.div_ceil(2) * height.div_ceil(2)
}

fn planes_rgba(
    planes: &[u8],
    width: usize,
    height: usize,
    scaled: Option<(usize, usize)>,
    rgba: &mut Vec<u8>,
) {
    let (y, chroma) = planes.split_at(width * height);
    let (u, v) = chroma.split_at(chroma.len() / 2);
    let picture = codec::yuv::Planes {
        width,
        height,
        y,
        y_stride: width,
        u,
        v,
        uv_stride: width.div_ceil(2),
    };
    match scaled {
        Some((to_width, to_height)) => {
            codec::yuv::point_sample(&picture, to_width, to_height, rgba);
        }
        None => codec::yuv::to_rgba(&picture, rgba),
    }
}

#[derive(Default)]
struct Error {
    sum: u64,
    worst: u8,
    channels: u64,
}

impl Error {
    fn add(&mut self, source: &[u8], shown: &[u8]) {
        for (source, shown) in source
            .as_chunks::<4>()
            .0
            .iter()
            .zip(shown.as_chunks::<4>().0)
        {
            for channel in 0..3 {
                let error = source[channel].abs_diff(shown[channel]);
                self.sum += u64::from(error);
                self.worst = self.worst.max(error);
                self.channels += 1;
            }
        }
    }

    fn line(&self) -> String {
        #[allow(clippy::cast_precision_loss)]
        let mean = self.sum as f64 / self.channels.max(1) as f64;
        format!("mean {mean:.3} worst {}", self.worst)
    }
}

fn short_movie(
    encoder: &Encoder,
    webm: &Path,
    probe: &Probe,
    scaled: Option<(u16, u16)>,
) -> Result<(String, Vec<u8>), String> {
    let full = (usize::from(probe.width), usize::from(probe.height));
    let (width, height) = scaled.map_or(full, |(width, height)| {
        (usize::from(width), usize::from(height))
    });
    let raw = decode_planes(encoder, webm)?;
    let frame_len = planes_len(full.0, full.1);
    let decoded = raw.len() / frame_len;
    if raw.len() % frame_len != 0 || decoded != probe.times.len() {
        return Err(format!(
            "{}: {decoded} frames decoded ({} B) for {} packets",
            webm.display(),
            raw.len(),
            probe.times.len()
        ));
    }
    let kept = if scaled.is_some() {
        height
    } else {
        kept_rows(width, height)
    };
    let first_row = (height - kept) / 2;
    let columns = width.div_ceil(4);
    let rows = kept.div_ceil(4);
    let frame_bytes = columns.next_power_of_two() * rows.next_power_of_two() * 8;
    let header = frames::Frames {
        width: u16::try_from(width).map_err(|_| "over 65,535 columns")?,
        height: u16::try_from(kept).map_err(|_| "over 65,535 rows")?,
        length: probe.length,
        times: probe.times.clone(),
        frame_bytes: u32::try_from(frame_bytes).map_err(|_| "a frame over 4 GiB")?,
    };
    let mut file = header.header();
    let mut bc1 = Error::default();
    let mut rgba = Vec::new();
    for planes in raw.chunks_exact(frame_len) {
        planes_rgba(
            planes,
            full.0,
            full.1,
            scaled.map(|_| (width, height)),
            &mut rgba,
        );
        let band = first_row * width * 4..(first_row + kept) * width * 4;
        let level = Level {
            width: u32::try_from(width).map_err(|_| "over 4 Gi columns")?,
            height: u32::try_from(kept).map_err(|_| "over 4 Gi rows")?,
            rgba: rgba[band].to_vec(),
        };
        let linear = crate::level::level_blocks(&level, BlockFormat::Bc1);
        let [shown, _] = crate::level::reference(&[level.clone(), tiles::box_level(&level)], false);
        bc1.add(&level.rgba, &shown.rgba);
        file.extend(tiles::swizzle_blocks(&linear, 8, columns, rows));
    }
    let line = format!(
        "{} frames {width}x{kept} kept of {}x{}, length {} us, {} B, frame {frame_bytes} B, BC1 error {}",
        probe.times.len(),
        probe.width,
        probe.height,
        probe.length,
        file.len(),
        bc1.line(),
    );
    Ok((line, file))
}

/// Not encoded again. Page positions are counted from the packets, so no decoder trims samples mid-stream.
fn copy_sound(encoder: &Encoder, webm: &Path) -> Result<Vec<u8>, String> {
    let ogg = webm.with_extension("ogg.part");
    encoder.ffmpeg(&[
        "-i",
        utf8(webm)?,
        "-map",
        "0:a:0",
        "-c:a",
        "copy",
        // Without it the stream's serial number is random, and no two runs write the same bytes.
        "-fflags",
        "+bitexact",
        "-f",
        "ogg",
        utf8(&ogg)?,
    ])?;
    count_granules(&take(&ogg)?).map_err(|error| format!("{}: {error}", webm.display()))
}

fn encode(encoder: &Encoder, webm: &Path, has_audio: bool) -> Result<Vec<u8>, String> {
    let mp4 = webm.with_extension("mp4.part");
    let mut args = vec!["-i", utf8(webm)?];
    args.extend(H264_ARGS);
    if has_audio {
        args.extend(AAC_ARGS);
    } else {
        args.push("-an");
    }
    args.extend(["-movflags", "+faststart", "-f", "mp4", utf8(&mp4)?]);
    encoder.ffmpeg(&args)?;
    take(&mp4)
}

fn take(path: &Path) -> Result<Vec<u8>, String> {
    let file = fs::read(path).map_err(|error| crate::io_error(path, &error))?;
    crate::packs::remove(path)?;
    Ok(file)
}

fn utf8(path: &Path) -> Result<&str, String> {
    path.to_str()
        .ok_or_else(|| format!("{}: not UTF-8", path.display()))
}

#[cfg(test)]
mod tests {
    use super::{Encoder, copy_sound, kept_rows, micros, probe, short_movie};

    fn encoder() -> Encoder {
        Encoder {
            ffmpeg: "ffmpeg".into(),
            ffprobe: "ffprobe".into(),
        }
    }

    #[test]
    fn keeps_the_rows_the_picture_area_shows() {
        assert_eq!(kept_rows(800, 600), 456);
        assert_eq!(kept_rows(960, 540), 540);
        assert_eq!(micros("1.666000"), Ok(1_666_000));
        assert_eq!(micros("0.033"), Ok(33_000));
    }

    #[test]
    fn a_short_movie_becomes_its_frames_at_the_webms_times() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-scratch/short-movie");
        std::fs::create_dir_all(&dir).unwrap();
        let webm = dir.join("short.webm");
        encoder()
            .ffmpeg(&[
                "-f",
                "lavfi",
                "-i",
                "testsrc=size=64x96:rate=30",
                "-t",
                "0.4",
                "-c:v",
                "libvpx",
                "-f",
                "webm",
                webm.to_str().unwrap(),
            ])
            .unwrap();
        let probe = probe(&encoder(), &webm).unwrap();
        assert_eq!(probe.times.len(), 12);
        assert!(probe.is_short());
        assert!(
            !super::Probe {
                audio: true,
                ..super::probe(&encoder(), &webm).unwrap()
            }
            .is_short()
        );
        let (_, file) = short_movie(&encoder(), &webm, &probe, None).unwrap();
        let frames = format::frames::Frames::parse(&file, file.len()).unwrap();
        assert_eq!(frames.times, probe.times);
        assert_eq!(frames.times[..3], [0, 33_000, 67_000]);
        assert_eq!(frames.length, probe.length);
        assert_eq!((frames.width, frames.height), (64, 40));
        // 16 x 10 blocks stored in a 16 x 16 grid.
        assert_eq!(frames.frame_bytes, 16 * 16 * 8);
        assert_eq!(file.len(), frames.data_offset() + 12 * 16 * 16 * 8);
        let frame = |n: usize| {
            let start = frames.data_offset() + n * frames.frame_bytes as usize;
            &file[start..start + frames.frame_bytes as usize]
        };
        assert_ne!(frame(0), frame(6));
    }

    #[test]
    fn the_preview_becomes_frames_at_its_box_and_its_sound_an_ogg() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-scratch/preview-movie");
        std::fs::create_dir_all(&dir).unwrap();
        let webm = dir.join("preview.webm");
        encoder()
            .ffmpeg(&[
                "-f",
                "lavfi",
                "-i",
                "testsrc=size=800x600:rate=30",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:sample_rate=44100",
                "-t",
                "0.4",
                "-c:v",
                "libvpx",
                "-c:a",
                "libvorbis",
                "-f",
                "webm",
                webm.to_str().unwrap(),
            ])
            .unwrap();
        let probe = probe(&encoder(), &webm).unwrap();
        assert!(probe.audio);
        let scaled = Some(engine::config_screen::PREVIEW_BOX);
        let (_, file) = short_movie(&encoder(), &webm, &probe, scaled).unwrap();
        let frames = format::frames::Frames::parse(&file, file.len()).unwrap();
        assert_eq!((frames.width, frames.height), (144, 82));
        assert_eq!(frames.times, probe.times);
        // 36 x 21 blocks stored in a 64 x 32 grid.
        assert_eq!(frames.frame_bytes, 64 * 32 * 8);
        assert_eq!(file.len(), frames.data_offset() + 12 * 64 * 32 * 8);
        let sound = copy_sound(&encoder(), &webm).unwrap();
        let again = copy_sound(&encoder(), &webm).unwrap();
        assert!(sound == again, "a resumed run ends in the same bytes");
        let ogg = dir.join("preview.ogg");
        std::fs::write(&ogg, sound).unwrap();
        let codec = encoder()
            .ffprobe(&["-show_entries", "stream=codec_name", ogg.to_str().unwrap()])
            .unwrap();
        assert_eq!(codec.trim(), "vorbis");
    }

    fn decode_webm(webm: &std::path::Path) -> Vec<i16> {
        let file = std::fs::read(webm).unwrap();
        let mut samples = Vec::new();
        codec::decode_vorbis(&file, 44_100, |packet| samples.extend_from_slice(packet)).unwrap();
        samples
    }

    fn stream_ogg(ogg: &std::path::Path) -> Vec<i16> {
        let file = std::fs::read(ogg).unwrap();
        let mut stream = codec::VorbisStream::new(44_100);
        let mut samples = Vec::new();
        for chunk in file.chunks(4_096) {
            stream.push(chunk);
            stream
                .decode(|packet| samples.extend_from_slice(packet))
                .unwrap();
        }
        stream.finish();
        assert!(
            stream
                .decode(|packet| samples.extend_from_slice(packet))
                .unwrap()
        );
        samples
    }

    /// Noise bursts over silence make libvorbis switch between short and long blocks, whose packets ffmpeg's
    /// millisecond times miscount.
    #[test]
    fn the_previews_ogg_holds_every_sample_of_its_webm() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-scratch/preview-ogg");
        std::fs::create_dir_all(&dir).unwrap();
        let webm = dir.join("bursts.webm");
        encoder().ffmpeg(&[
            "-f",
            "lavfi",
            "-i",
            "aevalsrc=if(lt(mod(t\\,0.37)\\,0.04)\\,random(0)*2-1\\,0)|if(lt(mod(t\\,0.29)\\,0.03)\\,random(1)*2-1\\,0):s=44100:d=6",
            "-c:a",
            "libvorbis",
            "-f",
            "webm",
            webm.to_str().unwrap(),
        ])
        .unwrap();
        let ogg = dir.join("bursts.ogg");
        std::fs::write(&ogg, copy_sound(&encoder(), &webm).unwrap()).unwrap();

        let expected = decode_webm(&webm);
        let installed = stream_ogg(&ogg);
        assert_eq!(installed.len(), expected.len());
        assert!(installed == expected, "the samples differ");
    }
}
