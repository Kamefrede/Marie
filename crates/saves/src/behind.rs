//! The saves' folder behind a thread of its own: no write, and no read a screen can wait for, runs on the caller's.
//!
//! The thread takes the card's work strictly in order, so a read asked for after a write sees it. A write counts as done
//! only once [`Store::writing`] says so: the player is told of a save after that, never before.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};

use crate::dir::Dir;
use crate::slot::{RANKED, Slot, Store, Thumbnail};

enum Job {
    /// Lists the folder and reads each slot's rank.
    Scan,
    /// Reads these files whole.
    Fetch(Vec<String>),
    Write {
        name: String,
        previous: Option<String>,
        bytes: Vec<u8>,
    },
}

/// What is known of a file: all of it, or its first [`RANKED`] bytes.
struct Known {
    read: Result<Vec<u8>, String>,
    whole: bool,
}

impl Known {
    fn rank(bytes: &[u8]) -> Self {
        Self {
            read: Ok(bytes[..bytes.len().min(RANKED)].to_vec()),
            whole: false,
        }
    }
}

#[derive(Default)]
struct State {
    waiting: VecDeque<Job>,
    /// The thread works on a job it took off `waiting`; whether that is a write.
    working: Option<bool>,
    /// The folder's files as they stand once every waiting write is done; `None` until the first scan ends.
    files: Option<BTreeMap<String, Known>>,
    failed: Vec<String>,
    closing: bool,
}

impl State {
    /// Takes `files` as read from the card, with the writes still waiting laid over them.
    fn lay_waiting_over(&mut self) {
        let Some(files) = &mut self.files else {
            return;
        };
        for job in &self.waiting {
            if let Job::Write { name, bytes, .. } = job {
                files.insert(name.clone(), Known::rank(bytes));
            }
        }
    }

    fn knows_whole(&self, name: &str) -> bool {
        self.files
            .as_ref()
            .is_some_and(|files| files.get(name).is_none_or(|known| known.whole))
    }
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn push(&self, job: Job) {
        self.lock().waiting.push_back(job);
        self.changed.notify_all();
    }

    fn serve(&self, dir: &mut Dir, mut before_each: impl FnMut()) {
        loop {
            let mut state = self
                .changed
                .wait_while(self.lock(), |state| {
                    state.waiting.is_empty() && !state.closing
                })
                .unwrap_or_else(PoisonError::into_inner);
            let Some(job) = state.waiting.pop_front() else {
                return;
            };
            state.working = Some(matches!(job, Job::Write { .. }));
            drop(state);
            before_each();
            self.run(dir, job);
            self.lock().working = None;
            self.changed.notify_all();
        }
    }

    fn run(&self, dir: &mut Dir, job: Job) {
        match job {
            Job::Scan => {
                let files = scan(dir);
                let mut state = self.lock();
                state.files = Some(files);
                state.lay_waiting_over();
            }
            Job::Fetch(names) => {
                let read: Vec<_> = names
                    .into_iter()
                    .map(|name| {
                        let read = dir.read(&name, usize::MAX);
                        (name, Known { read, whole: true })
                    })
                    .collect();
                let mut state = self.lock();
                if let Some(files) = &mut state.files {
                    files.extend(read);
                }
                state.lay_waiting_over();
            }
            Job::Write {
                name,
                previous,
                bytes,
            } => {
                let written = match previous {
                    Some(previous) => dir.write_over(&name, &previous, &bytes),
                    None => dir.write(&name, &bytes),
                };
                if let Err(error) = written {
                    let mut state = self.lock();
                    state.failed.push(error);
                    // What the write replaced stands again: the folder is read anew before anything else asks.
                    state.files = None;
                    state.waiting.push_front(Job::Scan);
                }
            }
        }
    }
}

/// The folder's files with each slot's rank read. A folder that cannot be listed holds none: [`Behind::list`] asks it
/// again for the error.
fn scan(dir: &Dir) -> BTreeMap<String, Known> {
    dir.list()
        .unwrap_or_default()
        .into_iter()
        .map(|name| {
            let read = match Slot::from_file_name(&name) {
                Some(_) => dir.read(&name, RANKED),
                None => Ok(Vec::new()),
            };
            (name, Known { read, whole: false })
        })
        .collect()
}

pub struct Behind {
    /// The platform's side of the store: its clock and the thumbnail.
    pub dir: Dir,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Behind {
    /// Starts the thread over `dir`. It runs `before_each` before each job.
    pub fn start(dir: Dir, before_each: impl FnMut() + Send + 'static) -> Self {
        let shared = Arc::new(Shared::default());
        shared.push(Job::Scan);
        let mut own = Dir::new(dir.path.clone(), dir.clock);
        let served = Arc::clone(&shared);
        let thread = thread::spawn(move || served.serve(&mut own, before_each));
        Self {
            dir,
            shared,
            thread: Some(thread),
        }
    }

    fn enqueue(&self, name: &str, previous: Option<&str>, bytes: &[u8]) {
        let mut state = self.shared.lock();
        if previous.is_some() {
            state.waiting.retain(
                |job| !matches!(job, Job::Write { name: waiting, previous: Some(_), .. } if waiting == name),
            );
        }
        state.waiting.push_back(Job::Write {
            name: name.to_owned(),
            previous: previous.map(str::to_owned),
            bytes: bytes.to_vec(),
        });
        state.lay_waiting_over();
        drop(state);
        self.shared.changed.notify_all();
    }
}

impl Drop for Behind {
    /// Writes what still waits.
    fn drop(&mut self) {
        self.shared.lock().closing = true;
        self.shared.changed.notify_all();
        if let Some(thread) = self.thread.take() {
            drop(thread.join());
        }
    }
}

impl Store for Behind {
    fn now(&self) -> u64 {
        self.dir.now()
    }

    fn list(&self) -> Result<Vec<String>, String> {
        if let Some(files) = &self.shared.lock().files
            && !files.is_empty()
        {
            return Ok(files.keys().cloned().collect());
        }
        self.wait();
        self.dir.list()
    }

    fn read(&self, name: &str, len: usize) -> Result<Vec<u8>, String> {
        if let Some(known) = self
            .shared
            .lock()
            .files
            .as_ref()
            .and_then(|files| files.get(name))
            && (known.whole || (len <= RANKED && Slot::from_file_name(name).is_some()))
        {
            return known
                .read
                .clone()
                .map(|bytes| bytes[..len.min(bytes.len())].to_vec());
        }
        self.wait();
        self.dir.read(name, len)
    }

    fn write(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.enqueue(name, None, bytes);
        Ok(())
    }

    /// A write of `name` that still waits is dropped for this one, which holds all it held.
    fn write_over(&mut self, name: &str, previous: &str, bytes: &[u8]) -> Result<(), String> {
        self.enqueue(name, Some(previous), bytes);
        Ok(())
    }

    fn thumbnail(&mut self) -> Result<Thumbnail, String> {
        self.dir.thumbnail()
    }

    /// A save's rank comes from the scan, so a save waits for that too.
    fn thumbnail_due(&self) -> bool {
        self.dir.thumbnail_due() || self.shared.lock().files.is_none()
    }

    fn ready(&mut self, slots: &[Slot]) -> bool {
        let mut state = self.shared.lock();
        let names: Vec<String> = slots.iter().map(|slot| slot.file_name()).collect();
        let missing: Vec<String> = names
            .iter()
            .filter(|name| !state.knows_whole(name))
            .cloned()
            .collect();
        if state.files.is_none() {
            return false;
        }
        if missing.is_empty() {
            return true;
        }
        let asked = state.waiting.iter().any(|job| matches!(job, Job::Fetch(_)))
            || state.working == Some(false);
        if !asked {
            // Only what the screen shows stays whole: a slot is some hundred KB.
            for (name, known) in state.files.iter_mut().flatten() {
                if known.whole
                    && !names.contains(name)
                    && let Ok(bytes) = &known.read
                {
                    *known = Known::rank(bytes);
                }
            }
            state.waiting.push_back(Job::Fetch(missing));
            drop(state);
            self.shared.changed.notify_all();
        }
        false
    }

    fn writing(&self) -> bool {
        let state = self.shared.lock();
        state.working == Some(true)
            || state
                .waiting
                .iter()
                .any(|job| matches!(job, Job::Write { .. }))
    }

    fn wait(&self) {
        let idle = self
            .shared
            .changed
            .wait_while(self.shared.lock(), |state| {
                state.working.is_some() || !state.waiting.is_empty()
            })
            .unwrap_or_else(PoisonError::into_inner);
        drop(idle);
    }

    fn take_failed(&mut self) -> Vec<String> {
        std::mem::take(&mut self.shared.lock().failed)
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::mpsc::{self, Receiver, Sender};

    use super::*;
    use crate::system::{FILE_NAME, PREVIOUS_NAME};

    /// A store whose thread takes a job, the first scan included, each time the sender gives it one.
    fn held(name: &str) -> (Behind, Sender<()>) {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join(format!("../../target/behind-{name}-{}", std::process::id()));
        let (go, gate): (Sender<()>, Receiver<()>) = mpsc::channel();
        // A dropped sender lets every job through.
        let behind = Behind::start(Dir::new(path, || 0), move || {
            let _ = gate.recv();
        });
        (behind, go)
    }

    fn slot(number: u32) -> Slot {
        Slot {
            kind: crate::slot::Kind::Save,
            number,
        }
    }

    fn remove(behind: Behind) {
        let path = behind.dir.path.clone();
        drop(behind);
        std::fs::remove_dir_all(path).unwrap();
    }

    /// The card stands still: a write and every question a frame asks return, and nothing counts as saved.
    #[test]
    fn a_frame_never_waits_for_the_card() {
        let (mut behind, go) = held("still");
        assert!(behind.thumbnail_due(), "a save waits for the ranks");
        behind.write("save-01.msv", b"one").unwrap();
        assert!(behind.writing());
        assert!(!behind.ready(&[slot(1)]));
        assert!(!behind.dir.path.exists());
        drop(go);
        behind.wait();
        assert!(!behind.writing());
        assert_eq!(behind.dir.read("save-01.msv", 9).unwrap(), b"one");
        remove(behind);
    }

    /// A screen that asks right after a write gets the written file, though the same file's older read was under way.
    #[test]
    fn a_read_after_a_write_sees_it() {
        let (mut behind, go) = held("order");
        behind.write("save-01.msv", b"old").unwrap();
        go.send(()).unwrap();
        go.send(()).unwrap();
        while behind.writing() || behind.thumbnail_due() {
            std::thread::yield_now();
        }
        assert!(!behind.ready(&[slot(1)]), "asks for the old file");
        behind.write("save-01.msv", b"new").unwrap();
        drop(go);
        while !behind.ready(&[slot(1)]) {
            std::thread::yield_now();
        }
        assert_eq!(behind.read("save-01.msv", usize::MAX).unwrap(), b"new");
        assert_eq!(behind.list().unwrap(), ["save-01.msv"]);
        remove(behind);
    }

    /// The newest system file replaces one still waiting, behind the save asked for between them, and the file on the
    /// card is the one kept as the previous.
    #[test]
    fn a_system_file_replaces_one_still_waiting() {
        let (mut behind, go) = held("system");
        go.send(()).unwrap();
        behind
            .write_over(FILE_NAME, PREVIOUS_NAME, b"first")
            .unwrap();
        go.send(()).unwrap();
        while behind.writing() {
            std::thread::yield_now();
        }
        // The thread stands in this one, so what follows waits.
        behind.write("save-02.msv", b"before").unwrap();
        while !behind.shared.lock().waiting.is_empty() {
            std::thread::yield_now();
        }
        behind
            .write_over(FILE_NAME, PREVIOUS_NAME, b"second")
            .unwrap();
        behind.write("save-01.msv", b"save").unwrap();
        behind
            .write_over(FILE_NAME, PREVIOUS_NAME, b"third")
            .unwrap();
        assert_eq!(behind.shared.lock().waiting.len(), 2);
        drop(go);
        behind.wait();
        assert_eq!(behind.dir.read(FILE_NAME, 9).unwrap(), b"third");
        assert_eq!(behind.dir.read(PREVIOUS_NAME, 9).unwrap(), b"first");
        assert_eq!(behind.dir.read("save-01.msv", 9).unwrap(), b"save");
        remove(behind);
    }

    /// A failed write is told once, the old file is read again, and the writes after it still land.
    #[test]
    fn a_failed_write_is_told_and_the_old_file_stands() {
        let (mut behind, go) = held("failed");
        drop(go);
        behind.write("save-01.msv", b"old").unwrap();
        behind.wait();
        let in_the_way = behind.dir.path.join("save-01.msv.new");
        std::fs::create_dir(&in_the_way).unwrap();
        behind.write("save-01.msv", b"new").unwrap();
        behind.write("save-02.msv", b"two").unwrap();
        while behind.writing() {
            std::thread::yield_now();
        }
        assert_eq!(behind.take_failed().len(), 1);
        assert_eq!(behind.take_failed(), [] as [String; 0]);
        std::fs::remove_dir(in_the_way).unwrap();
        assert_eq!(behind.read("save-01.msv", usize::MAX).unwrap(), b"old");
        assert_eq!(behind.read("save-02.msv", usize::MAX).unwrap(), b"two");
        remove(behind);
    }

    /// The app's end: what still waits is written before the store is gone.
    #[test]
    fn the_end_writes_what_waits() {
        let (mut behind, go) = held("end");
        behind.write("save-01.msv", b"one").unwrap();
        behind
            .write_over(FILE_NAME, PREVIOUS_NAME, b"system")
            .unwrap();
        let after = Dir::new(behind.dir.path.clone(), || 0);
        drop(go);
        drop(behind);
        assert_eq!(after.read("save-01.msv", 9).unwrap(), b"one");
        assert_eq!(after.read(FILE_NAME, 9).unwrap(), b"system");
        std::fs::remove_dir_all(&after.path).unwrap();
    }
}
