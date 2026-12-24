//! The movies: each `WebM` the script or Extra can play, converted by an `FFmpeg` program the caller names.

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

/// The sound page's movie preview: the exe fills `sound.svg`'s `moviepreview` box with
/// `<m:movie id='preview' ... xlink:href='preview.webm' loop='false'>`, a path beside the page.
const CONFIG_PREVIEW: &str = "data/screen/config/preview.webm";

/// H.264 High 3.1 at the source's size, 30 fps CFR, AAC-LC stereo: the encode `research/vita-port-lessons.md`
/// "Movies" records.
///
/// 800x600 needs level 3.1. The filter maps each level into 16-235 and chroma 16-240 about 127.5:
/// the PC's `data/shader/yuv.fx` reads the `WebM`'s levels as full range with chroma centred at 127.5, and the Vita's
/// `YVU420P2_CSC1` expands BT.709 video range, so CSC1 of the mapped levels is the PC's picture.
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

/// The `FFmpeg` programs that decode the `WebM`s and encode the MP4s: H.264 through libx264, AAC. Which build ships is
/// the caller's choice; the install bundles none.
pub struct Encoder {
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
}

impl Encoder {
    /// Whether both programs start and this `FFmpeg` can encode the Vita's H.264.
    #[must_use]
    pub fn works(&self) -> bool {
        let encoders = self.ffmpeg(&["-encoders"]);
        encoders.is_ok_and(|list| String::from_utf8_lossy(&list).contains("libx264"))
            && run_quietly(&self.ffprobe, &["-version"]).is_ok()
    }

    /// Runs ffmpeg quietly, overwriting outputs, and returns its standard output.
    ///
    /// # Errors
    /// When ffmpeg cannot start or fails; the error holds its standard error.
    pub fn ffmpeg(&self, args: &[&str]) -> Result<Vec<u8>, String> {
        let mut quiet = vec!["-v", "error", "-nostdin", "-y"];
        quiet.extend_from_slice(args);
        run_quietly(&self.ffmpeg, &quiet)
    }

    /// Runs ffprobe with one bare value per line and returns its output.
    ///
    /// # Errors
    /// When ffprobe cannot start or fails.
    pub fn ffprobe(&self, args: &[&str]) -> Result<String, String> {
        let mut quiet = vec!["-v", "error", "-of", "default=noprint_wrappers=1:nokey=1"];
        quiet.extend_from_slice(args);
        run_quietly(&self.ffprobe, &quiet).map(|out| String::from_utf8_lossy(&out).into_owned())
    }
}

/// Runs `program` and returns its standard output, or its standard error when it fails.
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

/// The listed `.webm` paths, sorted and without repeats.
///
/// With no list: every full-screen movie the script can play (`natives::movie_sources`), every movie of Extra's movie tab
/// (`movie.csv`), which holds every movie a story `<cg>` or `<layer>` names (movies-4: 900 sources), and the sound
/// page's preview.
///
/// # Errors
/// When the script, Extra's movie list or a movie it names is not in the archives.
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

/// Converts each listed `.webm` for the Vita.
///
/// A silent movie of [`frames::SHORT_US`] or less becomes its frames at
/// `<out>/<archive path>.frames` ([`short_movie`]), which the Vita shows as a picture; every other one becomes H.264 MP4
/// at `<out>/<archive path>.mp4`, which `SceAvPlayer` plays: the encode `tools bench-prep` measured on hardware
/// (`research/vita-port-lessons.md`, "Movies"). Audio becomes AAC; a silent movie stays video only. Config's preview
/// becomes its frames at [`engine::config_screen::PREVIEW_BOX`] and its sound the `WebM`'s own Vorbis track at `<out>/<archive path>.ogg`,
/// which the Vita mixes with no player. Returns the summary lines.
///
/// # Errors
/// When a movie cannot be read, probed or converted, or a file cannot be written.
pub fn movies(
    encoder: &Encoder,
    vfs: &Vfs<impl Storage>,
    paths: &[String],
    out: &Path,
    progress: impl Fn(crate::Progress),
) -> Result<String, String> {
    let started = Instant::now();
    let (mut converted, mut skipped, mut bytes) = (0, 0, 0);
    let mut short = Vec::new();
    for (done, path) in paths.iter().enumerate() {
        progress(crate::Progress::at(
            done,
            converted,
            paths.len(),
            started.elapsed(),
        ));
        let mp4 = out.join(path).with_extension("mp4");
        let frames_path = out.join(path).with_extension("frames");
        let ogg = out.join(path).with_extension("ogg");
        let preview = path == CONFIG_PREVIEW;
        if mp4.exists() || (frames_path.exists() && (!preview || ogg.exists())) {
            skipped += 1;
            continue;
        }
        let entry = vfs
            .lookup(path)
            .ok_or_else(|| format!("{path}: not in the archives"))?;
        let len = usize::try_from(entry.read_len()).map_err(|_| format!("{path}: too large"))?;
        let webm = mp4.with_extension("webm.part");
        if let Some(dir) = mp4.parent() {
            fs::create_dir_all(dir).map_err(|error| crate::io_error(dir, &error))?;
        }
        let mut bytes_read = vfs.read(entry, 0, len)?;
        bytes_read.truncate(entry.size as usize);
        fs::write(&webm, bytes_read).map_err(|error| crate::io_error(&webm, &error))?;
        let result = probe(encoder, &webm).and_then(|probe| {
            if preview {
                let line = short_movie(
                    encoder,
                    &webm,
                    &probe,
                    &frames_path,
                    Some(engine::config_screen::PREVIEW_BOX),
                )?;
                if probe.audio {
                    copy_sound(encoder, &webm, &ogg)?;
                }
                short.push(format!("{path}: {line}"));
                Ok(frames_path.clone())
            } else if probe.is_short() {
                let line = short_movie(encoder, &webm, &probe, &frames_path, None)?;
                short.push(format!("{path}: {line}"));
                Ok(frames_path.clone())
            } else {
                encode(encoder, &webm, &mp4, probe.audio).map(|()| mp4.clone())
            }
        });
        fs::remove_file(&webm).map_err(|error| crate::io_error(&webm, &error))?;
        let written = result?;
        bytes += fs::metadata(&written)
            .map_err(|error| crate::io_error(&written, &error))?
            .len();
        converted += 1;
    }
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

/// Prints a line per movie: its archive path, bytes, length in microseconds, frames and sound.
///
/// # Errors
/// When a movie cannot be read or probed.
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

/// What [`movies`] needs of a `WebM` before it picks frames or an encode.
struct Probe {
    width: u16,
    height: u16,
    /// The loop period in microseconds by the desktop player's rule: the stated duration, or the last packet's time
    /// plus a frame when the stated one is not past it.
    length: u64,
    /// The video packets' times in microseconds, in file order.
    times: Vec<u64>,
    audio: bool,
}

impl Probe {
    /// Whether the movie becomes frames. One with sound keeps the player: the frames carry none.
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

/// Seconds as ffprobe prints them, to whole microseconds.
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

/// The rows of a movie `width` x `height` that [`frames::Frames`] keeps: the centred band [`engine::place_movie`]
/// shows in the 540-row picture area, and 2 rows or more beyond each edge for bilinear sampling, in whole BC1 blocks.
/// The rest lies off the screen.
fn kept_rows(width: usize, height: usize) -> usize {
    // The area's 540 rows, a whole number.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let area = scene::AREA_HEIGHT as usize;
    let shown = (area * width).div_ceil(960);
    (shown + 4).next_multiple_of(4).min(height)
}

/// Decodes `webm`'s video to `yuv420p` frames at its own size.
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

/// One frame's `planes` (`width` x `height`) to RGBA, or with `scaled` [`codec::yuv::point_sample`]d to that box.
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

/// Mean and worst channel error, red to blue.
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

/// Writes the movie `webm` as [`frames::Frames`]: each frame ffmpeg decodes, through `yuv.fx`'s matrix
/// ([`codec::yuv`], as the desktop draws it), in swizzled BC1 blocks. A full-screen short movie keeps its
/// [`kept_rows`]: an 800x600 one keeps 456 rows, 1024x512 stored, 256 KiB a frame, where the whole frame pads to
/// 1024x1024. With `scaled`, every frame is [`codec::yuv::point_sample`]d to that size, all its rows kept: Config's preview at
/// [`engine::config_screen::PREVIEW_BOX`]. Returns the line [`movies`] reports for it: the frame count, the file's bytes, BC1's mean and worst
/// channel error over all frames.
fn short_movie(
    encoder: &Encoder,
    webm: &Path,
    probe: &Probe,
    out: &Path,
    scaled: Option<(u16, u16)>,
) -> Result<String, String> {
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
    // Written beside the final name, then renamed, so an interrupted run leaves no frames file a rerun would skip.
    let partial = out.with_extension("frames.part");
    fs::write(&partial, &file).map_err(|error| crate::io_error(&partial, &error))?;
    fs::rename(&partial, out).map_err(|error| crate::io_error(out, &error))?;
    Ok(format!(
        "{} frames {width}x{kept} kept of {}x{}, length {} us, {} B, frame {frame_bytes} B, BC1 error {}",
        probe.times.len(),
        probe.width,
        probe.height,
        probe.length,
        file.len(),
        bc1.line(),
    ))
}

/// Copies `webm`'s sound track, Vorbis, into an Ogg file at `ogg`, not encoded again, with each page's granule
/// position counted from its packets so no decoder trims samples mid-stream.
fn copy_sound(encoder: &Encoder, webm: &Path, ogg: &Path) -> Result<(), String> {
    let partial = ogg.with_extension("ogg.part");
    encoder.ffmpeg(&[
        "-i",
        utf8(webm)?,
        "-map",
        "0:a:0",
        "-c:a",
        "copy",
        "-f",
        "ogg",
        utf8(&partial)?,
    ])?;
    let remuxed = fs::read(&partial).map_err(|error| crate::io_error(&partial, &error))?;
    let counted =
        count_granules(&remuxed).map_err(|error| format!("{}: {error}", webm.display()))?;
    fs::write(&partial, counted).map_err(|error| crate::io_error(&partial, &error))?;
    fs::rename(&partial, ogg).map_err(|error| crate::io_error(ogg, &error))
}

fn encode(encoder: &Encoder, webm: &Path, mp4: &Path, has_audio: bool) -> Result<(), String> {
    let source = utf8(webm)?;
    // Written beside the final name, then renamed, so an interrupted run leaves no MP4 a rerun would skip.
    let partial: PathBuf = mp4.with_extension("mp4.part");
    let mut args = vec!["-i", source];
    args.extend(H264_ARGS);
    if has_audio {
        args.extend(AAC_ARGS);
    } else {
        args.push("-an");
    }
    args.extend(["-movflags", "+faststart", "-f", "mp4", utf8(&partial)?]);
    encoder.ffmpeg(&args)?;
    fs::rename(&partial, mp4).map_err(|error| crate::io_error(mp4, &error))
}

fn utf8(path: &Path) -> Result<&str, String> {
    path.to_str()
        .ok_or_else(|| format!("{}: not UTF-8", path.display()))
}

#[cfg(test)]
mod tests {
    use super::{Encoder, copy_sound, kept_rows, micros, probe, short_movie};

    /// The `FFmpeg` on `PATH`.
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

    /// A short `WebM` made by ffmpeg becomes one frame per video packet, at the packets' times, with the stated length.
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
        let out = dir.join("short.frames");
        short_movie(&encoder(), &webm, &probe, &out, None).unwrap();
        let file = std::fs::read(&out).unwrap();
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

    /// Config's preview becomes frames at its box on the display, all rows kept, and its sound the `WebM`'s own Vorbis
    /// track in an Ogg file.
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
        let out = dir.join("preview.frames");
        short_movie(
            &encoder(),
            &webm,
            &probe,
            &out,
            Some(engine::config_screen::PREVIEW_BOX),
        )
        .unwrap();
        let file = std::fs::read(&out).unwrap();
        let frames = format::frames::Frames::parse(&file, file.len()).unwrap();
        assert_eq!((frames.width, frames.height), (144, 82));
        assert_eq!(frames.times, probe.times);
        // 36 x 21 blocks stored in a 64 x 32 grid.
        assert_eq!(frames.frame_bytes, 64 * 32 * 8);
        assert_eq!(file.len(), frames.data_offset() + 12 * 64 * 32 * 8);
        let ogg = dir.join("preview.ogg");
        copy_sound(&encoder(), &webm, &ogg).unwrap();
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

    /// The Vita's decoder, fed the installed Ogg, gives the `WebM`'s own track sample for sample. Noise bursts over
    /// silence make libvorbis switch between short and long blocks, whose packets ffmpeg's millisecond times miscount.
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
        copy_sound(&encoder(), &webm, &ogg).unwrap();

        let expected = decode_webm(&webm);
        let installed = stream_ogg(&ogg);
        assert_eq!(installed.len(), expected.len());
        assert!(installed == expected, "the samples differ");
    }
}
