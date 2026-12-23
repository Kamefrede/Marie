//! The PC-side install step: reads the player's Dies irae archives and writes the Vita install folder: the picture
//! packs (`format::pack`), one per DZI from its level 0 (each tile carries its own second level; no draw reads the
//! DZI's smaller levels) and one per blurred picture ([`blur`]), a manifest of their SHA-256s, and the movies
//! ([`movie`]).
//!
//! It lives in its own crate because it ships to players inside the desktop build, and `tools` must not ship.

pub mod blur;
pub mod level;
pub mod movie;
mod ogg_granules;

use std::fmt::Write as _;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use format::cfi::RotateKey;
use format::dzi::{self, Dzi};
use format::exec::Exec;
use format::libp::Entry;
use res::{Source, Storage, Vfs};
use sha2::{Digest, Sha256};

use codec::tiles::{self, Level};

pub const MANIFEST: &str = "manifest.sha256";

struct Files(Vec<File>);

impl Storage for Files {
    fn read_at(&self, archive: u8, offset: u64, buf: &mut [u8]) -> Result<(), String> {
        res::file::read_exact_at(&self.0[usize::from(archive)], buf, offset)
            .map_err(|error| format!("archive {archive} at {offset}: {error}"))
    }
}

/// The Steam edition's `data1`-`data3` from `steam_dir`, then the r18 `data4`, merged in that order.
///
/// # Errors
/// When an archive cannot be opened or its index is malformed.
pub fn mount(steam_dir: &Path, data4: &Path) -> Result<Vfs<impl Storage>, String> {
    let paths = (1..=3)
        .map(|n| steam_dir.join(format!("data{n}.dat")))
        .chain([data4.to_path_buf()]);
    let files = paths
        .map(|path| File::open(&path).map_err(|error| format!("{}: {error}", path.display())))
        .collect::<Result<Vec<_>, _>>()?;
    let steam = RotateKey::AMANTES_AMENTES;
    Vfs::mount(
        Files(files),
        vec![steam, steam, steam, RotateKey::ACTA_EST_FABULA],
    )
}

/// The archive folder whose pictures pack exact: the screens' translucent UI art, which BC3 visibly damages
/// (`research/screens.md`).
const EXACT: &str = "data/screen/";

/// One pack to write: a DZI level, or its copy blurred by `blur` (`MALIE_CGFILTER`'s `blur <n>`).
pub struct Job {
    pub dzi: String,
    pub level: usize,
    pub blur: Option<f32>,
}

impl Job {
    /// Whether the job's pictures pack as RGBA8: every picture under `data/screen/`.
    #[must_use]
    pub fn is_exact(&self) -> bool {
        self.dzi
            .get(..EXACT.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(EXACT))
    }

    /// `<dzi path without .dzi>/<level>.mpk` under the install folder; a blurred copy's `<level>@blur <n>.mpk`, its
    /// level named as `scene::filter::blurred` names the picture.
    #[must_use]
    pub fn pack_path(&self, out: &Path) -> PathBuf {
        let blur = self
            .blur
            .map_or_else(String::new, |amount| format!("@blur {amount}"));
        let name = format!("{}{blur}.mpk", self.level);
        out.join(&self.dzi).with_extension("").join(name)
    }
}

/// Level 0 of every DZI in the archives, or of every `stride`-th DZI when sampling, or of the DZIs at `pictures`
/// (archive paths, case-insensitive) when it is not empty.
///
/// # Errors
/// When a DZI cannot be read or parsed.
pub fn jobs(
    vfs: &Vfs<impl Storage>,
    stride: usize,
    pictures: &[String],
) -> Result<Vec<Job>, String> {
    let mut jobs = Vec::new();
    for (path, entry) in vfs
        .index()
        .iter()
        .filter(|(path, _)| {
            Path::new(path)
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("dzi"))
        })
        .filter(|(path, _)| {
            pictures.is_empty()
                || pictures
                    .iter()
                    .any(|picture| picture.eq_ignore_ascii_case(path))
        })
        .step_by(stride.max(1))
    {
        let text = read(vfs, entry)?;
        let dzi = Dzi::parse(&text).map_err(|error| format!("{path}: {error}"))?;
        if dzi.levels.is_empty() {
            return Err(format!("{path}: no levels"));
        }
        jobs.push(Job {
            dzi: path.to_owned(),
            level: 0,
            blur: None,
        });
    }
    Ok(jobs)
}

/// What a run did. `failed` holds one line per job that could not be converted or checked; the rest still ran.
#[derive(Default)]
pub struct Summary {
    pub done: usize,
    pub skipped: usize,
    pub tiles: usize,
    pub failed: Vec<String>,
}

/// Writes each job's pack on `threads` workers, then the manifest over all jobs' packs.
///
/// A pack already present is skipped. Each pack is written to a temporary name and renamed, so a killed run leaves only whole packs and a rerun
/// resumes.
///
/// # Errors
/// When the manifest cannot be written.
pub fn convert(
    vfs: &Vfs<impl Storage>,
    jobs: &[Job],
    out: &Path,
    threads: usize,
) -> Result<Summary, String> {
    let summary = for_each_job(jobs, threads, |job| {
        let path = job.pack_path(out);
        if path.is_file() {
            return Ok(None);
        }
        let (pack, stored) = level::encode(&source_picture(vfs, job)?, job.is_exact())?;
        let dir = path.parent().ok_or("pack path has no parent")?;
        fs::create_dir_all(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
        let partial = path.with_extension("mpk.partial");
        fs::write(&partial, &pack).map_err(|error| format!("{}: {error}", partial.display()))?;
        fs::rename(&partial, &path).map_err(|error| format!("{}: {error}", path.display()))?;
        Ok(Some(stored))
    });
    write_manifest(jobs, out)?;
    Ok(summary)
}

/// Decodes each job's pack and compares every slot, byte for byte, with the source picture's tile encoded and decoded
/// without a pack ([`level::reference`]).
#[must_use]
pub fn check(vfs: &Vfs<impl Storage>, jobs: &[Job], out: &Path, threads: usize) -> Summary {
    for_each_job(jobs, threads, |job| {
        let path = job.pack_path(out);
        let file = fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        let slots = level::decode(&file)?;
        let cut = tiles::cut(&source_picture(vfs, job)?);
        if slots.len() != cut.len() {
            return Err(format!(
                "{} slots, the picture cuts into {}",
                slots.len(),
                cut.len()
            ));
        }
        for (n, (slot, tile)) in slots.iter().zip(&cut).enumerate() {
            let expected = (!level::is_empty(&tile.levels[0]))
                .then(|| level::reference(&tile.levels, job.is_exact()));
            if *slot != expected {
                return Err(format!("slot {n} differs from the reference decode"));
            }
        }
        Ok(Some(slots.iter().flatten().count()))
    })
}

/// Runs `work` over the jobs on `threads` workers. `work` returns the tiles it handled, or `None` for a skipped job.
fn for_each_job(
    jobs: &[Job],
    threads: usize,
    work: impl Fn(&Job) -> Result<Option<usize>, String> + Sync,
) -> Summary {
    let next = AtomicUsize::new(0);
    let summary = Mutex::new(Summary::default());
    std::thread::scope(|scope| {
        for _ in 0..threads.max(1) {
            scope.spawn(|| {
                while let Some(job) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let result = work(job);
                    let mut summary = summary
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    match result {
                        Ok(Some(tiles)) => {
                            summary.done += 1;
                            summary.tiles += tiles;
                        }
                        Ok(None) => summary.skipped += 1,
                        Err(error) => summary
                            .failed
                            .push(format!("{} level {}: {error}", job.dzi, job.level)),
                    }
                    drop(summary);
                }
            });
        }
    });
    summary
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The DZI level's tiles joined into one picture, blurred when the job asks, as the PC blurs its DIB at load. Level `n` is the full size halved `n` times, rounded up; a cell
/// with no file stays alpha 0.
///
/// # Errors
/// When the DZI or a tile file cannot be read or decoded.
pub fn source_picture(vfs: &Vfs<impl Storage>, job: &Job) -> Result<Level, String> {
    let entry = vfs.lookup(&job.dzi).ok_or("DZI vanished from the index")?;
    let text = read(vfs, entry)?;
    let dzi = Dzi::parse(&text).map_err(|error| error.to_string())?;
    let level = &dzi.levels[job.level];
    let halve = |side: u32| side.div_ceil(1 << job.level.min(31));
    let mut picture = Level {
        width: halve(dzi.width),
        height: halve(dzi.height),
        rgba: Vec::new(),
    };
    picture.rgba = vec![0; picture.width as usize * picture.height as usize * 4];
    for (cell, name) in (0..).zip(&level.tiles) {
        let Some(name) = name else { continue };
        let at = [cell % level.cols * PITCH, cell / level.cols * PITCH];
        let tile = source_tile(vfs, &dzi::tile_stem(&job.dzi, name))?;
        blit(&mut picture, at, &tile);
    }
    if let Some(amount) = job.blur {
        codec::blur(&mut picture.rgba, picture.width as usize, amount);
    }
    Ok(picture)
}

/// The DZI grid's cell pitch in texels.
const PITCH: u32 = 256;

/// Copies `image` into `picture` at `at`, clipped to the picture.
fn blit(picture: &mut Level, at: [u32; 2], image: &Level) {
    let columns = image.width.min(picture.width.saturating_sub(at[0])) as usize;
    for row in 0..image.height.min(picture.height.saturating_sub(at[1])) {
        let from = (row * image.width) as usize * 4;
        let to = ((at[1] + row) * picture.width + at[0]) as usize * 4;
        picture.rgba[to..to + columns * 4].copy_from_slice(&image.rgba[from..from + columns * 4]);
    }
}

/// The tile file the DZI names, WebP or PNG, decoded.
fn source_tile(vfs: &Vfs<impl Storage>, stem: &str) -> Result<Level, String> {
    let (path, entry, png) = [("webp", false), ("png", true)]
        .into_iter()
        .find_map(|(extension, png)| {
            let path = format!("{stem}.{extension}");
            vfs.lookup(&path).map(|entry| (path, entry, png))
        })
        .ok_or_else(|| format!("{stem}: no tile file"))?;
    let file = read(vfs, entry)?;
    let mut rgba = Vec::new();
    let image = if png {
        codec::decode_png(&file, &mut rgba)
    } else {
        codec::decode_webp(&file, &mut rgba)
    }
    .map_err(|error| format!("{path}: {error}"))?;
    Ok(Level {
        width: image.width,
        height: image.height,
        rgba,
    })
}

fn read(vfs: &Vfs<impl Storage>, entry: Entry) -> Result<Vec<u8>, String> {
    let len = usize::try_from(entry.read_len()).map_err(|_| "file too large")?;
    vfs.read(entry, 0, len)
}

const EXEC: &str = "data/system/exec.dat";

fn exec(vfs: &Vfs<impl Storage>) -> Result<Exec, String> {
    let entry = vfs
        .lookup(EXEC)
        .ok_or_else(|| format!("{EXEC}: not in the archives"))?;
    let len = usize::try_from(entry.read_len()).map_err(|_| format!("{EXEC}: too large"))?;
    Exec::parse(&vfs.read(entry, 0, len)?).map_err(|error| format!("{EXEC}: {error}"))
}

/// `<sha256>  <path>` per present pack, sorted by path, in `sha256sum -c` form.
fn write_manifest(jobs: &[Job], out: &Path) -> Result<(), String> {
    let mut lines: Vec<String> = Vec::new();
    for job in jobs {
        let path = job.pack_path(out);
        let Ok(file) = fs::read(&path) else { continue };
        let relative = path.strip_prefix(out).map_err(|error| error.to_string())?;
        let mut line = String::new();
        for byte in Sha256::digest(&file) {
            write!(line, "{byte:02x}").map_err(|error| error.to_string())?;
        }
        write!(line, "  {}", relative.display()).map_err(|error| error.to_string())?;
        lines.push(line);
    }
    lines.sort_by(|a, b| a[66..].cmp(&b[66..]));
    fs::create_dir_all(out).map_err(|error| format!("{}: {error}", out.display()))?;
    let manifest = out.join(MANIFEST);
    fs::write(&manifest, lines.join("\n") + "\n")
        .map_err(|error| format!("{}: {error}", manifest.display()))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    /// A run that lists only movies has no pack job, and its output folder does not exist yet.
    #[test]
    fn a_manifest_with_no_pack_makes_its_folder() {
        let out =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/install-test-empty-manifest");
        let _ = std::fs::remove_dir_all(&out);
        super::write_manifest(&[], &out).unwrap();
        assert_eq!(
            std::fs::read_to_string(out.join(super::MANIFEST)).unwrap(),
            "\n"
        );
        std::fs::remove_dir_all(&out).unwrap();
    }
}
