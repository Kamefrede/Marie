//! `vita-install` and `vita-install-check`: the install crate's picture conversion and its decode check, timed.

use std::path::Path;
use std::time::Instant;

pub struct Options {
    /// Convert every `stride`-th DZI only; 1 converts them all.
    pub stride: usize,
    pub check: bool,
    /// Convert only these DZIs (archive paths); empty converts them all.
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
    for failure in &summary.failed {
        eprintln!("{failure}");
    }
    if summary.failed.is_empty() {
        Ok(())
    } else {
        Err(format!("{} packs failed", summary.failed.len()))
    }
}
