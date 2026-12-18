//! The `scene` step: a scene change's reads through `res`, optionally behind a streaming BGM. No decoding.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::sync::mpsc;

use format::cfi::RotateKey;
use format::dzi::{self, Dzi};
use format::libp::Entry;
use res::{Chunk, Queue, Storage, Vfs};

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

const DZI_TAG: u32 = 0;
const BGM_TAG: u32 = u32::MAX;
const FIRST_TILE_TAG: u32 = 1;
/// The BGM's first chunk is due this long after it is queued, and each next chunk this much later: a ring a few
/// seconds deep, so every picture read comes first.
const BGM_SLACK_US: u64 = 1_000_000;
const BGM_STEP_US: u64 = 1_000_000;

pub struct Scene<'a> {
    pub picture: &'a str,
    pub level: usize,
    pub bgm: Option<&'a str>,
    pub chunk: u32,
}

/// What a scene step measured. Times are microseconds.
#[derive(Debug, Default)]
pub struct Report {
    pub dzi_us: u64,
    pub tiles: usize,
    pub files: usize,
    pub bytes: u64,
    /// Per tile file, queued to its last chunk ready, in request order.
    pub tile_us: Vec<u64>,
    pub all_tiles_us: u64,
    pub bgm_chunks: u32,
    pub bgm_chunks_during_tiles: u32,
}

impl Report {
    /// The fields as JSON object members, without braces.
    #[must_use]
    pub fn json_fields(&self) -> String {
        let mut sorted = self.tile_us.clone();
        sorted.sort_unstable();
        let mut out = format!(
            "\"kind\":\"scene\",\"dzi_ms\":{},\"tiles\":{},\"files\":{},\"bytes\":{},\"all_tiles_ms\":{},\"tile_p50_ms\":{},\"tile_p99_ms\":{},\"tile_max_ms\":{},\"bgm_chunks\":{},\"bgm_chunks_during_tiles\":{},\"tile_us\":[",
            ms(self.dzi_us),
            self.tiles,
            self.files,
            self.bytes,
            ms(self.all_tiles_us),
            ms(percentile(&sorted, 50)),
            ms(percentile(&sorted, 99)),
            ms(sorted.last().copied().unwrap_or(0)),
            self.bgm_chunks,
            self.bgm_chunks_during_tiles,
        );
        for (n, us) in self.tile_us.iter().enumerate() {
            let comma = if n == 0 { "" } else { "," };
            let _ = write!(out, "{comma}{us}");
        }
        out.push(']');
        out
    }
}

/// Runs one scene change on a fresh I/O thread: the BGM first when given (waiting for its first chunk), then the
/// DZI, then every tile file of the level at once, all urgent.
///
/// # Errors
/// When a path is missing, the DZI is malformed, or a read fails.
pub fn run<S: Storage>(
    vfs: &Vfs<S>,
    scene: &Scene,
    now: &(impl Fn() -> u64 + Sync),
) -> Result<Report, String> {
    let queue = Queue::new(scene.chunk);
    let (sender, receiver) = mpsc::channel();
    std::thread::scope(|scope| {
        scope.spawn(|| queue.serve(vfs, now, |chunk| drop(sender.send(chunk))));
        let report = measure(vfs, &queue, &receiver, scene, now);
        queue.close();
        report
    })
}

fn measure<S: Storage>(
    vfs: &Vfs<S>,
    queue: &Queue,
    receiver: &mpsc::Receiver<Chunk>,
    scene: &Scene,
    now: &impl Fn() -> u64,
) -> Result<Report, String> {
    let lookup = |path: &str| {
        vfs.lookup(path)
            .ok_or_else(|| format!("{path} is not in the archives"))
    };
    let mut report = Report::default();
    let receive = |report: &mut Report| -> Result<Chunk, String> {
        loop {
            let chunk = receiver.recv().map_err(|_| "the I/O thread stopped")?;
            chunk.bytes.as_ref().map_err(Clone::clone)?;
            if chunk.tag != BGM_TAG {
                return Ok(chunk);
            }
            report.bgm_chunks += 1;
            if chunk.index == 0 {
                return Ok(chunk);
            }
        }
    };

    if let Some(bgm) = scene.bgm {
        let at = now();
        queue.request(BGM_TAG, lookup(bgm)?, at + BGM_SLACK_US, BGM_STEP_US, at);
        while receive(&mut report)?.tag != BGM_TAG {}
    }

    let dzi_entry = lookup(scene.picture)?;
    let at = now();
    queue.request(DZI_TAG, dzi_entry, at, 0, at);
    let mut dzi_bytes = Vec::new();
    loop {
        let chunk = receive(&mut report)?;
        dzi_bytes.extend(chunk.bytes.unwrap_or_default());
        if chunk.last {
            report.dzi_us = chunk.ready_at - chunk.queued_at;
            break;
        }
    }
    let dzi = Dzi::parse(&dzi_bytes).map_err(|error| format!("{}: {error}", scene.picture))?;
    let level = dzi
        .levels
        .get(scene.level)
        .ok_or_else(|| format!("{} has no level {}", scene.picture, scene.level))?;
    let names: BTreeSet<&str> = level.tiles.iter().flatten().copied().collect();
    report.tiles = level.tiles.iter().flatten().count();
    let entries = names
        .iter()
        .map(|name| tile(vfs, scene.picture, name))
        .collect::<Result<Vec<Entry>, String>>()?;
    report.files = entries.len();
    report.bytes = entries.iter().map(|entry| u64::from(entry.size)).sum();

    let bgm_before = report.bgm_chunks;
    let tiles_queued = now();
    for (tag, entry) in (FIRST_TILE_TAG..).zip(&entries) {
        queue.request(tag, *entry, tiles_queued, 0, tiles_queued);
    }
    report.tile_us = vec![0; entries.len()];
    let mut left = entries.len();
    while left > 0 {
        let chunk = receive(&mut report)?;
        if !chunk.last {
            continue;
        }
        let slot = usize::try_from(chunk.tag - FIRST_TILE_TAG).map_err(|_| "bad tag")?;
        report.tile_us[slot] = chunk.ready_at - chunk.queued_at;
        report.all_tiles_us = chunk.ready_at - tiles_queued;
        left -= 1;
    }
    report.bgm_chunks_during_tiles = report.bgm_chunks - bgm_before;
    queue.cancel(BGM_TAG);
    Ok(report)
}

fn tile<S: Storage>(vfs: &Vfs<S>, dzi_path: &str, name: &str) -> Result<Entry, String> {
    let stem = dzi::tile_stem(dzi_path, name);
    ["webp", "png"]
        .iter()
        .find_map(|ext| vfs.lookup(&format!("{stem}.{ext}")))
        .ok_or_else(|| format!("tile {stem} is not in the archives"))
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
