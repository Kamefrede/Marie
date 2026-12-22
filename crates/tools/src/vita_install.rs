//! `vita-install` and `vita-install-check`: the install crate's picture conversion and its decode check, timed.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use format::exec::Exec;
use format::svg;
use format::tf::Transform;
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

/// The listed `.webm` paths, sorted and without repeats; with no list, every full-screen movie the script can play
/// (`natives::movie_sources`) and every movie of Extra's movie tab (`movie.csv`), found as the story finds its own.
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

#[cfg(test)]
mod tests {
    use format::exec::{Exec, Function};

    use super::blur_pairs;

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
}
