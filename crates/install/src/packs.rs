//! `packs.dat`, the archive of everything the converter made of the pictures and movies.
//!
//! It holds the picture packs, the movies' MP4s and frames, and the preview's sound. The Vita opens one file where a file
//! for each took it 12 ms each to look up.
//!
//! It is a LIBP archive with no cipher. While a run converts, it is [`PART`]: the files one after another in the order of
//! the run's list, behind room for the index, and [`LIST`] gets a line for each once its bytes are written. A killed run
//! goes on from the lines whose files read back whole. [`Packs::finish`] writes the index and renames the file, so two
//! runs over the same archives write the same bytes, stopped or not.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{BufRead as _, BufReader, Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, PoisonError};

use res::{Source as _, Storage, Vfs};
use sha2::{Digest, Sha256};

pub use res::PACKS;

use crate::game::SOURCE;
use crate::libp::{ALIGN as KIB, Records};

const PART: &str = "packs.dat.part";
const LIST: &str = "packs.list.part";
/// Held while a run writes into the folder.
const LOCK: &str = "converter.lock";

/// Changed when a build writes other packs or movies from the same archives, so a rerun replaces them.
const VERSION: u32 = 1;

/// Where each file starts: a flash page, so a read of 256 KiB takes no page more than from a file of its own.
const ALIGN: u64 = 16 * 1024;

/// The longest file FAT32 holds.
const LONGEST: u64 = u32::MAX as u64;

/// How many packs past the next one to write are converted ahead of it, and so held in memory or lost to a kill.
const AHEAD: usize = 64;

/// What a run writes: the names it may give its files, and what it makes them from.
pub struct Plan {
    /// Every name a file may get, as long a name as any for a movie whose kind only its conversion tells.
    names: Vec<String>,
    source: [u8; 32],
}

impl Plan {
    /// The plan for the files `names`, made from the archives in `vfs`.
    pub fn new(vfs: &Vfs<impl Storage>, names: Vec<String>) -> Self {
        let mut source = Sha256::new();
        source.update(VERSION.to_le_bytes());
        for (path, entry) in vfs.index().iter() {
            source.update(format!(
                "{path}\0{}\0{}\0{}\n",
                entry.archive, entry.offset, entry.size
            ));
        }
        for name in &names {
            source.update(format!("{name}\n"));
        }
        Self {
            names,
            source: source.finalize().into(),
        }
    }

    fn base(&self) -> Result<u64, String> {
        let names = self.names.iter().map(|name| (name.as_str(), 0));
        let all: Vec<(&str, u32)> = names.chain([(SOURCE, 0)]).collect();
        Ok((Records::of(&all)?.len() as u64).next_multiple_of(ALIGN))
    }

    fn head(&self) -> String {
        hex(&self.source)
    }

    /// Whether `folder`'s `packs.dat` is whole and written by this plan. Its source comes last in it.
    fn finished(&self, folder: &Path) -> Option<Vfs<impl Storage + use<>>> {
        let packs = mount(folder).ok()?;
        let entry = packs.lookup(SOURCE)?;
        let len = fs::metadata(folder.join(PACKS)).ok()?.len();
        let is_whole = len == entry.offset + u64::from(entry.size);
        let source = packs.read(entry, 0, self.source.len()).ok()?;
        (is_whole && source == self.source).then_some(packs)
    }

    /// The names already in `folder`, by the finished file or by the stopped run's list, unread.
    #[must_use]
    pub fn held(&self, folder: &Path) -> BTreeSet<String> {
        if let Some(packs) = self.finished(folder) {
            return packs
                .index()
                .iter()
                .map(|(path, _)| path.to_owned())
                .collect();
        }
        let list = fs::read_to_string(folder.join(LIST)).unwrap_or_default();
        let mut lines = list.lines();
        if lines.next() != Some(&self.head()) {
            return BTreeSet::new();
        }
        lines
            .filter_map(Placed::parse)
            .map(|placed| placed.path)
            .collect()
    }
}

/// A line of [`LIST`]. The file starts at the first [`ALIGN`] boundary after the one before.
struct Placed {
    sha256: String,
    size: u32,
    path: String,
}

impl Placed {
    fn parse(line: &str) -> Option<Self> {
        let (sha256, rest) = line.split_once(' ')?;
        let (size, path) = rest.split_once(' ')?;
        Some(Self {
            sha256: sha256.to_owned(),
            size: size.parse().ok()?,
            path: path.to_owned(),
        })
    }
}

/// The files being written.
struct Open {
    part: File,
    list: File,
    /// Where the part's last file ends.
    end: u64,
    /// Offset and size.
    files: BTreeMap<String, (u64, u32)>,
}

enum State {
    Finished(BTreeSet<String>),
    Open(Open),
}

/// A run's `packs.dat`, being written or finished before.
pub struct Packs<'a> {
    plan: &'a Plan,
    folder: PathBuf,
    base: u64,
    state: Mutex<State>,
}

impl<'a> Packs<'a> {
    /// Opens `folder`'s `packs.dat` where a run before left it: finished, or up to the last file that reads back whole.
    /// One of another plan is written anew.
    ///
    /// # Errors
    /// When a file cannot be read, written or removed.
    pub fn open(folder: &Path, plan: &'a Plan) -> Result<Self, String> {
        let base = plan.base()?;
        let at = |state| Self {
            plan,
            folder: folder.to_owned(),
            base,
            state: Mutex::new(state),
        };
        if plan.finished(folder).is_some() {
            for left in [PART, LIST] {
                remove(&folder.join(left))?;
            }
            return Ok(at(State::Finished(plan.held(folder))));
        }
        remove(&folder.join(PACKS))?;
        let open = |name: &str| {
            let path = folder.join(name);
            OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(&path)
                .map_err(|error| crate::io_error(&path, &error))
        };
        let (part, list) = (open(PART)?, open(LIST)?);
        let mut open = Open {
            part,
            list,
            end: base,
            files: BTreeMap::new(),
        };
        open.resume(&plan.head())
            .map_err(|error| crate::io_error(&folder.join(PART), &error))?;
        Ok(at(State::Open(open)))
    }

    pub fn holds(&self, path: &str) -> bool {
        match &*self.lock() {
            State::Finished(names) => names.contains(path),
            State::Open(open) => open.files.contains_key(path),
        }
    }

    /// Writes `bytes` as the next file, `path`.
    ///
    /// # Errors
    /// When the disk refuses, or the file would pass what a FAT32 card holds.
    pub fn append(&self, path: &str, bytes: &[u8]) -> Result<(), String> {
        let mut state = self.lock();
        let State::Open(open) = &mut *state else {
            return Err(format!("{path}: {PACKS} is finished without it"));
        };
        let start = open.end.next_multiple_of(ALIGN);
        let end = start + bytes.len() as u64;
        // The source, last, takes one more place.
        if end + 2 * ALIGN > LONGEST {
            return Err(format!(
                "{PACKS} passes the 4 GiB a memory card's file holds."
            ));
        }
        let size = u32::try_from(bytes.len()).map_err(|_| format!("{path}: too large"))?;
        let written = open.append(path, bytes, start, size);
        drop(state);
        written.map_err(|error| crate::io_error(&self.folder.join(PART), &error))
    }

    /// Writes the index and gives the file its name.
    ///
    /// # Errors
    /// When the disk refuses, or a file was given a name the plan has no room for.
    pub fn finish(self) -> Result<(), String> {
        let state = self
            .state
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner);
        let State::Open(mut open) = state else {
            return Ok(());
        };
        let part = self.folder.join(PART);
        let failed = |error: std::io::Error| crate::io_error(&part, &error);
        let source = open.end.next_multiple_of(ALIGN);
        let mut files: Vec<(&str, u32)> = Vec::new();
        let mut offsets = Vec::new();
        for (path, (offset, size)) in &open.files {
            files.push((path, *size));
            offsets.push(*offset);
        }
        files.push((SOURCE, 32));
        offsets.push(source);
        let records = Records::of(&files)?;
        let kib = |offset: u64| u32::try_from((offset - self.base) / KIB);
        let mut table = records
            .order
            .iter()
            .map(|&n| kib(offsets[n]).map_err(|_| "packs.dat passes 4 TiB"))
            .collect::<Result<Vec<u32>, _>>()?;
        // Entries no record names, up to where the data starts.
        let base = usize::try_from(self.base).map_err(|_| "index too large")?;
        let room = base
            .checked_sub(records.len())
            .ok_or("packs.dat's index outgrew its room")?;
        table.resize(table.len() + room / 4, 0);
        let index = records.index(&table)?;
        open.pad(source).map_err(failed)?;
        open.part.write_all(&self.plan.source).map_err(failed)?;
        open.part.seek(SeekFrom::Start(0)).map_err(failed)?;
        open.part.write_all(&index).map_err(failed)?;
        open.part.sync_all().map_err(failed)?;
        drop(open);
        let path = self.folder.join(PACKS);
        fs::rename(&part, &path).map_err(|error| crate::io_error(&path, &error))?;
        remove(&self.folder.join(LIST))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Open {
    /// Takes up the list's files while their bytes match, and cuts both files after the last that does.
    fn resume(&mut self, head: &str) -> std::io::Result<()> {
        let mut lines = BufReader::new(self.list.try_clone()?);
        let mut line = String::new();
        let mut listed = 0;
        lines.read_line(&mut line)?;
        if line.strip_suffix('\n') == Some(head) {
            listed = line.len() as u64;
            loop {
                line.clear();
                // A line cut in a letter's middle is no text: the list ends there.
                if lines.read_line(&mut line).is_err() {
                    break;
                }
                let Some(placed) = line.strip_suffix('\n').and_then(Placed::parse) else {
                    break;
                };
                let start = self.end.next_multiple_of(ALIGN);
                if !self.reads_back(start, &placed)? {
                    break;
                }
                self.end = start + u64::from(placed.size);
                self.files.insert(placed.path, (start, placed.size));
                listed += line.len() as u64;
            }
        }
        self.list.set_len(listed)?;
        self.list.seek(SeekFrom::Start(listed))?;
        if listed == 0 {
            writeln!(self.list, "{head}")?;
            self.part.set_len(0)?;
        } else {
            self.part.set_len(self.end)?;
        }
        Ok(())
    }

    fn reads_back(&mut self, start: u64, placed: &Placed) -> std::io::Result<bool> {
        self.part.seek(SeekFrom::Start(start))?;
        let mut hash = Sha256::new();
        std::io::copy(&mut (&self.part).take(u64::from(placed.size)), &mut hash)?;
        Ok(hex(&hash.finalize()) == placed.sha256)
    }

    /// Zeros from the last file's end to `start`, and the place to write there. A FAT disk leaves what it held before in a
    /// gap.
    fn pad(&mut self, start: u64) -> std::io::Result<()> {
        let from = if self.files.is_empty() { 0 } else { self.end };
        self.part.seek(SeekFrom::Start(from))?;
        std::io::copy(&mut std::io::repeat(0).take(start - from), &mut self.part)?;
        Ok(())
    }

    fn append(&mut self, path: &str, bytes: &[u8], start: u64, size: u32) -> std::io::Result<()> {
        self.pad(start)?;
        self.part.write_all(bytes)?;
        let line = format!("{} {size} {path}\n", hex(&Sha256::digest(bytes)));
        self.list.write_all(line.as_bytes())?;
        self.end = start + u64::from(size);
        self.files.insert(path.to_owned(), (start, size));
        Ok(())
    }
}

/// Hands out the results of jobs worked on side by side in the jobs' order, up to the first failure: a result past it
/// would stand in another place than in a run without one.
pub struct InOrder<T> {
    state: Mutex<Turns<T>>,
    moved: Condvar,
}

struct Turns<T> {
    next: usize,
    /// The finished ones after `next`.
    waiting: BTreeMap<usize, T>,
    is_stopped: bool,
}

impl<T> Default for InOrder<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> InOrder<T> {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            state: Mutex::new(Turns {
                next: 0,
                waiting: BTreeMap::new(),
                is_stopped: false,
            }),
            moved: Condvar::new(),
        }
    }

    /// Waits until job `n` is at most [`AHEAD`] past the next one out. False once the run has stopped.
    pub fn wait(&self, n: usize) -> bool {
        let turns = self
            .moved
            .wait_while(self.lock(), |turns| {
                !turns.is_stopped && n > turns.next + AHEAD
            })
            .unwrap_or_else(PoisonError::into_inner);
        !turns.is_stopped
    }

    /// Hands out nothing more.
    pub fn stop(&self) {
        self.lock().is_stopped = true;
        self.moved.notify_all();
    }

    /// Takes job `n`'s result, and hands every one whose turn it now is to `out`. An error of `out` stops the run.
    ///
    /// # Errors
    /// `out`'s first error.
    pub fn put(
        &self,
        n: usize,
        result: T,
        mut out: impl FnMut(T) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut turns = self.lock();
        turns.waiting.insert(n, result);
        while !turns.is_stopped {
            let next = turns.next;
            let Some(result) = turns.waiting.remove(&next) else {
                break;
            };
            if let Err(error) = out(result) {
                turns.is_stopped = true;
                drop(turns);
                self.moved.notify_all();
                return Err(error);
            }
            turns.next += 1;
        }
        drop(turns);
        self.moved.notify_all();
        Ok(())
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Turns<T>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The one run at work in a folder. Two would write the same parts, and the one still running when the other ends would
/// write on into the finished file. The system frees the lock of a killed run.
pub struct Alone {
    path: PathBuf,
    _lock: File,
}

impl Alone {
    /// Takes `folder` for this run.
    ///
    /// # Errors
    /// When another run is at work in `folder`, or the lock's file cannot be made.
    pub fn in_folder(folder: &Path) -> Result<Self, String> {
        let path = folder.join(LOCK);
        let lock = File::create(&path).map_err(|error| crate::io_error(&path, &error))?;
        // A disk that has no locks, as some network shares, gives another error and is written without one.
        if matches!(lock.try_lock(), Err(TryLockError::WouldBlock)) {
            return Err(format!(
                "Another converter is writing into {}. Wait until it ends, or close it, and start again.",
                folder.display()
            ));
        }
        Ok(Self { path, _lock: lock })
    }
}

impl Drop for Alone {
    fn drop(&mut self) {
        drop(fs::remove_file(&self.path));
    }
}

#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

/// Removes the file at `path` if it is there.
///
/// # Errors
/// When the system refuses.
pub fn remove(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            Err(crate::io_error(path, &error))
        }
        _ => Ok(()),
    }
}

/// Mounts `folder`'s `packs.dat` as the Vita does.
///
/// # Errors
/// When it cannot be read or its index is malformed.
pub fn mount(folder: &Path) -> Result<Vfs<impl Storage + use<>>, String> {
    let path = folder.join(PACKS);
    let file = File::open(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    Vfs::mount(crate::Files(vec![file]), [None])
}

#[cfg(test)]
mod tests {
    use res::Source as _;

    use super::{AHEAD, Alone, InOrder, LIST, LOCK, PACKS, PART, Packs, Plan};

    fn plan(source: u8) -> Plan {
        Plan {
            names: [
                "data/a/0.mpk",
                "data/a/0@blur 4.mpk",
                "data/b/0.mpk",
                "data/m.mp4",
            ]
            .map(str::to_owned)
            .to_vec(),
            source: [source; 32],
        }
    }

    /// The files of a run, the movie's kind not the one its plan named.
    fn files() -> [(&'static str, Vec<u8>); 4] {
        [
            ("data/a/0.mpk", vec![1; 40_000]),
            ("data/a/0@blur 4.mpk", vec![2; 5]),
            ("data/b/0.mpk", vec![3; 16_384]),
            ("data/m.frames", vec![4; 100]),
        ]
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-scratch/install-packs")
            .join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Appends what `folder` lacks and finishes. Returns how many files it lacked, and the bytes of `packs.dat`.
    fn run(folder: &std::path::Path, plan: &Plan) -> (usize, Vec<u8>) {
        let packs = Packs::open(folder, plan).unwrap();
        let mut written = 0;
        for (path, bytes) in files() {
            if !packs.holds(path) {
                packs.append(path, &bytes).unwrap();
                written += 1;
            }
        }
        packs.finish().unwrap();
        (written, std::fs::read(folder.join(PACKS)).unwrap())
    }

    #[test]
    fn every_file_reads_back_from_the_archive_and_a_rerun_keeps_it() {
        let dir = scratch("whole");
        let (written, bytes) = run(&dir, &plan(1));
        assert_eq!(written, 4);
        let packs = super::mount(&dir).unwrap();
        for (path, bytes) in files() {
            let entry = packs.lookup(path).unwrap();
            assert_eq!(entry.offset % super::ALIGN, 0);
            let read = packs.read(entry, 0, usize::try_from(entry.read_len()).unwrap());
            assert_eq!(read.unwrap(), bytes, "{path}");
        }
        assert_eq!(run(&dir, &plan(1)), (0, bytes));
        assert_eq!(run(&dir, &plan(2)).0, 4, "made from other archives");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    }

    /// A kill leaves any beginning of the two files: every cut of each resumes to the same bytes.
    #[test]
    fn a_run_stopped_anywhere_ends_in_the_same_bytes() {
        let (_, whole) = run(&scratch("reference"), &plan(1));
        let dir = scratch("stopped");
        let (part, list) = (dir.join(PART), dir.join(LIST));
        let made_from = plan(1);
        let packs = Packs::open(&dir, &made_from).unwrap();
        for (path, bytes) in &files()[..3] {
            packs.append(path, bytes).unwrap();
        }
        drop(packs);
        let left = [&part, &list].map(|path| std::fs::read(path).unwrap());
        let mut seen = std::collections::BTreeSet::new();
        let list_cuts = (0..=left[1].len()).map(|cut| (left[0].len(), cut));
        let part_cuts = (0..=left[0].len())
            .step_by(4096)
            .map(|cut| (cut, left[1].len()));
        for (part_len, list_len) in list_cuts.chain(part_cuts) {
            let _ = std::fs::remove_file(dir.join(PACKS));
            std::fs::write(&part, &left[0][..part_len]).unwrap();
            std::fs::write(&list, &left[1][..list_len]).unwrap();
            let (written, bytes) = run(&dir, &plan(1));
            assert!(bytes == whole, "cut at {part_len} and {list_len}");
            seen.insert(written);
        }
        assert_eq!(seen.into_iter().collect::<Vec<_>>(), [1, 2, 3, 4]);
        // Killed between the rename and the list's removal.
        std::fs::write(&list, &left[1]).unwrap();
        assert_eq!(run(&dir, &plan(1)), (0, whole));
        assert!(!list.exists());
    }

    #[test]
    fn results_come_out_in_the_jobs_order() {
        let order = InOrder::new();
        let mut out = Vec::new();
        for n in [2, 0, 3, 1] {
            order
                .put(n, n, |n| {
                    out.push(n);
                    Ok(())
                })
                .unwrap();
        }
        assert_eq!(out, [0, 1, 2, 3]);
    }

    /// A later file written after a full disk refused one would lie in its place in the next run's `packs.dat`.
    #[test]
    fn nothing_goes_out_past_a_failure() {
        let order = InOrder::new();
        let mut asked = Vec::new();
        order.put(1, 1, |_| Ok(())).unwrap();
        let full = order.put(0, 0, |n| {
            asked.push(n);
            Err("full".to_owned())
        });
        assert_eq!((full, asked), (Err("full".to_owned()), vec![0]));
        assert_eq!(order.put(2, 2, |_| Err("asked".to_owned())), Ok(()));
        assert!(!order.wait(3 + AHEAD), "the workers go home");
    }

    #[test]
    fn a_second_run_in_the_folder_is_refused_until_the_first_ends() {
        let dir = scratch("alone");
        let first = Alone::in_folder(&dir).unwrap();
        assert!(Alone::in_folder(&dir).is_err());
        assert!(
            dir.join(LOCK).exists(),
            "the refused one takes nothing away"
        );
        drop(first);
        assert!(!dir.join(LOCK).exists());
        std::fs::write(dir.join(LOCK), "").unwrap();
        Alone::in_folder(&dir).unwrap();
    }
}
