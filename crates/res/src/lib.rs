//! The VFS over a [`Storage`] and the read queue: positioned reads of at most one chunk, served earliest need-by
//! first. The platform owns the I/O thread and the clock: it runs [`Queue::serve`] on its thread and passes times in.
//! Times are microseconds on the caller's clock.

pub mod file;
pub mod manifest;
pub mod pack;
pub mod picture;
pub mod reopen;

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError, mpsc};

use format::cfi::{BLOCK, RotateKey};
use format::libp::{Entry, Header, IndexBuilder, MergedIndex};
use format::splice::RENAMED_PICTURES;

/// The archive of the game's own files, which the converter writes (`install::game`), and its key.
pub const GAME: &str = "game.dat";
pub const GAME_KEY: RotateKey = RotateKey::ACTA_EST_FABULA;

/// The archive of the pictures and movies the converter made (`install::packs`). It has no cipher.
pub const PACKS: &str = "packs.dat";

/// Positioned reads from the mounted archives, one handle per archive.
pub trait Storage: Sync {
    /// Fills `buf` from `offset` in archive `archive` (mount order).
    ///
    /// # Errors
    /// When the archive cannot be read, or ends before `buf` is full.
    fn read_at(&self, archive: u8, offset: u64, buf: &mut [u8]) -> Result<(), String>;
}

/// Where [`Queue::serve`] reads chunks from: the mounted archives, or anything else that maps an [`Entry`] to bytes.
pub trait Source: Sync {
    /// Reads `len` bytes of `entry` from `start`, a block-aligned offset within it, ready to use.
    ///
    /// # Errors
    /// When the bytes cannot be read.
    fn read(&self, entry: Entry, start: u64, len: usize) -> Result<Vec<u8>, String>;
}

/// `data3`'s title folder, which `data4`'s own hides, and the name [`Vfs::mount_editions`] keeps it under.
pub const TITLE_FOLDER: &str = "data/screen/title/";
pub const AMANTES_TITLE_FOLDER: &str = "data/screen/title.aa/";
/// `data3`'s list of the CG tab, which `data4`'s own hides, and the name [`Vfs::mount_editions`] keeps it under.
pub const CG_LIST: &str = "data/extra/cg.csv";
pub const AMANTES_CG_LIST: &str = "data/extra/cg.aa.csv";
/// The folders of the story's CGs and of Extra's tiles.
const CG_FOLDERS: [&str; 2] = ["data/picture/event/", "data/picture/event/thumbnl/"];

/// The archives mounted in order into one merged index, each with its cipher key, if it has one.
pub struct Vfs<S> {
    storage: S,
    keys: Vec<Option<RotateKey>>,
    index: MergedIndex,
}

impl<S: Storage> Vfs<S> {
    /// Reads and mounts each archive's index; `keys[n]` is archive `n`'s key, `None` for an archive with no cipher.
    ///
    /// # Errors
    /// When an index cannot be read or is malformed.
    pub fn mount(
        storage: S,
        keys: impl IntoIterator<Item = impl Into<Option<RotateKey>>>,
    ) -> Result<Self, String> {
        let keys: Vec<Option<RotateKey>> = keys.into_iter().map(Into::into).collect();
        let mut builder = IndexBuilder::new();
        for (archive, key) in (0..).zip(&keys) {
            mount_index(&mut builder, &storage, archive, key.as_ref())?;
        }
        Ok(Self {
            storage,
            keys,
            index: builder.finish(),
        })
    }

    /// The PC's archives as [`Self::mount`] takes them, `data4`'s last, the title folder and the CG list it hides kept
    /// as [`AMANTES_TITLE_FOLDER`] and [`AMANTES_CG_LIST`], and the pictures it replaces under the names of
    /// [`format::splice::RENAMED_PICTURES`]. `game.dat`, written from this index, holds them all as its own files.
    ///
    /// # Errors
    /// When an index cannot be read or is malformed.
    pub fn mount_editions(storage: S, keys: Vec<RotateKey>) -> Result<Self, String> {
        let mut builder = IndexBuilder::new();
        for (archive, key) in (0..).zip(&keys) {
            if usize::from(archive) + 1 == keys.len() {
                let pictures = CG_FOLDERS.iter().flat_map(|folder| {
                    RENAMED_PICTURES
                        .map(|(name, kept)| (format!("{folder}{name}"), format!("{folder}{kept}")))
                });
                let lists = [
                    (TITLE_FOLDER, AMANTES_TITLE_FOLDER),
                    (CG_LIST, AMANTES_CG_LIST),
                ];
                for (hidden, kept) in lists
                    .map(|(hidden, kept)| (hidden.to_owned(), kept.to_owned()))
                    .into_iter()
                    .chain(pictures)
                {
                    builder
                        .also_as(&hidden, &kept)
                        .map_err(|error| format!("{kept}: {error}"))?;
                }
            }
            mount_index(&mut builder, &storage, archive, Some(key))?;
        }
        Ok(Self {
            storage,
            keys: keys.into_iter().map(Some).collect(),
            index: builder.finish(),
        })
    }

    #[must_use]
    pub fn lookup(&self, path: &str) -> Option<Entry> {
        self.index.lookup(path)
    }

    /// The copy of `path` that `entry`, the winning one, hides: the last mounted before it. It reads the indexes of the
    /// archives under `entry`'s again, since the merged index keeps winners only.
    ///
    /// # Errors
    /// When an index cannot be read or is malformed.
    pub fn hidden_by(&self, entry: Entry, path: &str) -> Result<Option<Entry>, String> {
        for (archive, key) in (0..entry.archive).zip(&self.keys).rev() {
            let mut builder = IndexBuilder::new();
            mount_index(&mut builder, &self.storage, archive, key.as_ref())?;
            if let Some(found) = builder.finish().lookup(path) {
                return Ok(Some(Entry { archive, ..found }));
            }
        }
        Ok(None)
    }

    /// Fills `buf` from `start`, a block-aligned offset within `entry`, decrypted. It may read past the entry's end, into
    /// the padding of its last block.
    ///
    /// # Errors
    /// When the bytes cannot be read.
    pub fn read_into(&self, entry: Entry, start: u64, buf: &mut [u8]) -> Result<(), String> {
        let key = self
            .keys
            .get(usize::from(entry.archive))
            .ok_or("entry of an unmounted archive")?;
        let offset = entry.offset + start;
        self.storage.read_at(entry.archive, offset, buf)?;
        if let Some(key) = key {
            key.decrypt(offset, buf);
        }
        Ok(())
    }

    #[must_use]
    pub const fn index(&self) -> &MergedIndex {
        &self.index
    }
}

fn mount_index(
    builder: &mut IndexBuilder,
    storage: &impl Storage,
    archive: u8,
    key: Option<&RotateKey>,
) -> Result<(), String> {
    builder
        .mount(&read_index(storage, archive, key)?)
        .map_err(|error| format!("archive {archive}: {error}"))
}

fn read_index(
    storage: &impl Storage,
    archive: u8,
    key: Option<&RotateKey>,
) -> Result<Vec<u8>, String> {
    let decrypt = |bytes: &mut [u8]| {
        if let Some(key) = key {
            key.decrypt(0, bytes);
        }
    };
    let mut header = [0; Header::LEN];
    storage.read_at(archive, 0, &mut header)?;
    decrypt(&mut header);
    let header = Header::parse(&header).map_err(|error| format!("archive {archive}: {error}"))?;
    let len = usize::try_from(header.index_read_len()).map_err(|_| "index too large")?;
    let mut index = vec![0; len];
    storage.read_at(archive, 0, &mut index)?;
    decrypt(&mut index);
    Ok(index)
}

impl<S: Storage> Source for Vfs<S> {
    /// Reads and decrypts `len` bytes of `entry` from `start`, a block-aligned offset within it.
    fn read(&self, entry: Entry, start: u64, len: usize) -> Result<Vec<u8>, String> {
        let mut bytes = vec![0; len];
        self.read_into(entry, start, &mut bytes)?;
        let end = u64::from(entry.size).saturating_sub(start);
        bytes.truncate(usize::try_from(end).unwrap_or(usize::MAX));
        Ok(bytes)
    }
}

/// The next chunk of request `tag` from the channel [`Queue::serve`]'s sink feeds.
///
/// Chunks of other tags are dropped: they belong to requests that failed and were cancelled after the I/O thread had already served them.
///
/// # Errors
/// When the I/O thread stopped.
pub fn next_chunk(chunks: &mpsc::Receiver<Chunk>, tag: u32) -> Result<Chunk, mpsc::RecvError> {
    loop {
        let chunk = chunks.recv()?;
        if chunk.tag == tag {
            return Ok(chunk);
        }
    }
}

/// One served chunk of a request: the bytes of `entry` from `index * chunk` on, decrypted.
#[derive(Debug)]
pub struct Chunk {
    pub tag: u32,
    pub index: u32,
    /// The request's last chunk.
    pub last: bool,
    pub bytes: Result<Vec<u8>, String>,
    pub queued_at: u64,
    pub ready_at: u64,
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Pending {
    need_by: u64,
    /// Queue order, so equal need-by times are served first in, first out.
    sequence: u64,
    tag: u32,
    index: u32,
    last: bool,
    entry: (u8, u64, u32),
    queued_at: u64,
}

#[derive(Default)]
struct State {
    heap: BinaryHeap<Reverse<Pending>>,
    sequence: u64,
    closed: bool,
}

/// The read queue. Share it between the threads that request and the one I/O thread that serves.
pub struct Queue {
    chunk: u32,
    state: Mutex<State>,
    ready: Condvar,
}

/// The read size the architecture starts from, until the art benchmark sets it.
pub const DEFAULT_CHUNK: u32 = 64 * 1024;

impl Queue {
    /// # Panics
    /// When `chunk` is zero or not a whole number of cipher blocks.
    #[must_use]
    pub fn new(chunk: u32) -> Self {
        assert!(
            chunk > 0 && (chunk as usize).is_multiple_of(BLOCK),
            "chunk {chunk} is not a whole number of cipher blocks"
        );
        Self {
            chunk,
            state: Mutex::new(State::default()),
            ready: Condvar::new(),
        }
    }

    #[must_use]
    pub const fn chunk(&self) -> u32 {
        self.chunk
    }

    /// Queues `entry` as a sequence of chunks under `tag`: chunk `n` must be ready by `need_by + n * step`. Returns
    /// the chunk count.
    pub fn request(&self, tag: u32, entry: Entry, need_by: u64, step: u64, now: u64) -> u32 {
        let chunks = self.push(&mut self.lock(), tag, entry, need_by, step, now);
        self.ready.notify_one();
        chunks
    }

    /// Queues every `(tag, entry)` under one lock, all due by `need_by` with no step between chunks, so the I/O
    /// thread serves nothing else between them that is due later.
    pub fn request_batch(
        &self,
        requests: impl IntoIterator<Item = (u32, Entry)>,
        need_by: u64,
        now: u64,
    ) {
        let mut state = self.lock();
        for (tag, entry) in requests {
            self.push(&mut state, tag, entry, need_by, 0, now);
        }
        drop(state);
        self.ready.notify_one();
    }

    fn push(
        &self,
        state: &mut State,
        tag: u32,
        entry: Entry,
        need_by: u64,
        step: u64,
        now: u64,
    ) -> u32 {
        let chunks = u32::try_from(entry.read_len().div_ceil(u64::from(self.chunk)))
            .unwrap_or(u32::MAX)
            .max(1);
        for index in 0..chunks {
            state.sequence += 1;
            let pending = Pending {
                need_by: need_by.saturating_add(step.saturating_mul(u64::from(index))),
                sequence: state.sequence,
                tag,
                index,
                last: index + 1 == chunks,
                entry: (entry.archive, entry.offset, entry.size),
                queued_at: now,
            };
            state.heap.push(Reverse(pending));
        }
        chunks
    }

    /// Drops every queued chunk of `tag`; a chunk already being read still completes.
    pub fn cancel(&self, tag: u32) {
        self.lock()
            .heap
            .retain(|Reverse(pending)| pending.tag != tag);
    }

    /// Makes [`Queue::serve`] return once its current chunk is done; queued chunks are dropped.
    pub fn close(&self) {
        let mut state = self.lock();
        state.closed = true;
        state.heap.clear();
        drop(state);
        self.ready.notify_all();
    }

    /// The I/O loop: waits for a request, reads the earliest need-by chunk, hands it to `sink`, until closed.
    pub fn serve(&self, source: &impl Source, now: impl Fn() -> u64, mut sink: impl FnMut(Chunk)) {
        while let Some(pending) = self.next() {
            let (archive, offset, size) = pending.entry;
            let entry = Entry {
                archive,
                offset,
                size,
            };
            let start = u64::from(pending.index) * u64::from(self.chunk);
            let len = entry
                .read_len()
                .saturating_sub(start)
                .min(u64::from(self.chunk));
            let bytes = usize::try_from(len)
                .map_err(|_| "chunk too large".to_owned())
                .and_then(|len| source.read(entry, start, len));
            sink(Chunk {
                tag: pending.tag,
                index: pending.index,
                last: pending.last,
                bytes,
                queued_at: pending.queued_at,
                ready_at: now(),
            });
        }
    }

    fn next(&self) -> Option<Pending> {
        let mut state = self.lock();
        loop {
            if state.closed {
                return None;
            }
            if let Some(Reverse(pending)) = state.heap.pop() {
                return Some(pending);
            }
            state = self
                .ready
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(size: u32) -> Entry {
        Entry {
            archive: 0,
            offset: 0x400,
            size,
        }
    }

    fn drain(queue: &Queue) -> Vec<(u32, u32, u64)> {
        let mut served = Vec::new();
        let mut state = queue.lock();
        while let Some(Reverse(pending)) = state.heap.pop() {
            served.push((pending.tag, pending.index, pending.need_by));
        }
        served
    }

    #[test]
    fn earliest_need_by_first_and_streams_interleave_behind_tiles() {
        let queue = Queue::new(64);
        // A 200-byte stream is four chunks due at 1000, 1100, 1200, 1300; then two one-chunk tiles due at 1050.
        assert_eq!(queue.request(9, entry(200), 1000, 100, 0), 4);
        assert_eq!(queue.request(1, entry(10), 1050, 0, 5), 1);
        assert_eq!(queue.request(2, entry(64), 1050, 0, 5), 1);
        assert_eq!(
            drain(&queue),
            [
                (9, 0, 1000),
                (1, 0, 1050),
                (2, 0, 1050),
                (9, 1, 1100),
                (9, 2, 1200),
                (9, 3, 1300)
            ]
        );
    }

    #[test]
    fn a_batch_is_served_before_a_stream_chunk_due_later() {
        let queue = Queue::new(64);
        queue.request(9, entry(200), 1000, 100, 0);
        queue.request_batch([(1, entry(10)), (2, entry(100))], 1050, 5);
        assert_eq!(
            drain(&queue),
            [
                (9, 0, 1000),
                (1, 0, 1050),
                (2, 0, 1050),
                (2, 1, 1050),
                (9, 1, 1100),
                (9, 2, 1200),
                (9, 3, 1300)
            ]
        );
    }

    #[test]
    fn cancel_drops_only_that_tag() {
        let queue = Queue::new(64);
        queue.request(9, entry(500), 0, 10, 0);
        queue.request(1, entry(10), 5, 0, 0);
        queue.cancel(9);
        assert_eq!(drain(&queue), [(1, 0, 5)]);
    }

    struct Zeros;

    impl Source for Zeros {
        fn read(&self, _: Entry, _: u64, len: usize) -> Result<Vec<u8>, String> {
            Ok(vec![0; len])
        }
    }

    #[test]
    fn a_failed_request_leaves_no_chunks_for_the_next() {
        let queue = std::sync::Arc::new(Queue::new(64));
        let (sink, chunks) = mpsc::channel();
        let io = {
            let queue = std::sync::Arc::clone(&queue);
            std::thread::spawn(move || queue.serve(&Zeros, || 0, |chunk| drop(sink.send(chunk))))
        };
        queue.request(1, entry(256), 0, 0, 0);
        assert_eq!(next_chunk(&chunks, 1).map(|chunk| chunk.index), Ok(0));
        // The consumer fails here (its texture allocation, on the Vita) and cancels the rest of request 1.
        queue.cancel(1);
        queue.request(2, entry(100), 0, 0, 0);
        // 100 bytes read as whole cipher blocks: 64 and 48.
        let mut served = Vec::new();
        loop {
            let chunk = next_chunk(&chunks, 2).expect("the I/O thread runs");
            served.push((chunk.tag, chunk.index, chunk.bytes.map(|bytes| bytes.len())));
            if chunk.last {
                break;
            }
        }
        assert_eq!(served, [(2, 0, Ok(64)), (2, 1, Ok(48))]);
        queue.close();
        io.join().expect("the I/O thread ends");
    }

    #[test]
    #[should_panic(expected = "whole number of cipher blocks")]
    fn chunk_must_be_whole_blocks() {
        let _ = Queue::new(100);
    }
}
