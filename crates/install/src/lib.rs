//! The PC-side install step: reads the player's Dies irae archives and writes the folder the player copies to the
//! Vita: [`game::GAME`], the archive of the game's own files, [`packs::PACKS`], the archive of what the converter made, and
//! last [`MANIFEST`], a line for each of the two. The packs hold the pictures (`format::pack`), one per DZI from its level 0
//! (each tile carries its own second level; no draw reads the DZI's smaller levels) and one per blurred picture ([`blur`]),
//! and the movies ([`movie`]).
//!
//! It lives in its own crate because it ships to players inside the converter, and `tools` must not ship.

pub mod blur;
pub mod game;
pub mod level;
mod libp;
pub mod movie;
mod ogg_granules;
pub mod packs;
mod run;
pub mod voice_pauses;
pub mod walk;

pub use run::{Install, Left, Step, Written, open};

use std::fs::{self, File};
use std::io::Read as _;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use format::cfi::RotateKey;
use format::dzi::{self, Dzi};
use format::exec::Exec;
use format::libp::{Entry, Header};
use res::manifest::{END, Line, fnv};
use res::{Source, Storage, Vfs};
use sha2::{Digest, Sha256};

use codec::tiles::{self, Level};

use packs::{InOrder, Packs};

pub use res::manifest::MANIFEST;

pub(crate) struct Files(pub(crate) Vec<File>);

impl Storage for Files {
    fn read_at(&self, archive: u8, offset: u64, buf: &mut [u8]) -> Result<(), String> {
        res::file::read_exact_at(&self.0[usize::from(archive)], buf, offset)
            .map_err(|error| format!("archive {archive} at {offset}: {error}"))
    }
}

/// Where the player gets the Steam archives.
const STEAM_SOURCE: &str = "They come with Dies irae ~Amantes amentes~ on Steam: choose the game's folder, \
     steamapps/common/Dies irae ~Amantes amentes~.";
/// Where the player gets `data4.dat`.
const PATCH_SOURCE: &str =
    "data4.dat comes from the free English 18+ patch for Dies irae; Steam does not ship it.";

/// What an archive is, told by its index: the key that opens it and its record count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Archive {
    /// Steam's `data1`-`data3`, numbered.
    Steam(u8),
    /// Steam's `data4.cn.dat`, its Chinese text.
    SteamChinese,
    /// An archive the Steam key opens with a record count no known build has.
    SteamOther,
    /// The 18+ patch's `data4.dat`.
    Patch,
    Unknown,
}

/// Index records per Steam archive. `data3` has two known builds: 6,798 records (58,967,040 B) and 7,525
/// (84,934,656 B) (`research/pc-data.md`).
const STEAM_RECORDS: [(u32, u8); 4] = [(82_346, 1), (20_467, 2), (6_798, 3), (7_525, 3)];

/// Index records of Steam's `data4.cn.dat` (102,170,624 B).
const STEAM_CHINESE_RECORDS: u32 = 2_377;

fn identify(file: &File) -> Archive {
    let mut block = [0; Header::LEN];
    if res::file::read_exact_at(file, &mut block, 0).is_err() {
        return Archive::Unknown;
    }
    let records = |key: RotateKey| {
        let mut block = block;
        key.decrypt(0, &mut block);
        Header::parse(&block).ok().map(|header| header.records)
    };
    if records(RotateKey::ACTA_EST_FABULA).is_some() {
        return Archive::Patch;
    }
    let Some(steam) = records(RotateKey::AMANTES_AMENTES) else {
        return Archive::Unknown;
    };
    if steam == STEAM_CHINESE_RECORDS {
        return Archive::SteamChinese;
    }
    STEAM_RECORDS
        .iter()
        .find(|&&(count, _)| count == steam)
        .map_or(Archive::SteamOther, |&(_, number)| Archive::Steam(number))
}

/// Opens `data1`-`data3` from `steam_dir` and `data4` at its path, and checks each is the archive its place needs.
/// Every error names the file and says where the player gets the right one.
fn open_inputs(steam_dir: &Path, data4: &Path) -> Result<Vec<File>, String> {
    let mut files = Vec::new();
    for number in 1..=3 {
        let name = format!("data{number}.dat");
        let path = steam_dir.join(&name);
        let file = File::open(&path).map_err(|error| {
            let folder = steam_dir.display();
            if error.kind() == std::io::ErrorKind::NotFound {
                format!("{name} is missing from {folder}. {STEAM_SOURCE}")
            } else {
                format!("{name} in {folder} cannot be opened: {error}. {STEAM_SOURCE}")
            }
        })?;
        match identify(&file) {
            Archive::Steam(found) if found == number => {}
            Archive::Steam(found) => {
                return Err(format!(
                    "{} holds Steam's data{found}.dat, not {name}. {STEAM_SOURCE}",
                    path.display()
                ));
            }
            Archive::Patch => {
                return Err(format!(
                    "{} is the 18+ patch's data4.dat, not {name}. {STEAM_SOURCE}",
                    path.display()
                ));
            }
            Archive::SteamChinese | Archive::SteamOther | Archive::Unknown => {
                return Err(format!(
                    "{} is not a {name} this installer knows, or it is damaged. {STEAM_SOURCE}",
                    path.display()
                ));
            }
        }
        files.push(file);
    }
    let file = File::open(data4)
        .map_err(|error| format!("{} is missing ({error}). {PATCH_SOURCE}", data4.display()))?;
    match identify(&file) {
        Archive::Patch => {}
        Archive::SteamChinese => {
            return Err(format!(
                "{} is Steam's data4.cn.dat, not the 18+ patch's data4.dat. {PATCH_SOURCE}",
                data4.display()
            ));
        }
        Archive::Steam(found) => {
            return Err(format!(
                "{} is Steam's data{found}.dat, not data4.dat. {PATCH_SOURCE}",
                data4.display()
            ));
        }
        Archive::SteamOther | Archive::Unknown => {
            return Err(format!(
                "{} is not the 18+ patch's data4.dat, or it is damaged. {PATCH_SOURCE}",
                data4.display()
            ));
        }
    }
    files.push(file);
    Ok(files)
}

/// Checks that `steam_dir` and `data4` hold the archives the install reads, in no time.
///
/// # Errors
/// When an archive is missing or not the one its place needs, in words a player can act on.
pub fn check_inputs(steam_dir: &Path, data4: &Path) -> Result<(), String> {
    open_inputs(steam_dir, data4).map(drop)
}

/// The Steam edition's `data1`-`data3` from `steam_dir`, then the r18 `data4`, merged in that order.
///
/// # Errors
/// When an archive is missing or not the one its place needs (in words a player can act on), or its index is
/// malformed.
pub fn mount(steam_dir: &Path, data4: &Path) -> Result<Vfs<impl Storage + use<>>, String> {
    let files = open_inputs(steam_dir, data4)?;
    let steam = RotateKey::AMANTES_AMENTES;
    Vfs::mount_editions(
        Files(files),
        vec![steam, steam, steam, RotateKey::ACTA_EST_FABULA],
    )
}

/// The archive folder whose pictures pack exact: the screens' translucent UI art, which BC3 visibly damages
/// (`research/screens.md`).
pub(crate) const EXACT: &str = "data/screen/";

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

    /// Its pack's path in [`packs::PACKS`], `<dzi path without .dzi>/<level>.mpk`; a blurred copy's `<level>@blur <n>.mpk`,
    /// its level named as `scene::filter::blurred` names the picture.
    #[must_use]
    pub fn pack_name(&self) -> String {
        let stem = self
            .dzi
            .rsplit_once('.')
            .map_or(&*self.dzi, |(stem, _)| stem)
            .to_lowercase();
        let blur = self
            .blur
            .map_or_else(String::new, |amount| format!("@blur {amount}"));
        format!("{stem}/{}{blur}.mpk", self.level)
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

/// What a run did. `failed` holds one line per job that could not be converted or checked.
#[derive(Default)]
pub struct Summary {
    pub done: usize,
    pub skipped: usize,
    pub tiles: usize,
    pub failed: Vec<String>,
}

/// Writes each job's pack into `packs` on `threads` workers, in the jobs' order, up to the first that fails.
///
/// One it holds already is skipped, and one that lies in `folder` as a file of its own, as builds before wrote them, is
/// moved.
#[must_use]
pub fn convert(
    vfs: &Vfs<impl Storage>,
    jobs: &[Job],
    folder: &Path,
    packs: &Packs,
    threads: usize,
    progress: impl Fn(Progress) + Sync,
) -> Summary {
    let order = InOrder::new();
    for_each_job(jobs, threads, progress, |n, job| {
        if !order.wait(n) {
            return Ok(None);
        }
        let name = job.pack_name();
        let old = folder.join(&name);
        let made = if packs.holds(&name) {
            Ok(None)
        } else if let Some(pack) = whole_pack(&old) {
            Ok(Some((pack, None)))
        } else {
            source_picture(vfs, job)
                .and_then(|picture| level::encode(&picture, job.is_exact()))
                .map(|(pack, stored)| Some((pack, Some(stored))))
        };
        let (pack, stored) = match made {
            Ok(Some((pack, stored))) => (Some(pack), stored),
            Ok(None) => (None, None),
            Err(error) => {
                order.stop();
                return Err(error);
            }
        };
        order.put(n, pack.map(|pack| (name, pack)), |made| {
            let Some((name, pack)) = made else {
                return Ok(());
            };
            packs.append(&name, &pack)?;
            packs::remove(&folder.join(name))
        })?;
        Ok(stored)
    })
}

/// The pack at `path`, when there is one that decodes to its end.
fn whole_pack(path: &Path) -> Option<Vec<u8>> {
    let pack = fs::read(path).ok()?;
    level::decode(&pack).ok()?;
    Some(pack)
}

/// The kinds of file builds before wrote under `data/`, one for each picture and movie.
const OLD_KINDS: [&str; 6] = ["mpk", "mp4", "frames", "ogg", "partial", "part"];

/// Removes what builds before left under `dir`, files of [`OLD_KINDS`] and the folders that empties: what a run took over
/// is gone from there already. Anything else stays.
fn clear_old_layout(dir: &Path) -> Result<(), String> {
    let failed = |error| crate::io_error(dir, &error);
    let entries = match fs::read_dir(dir) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        entries => entries.map_err(failed)?,
    };
    for entry in entries {
        let entry = entry.map_err(failed)?;
        let path = entry.path();
        if entry.file_type().map_err(failed)?.is_dir() {
            clear_old_layout(&path)?;
        } else if path
            .extension()
            .is_some_and(|kind| OLD_KINDS.iter().any(|old| kind == *old))
        {
            packs::remove(&path)?;
        }
    }
    match fs::remove_dir(dir) {
        Err(error) if error.kind() != std::io::ErrorKind::DirectoryNotEmpty => Err(failed(error)),
        _ => Ok(()),
    }
}

/// Decodes each job's pack and compares every slot, byte for byte, with the source picture's tile encoded and decoded
/// without a pack ([`level::reference`]).
#[must_use]
pub fn check(
    vfs: &Vfs<impl Storage>,
    jobs: &[Job],
    packs: &Vfs<impl Storage>,
    threads: usize,
    progress: impl Fn(Progress) + Sync,
) -> Summary {
    for_each_job(jobs, threads, progress, |_, job| {
        let name = job.pack_name();
        let entry = packs
            .lookup(&name)
            .ok_or_else(|| format!("{name}: not in {}", packs::PACKS))?;
        let file = read(packs, entry)?;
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

/// How far a run is, for the caller to draw: items finished of `total`, and the time left.
///
/// The time left follows the pace of the items worked on so far, not those skipped as already written (`None` before
/// the first worked item finishes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub done: usize,
    pub total: usize,
    pub left: Option<Duration>,
}

impl Progress {
    /// `done` of `total` items, of which `worked` were worked on rather than skipped, `elapsed` since the first began.
    #[must_use]
    pub fn at(done: usize, worked: usize, total: usize, elapsed: Duration) -> Self {
        let left = u32::try_from(worked)
            .ok()
            .filter(|&worked| worked > 0)
            .and_then(|worked| {
                let remaining = u32::try_from(total.saturating_sub(done)).ok()?;
                Some(elapsed / worked * remaining)
            });
        Self { done, total, left }
    }
}

/// Runs `work` over the jobs on `threads` workers, calling `progress` after each job. `work` returns the tiles it
/// handled, or `None` for a skipped job.
fn for_each_job(
    jobs: &[Job],
    threads: usize,
    progress: impl Fn(Progress) + Sync,
    work: impl Fn(usize, &Job) -> Result<Option<usize>, String> + Sync,
) -> Summary {
    let started = Instant::now();
    let finished = AtomicUsize::new(0);
    let worked = AtomicUsize::new(0);
    let next = AtomicUsize::new(0);
    let summary = Mutex::new(Summary::default());
    std::thread::scope(|scope| {
        for _ in 0..threads.max(1) {
            scope.spawn(|| {
                loop {
                    let n = next.fetch_add(1, Ordering::Relaxed);
                    let Some(job) = jobs.get(n) else { break };
                    let result = work(n, job);
                    if !matches!(result, Ok(None)) {
                        worked.fetch_add(1, Ordering::Relaxed);
                    }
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
                    let done = finished.fetch_add(1, Ordering::Relaxed) + 1;
                    let worked = worked.load(Ordering::Relaxed);
                    progress(Progress::at(done, worked, jobs.len(), started.elapsed()));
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

/// `path` and the error, or, when the disk is full, a message that says so and that a rerun resumes.
fn io_error(path: &Path, error: &std::io::Error) -> String {
    if error.kind() == std::io::ErrorKind::StorageFull {
        return format!(
            "The disk holding {} is full. Free some space and start the converter again: it keeps every file it finished.",
            path.display()
        );
    }
    format!("{}: {error}", path.display())
}

/// The script's path in the archives.
pub const EXEC: &str = "data/system/exec.dat";

/// The script the game plays: the 18+ `data4`'s, the Amantes amentes scenes of `data3`'s spliced in.
///
/// [`format::splice`] joins them. The installer writes the result into [`game::GAME`]; the desktop, which reads the
/// player's own archives, makes it as it opens them. With no other copy under the winning one, as in
/// [`game::GAME`], it is that one.
///
/// # Errors
/// When a script cannot be read or parsed, or the two do not splice.
pub fn script(vfs: &Vfs<impl Storage>) -> Result<Exec, String> {
    let parse = |entry| Exec::parse(&read(vfs, entry)?).map_err(|error| format!("{EXEC}: {error}"));
    let winning = vfs
        .lookup(EXEC)
        .ok_or_else(|| format!("{EXEC}: not in the archives"))?;
    let exec = parse(winning)?;
    let Some(hidden) = vfs.hidden_by(winning, EXEC)? else {
        return Ok(exec);
    };
    format::splice::splice(exec, &parse(hidden)?).map_err(|error| {
        format!("data3.dat and data4.dat hold scripts this converter cannot join ({error}). Check that both are the English release's.")
    })
}

/// Bytes an estimated pack takes per texel of its DZI, ordinary then exact (RGBA8). Fitted to release-1's full
/// install, 1,483,587,348 B of packs for 4,101 jobs, where BC3 plus a second level would be 1.25 and RGBA8 5: lz4,
/// BC1 and empty tiles take the rest; rounded up, so that install estimates about 1 % high.
const PACK_BYTES_PER_TEXEL: [f64; 2] = [0.45, 1.8];

/// Converted movie bytes per source `WebM` byte, fitted the same way: release-1's MP4s, frames files and preview
/// sound, about 261.5 MB, against 551,133,048 B of `WebM`s; rounded up.
const MOVIE_BYTES_PER_SOURCE: f64 = 0.48;

/// The bytes the run will still write: each pack and movie of which `is_there` finds no name, estimated from its size in
/// the archives.
///
/// # Errors
/// When a DZI cannot be read or parsed.
pub fn estimate(
    vfs: &Vfs<impl Storage>,
    jobs: &[Job],
    movies: &[String],
    is_there: impl Fn(&str) -> bool,
) -> Result<u64, String> {
    let mut bytes = 0.0;
    for job in jobs.iter().filter(|job| !is_there(&job.pack_name())) {
        let entry = vfs.lookup(&job.dzi).ok_or("DZI vanished from the index")?;
        let text = read(vfs, entry)?;
        let dzi = Dzi::parse(&text).map_err(|error| format!("{}: {error}", job.dzi))?;
        let texels = f64::from(dzi.width) * f64::from(dzi.height);
        bytes = texels.mul_add(PACK_BYTES_PER_TEXEL[usize::from(job.is_exact())], bytes);
    }
    for path in movies {
        let written = ["mp4", "frames"]
            .iter()
            .any(|extension| is_there(&movie::name(path, extension)));
        let Some(entry) = vfs.lookup(path).filter(|_| !written) else {
            continue;
        };
        bytes = f64::from(entry.size).mul_add(MOVIE_BYTES_PER_SOURCE, bytes);
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a sum of positive sizes, far under 2^53"
    )]
    Ok(bytes as u64)
}

/// The most bytes one of [`reserve`]'s scratch files takes: a FAT32 card refuses a file of 4 GiB as if it were full.
#[cfg(not(unix))]
const SCRATCH_BYTES: u64 = 1 << 31;

/// Has the disk set `bytes` aside in scratch files, then removes them. `File::set_len` sets a file's end, for which
/// Microsoft's MS-FSA (`FileEndOfFileInformation`) reserves the clusters and requires `STATUS_DISK_FULL` when it
/// cannot.
#[cfg(not(unix))]
fn has_room(out: &Path, bytes: u64) -> std::io::Result<bool> {
    let mut scratch = Vec::new();
    let mut left = bytes;
    let sized = loop {
        let path = out.join(format!("space-check-{}.partial", scratch.len()));
        let file = File::create(&path);
        scratch.push(path);
        let part = left.min(SCRATCH_BYTES);
        let sized = file.and_then(|file| file.set_len(part));
        left -= part;
        if sized.is_err() || left == 0 {
            break sized;
        }
    };
    for path in scratch {
        drop(fs::remove_file(path));
    }
    match sized {
        Err(error) if error.kind() == std::io::ErrorKind::StorageFull => Ok(false),
        sized => sized.map(|()| true),
    }
}

/// Asks the file system: a file sized there is sparse and reserves nothing.
#[cfg(unix)]
fn has_room(out: &Path, bytes: u64) -> std::io::Result<bool> {
    let disk = rustix::fs::statvfs(out)?;
    Ok(disk.f_bavail.saturating_mul(disk.f_frsize) >= bytes)
}

/// Checks that the disk holding `out` has `bytes` free before the first write.
///
/// # Errors
/// When the disk is too small (in words a player acts on) or the folder cannot be written.
pub fn reserve(out: &Path, bytes: u64) -> Result<(), String> {
    fs::create_dir_all(out).map_err(|error| crate::io_error(out, &error))?;
    match has_room(out, bytes) {
        Ok(false) => Err(format!(
            "The disk holding {} has too little free space: the converted game needs about {:.1} GB more. Free some space and start the converter again.",
            out.display(),
            to_gb(bytes)
        )),
        Err(error) => Err(crate::io_error(out, &error)),
        Ok(true) => Ok(()),
    }
}

#[expect(clippy::cast_precision_loss, reason = "shown to one decimal")]
fn to_gb(bytes: u64) -> f64 {
    bytes as f64 / 1e9
}

/// Clears the way for a run into `folder`.
///
/// Each file whose size is not the one a former run's manifest gives is removed, so it is written again. The manifest
/// goes last, so a run that stops or fails leaves none: the Vita reads a manifest as "the install finished".
///
/// # Errors
/// When the manifest cannot be read, or a file cannot be removed.
pub fn begin(folder: &Path) -> Result<(), String> {
    let manifest = folder.join(MANIFEST);
    let listed = match fs::read_to_string(&manifest) {
        Ok(listed) => listed,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(crate::io_error(&manifest, &error)),
    };
    for line in listed.lines().filter_map(Line::parse) {
        let path = folder.join(line.path);
        let is_cut = fs::metadata(&path).is_ok_and(|file| file.len() != line.bytes);
        if is_cut {
            fs::remove_file(&path).map_err(|error| crate::io_error(&path, &error))?;
        }
    }
    fs::remove_file(&manifest).map_err(|error| crate::io_error(&manifest, &error))
}

/// Writes `folder`'s manifest, for a run in which nothing failed: a [`Line`] for [`game::GAME`] and one for
/// [`packs::PACKS`]. It is written under a temporary name and renamed, so it is whole or absent.
///
/// `progress` counts the steps of [`HASHED_AT_ONCE`] bytes the two files take to read.
///
/// # Errors
/// When a file cannot be read or the manifest cannot be written.
pub fn write_manifest(folder: &Path, progress: impl Fn(Progress)) -> Result<(), String> {
    let mut files = Vec::new();
    let mut total = 0;
    for name in [game::GAME, packs::PACKS] {
        let path = folder.join(name);
        let failed = |error| crate::io_error(&path, &error);
        let file = File::open(&path).map_err(failed)?;
        let bytes = file.metadata().map_err(failed)?.len();
        total += bytes.div_ceil(HASHED_AT_ONCE);
        files.push((name, path, file, bytes));
    }
    let total = usize::try_from(total).map_err(|error| error.to_string())?;
    let started = Instant::now();
    let mut done = 0;
    let mut text = String::new();
    for (name, path, mut file, bytes) in files {
        let failed = |error| crate::io_error(&path, &error);
        let mut hash = Sha256::new();
        for _ in 0..bytes.div_ceil(HASHED_AT_ONCE) {
            progress(Progress::at(done, done, total, started.elapsed()));
            std::io::copy(&mut (&mut file).take(HASHED_AT_ONCE), &mut hash).map_err(failed)?;
            done += 1;
        }
        let mut end = vec![0; usize::try_from(bytes.min(END)).map_err(|error| error.to_string())?];
        res::file::read_exact_at(&file, &mut end, bytes - bytes.min(END)).map_err(failed)?;
        let line = Line {
            sha256: &packs::hex(&hash.finalize()),
            bytes,
            end: Some(fnv(&end)),
            path: name,
        };
        text += &line.to_string();
        text.push('\n');
    }
    progress(Progress::at(total, total, total, started.elapsed()));
    let manifest = folder.join(MANIFEST);
    let partial = manifest.with_extension("sha256.partial");
    fs::write(&partial, text).map_err(|error| crate::io_error(&partial, &error))?;
    fs::rename(&partial, &manifest).map_err(|error| crate::io_error(&manifest, &error))
}

/// How much of a file is hashed between two calls of the progress.
const HASHED_AT_ONCE: u64 = 64 << 20;

/// The bytes the memory card must hold for `folder`: those its manifest lists, the manifest's own included.
///
/// # Errors
/// When the manifest cannot be read or a line is malformed.
pub fn card_needs(folder: &Path) -> Result<u64, String> {
    let path = folder.join(MANIFEST);
    let manifest = fs::read_to_string(&path).map_err(|error| crate::io_error(&path, &error))?;
    let mut bytes = manifest.len() as u64;
    for line in manifest.lines() {
        bytes += Line::parse(line)
            .ok_or_else(|| format!("{}: malformed line {line}", path.display()))?
            .bytes;
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use format::cfi::RotateKey;

    /// A folder of made-up archives: each a LIBP header with `records`, under `key`.
    fn folder(name: &str, archives: &[(&str, RotateKey, u32)]) -> PathBuf {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-scratch/install-inputs")
            .join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for &(file, key, records) in archives {
            let mut header = [0u8; 16];
            header[..4].copy_from_slice(b"LIBP");
            header[4..8].copy_from_slice(&records.to_le_bytes());
            key.encrypt(0, &mut header);
            std::fs::write(dir.join(file), header).unwrap();
        }
        dir
    }

    const STEAM: RotateKey = RotateKey::AMANTES_AMENTES;
    const PATCH: RotateKey = RotateKey::ACTA_EST_FABULA;

    fn inputs(name: &str, archives: &[(&str, RotateKey, u32)]) -> Result<usize, String> {
        let dir = folder(name, archives);
        super::open_inputs(&dir, &dir.join("data4.dat")).map(|files| files.len())
    }

    fn whole(data3: u32) -> Vec<(&'static str, RotateKey, u32)> {
        vec![
            ("data1.dat", STEAM, 82_346),
            ("data2.dat", STEAM, 20_467),
            ("data3.dat", STEAM, data3),
            ("data4.dat", PATCH, 69_293),
        ]
    }

    #[test]
    fn time_left_follows_the_pace_so_far() {
        use std::time::Duration;
        let at = super::Progress::at;
        assert_eq!(at(0, 0, 10, Duration::from_secs(5)).left, None);
        assert_eq!(
            at(2, 2, 10, Duration::from_secs(4)).left,
            Some(Duration::from_secs(16))
        );
        assert_eq!(
            at(10, 10, 10, Duration::from_secs(9)).left,
            Some(Duration::ZERO)
        );
    }

    /// A resumed run skips the packs already written in no time: the pace counts only the packs it converts.
    #[test]
    fn a_resumed_runs_time_left_counts_only_work_done_now() {
        use std::time::Duration;
        let at = super::Progress::at;
        assert_eq!(at(5, 0, 10, Duration::from_millis(1)).left, None);
        assert_eq!(
            at(7, 2, 10, Duration::from_secs(4)).left,
            Some(Duration::from_secs(6))
        );
    }

    /// Through the job runner: skipped jobs give no pace, so a resumed run shows no time left until it converts one.
    #[test]
    fn skipped_jobs_set_no_pace() {
        let jobs: Vec<super::Job> = (0..4)
            .map(|n| super::Job {
                dzi: format!("{n}.dzi"),
                level: 0,
                blur: None,
            })
            .collect();
        let seen = std::sync::Mutex::new(Vec::new());
        let summary = super::for_each_job(
            &jobs,
            1,
            |progress| seen.lock().unwrap().push(progress.left.is_some()),
            |_, job| Ok((!job.dzi.starts_with(['0', '1'])).then_some(1)),
        );
        assert_eq!((summary.skipped, summary.done), (2, 2));
        assert_eq!(seen.into_inner().unwrap(), [false, false, true, true]);
    }

    /// What the old layout wrote goes with its folders; a file it did not write keeps its own.
    #[test]
    fn clearing_the_old_layout_leaves_what_it_did_not_write() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-scratch/install-old-layout");
        let _ = std::fs::remove_dir_all(&dir);
        for file in ["a/b/0.mpk", "a/m.mp4", "a/0.mpk.partial", "s/saves/1.msy"] {
            let path = dir.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, [1]).unwrap();
        }
        super::clear_old_layout(&dir).unwrap();
        assert!(!dir.join("a").exists());
        assert!(dir.join("s/saves/1.msy").exists());
        super::clear_old_layout(&dir.join("s/none")).unwrap();
    }

    #[test]
    fn a_full_disk_says_so() {
        let full = std::io::Error::from(std::io::ErrorKind::StorageFull);
        let message = super::io_error(Path::new("out/a.mpk"), &full);
        assert!(
            message.starts_with("The disk holding out/a.mpk is full."),
            "{message}"
        );
    }

    #[test]
    fn both_known_data3_builds_are_accepted() {
        assert_eq!(inputs("old-data3", &whole(6_798)), Ok(4));
        assert_eq!(inputs("new-data3", &whole(7_525)), Ok(4));
    }

    #[test]
    fn a_missing_steam_archive_is_named_with_where_it_comes_from() {
        let mut archives = whole(6_798);
        archives.remove(1);
        let error = inputs("no-data2", &archives).unwrap_err();
        assert!(error.starts_with("data2.dat is missing from "), "{error}");
        assert!(error.contains("on Steam"), "{error}");
    }

    #[test]
    fn a_missing_data4_names_the_18_plus_patch() {
        let mut archives = whole(6_798);
        archives.pop();
        let error = inputs("no-data4", &archives).unwrap_err();
        assert!(error.contains("data4.dat is missing"), "{error}");
        assert!(error.contains("free English 18+ patch"), "{error}");
    }

    #[test]
    fn steams_data4_cn_given_as_data4_is_named() {
        let mut archives = whole(6_798);
        archives[3] = ("data4.dat", STEAM, 2_377);
        let error = inputs("cn-data4", &archives).unwrap_err();
        assert!(error.contains("is Steam's data4.cn.dat"), "{error}");
        archives[3] = ("data4.dat", STEAM, 12_345);
        let error = inputs("other-data4", &archives).unwrap_err();
        assert!(!error.contains("data4.cn.dat"), "{error}");
        assert!(error.contains("English 18+ patch"), "{error}");
    }

    /// An archive is told by its index, not its file name: `data1` copied over `data2` is caught.
    #[test]
    fn an_archive_under_another_name_is_caught_by_its_index() {
        let mut archives = whole(6_798);
        archives[1] = ("data2.dat", STEAM, 82_346);
        let error = inputs("swapped", &archives).unwrap_err();
        assert!(
            error.contains("holds Steam's data1.dat, not data2.dat"),
            "{error}"
        );
    }

    #[test]
    fn a_file_no_key_opens_is_not_an_archive() {
        let mut archives = whole(6_798);
        archives[2] = ("data3.dat", PATCH, 6_798);
        let error = inputs("patch-as-data3", &archives).unwrap_err();
        assert!(
            error.contains("is the 18+ patch's data4.dat, not data3.dat"),
            "{error}"
        );
        let dir = folder("garbage", &whole(6_798));
        std::fs::write(dir.join("data4.dat"), [0u8; 16]).unwrap();
        let error = super::open_inputs(&dir, &dir.join("data4.dat")).unwrap_err();
        assert!(
            error.contains("is not the 18+ patch's data4.dat"),
            "{error}"
        );
    }

    #[test]
    fn a_disk_too_small_is_refused_before_the_first_write() {
        let out =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/test-scratch/install-full");
        let _ = std::fs::remove_dir_all(&out);
        let error = super::reserve(&out, 1 << 60).unwrap_err();
        assert!(error.contains("has too little free space"), "{error}");
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 0);
        std::fs::remove_dir_all(&out).unwrap();
    }

    #[test]
    fn the_space_check_leaves_no_scratch_file() {
        let out =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/test-scratch/install-space");
        let _ = std::fs::remove_dir_all(&out);
        super::reserve(&out, 1 << 20).unwrap();
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 0);
        std::fs::remove_dir_all(&out).unwrap();
    }

    /// The manifest lists both files with their sizes and ends, as the Vita checks them, and a rerun's [`super::begin`]
    /// removes it with a file cut short, one of the old layout too.
    #[test]
    fn the_manifest_passes_the_vitas_check_and_a_rerun_drops_a_cut_file() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-scratch/install-manifest");
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(folder.join("data/m")).unwrap();
        let (game, packs) = (folder.join("game.dat"), folder.join("packs.dat"));
        std::fs::write(&game, [5; 11]).unwrap();
        std::fs::write(&packs, [6; 3000]).unwrap();
        super::write_manifest(&folder, |_| {}).unwrap();
        let manifest = folder.join(super::MANIFEST);
        let text = std::fs::read_to_string(&manifest).unwrap();
        res::manifest::check(&text, [11, 3000], |file, at, len| {
            let bytes = std::fs::read(folder.join(file)).unwrap();
            Ok(bytes[usize::try_from(at).unwrap()..][..len].to_vec())
        })
        .unwrap();
        assert_eq!(
            super::card_needs(&folder).unwrap(),
            3011 + text.len() as u64
        );

        let (long, short) = (
            folder.join("data/m/long.mp4"),
            folder.join("data/m/0@blur 4.mpk"),
        );
        std::fs::write(&long, [0; 6]).unwrap();
        std::fs::write(&short, [0; 2]).unwrap();
        std::fs::write(&packs, [6; 2999]).unwrap();
        let old = "ab  7  data/m/long.mp4\nab  2  data/m/0@blur 4.mpk\n";
        std::fs::write(&manifest, text + old).unwrap();
        super::begin(&folder).unwrap();
        assert!(!packs.exists() && !long.exists(), "a cut file goes");
        assert!(game.exists() && short.exists(), "a whole file stays");
        assert!(!manifest.exists());
        super::begin(&folder).unwrap();
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
