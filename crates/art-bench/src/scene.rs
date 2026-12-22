//! The `scene` step: a scene change through `res`, optionally behind a streaming BGM.
//!
//! An I/O thread reads, decode workers decode each tile file straight into its texture memory, and the measuring
//! thread waits on both.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::sync::{Mutex, PoisonError, mpsc};

use format::cfi::RotateKey;
use format::dzi::{self, Dzi};
use format::libp::Entry;
use res::{Chunk, Queue, Source, Storage, Vfs};

/// Archive files in mount order with their keys, by the set name a plan line gives.
#[must_use]
pub fn archive_set(name: &str) -> Option<&'static [(&'static str, RotateKey)]> {
    const AMANTES_R18: [(&str, RotateKey); 4] = [
        ("data1.dat", RotateKey::AMANTES_AMENTES),
        ("data2.dat", RotateKey::AMANTES_AMENTES),
        ("data3.dat", RotateKey::AMANTES_AMENTES),
        ("data4.dat", RotateKey::ACTA_EST_FABULA),
    ];
    const R18_PATCH: [(&str, RotateKey); 1] = [("data4.dat", RotateKey::ACTA_EST_FABULA)];
    match name {
        "amantes-r18" => Some(&AMANTES_R18),
        "r18-patch" => Some(&R18_PATCH),
        _ => None,
    }
}

/// A picture tile's grid pitch in pixels; no tile file decodes larger.
pub const TILE: u32 = 256;
/// The texture memory one tile file may fill.
pub const TILE_BYTES: usize = (TILE * TILE * 4) as usize;

const DZI_TAG: u32 = 0;
const BGM_TAG: u32 = u32::MAX;
const FIRST_TILE_TAG: u32 = 1;
/// The BGM's first chunk is due this long after it is queued, and each next chunk this much later: a ring a few
/// seconds deep, so every picture read comes first.
const BGM_SLACK_US: u64 = 1_000_000;
const BGM_STEP_US: u64 = 1_000_000;

/// Where a scene's tile files come from: the archives, or files prepared at install.
pub trait TileStore: Source {
    /// The archive entry at `path`.
    fn lookup(&self, path: &str) -> Option<Entry>;

    /// The entries of the tile files with these stems (archive paths without extension), in order.
    ///
    /// # Errors
    /// When a tile file is missing.
    fn entries(&self, stems: &[String]) -> Result<Vec<Entry>, String>;
}

impl<S: Storage> TileStore for Vfs<S> {
    fn lookup(&self, path: &str) -> Option<Entry> {
        Self::lookup(self, path)
    }

    fn entries(&self, stems: &[String]) -> Result<Vec<Entry>, String> {
        stems
            .iter()
            .map(|stem| {
                ["webp", "png"]
                    .iter()
                    .find_map(|ext| Self::lookup(self, &format!("{stem}.{ext}")))
                    .ok_or_else(|| format!("tile {stem} is not in the archives"))
            })
            .collect()
    }
}

/// The threads of a scene change other than the measuring one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Io,
    Decoder(usize),
}

pub struct Scene<'a> {
    pub picture: &'a str,
    pub level: usize,
    pub bgm: Option<&'a str>,
    pub chunk: u32,
    pub decoders: usize,
}

/// How the platform runs a scene's threads.
///
/// `place` moves the calling thread to its role's core and priority and returns what the kernel then reports,
/// `decoder` makes one worker's decoder, `now` is the clock in microseconds.
pub struct Platform<'a, P, M, N> {
    pub place: &'a P,
    pub decoder: &'a M,
    pub now: &'a N,
}

/// How a decoder left a tile's texels: RGBA, or blocks the GPU samples as they are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Texels {
    Rgba8,
    Bc1,
    Bc3,
}

/// A decoded tile file: where its texels start in the scene's texture memory, its size and layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Decoded {
    pub offset: usize,
    pub width: u32,
    pub height: u32,
    pub texels: Texels,
}

/// What a scene step measured. Times are microseconds; `*_at` are clock readings.
#[derive(Debug, Default)]
pub struct Report {
    pub dzi_us: u64,
    pub entries_us: u64,
    pub tiles: usize,
    pub files: usize,
    pub bytes: u64,
    pub tiles_queued_at: u64,
    /// Per tile file in request order: queued to its last chunk read.
    pub read_us: Vec<u64>,
    /// Per tile file in request order: its decode alone.
    pub decode_us: Vec<u64>,
    pub all_read_us: u64,
    pub all_decoded_us: u64,
    pub bgm_chunks: u32,
    /// BGM chunks served after the tiles were queued and before the last tile file was read.
    pub bgm_chunks_during_tiles: u32,
    /// When each BGM chunk was served.
    bgm_ready_at: Vec<u64>,
    /// Per role, the affinity mask and priority the kernel reported after placing it.
    pub placed: Vec<(Role, i32, i32)>,
    pub decoded: Vec<Decoded>,
    /// Row-major per grid cell, the index into `decoded` of the file it shows.
    pub cells: Vec<Option<usize>>,
    pub cols: u32,
    /// The level's size in texels.
    pub width: u32,
    pub height: u32,
}

impl Report {
    /// The fields as JSON object members, without braces.
    #[must_use]
    pub fn json_fields(&self) -> String {
        let mut out = format!(
            "\"kind\":\"scene\",\"dzi_ms\":{},\"entries_ms\":{},\"tiles\":{},\"files\":{},\"bytes\":{},\"all_read_ms\":{},\"all_decoded_ms\":{},\"bgm_chunks\":{},\"bgm_chunks_during_tiles\":{}",
            ms(self.dzi_us),
            ms(self.entries_us),
            self.tiles,
            self.files,
            self.bytes,
            ms(self.all_read_us),
            ms(self.all_decoded_us),
            self.bgm_chunks,
            self.bgm_chunks_during_tiles,
        );
        for (name, values) in [("read", &self.read_us), ("decode", &self.decode_us)] {
            let mut sorted = values.clone();
            sorted.sort_unstable();
            let _ = write!(
                out,
                ",\"{name}_p50_ms\":{},\"{name}_p99_ms\":{},\"{name}_max_ms\":{},\"{name}_us\":{values:?}",
                ms(percentile(&sorted, 50)),
                ms(percentile(&sorted, 99)),
                ms(sorted.last().copied().unwrap_or(0)),
            );
        }
        out.push_str(",\"threads\":[");
        for (n, (role, mask, priority)) in self.placed.iter().enumerate() {
            let comma = if n == 0 { "" } else { "," };
            let _ = write!(
                out,
                "{comma}{{\"role\":\"{role:?}\",\"mask\":{mask},\"priority\":{priority}}}"
            );
        }
        out.push(']');
        out
    }
}

enum Message<'m> {
    Chunk(Chunk),
    Decoded(Done<'m>),
    Placed(Role, Result<(i32, i32), String>),
}

struct Done<'m> {
    file: usize,
    result: Result<(u32, u32, Texels), String>,
    /// The tile's slot of the scene's memory, handed back to the measuring thread.
    texels: &'m [u8],
    us: u64,
    at: u64,
}

struct Job<'m> {
    file: usize,
    bytes: Vec<u8>,
    texels: &'m mut [u8],
}

/// Runs one scene change and measures it.
///
/// The BGM goes first when given (waiting for its first chunk), then the DZI, then every tile file of the level as
/// one urgent batch. Each file decodes into its own `TILE_BYTES` slot of `memory`.
///
/// # Errors
/// When a path is missing, the DZI is malformed, a read or decode fails, or `memory` has too few slots.
pub fn run<T, P, M, D, N>(
    store: &T,
    scene: &Scene,
    platform: &Platform<P, M, N>,
    memory: &mut [u8],
) -> Result<Report, String>
where
    T: TileStore,
    P: Fn(Role) -> Result<(i32, i32), String> + Sync,
    M: Fn() -> Result<D, String> + Sync,
    D: FnMut(&[u8], &mut [u8]) -> Result<(u32, u32, Texels), String>,
    N: Fn() -> u64 + Sync,
{
    run_observed(store, scene, platform, memory, |_, _, _| Ok(()))
}

/// [`run`], calling `decoded` on the measuring thread with the report so far, the file's index and its texels as each
/// tile file's decode is booked, so a caller can use a tile before the rest are in.
///
/// # Errors
/// As [`run`], or `decoded`'s error, which stops the scene.
pub fn run_observed<'m, T, P, M, D, N, O>(
    store: &T,
    scene: &Scene,
    platform: &Platform<P, M, N>,
    memory: &'m mut [u8],
    mut decoded: O,
) -> Result<Report, String>
where
    T: TileStore,
    P: Fn(Role) -> Result<(i32, i32), String> + Sync,
    M: Fn() -> Result<D, String> + Sync,
    D: FnMut(&[u8], &mut [u8]) -> Result<(u32, u32, Texels), String>,
    N: Fn() -> u64 + Sync,
    O: FnMut(&Report, usize, &'m [u8]) -> Result<(), String>,
{
    let queue = Queue::new(scene.chunk);
    let (sender, receiver) = mpsc::channel();
    let (jobs, job_receiver) = mpsc::channel::<Job>();
    let job_receiver = Mutex::new(job_receiver);
    std::thread::scope(|scope| {
        let io_sender = sender.clone();
        let queue = &queue;
        scope.spawn(move || {
            let placed = (platform.place)(Role::Io);
            let _ = io_sender.send(Message::Placed(Role::Io, placed));
            queue.serve(store, platform.now, |chunk| {
                drop(io_sender.send(Message::Chunk(chunk)));
            });
        });
        for worker in 0..scene.decoders {
            let sender = sender.clone();
            let job_receiver = &job_receiver;
            scope.spawn(move || decode_worker(worker, platform, job_receiver, &sender));
        }
        drop(sender);
        let slots: Vec<&mut [u8]> = memory
            .as_chunks_mut::<TILE_BYTES>()
            .0
            .iter_mut()
            .map(<[u8; TILE_BYTES]>::as_mut_slice)
            .collect();
        let mut measure = Measure {
            receiver: &receiver,
            report: Report::default(),
            decoded: Vec::new(),
        };
        let report = measure
            .picture(store, queue, scene, platform.now)
            .and_then(|entries| {
                measure.tiles(queue, &entries, &jobs, platform.now, slots, &mut decoded)
            })
            .map(|()| measure.report);
        queue.close();
        drop(jobs);
        report
    })
}

fn decode_worker<'m, P, M, D, N>(
    worker: usize,
    platform: &Platform<P, M, N>,
    jobs: &Mutex<mpsc::Receiver<Job<'m>>>,
    sender: &mpsc::Sender<Message<'m>>,
) where
    P: Fn(Role) -> Result<(i32, i32), String>,
    M: Fn() -> Result<D, String>,
    D: FnMut(&[u8], &mut [u8]) -> Result<(u32, u32, Texels), String>,
    N: Fn() -> u64,
{
    let role = Role::Decoder(worker);
    let _ = sender.send(Message::Placed(role, (platform.place)(role)));
    let mut decoder = (platform.decoder)();
    loop {
        let job = jobs.lock().unwrap_or_else(PoisonError::into_inner).recv();
        let Ok(job) = job else {
            return;
        };
        let started = (platform.now)();
        let result = match decoder.as_mut() {
            Ok(decode) => decode(&job.bytes, &mut *job.texels),
            Err(error) => Err(error.clone()),
        };
        let at = (platform.now)();
        let _ = sender.send(Message::Decoded(Done {
            file: job.file,
            result,
            texels: job.texels,
            us: at - started,
            at,
        }));
    }
}

/// The measuring thread's side of a scene change.
struct Measure<'r, 'm> {
    receiver: &'r mpsc::Receiver<Message<'m>>,
    report: Report,
    /// Decodes finished but not yet booked.
    decoded: Vec<Done<'m>>,
}

impl<'m> Measure<'_, 'm> {
    /// Waits for the next message. Returns a chunk of a picture file or the BGM's first; books everything else.
    fn receive(&mut self) -> Result<Option<Chunk>, String> {
        let message = self
            .receiver
            .recv()
            .map_err(|_| "the scene threads stopped")?;
        match message {
            Message::Chunk(chunk) => {
                chunk.bytes.as_ref().map_err(Clone::clone)?;
                if chunk.tag != BGM_TAG {
                    return Ok(Some(chunk));
                }
                self.report.bgm_chunks += 1;
                self.report.bgm_ready_at.push(chunk.ready_at);
                Ok((chunk.index == 0).then_some(chunk))
            }
            Message::Decoded(done) => {
                self.decoded.push(done);
                Ok(None)
            }
            Message::Placed(role, placed) => {
                let (mask, priority) = placed?;
                self.report.placed.push((role, mask, priority));
                Ok(None)
            }
        }
    }

    /// Starts the BGM when given, reads the DZI and looks up the level's tile files.
    fn picture(
        &mut self,
        store: &impl TileStore,
        queue: &Queue,
        scene: &Scene,
        now: &impl Fn() -> u64,
    ) -> Result<Vec<Entry>, String> {
        let lookup = |path: &str| {
            store
                .lookup(path)
                .ok_or_else(|| format!("{path} is not in the archives"))
        };
        if let Some(bgm) = scene.bgm {
            let at = now();
            queue.request(BGM_TAG, lookup(bgm)?, at + BGM_SLACK_US, BGM_STEP_US, at);
            while self.receive()?.is_none_or(|chunk| chunk.tag != BGM_TAG) {}
        }

        let at = now();
        queue.request(DZI_TAG, lookup(scene.picture)?, at, 0, at);
        let mut dzi_bytes = Vec::new();
        loop {
            let Some(chunk) = self.receive()? else {
                continue;
            };
            dzi_bytes.extend(chunk.bytes.unwrap_or_default());
            if chunk.last {
                self.report.dzi_us = chunk.ready_at - chunk.queued_at;
                break;
            }
        }
        let dzi = Dzi::parse(&dzi_bytes).map_err(|error| format!("{}: {error}", scene.picture))?;
        let level = dzi
            .levels
            .get(scene.level)
            .ok_or_else(|| format!("{} has no level {}", scene.picture, scene.level))?;
        let names: Vec<&str> = level
            .tiles
            .iter()
            .flatten()
            .copied()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        self.report.cols = level.cols;
        self.report.width = (dzi.width >> scene.level).max(1);
        self.report.height = (dzi.height >> scene.level).max(1);
        self.report.tiles = level.tiles.iter().flatten().count();
        self.report.cells = level
            .tiles
            .iter()
            .map(|cell| cell.and_then(|name| names.iter().position(|&known| known == name)))
            .collect();
        let stems: Vec<String> = names
            .iter()
            .map(|name| dzi::tile_stem(scene.picture, name))
            .collect();
        let started = now();
        let entries = store.entries(&stems)?;
        self.report.entries_us = now() - started;
        self.report.files = entries.len();
        self.report.bytes = entries.iter().map(|entry| u64::from(entry.size)).sum();
        Ok(entries)
    }

    /// Queues every tile file as one batch, hands each to a decode worker once read, and waits for every decode.
    fn tiles(
        &mut self,
        queue: &Queue,
        entries: &[Entry],
        jobs: &mpsc::Sender<Job<'m>>,
        now: &impl Fn() -> u64,
        slots: Vec<&'m mut [u8]>,
        decoded: &mut impl FnMut(&Report, usize, &'m [u8]) -> Result<(), String>,
    ) -> Result<(), String> {
        if slots.len() < entries.len() {
            return Err(format!(
                "{} tile files, texture memory for {}",
                entries.len(),
                slots.len()
            ));
        }
        let queued = now();
        self.report.tiles_queued_at = queued;
        queue.request_batch(
            (FIRST_TILE_TAG..).zip(entries.iter().copied()),
            queued,
            queued,
        );
        self.report.read_us = vec![0; entries.len()];
        self.report.decode_us = vec![0; entries.len()];
        self.report.decoded = (0..entries.len())
            .map(|file| Decoded {
                offset: file * TILE_BYTES,
                width: 0,
                height: 0,
                texels: Texels::Rgba8,
            })
            .collect();
        let mut slots: Vec<Option<&mut [u8]>> = slots.into_iter().map(Some).collect();
        let mut files: Vec<Vec<u8>> = vec![Vec::new(); entries.len()];
        let mut unread = entries.len();
        let mut undecoded = entries.len();
        while undecoded > 0 {
            undecoded -= self.book_decodes(queued, decoded)?;
            if undecoded == 0 {
                break;
            }
            let Some(chunk) = self.receive()? else {
                continue;
            };
            let file = usize::try_from(chunk.tag - FIRST_TILE_TAG).map_err(|_| "bad tag")?;
            files[file].extend(chunk.bytes.unwrap_or_default());
            if !chunk.last {
                continue;
            }
            self.report.read_us[file] = chunk.ready_at - chunk.queued_at;
            self.report.all_read_us = chunk.ready_at - queued;
            unread -= 1;
            if unread == 0 {
                let during = queued..=chunk.ready_at;
                let count = self
                    .report
                    .bgm_ready_at
                    .iter()
                    .filter(|at| during.contains(at))
                    .count();
                self.report.bgm_chunks_during_tiles = u32::try_from(count).unwrap_or(u32::MAX);
            }
            let texels = slots[file].take().ok_or("tile file read twice")?;
            let job = Job {
                file,
                bytes: std::mem::take(&mut files[file]),
                texels,
            };
            jobs.send(job).map_err(|_| "no decode worker is running")?;
        }
        queue.cancel(BGM_TAG);
        Ok(())
    }

    /// Books the finished decodes into the report; returns how many.
    fn book_decodes(
        &mut self,
        queued: u64,
        decoded: &mut impl FnMut(&Report, usize, &'m [u8]) -> Result<(), String>,
    ) -> Result<usize, String> {
        let count = self.decoded.len();
        for done in std::mem::take(&mut self.decoded) {
            let file = done.file;
            let (width, height, texels) = done
                .result
                .map_err(|error| format!("tile file {file}: {error}"))?;
            if width > TILE || height > TILE {
                return Err(format!("tile file {file} is {width}x{height}"));
            }
            self.report.decoded[file].width = width;
            self.report.decoded[file].height = height;
            self.report.decoded[file].texels = texels;
            self.report.decode_us[file] = done.us;
            self.report.all_decoded_us = done.at - queued;
            decoded(&self.report, file, done.texels)?;
        }
        Ok(count)
    }
}

#[must_use]
pub const fn percentile(sorted: &[u64], percent: usize) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    sorted[(sorted.len() - 1) * percent / 100]
}

/// Milliseconds with microsecond precision, as a JSON number.
#[must_use]
pub fn ms(us: u64) -> String {
    format!("{}.{:03}", us / 1000, us % 1000)
}
