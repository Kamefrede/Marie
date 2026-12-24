//! `vita-install` and `vita-install-check`: the install crate's conversion and its decode check, timed, with the
//! `FFmpeg` on `PATH`.

use std::path::Path;
use std::time::Instant;

use install::movie::{self, Encoder};

pub struct Options {
    /// Convert every `stride`-th DZI only; 1 converts them all.
    pub stride: usize,
    pub check: bool,
    /// Convert only these DZIs and movies (archive paths, from `--picture` or a `--pictures` file with one per line, as
    /// `marie`'s `pictures.txt`); empty converts every DZI and every full-screen movie the script can play.
    pub pictures: Vec<String>,
    /// List each movie's length, size and sound, and convert nothing.
    pub list_movies: bool,
    /// Print the estimated bytes still to write, packs and movies apart, and convert nothing.
    pub estimate: bool,
}

impl Options {
    pub fn parse(flags: &[String]) -> Result<Self, String> {
        let mut options = Self {
            stride: 1,
            check: false,
            pictures: Vec::new(),
            list_movies: false,
            estimate: false,
        };
        let mut flags = flags.iter();
        while let Some(flag) = flags.next() {
            match flag.as_str() {
                "--check" => options.check = true,
                "--list-movies" => options.list_movies = true,
                "--estimate" => options.estimate = true,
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

/// Rewrites one line on standard error: done of total and the time left.
fn show(progress: install::Progress) {
    let left = progress
        .left
        .map_or_else(|| "-".to_owned(), |left| format!("{} s", left.as_secs()));
    eprint!("\r{} of {}, {left} left   ", progress.done, progress.total);
    if progress.done == progress.total {
        eprintln!();
    }
}

/// Writes into `folder` the folder the player copies to the Vita: `game.dat`, `packs.dat` and the manifest.
pub fn run(steam_dir: &Path, data4: &Path, folder: &Path, options: &Options) -> Result<(), String> {
    let started = Instant::now();
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let encoder = Encoder {
        ffmpeg: "ffmpeg".into(),
        ffprobe: "ffprobe".into(),
    };
    if options.list_movies {
        let vfs = install::mount(steam_dir, data4)?;
        let paths = movie::movie_paths(&vfs, &options.pictures)?;
        return movie::list_movies(&encoder, &vfs, &paths, folder);
    }
    let install = install::open(steam_dir, data4, options.stride, &options.pictures, threads)?;
    println!(
        "opened, {} pack jobs, {threads} threads, {:.1} s",
        install.pictures.len(),
        started.elapsed().as_secs_f64()
    );
    if options.estimate {
        let left = install.left(folder)?;
        println!(
            "estimate: {} {} B, packs {} B, movies {} B",
            install::game::GAME,
            left.game,
            left.pictures,
            left.movies
        );
        return Ok(());
    }
    let started = Instant::now();
    if options.check {
        let summary = install::check(
            &install.vfs,
            &install.pictures,
            &install::packs::mount(folder)?,
            threads,
            show,
        );
        report("checked", &summary, started);
        for failure in &summary.failed {
            eprintln!("{failure}");
        }
        return if summary.failed.is_empty() {
            Ok(())
        } else {
            Err(format!("{} packs failed", summary.failed.len()))
        };
    }
    let written = install.write(folder, &encoder, threads, |_, progress| show(progress))?;
    println!(
        "{}: {} B, {}",
        install::game::GAME,
        install.game.bytes(),
        if written.game {
            "written"
        } else {
            "kept as present"
        }
    );
    report("converted", &written.pictures, started);
    println!("{}", written.movies);
    println!("the folder holds {} B", written.card_bytes);
    Ok(())
}

fn report(did: &str, summary: &install::Summary, started: Instant) {
    println!(
        "{did}: {} packs ({} tiles), {} skipped as present, {} failed, {:.1} s",
        summary.done,
        summary.tiles,
        summary.skipped,
        summary.failed.len(),
        started.elapsed().as_secs_f64()
    );
}
