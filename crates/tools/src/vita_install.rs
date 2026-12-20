//! `vita-install` and `vita-install-check`: the install crate's picture conversion and its decode check, timed.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use format::exec::Exec;
use res::picture::{self, Kind};
use res::{Source, Storage, Vfs};

use crate::bench_prep::{AAC_ARGS, H264_ARGS, ffmpeg, ffprobe};

pub struct Options {
    /// Convert every `stride`-th DZI only; 1 converts them all.
    pub stride: usize,
    pub check: bool,
    /// Convert only these DZIs and movies (archive paths, from `--picture` or a `--pictures` file with one per line, as
    /// `marie`'s `pictures.txt`); empty converts every DZI and every full-screen movie the script can play.
    pub pictures: Vec<String>,
}

impl Options {
    pub fn parse(flags: &[String]) -> Result<Self, String> {
        let mut options = Self {
            stride: 1,
            check: false,
            pictures: Vec::new(),
        };
        let mut flags = flags.iter();
        while let Some(flag) = flags.next() {
            match flag.as_str() {
                "--check" => options.check = true,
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
    let jobs = install::jobs(&vfs, options.stride, &options.pictures)?;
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

/// The listed `.webm` paths, sorted and without repeats; with no list, every full-screen movie the script can play
/// (`natives::movie_sources`).
fn movie_paths(vfs: &Vfs<impl Storage>, pictures: &[String]) -> Result<Vec<String>, String> {
    const EXEC: &str = "data/system/exec.dat";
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
    let entry = vfs
        .lookup(EXEC)
        .ok_or_else(|| format!("{EXEC}: not in the archives"))?;
    let len = usize::try_from(entry.read_len()).map_err(|_| format!("{EXEC}: too large"))?;
    let exec =
        Exec::parse(&vfs.read(entry, 0, len)?).map_err(|error| format!("{EXEC}: {error}"))?;
    let mut paths = BTreeSet::new();
    for src in natives::movie_sources(&exec)? {
        match picture::find(&src, |path| vfs.lookup(path).is_some()) {
            Some((path, Kind::Movie)) => paths.insert(path),
            _ => {
                return Err(format!(
                    "full-screen movie {src} is not a movie in the archives"
                ));
            }
        };
    }
    Ok(paths.into_iter().collect())
}

/// Converts each listed `.webm` to H.264 MP4 at `<out>/<archive path>.mp4`, which `SceAvPlayer` plays: the encode
/// `tools bench-prep` measured on hardware (`research/vita-port-lessons.md`, "Movies"). Audio becomes AAC; a silent
/// movie stays video only. Returns the summary line.
fn movies(vfs: &Vfs<impl Storage>, paths: &[String], out: &Path) -> Result<String, String> {
    let started = Instant::now();
    let (mut converted, mut skipped, mut bytes) = (0, 0, 0);
    for path in paths {
        let mp4 = out.join(path).with_extension("mp4");
        if mp4.exists() {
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
        let result = encode(&webm, &mp4);
        fs::remove_file(&webm).map_err(|error| format!("{}: {error}", webm.display()))?;
        result?;
        bytes += fs::metadata(&mp4)
            .map_err(|error| format!("{}: {error}", mp4.display()))?
            .len();
        converted += 1;
    }
    Ok(format!(
        "movies: {converted} converted ({bytes} bytes), {skipped} skipped as present, {:.1} s",
        started.elapsed().as_secs_f64()
    ))
}

fn encode(webm: &Path, mp4: &Path) -> Result<(), String> {
    let source = utf8(webm)?;
    let has_audio = !ffprobe(&[
        "-select_streams",
        "a",
        "-show_entries",
        "stream=index",
        source,
    ])?
    .trim()
    .is_empty();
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
