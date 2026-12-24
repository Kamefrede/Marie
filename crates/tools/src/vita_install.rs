//! `vita-install` and `vita-install-check`: the install crate's conversion and its decode check, timed, with the
//! `FFmpeg` on `PATH`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Instant;

use install::movie::{self, Encoder};
use install::voice_pauses::Found;
use res::{Source as _, Storage, Vfs};
use scene::story::{Fonts, SHORT, Style, TALL};

pub struct Options {
    /// Convert every `stride`-th DZI only; 1 converts them all.
    pub stride: usize,
    pub check: bool,
    /// Convert only these DZIs and movies (archive paths, from `--picture` or a `--pictures` file with one per line, as
    /// `marie`'s `pictures.txt`); empty converts every DZI and every full-screen movie the script can play.
    pub pictures: Vec<String>,
    /// List each movie's length, size and sound, and convert nothing.
    pub list_movies: bool,
    /// List each cut inside a voice, with the ms of its share and of its pause, and convert nothing.
    pub list_pauses: bool,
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
            list_pauses: false,
            estimate: false,
        };
        let mut flags = flags.iter();
        while let Some(flag) = flags.next() {
            match flag.as_str() {
                "--check" => options.check = true,
                "--list-movies" => options.list_movies = true,
                "--list-pauses" => options.list_pauses = true,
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

/// The cuts our split makes in the pages of `exec` that one voice reads, each with its pause: a page whose frame the
/// script walks do not tell is split in both boxes.
fn voice_pauses(
    vfs: &Vfs<impl Storage + Sync>,
    exec: &format::exec::Exec,
    threads: usize,
) -> Result<Vec<Found>, String> {
    let started = Instant::now();
    let read = |path: &str| {
        let entry = vfs.lookup(path).ok_or_else(|| format!("{path}: missing"))?;
        let len = usize::try_from(entry.read_len()).map_err(|_| format!("{path}: too large"))?;
        vfs.read(entry, 0, len)
    };
    let pictures = scene::text::pictures(|path| {
        let mut rgba = Vec::new();
        let image = codec::decode_png(&read(&format!("data/{path}")).ok()?, &mut rgba).ok()?;
        Some(scene::text::picture(image.width, image.height, &rgba))
    });
    let mut fonts = Fonts::new(
        std::sync::Arc::<[u8]>::from(read(scene::text::FONT)?),
        pictures,
    )
    .map_err(|error| error.to_string())?;

    let shown: BTreeSet<_> = crate::script_sweep::pages(exec)?
        .into_iter()
        .flatten()
        .collect();
    let mut frames: BTreeMap<u32, BTreeSet<String>> = BTreeMap::new();
    for page in &shown {
        if let &[message] = page.messages.as_slice() {
            frames
                .entry(message)
                .or_default()
                .extend(page.frame.clone());
        }
    }
    let mut pages: BTreeMap<u32, (String, Vec<engine::voice_pauses::Cut>)> = BTreeMap::new();
    for page in &shown {
        let (&[message], [voice]) = (page.messages.as_slice(), page.voices.as_slice()) else {
            continue;
        };
        let columns = if frames[&message].is_empty() {
            vec![SHORT, TALL]
        } else {
            frames[&message]
                .iter()
                .map(|frame| engine::message_window::frame_column(frame))
                .collect()
        };
        for column in columns {
            let style = Style::new(page.font_size);
            let cuts = engine::voice_pauses::cuts(exec, &mut fonts, &[message], column, style);
            if cuts.is_empty() {
                continue;
            }
            let (_, known) = pages
                .entry(message)
                .or_insert_with(|| (voice.clone(), Vec::new()));
            known.extend(cuts);
        }
    }
    for (_, cuts) in pages.values_mut() {
        cuts.sort_by_key(|cut| cut.record);
        cuts.dedup_by_key(|cut| cut.record);
    }
    println!(
        "voice pauses: walked in {:.1} s",
        started.elapsed().as_secs_f64()
    );
    install::voice_pauses::find(vfs, &pages, threads)
}

/// Writes into `folder` the folder the player copies to the Vita: `game.dat`, and the packs and movies under `install/`.
pub fn run(steam_dir: &Path, data4: &Path, folder: &Path, options: &Options) -> Result<(), String> {
    let started = Instant::now();
    let vfs = install::mount(steam_dir, data4)?;
    let out = &folder.join(install::INSTALL);
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let exec = install::script(&vfs)?;
    let pauses = voice_pauses(&vfs, &exec, threads)?;
    let table = install::voice_pauses::table(&pauses);
    let messages: BTreeSet<u32> = pauses.iter().map(|cut| cut.message).collect();
    println!(
        "voice pauses: {} of {} cuts on {} pages, {:.1} s",
        table.len(),
        pauses.len(),
        messages.len(),
        started.elapsed().as_secs_f64()
    );
    if options.list_pauses {
        for cut in &pauses {
            let pause = cut
                .pause_ms
                .map_or_else(|| "-".to_owned(), |ms| ms.to_string());
            println!("{} {} {} {pause}", cut.message, cut.record, cut.share_ms);
        }
        return Ok(());
    }
    let own = vec![
        (install::EXEC, exec.to_bytes()?),
        (engine::voice_pauses::FILE, table.to_bytes(&exec)),
    ];
    let game = install::game::Layout::of(vfs.index().iter(), own)?;
    let encoder = Encoder {
        ffmpeg: "ffmpeg".into(),
        ffprobe: "ffprobe".into(),
    };
    if options.list_movies {
        return movie::list_movies(
            &encoder,
            &vfs,
            &movie::movie_paths(&vfs, &options.pictures)?,
            out,
        );
    }
    let mut jobs = install::jobs(&vfs, options.stride, &options.pictures)?;
    let blurred = install::blur::blurred_jobs(&vfs, &options.pictures)?;
    println!("{} blurred pictures", blurred.len());
    jobs.extend(blurred);
    println!(
        "mounted, {} pack jobs, {threads} threads, {:.1} s",
        jobs.len(),
        started.elapsed().as_secs_f64()
    );
    let movie_paths = movie::movie_paths(&vfs, &options.pictures)?;
    if options.estimate {
        let packs = install::estimate(&vfs, &jobs, &[], out)?;
        let movies = install::estimate(&vfs, &[], &movie_paths, out)?;
        let game_bytes = if game.is_written(folder) {
            0
        } else {
            game.bytes()
        };
        println!(
            "estimate: {} {game_bytes} B, packs {packs} B, movies {movies} B",
            install::game::GAME
        );
        return Ok(());
    }
    let started = Instant::now();
    let summary = if options.check {
        install::check(&vfs, &jobs, out, threads, show)
    } else {
        install::begin(folder)?;
        let game_bytes = if game.is_written(folder) {
            0
        } else {
            game.bytes()
        };
        let bytes = install::estimate(&vfs, &jobs, &movie_paths, out)? + game_bytes;
        install::reserve(folder, bytes)?;
        let written = game.write(&vfs, folder, show)?;
        println!(
            "{}: {} B, {}",
            install::game::GAME,
            game.bytes(),
            if written {
                "written"
            } else {
                "kept as present"
            }
        );
        install::convert(&vfs, &jobs, out, threads, show)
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
    let movies = movie::movies(&encoder, &vfs, &movie_paths, out, show)?;
    for failure in &summary.failed {
        eprintln!("{failure}");
    }
    if !summary.failed.is_empty() {
        return Err(format!(
            "{} packs failed; no manifest written",
            summary.failed.len()
        ));
    }
    println!("{movies}");
    if !options.check {
        install::write_manifest(&jobs, &movie_paths, folder)?;
        println!("{}", install::card_needs(folder)?);
    }
    Ok(())
}
