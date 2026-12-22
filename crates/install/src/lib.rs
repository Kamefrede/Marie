//! The PC-side install step: reads the player's Dies irae archives and writes the Vita install folder. Today it writes
//! the picture packs (`format::pack`), one per DZI level, and a manifest of their SHA-256s.
//!
//! It lives in its own crate because it ships to players inside the desktop build, and `tools` must not ship.

pub mod level;

use std::fmt::Write as _;
use std::fs::{self, File};
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use format::cfi::RotateKey;
use format::dzi::{self, Dzi};
use format::libp::Entry;
use format::pack::EMPTY;
use res::{Source, Storage, Vfs};
use sha2::{Digest, Sha256};

use level::Rgba;

pub const MANIFEST: &str = "manifest.sha256";

struct Files(Vec<File>);

impl Storage for Files {
    fn read_at(&self, archive: u8, offset: u64, buf: &mut [u8]) -> Result<(), String> {
        self.0[usize::from(archive)]
            .read_exact_at(buf, offset)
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

/// One pack to write: a DZI level.
pub struct Job {
    pub dzi: String,
    pub level: usize,
}

impl Job {
    /// `<dzi path without .dzi>/<level>.mpk` under the install folder.
    #[must_use]
    pub fn pack_path(&self, out: &Path) -> PathBuf {
        out.join(&self.dzi)
            .with_extension("")
            .join(format!("{}.mpk", self.level))
    }
}

/// Every level of every DZI in the archives, or of every `stride`-th DZI when sampling, or of the DZIs at `pictures`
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
        jobs.extend((0..dzi.levels.len()).map(|level| Job {
            dzi: path.to_owned(),
            level,
        }));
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
        let (cols, rows, grid, tiles) = source_level(vfs, job)?;
        let pack = level::encode(cols, rows, grid, &tiles)?;
        let dir = path.parent().ok_or("pack path has no parent")?;
        fs::create_dir_all(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
        let partial = path.with_extension("mpk.partial");
        fs::write(&partial, &pack).map_err(|error| format!("{}: {error}", partial.display()))?;
        fs::rename(&partial, &path).map_err(|error| format!("{}: {error}", path.display()))?;
        Ok(Some(tiles.len()))
    });
    write_manifest(jobs, out)?;
    Ok(summary)
}

/// Decodes each job's pack and compares every slot, byte for byte, with the source tile encoded and decoded without
/// a pack ([`level::reference`]).
#[must_use]
pub fn check(vfs: &Vfs<impl Storage>, jobs: &[Job], out: &Path, threads: usize) -> Summary {
    for_each_job(jobs, threads, |job| {
        let path = job.pack_path(out);
        let file = fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        let slots = level::decode(&file)?;
        let (_, _, grid, tiles) = source_level(vfs, job)?;
        if slots.len() != grid.len() {
            return Err(format!("{} slots, the DZI has {}", slots.len(), grid.len()));
        }
        for (n, (slot, &source)) in slots.iter().zip(&grid).enumerate() {
            let expected = (source != EMPTY).then(|| level::reference(&tiles[usize::from(source)]));
            if slot.as_ref().map(|tile| &tile.texels) != expected.as_ref() {
                return Err(format!("slot {n} differs from the reference decode"));
            }
        }
        Ok(Some(tiles.len()))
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

/// The level's grid and its distinct source tiles, decoded, in row-major order of first use. The grid's slots index
/// that list.
fn source_level(
    vfs: &Vfs<impl Storage>,
    job: &Job,
) -> Result<(u16, u16, Vec<u16>, Vec<Rgba>), String> {
    let entry = vfs.lookup(&job.dzi).ok_or("DZI vanished from the index")?;
    let text = read(vfs, entry)?;
    let dzi = Dzi::parse(&text).map_err(|error| error.to_string())?;
    let level = &dzi.levels[job.level];
    let mut names: Vec<&str> = Vec::new();
    let mut grid = Vec::with_capacity(level.tiles.len());
    for name in &level.tiles {
        let slot = match name {
            None => EMPTY,
            Some(name) => {
                let index = names
                    .iter()
                    .position(|seen| seen == name)
                    .unwrap_or_else(|| {
                        names.push(name);
                        names.len() - 1
                    });
                u16::try_from(index).map_err(|_| "over 65,534 tiles in one level")?
            }
        };
        grid.push(slot);
    }
    let tiles = names
        .iter()
        .map(|name| source_tile(vfs, &dzi::tile_stem(&job.dzi, name)))
        .collect::<Result<Vec<_>, _>>()?;
    let cols = u16::try_from(level.cols).map_err(|_| "grid over 65,535 columns")?;
    let rows = u16::try_from(level.rows).map_err(|_| "grid over 65,535 rows")?;
    Ok((cols, rows, grid, tiles))
}

/// The tile file the DZI names, WebP or PNG, decoded.
fn source_tile(vfs: &Vfs<impl Storage>, stem: &str) -> Result<Rgba, String> {
    let (path, entry, png) = [("webp", false), ("png", true)]
        .into_iter()
        .find_map(|(extension, png)| {
            let path = format!("{stem}.{extension}");
            vfs.lookup(&path).map(|entry| (path, entry, png))
        })
        .ok_or_else(|| format!("{stem}: no tile file"))?;
    let file = read(vfs, entry)?;
    let mut texels = Vec::new();
    let image = if png {
        codec::decode_png(&file, &mut texels)
    } else {
        codec::decode_webp(&file, &mut texels)
    }
    .map_err(|error| format!("{path}: {error}"))?;
    Ok(Rgba {
        width: u16::try_from(image.width).map_err(|_| format!("{path}: over 65,535 px"))?,
        height: u16::try_from(image.height).map_err(|_| format!("{path}: over 65,535 px"))?,
        texels,
    })
}

fn read(vfs: &Vfs<impl Storage>, entry: Entry) -> Result<Vec<u8>, String> {
    let len = usize::try_from(entry.read_len()).map_err(|_| "file too large")?;
    vfs.read(entry, 0, len)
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
    let manifest = out.join(MANIFEST);
    fs::write(&manifest, lines.join("\n") + "\n")
        .map_err(|error| format!("{}: {error}", manifest.display()))
}
