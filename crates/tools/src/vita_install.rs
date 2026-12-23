//! `vita-install` and `vita-install-check`: the install crate's picture conversion and its decode check, timed.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use codec::tiles::{self, Level};
use format::exec::Exec;
use format::frames;
use format::pack::BlockFormat;
use format::svg;
use format::tf::Transform;
use res::picture::{self, Kind};
use res::{Source, Storage, Vfs};

use crate::bench_prep::{AAC_ARGS, H264_ARGS, ffmpeg, ffprobe};
use crate::ogg_granules::count_granules;

pub struct Options {
    /// Convert every `stride`-th DZI only; 1 converts them all.
    pub stride: usize,
    pub check: bool,
    /// Convert only these DZIs and movies (archive paths, from `--picture` or a `--pictures` file with one per line, as
    /// `marie`'s `pictures.txt`); empty converts every DZI and every full-screen movie the script can play.
    pub pictures: Vec<String>,
    /// List each movie's length, size and sound, and convert nothing.
    pub list_movies: bool,
}

impl Options {
    pub fn parse(flags: &[String]) -> Result<Self, String> {
        let mut options = Self {
            stride: 1,
            check: false,
            pictures: Vec::new(),
            list_movies: false,
        };
        let mut flags = flags.iter();
        while let Some(flag) = flags.next() {
            match flag.as_str() {
                "--check" => options.check = true,
                "--list-movies" => options.list_movies = true,
                "--every" => {
                    options.stride = flags
                        .next()
                        .and_then(|stride| stride.parse().ok())
                        .filter(|&stride| stride > 0)
                        .ok_or("--every takes a positive count")?;
                }
                "--picture" => options
                    .pictures
                    .push(flags.next().ok_or("--picture takes a DZI path")?.clone()),
                "--pictures" => {
                    let list = flags.next().ok_or("--pictures takes a file")?;
                    let text = std::fs::read_to_string(list)
                        .map_err(|error| format!("{list}: {error}"))?;
                    let before = options.pictures.len();
                    options.pictures.extend(
                        text.lines()
                            .filter(|line| !line.is_empty())
                            .map(str::to_owned),
                    );
                    // An empty list would otherwise mean "convert every picture".
                    if options.pictures.len() == before {
                        return Err(format!("{list} lists no pictures"));
                    }
                }
                _ => return Err(format!("unknown flag {flag}")),
            }
        }
        Ok(options)
    }
}

pub fn run(steam_dir: &Path, data4: &Path, out: &Path, options: &Options) -> Result<(), String> {
    let started = Instant::now();
    let vfs = install::mount(steam_dir, data4)?;
    if options.list_movies {
        return list_movies(&vfs, &movie_paths(&vfs, &options.pictures)?, out);
    }
    let mut jobs = install::jobs(&vfs, options.stride, &options.pictures)?;
    let blurred = blurred_jobs(&vfs, &options.pictures)?;
    println!("{} blurred pictures", blurred.len());
    jobs.extend(blurred);
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    println!(
        "mounted, {} pack jobs, {threads} threads, {:.1} s",
        jobs.len(),
        started.elapsed().as_secs_f64()
    );
    let started = Instant::now();
    let summary = if options.check {
        install::check(&vfs, &jobs, out, threads)
    } else {
        install::convert(&vfs, &jobs, out, threads)?
    };
    println!(
        "{}: {} packs ({} tiles), {} skipped as present, {} failed, {:.1} s",
        if options.check {
            "checked"
        } else {
            "converted"
        },
        summary.done,
        summary.tiles,
        summary.skipped,
        summary.failed.len(),
        started.elapsed().as_secs_f64()
    );
    let movies = movies(&vfs, &movie_paths(&vfs, &options.pictures)?, out)?;
    for failure in &summary.failed {
        eprintln!("{failure}");
    }
    if summary.failed.is_empty() {
        println!("{movies}");
        Ok(())
    } else {
        Err(format!("{} packs failed", summary.failed.len()))
    }
}

const EXEC: &str = "data/system/exec.dat";
/// The sound page's movie preview: the exe fills `sound.svg`'s `moviepreview` box with
/// `<m:movie id='preview' ... xlink:href='preview.webm' loop='false'>`, a path beside the page.
const CONFIG_PREVIEW: &str = "data/screen/config/preview.webm";

fn exec(vfs: &Vfs<impl Storage>) -> Result<Exec, String> {
    let entry = vfs
        .lookup(EXEC)
        .ok_or_else(|| format!("{EXEC}: not in the archives"))?;
    let len = usize::try_from(entry.read_len()).map_err(|_| format!("{EXEC}: too large"))?;
    Exec::parse(&vfs.read(entry, 0, len)?).map_err(|error| format!("{EXEC}: {error}"))
}

/// A pack job per (DZI, blur amount) pair [`blur_pairs`] finds, only the listed DZIs' or pictures' when `pictures` is
/// not empty.
/// A pair whose picture has no DZI (`black`, a PNG) is left out: the engine draws it sharp.
fn blurred_jobs(vfs: &Vfs<impl Storage>, pictures: &[String]) -> Result<Vec<install::Job>, String> {
    let mut jobs = Vec::new();
    for (name, amount) in blur_pairs(&exec(vfs)?) {
        let Some((path, dzi)) = blurred_dzi(vfs, &name)? else {
            continue;
        };
        if !pictures.is_empty()
            && !pictures.iter().any(|listed| {
                listed.eq_ignore_ascii_case(&dzi) || listed.eq_ignore_ascii_case(&path)
            })
        {
            continue;
        }
        let blur = amount
            .parse()
            .map_err(|_| format!("blur amount {amount} of {name} is not a number"))?;
        jobs.push(install::Job {
            dzi,
            level: 0,
            blur: Some(blur),
        });
    }
    Ok(jobs)
}

/// The DZI picture `name` blurs: itself, or a picture SVG's one image, which the PC blurs (`<image>.dzi@filter`)
/// before the SVG places it, after the picture's own archive path. `None` for a fill or a PNG, which the engine draws
/// sharp.
fn blurred_dzi(vfs: &Vfs<impl Storage>, name: &str) -> Result<Option<(String, String)>, String> {
    let Some((path, kind)) = picture::find(name, |path| vfs.lookup(path).is_some()) else {
        return Ok(None);
    };
    match kind {
        Kind::Dzi => Ok(Some((path.clone(), path))),
        Kind::Svg => {
            let entry = vfs.lookup(&path).ok_or_else(|| format!("{path}: gone"))?;
            let len =
                usize::try_from(entry.read_len()).map_err(|_| format!("{path}: too large"))?;
            let bytes = vfs.read(entry, 0, len)?;
            if bytes.windows(8).any(|window| window == b"<animate") {
                return Err(format!("{path}: blurred, but animated"));
            }
            let shape = svg::picture(&bytes, Transform::IDENTITY)
                .ok_or_else(|| format!("{path}: blurred, but not one picture"))?;
            let svg::Picture::Image { href, .. } = shape else {
                return Ok(None);
            };
            let dir = path.rsplit_once('/').map_or("", |(dir, _)| dir);
            let dzi = format!("{dir}/{}", href.trim_start_matches("./"));
            Ok(Some((path, dzi)))
        }
        Kind::Png | Kind::Movie => Ok(None),
    }
}

/// Each (picture, blur amount) pair the script can show, read in code order: a `MALIE_CGFILTER` call whose literal is
/// `blur <n>` blurs the last `<cg>` named before it and every `<cg>` named after it until the next call. **Assumed**:
/// code order is play order (picture-filters-7 counted 28 pairs this way; unverified where a label starts under a
/// blur).
fn blur_pairs(exec: &Exec) -> BTreeSet<(String, String)> {
    let Some(filter) = exec.function("MALIE_CGFILTER") else {
        return BTreeSet::new();
    };
    let text = |offset: u32| {
        exec.data_utf16(offset)
            .map_or_else(String::new, |units| String::from_utf16_lossy(&units))
    };
    let code = &exec.code;
    let id = filter.id.to_le_bytes();
    let mut pairs = BTreeSet::new();
    let mut shown = None;
    let mut blur: Option<String> = None;
    for at in 0..code.len().saturating_sub(5) {
        let string = match code[at] {
            0x0C => Some(u32::from_le_bytes([
                code[at + 1],
                code[at + 2],
                code[at + 3],
                code[at + 4],
            ])),
            0x0A => Some(u32::from(u16::from_le_bytes([code[at + 1], code[at + 2]]))),
            _ => None,
        };
        for name in string.map(text).as_deref().map_or_else(Vec::new, cg_names) {
            if let Some(amount) = &blur {
                pairs.insert((name.clone(), amount.clone()));
            }
            shown = Some(name);
        }
        if code[at] != 0x2D || code[at + 1..at + 5] != id {
            continue;
        }
        let literal = [
            (at >= 5 && code[at - 5] == 0x0C).then(|| {
                u32::from_le_bytes([code[at - 4], code[at - 3], code[at - 2], code[at - 1]])
            }),
            (at >= 3 && code[at - 3] == 0x0A)
                .then(|| u32::from(u16::from_le_bytes([code[at - 2], code[at - 1]]))),
            (at >= 2 && code[at - 2] == 0x09).then(|| u32::from(code[at - 1])),
        ]
        .into_iter()
        .flatten()
        .map(text)
        .find(|literal| {
            literal.is_empty()
                || ["col ", "blur ", "inv "]
                    .iter()
                    .any(|kind| literal.starts_with(kind))
        })
        .unwrap_or_default();
        blur = literal
            .strip_prefix("blur ")
            .map(|amount| amount.trim().to_owned());
        if let (Some(amount), Some(name)) = (&blur, &shown) {
            pairs.insert((name.clone(), amount.clone()));
        }
    }
    pairs.retain(|(name, _)| name != "black");
    pairs
}

/// The `src` of every `<cg` tag in `text`.
fn cg_names(text: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("<cg") {
        let tag = &rest[start
            ..rest[start..]
                .find('>')
                .map_or(rest.len(), |end| start + end)];
        if let Some(src) = tag.find("src=") {
            let value = tag[src + 4..].trim_start_matches(['\'', '"']);
            let end = value.find(['\'', '"', ' ', '>']).unwrap_or(value.len());
            names.push(value[..end].to_owned());
        }
        rest = &rest[start + 3..];
    }
    names
}

/// The listed `.webm` paths, sorted and without repeats.
///
/// With no list: every full-screen movie the script can play (`natives::movie_sources`), every movie of Extra's movie tab
/// (`movie.csv`), which holds every movie a story `<cg>` or `<layer>` names (movies-4: 900 sources), and the sound
/// page's preview.
fn movie_paths(vfs: &Vfs<impl Storage>, pictures: &[String]) -> Result<Vec<String>, String> {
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
    let exec = exec(vfs)?;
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

/// Converts each listed `.webm` for the Vita. A silent movie of [`frames::SHORT_US`] or less becomes its frames at
/// `<out>/<archive path>.frames` ([`short_movie`]), which the Vita shows as a picture; every other one becomes H.264 MP4
/// at `<out>/<archive path>.mp4`, which `SceAvPlayer` plays: the encode `tools bench-prep` measured on hardware
/// (`research/vita-port-lessons.md`, "Movies"). Audio becomes AAC; a silent movie stays video only. Config's preview
/// becomes its frames at [`engine::config_screen::PREVIEW_BOX`] and its sound the `WebM`'s own Vorbis track at `<out>/<archive path>.ogg`,
/// which the Vita mixes with no player. Returns the summary lines.
fn movies(vfs: &Vfs<impl Storage>, paths: &[String], out: &Path) -> Result<String, String> {
    let started = Instant::now();
    let (mut converted, mut skipped, mut bytes) = (0, 0, 0);
    let mut short = Vec::new();
    for path in paths {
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
            fs::create_dir_all(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
        }
        let mut bytes_read = vfs.read(entry, 0, len)?;
        bytes_read.truncate(entry.size as usize);
        fs::write(&webm, bytes_read).map_err(|error| format!("{}: {error}", webm.display()))?;
        let result = probe(&webm).and_then(|probe| {
            if preview {
                let line = short_movie(
                    &webm,
                    &probe,
                    &frames_path,
                    Some(engine::config_screen::PREVIEW_BOX),
                )?;
                if probe.audio {
                    copy_sound(&webm, &ogg)?;
                }
                short.push(format!("{path}: {line}"));
                Ok(frames_path.clone())
            } else if probe.is_short() {
                let line = short_movie(&webm, &probe, &frames_path, None)?;
                short.push(format!("{path}: {line}"));
                Ok(frames_path.clone())
            } else {
                encode(&webm, &mp4, probe.audio).map(|()| mp4.clone())
            }
        });
        fs::remove_file(&webm).map_err(|error| format!("{}: {error}", webm.display()))?;
        let written = result?;
        bytes += fs::metadata(&written)
            .map_err(|error| format!("{}: {error}", written.display()))?
            .len();
        converted += 1;
    }
    short.push(format!(
        "movies: {converted} converted ({bytes} bytes), {} of them short as frames, {skipped} skipped as present, {:.1} s",
        short.len(),
        started.elapsed().as_secs_f64()
    ));
    Ok(short.join("\n"))
}

/// Prints a line per movie: its archive path, bytes, length in microseconds, frames and sound.
fn list_movies(vfs: &Vfs<impl Storage>, paths: &[String], out: &Path) -> Result<(), String> {
    fs::create_dir_all(out).map_err(|error| format!("{}: {error}", out.display()))?;
    let webm = out.join("list.webm.part");
    for path in paths {
        let entry = vfs
            .lookup(path)
            .ok_or_else(|| format!("{path}: not in the archives"))?;
        let len = usize::try_from(entry.read_len()).map_err(|_| format!("{path}: too large"))?;
        let mut bytes = vfs.read(entry, 0, len)?;
        bytes.truncate(entry.size as usize);
        fs::write(&webm, bytes).map_err(|error| format!("{}: {error}", webm.display()))?;
        let probe = probe(&webm)?;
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
    fs::remove_file(&webm).map_err(|error| format!("{}: {error}", webm.display()))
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

fn probe(webm: &Path) -> Result<Probe, String> {
    let source = utf8(webm)?;
    let audio = !ffprobe(&[
        "-select_streams",
        "a",
        "-show_entries",
        "stream=index",
        source,
    ])?
    .trim()
    .is_empty();
    let size = ffprobe(&[
        "-select_streams",
        "v:0",
        "-show_entries",
        "stream=width,height",
        source,
    ])?;
    let [width, height] = parse_lines::<u16>(&size)?[..] else {
        return Err(format!("{source}: no video size"));
    };
    let times = ffprobe(&[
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
    let stated = micros(ffprobe(&["-show_entries", "format=duration", source])?.trim())?;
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
fn decode_planes(webm: &Path) -> Result<Vec<u8>, String> {
    ffmpeg(&[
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
    webm: &Path,
    probe: &Probe,
    out: &Path,
    scaled: Option<(u16, u16)>,
) -> Result<String, String> {
    let full = (usize::from(probe.width), usize::from(probe.height));
    let (width, height) = scaled.map_or(full, |(width, height)| {
        (usize::from(width), usize::from(height))
    });
    let raw = decode_planes(webm)?;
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
        let linear = install::level::level_blocks(&level, BlockFormat::Bc1);
        let [shown, _] =
            install::level::reference(&[level.clone(), tiles::box_level(&level)], false);
        bc1.add(&level.rgba, &shown.rgba);
        file.extend(tiles::swizzle_blocks(&linear, 8, columns, rows));
    }
    fs::write(out, &file).map_err(|error| format!("{}: {error}", out.display()))?;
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
fn copy_sound(webm: &Path, ogg: &Path) -> Result<(), String> {
    let partial = ogg.with_extension("ogg.part");
    ffmpeg(&[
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
    let remuxed = fs::read(&partial).map_err(|error| format!("{}: {error}", partial.display()))?;
    let counted =
        count_granules(&remuxed).map_err(|error| format!("{}: {error}", webm.display()))?;
    fs::write(&partial, counted).map_err(|error| format!("{}: {error}", partial.display()))?;
    fs::rename(&partial, ogg).map_err(|error| format!("{}: {error}", ogg.display()))
}

fn encode(webm: &Path, mp4: &Path, has_audio: bool) -> Result<(), String> {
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
    ffmpeg(&args)?;
    fs::rename(&partial, mp4).map_err(|error| format!("{}: {error}", mp4.display()))
}

fn utf8(path: &Path) -> Result<&str, String> {
    path.to_str()
        .ok_or_else(|| format!("{}: not UTF-8", path.display()))
}

#[cfg(test)]
mod tests {
    use format::exec::{Exec, Function};

    use super::{blur_pairs, copy_sound, kept_rows, micros, probe, short_movie};

    const CG_FILTER: u32 = 61;

    /// Code that pushes each string in turn, and calls `MALIE_CGFILTER` after each one marked `true`.
    fn exec(steps: &[(&str, bool)]) -> Exec {
        let mut data = Vec::new();
        let mut code = Vec::new();
        for &(text, call) in steps {
            let at = u16::try_from(data.len()).unwrap();
            data.extend(text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
            code.push(0x0A);
            code.extend(at.to_le_bytes());
            if call {
                code.push(0x2D);
                code.extend(CG_FILTER.to_le_bytes());
            }
        }
        code.extend([0x05; 8]);
        Exec {
            variables: Vec::new(),
            memory_size: 16,
            functions: vec![Function {
                name: "MALIE_CGFILTER".into(),
                id: CG_FILTER,
                offset: 0,
            }],
            labels: Vec::new(),
            data,
            code,
            message_index: Vec::new(),
            messages: Vec::new(),
        }
    }

    #[test]
    fn pairs_a_blur_with_the_shown_cg_and_the_cgs_under_it() {
        let exec = exec(&[
            ("<cg src='p' time='500'>", false),
            ("blur 1", true),
            ("blur 2", true),
            ("<cg src='q'>", false),
            ("<cg src='black'>", false),
            ("", true),
            ("<cg src='r'>", false),
            ("inv 100", true),
            ("<cg src='s'>", false),
        ]);
        let pairs = blur_pairs(&exec);
        let pairs: Vec<(&str, &str)> = pairs
            .iter()
            .map(|(name, amount)| (name.as_str(), amount.as_str()))
            .collect();
        assert_eq!(pairs, [("p", "1"), ("p", "2"), ("q", "2")]);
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
        crate::bench_prep::ffmpeg(&[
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
        let probe = probe(&webm).unwrap();
        assert_eq!(probe.times.len(), 12);
        assert!(probe.is_short());
        assert!(
            !super::Probe {
                audio: true,
                ..super::probe(&webm).unwrap()
            }
            .is_short()
        );
        let out = dir.join("short.frames");
        short_movie(&webm, &probe, &out, None).unwrap();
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
        crate::bench_prep::ffmpeg(&[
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
        let probe = probe(&webm).unwrap();
        assert!(probe.audio);
        let out = dir.join("preview.frames");
        short_movie(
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
        copy_sound(&webm, &ogg).unwrap();
        let codec = crate::bench_prep::ffprobe(&[
            "-show_entries",
            "stream=codec_name",
            ogg.to_str().unwrap(),
        ])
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
        crate::bench_prep::ffmpeg(&[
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
        copy_sound(&webm, &ogg).unwrap();

        let expected = decode_webm(&webm);
        let installed = stream_ogg(&ogg);
        assert_eq!(installed.len(), expected.len());
        assert!(installed == expected, "the samples differ");
    }
}
