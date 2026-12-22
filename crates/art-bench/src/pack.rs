//! The `pack` step: a picture change from picture packs, one request per pack, optionally behind a streaming BGM.
//!
//! The I/O thread reads each pack in one pass; the measuring thread LZ4-inflates every tile into texture memory as
//! soon as its block has arrived, so the change is ready when the last pack's last tile is. [`Inflate`] picks how:
//! the product's way or one of the variants that separate where the inflate time goes.

use std::fmt::Write as _;
use std::sync::mpsc;

use format::libp::Entry;
use format::pack::Pack;
use res::pack::{PackLoad, Placed};
use res::{Chunk, Queue, Source};

use crate::scene::{Role, ms};

const BGM_TAG: u32 = u32::MAX;
/// As in the `scene` step: the BGM's chunks fall due a second apart, from a second after it is queued.
const BGM_SLACK_US: u64 = 1_000_000;
const BGM_STEP_US: u64 = 1_000_000;

/// Where the tiles inflate and on how many threads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Inflate {
    #[default]
    /// As the product: each tile into one tile-sized cached buffer as its block arrives, then copied into texture
    /// memory, on the measuring thread.
    Tile,
    /// The old product path: each tile straight into texture memory as its block arrives, on the measuring thread.
    Direct,
    /// Each tile into a cached buffer as its block arrives, then copied into texture memory, both timed.
    Staged,
    /// As `Staged`, but the copy is left out of `inflate_us` and `ready_us`: the decode alone.
    Cached,
    /// The pack read whole first, then its tiles inflated straight into texture memory by `n` placed workers.
    DirectWorkers(usize),
    /// As `DirectWorkers`, each worker inflating a tile into its own cached buffer, then copying it.
    StagedWorkers(usize),
}

impl Inflate {
    /// The plan's name for a variant: `tile`, `direct`, `staged`, `cached`, `direct-N` or `staged-N`.
    ///
    /// # Errors
    /// When `name` is none of them.
    pub fn parse(name: &str) -> Result<Self, String> {
        let workers = |count: &str| {
            count
                .parse()
                .ok()
                .filter(|&count| (1..=2).contains(&count))
                .ok_or_else(|| format!("inflate workers {count}: 1 or 2"))
        };
        match name.split_once('-') {
            None if name == "tile" => Ok(Self::Tile),
            None if name == "direct" => Ok(Self::Direct),
            None if name == "staged" => Ok(Self::Staged),
            None if name == "cached" => Ok(Self::Cached),
            Some(("direct", count)) => Ok(Self::DirectWorkers(workers(count)?)),
            Some(("staged", count)) => Ok(Self::StagedWorkers(workers(count)?)),
            _ => Err(format!("unknown inflate variant {name}")),
        }
    }
}

/// What a pack step measured. Times are microseconds from the packs being queued.
#[derive(Default)]
pub struct Report {
    pub inflate: Inflate,
    pub bytes: u64,
    pub tiles: usize,
    /// Per pack: its last chunk read.
    pub read_us: Vec<u64>,
    /// Per pack: its last tile in texture memory.
    pub ready_us: Vec<u64>,
    /// LZ4 inflating, summed over every chunk.
    pub inflate_us: u64,
    pub bgm_chunks_during_packs: u32,
    pub placed: Vec<(Role, i32, i32)>,
    /// Per pack, its header and where each tile sits in texture memory, from the pack's start there.
    pub loads: Vec<(Pack, Vec<Placed>)>,
}

impl Report {
    /// The fields as JSON object members, without braces.
    #[must_use]
    pub fn json_fields(&self) -> String {
        let mut out = format!(
            "\"kind\":\"pack\",\"inflate\":\"{:?}\",\"lz4\":\"{}\",\"packs\":{},\"tiles\":{},\"bytes\":{},\"ready_ms\":{},\"inflate_ms\":{},\"bgm_chunks_during_packs\":{},\"read_us\":{:?},\"ready_us\":{:?}",
            self.inflate,
            if cfg!(feature = "safe-decode") {
                "safe"
            } else {
                "unsafe"
            },
            self.loads.len(),
            self.tiles,
            self.bytes,
            ms(self.ready_us.iter().copied().max().unwrap_or(0)),
            ms(self.inflate_us),
            self.bgm_chunks_during_packs,
            self.read_us,
            self.ready_us,
        );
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

enum Message {
    Chunk(Chunk),
    Placed(Result<(i32, i32), String>),
}

/// Reads `packs` (entries `source` serves, tagged by index) as one urgent batch, after queueing `bgm` when given, and
/// inflates them into `memory` one after another, as `inflate` says.
///
/// # Errors
/// When a read fails, a pack is malformed or `memory` is too small.
#[allow(
    clippy::too_many_arguments,
    reason = "a bench step's inputs, passed straight through"
)]
pub fn run<S, P, N>(
    source: &S,
    chunk: u32,
    packs: &[Entry],
    bgm: Option<Entry>,
    inflate: Inflate,
    place: &P,
    now: &N,
    memory: &mut [u8],
) -> Result<Report, String>
where
    S: Source,
    P: Fn(Role) -> Result<(i32, i32), String> + Sync,
    N: Fn() -> u64 + Sync,
{
    let queue = Queue::new(chunk);
    let (sender, receiver) = mpsc::channel();
    std::thread::scope(|scope| {
        let queue = &queue;
        scope.spawn(move || {
            let _ = sender.send(Message::Placed(place(Role::Io)));
            queue.serve(source, now, |chunk| {
                drop(sender.send(Message::Chunk(chunk)));
            });
        });
        let report = measure(queue, &receiver, packs, bgm, inflate, place, now, memory);
        queue.close();
        report
    })
}

/// One pack being read under a variant.
enum Load {
    /// Inflating as blocks arrive, into texture memory or, when `staging` is given, into it first.
    Streaming {
        load: PackLoad,
        in_place: bool,
        staging: Option<Vec<u8>>,
        copied: usize,
    },
    /// Gathering the whole file for the workers.
    Whole(Vec<u8>),
}

#[allow(
    clippy::too_many_arguments,
    reason = "run's inputs and the channel it made"
)]
#[allow(
    clippy::too_many_lines,
    reason = "one loop over the I/O thread's messages"
)]
fn measure<P>(
    queue: &Queue,
    receiver: &mpsc::Receiver<Message>,
    packs: &[Entry],
    bgm: Option<Entry>,
    inflate: Inflate,
    place: &P,
    now: &(impl Fn() -> u64 + Sync),
    memory: &mut [u8],
) -> Result<Report, String>
where
    P: Fn(Role) -> Result<(i32, i32), String> + Sync,
{
    if let Some(bgm) = bgm {
        let queued = now();
        queue.request(BGM_TAG, bgm, queued + BGM_SLACK_US, BGM_STEP_US, queued);
    }
    let started = now();
    let tags = (0..).zip(packs.iter().copied());
    queue.request_batch(tags, started, started);

    let mut report = Report {
        inflate,
        read_us: vec![0; packs.len()],
        ready_us: vec![0; packs.len()],
        ..Report::default()
    };
    let mut memory_at = 0;
    let mut current = 0;
    let mut pending: Option<Load> = None;
    while current < packs.len() {
        let message = receiver.recv().map_err(|_| "the I/O thread stopped")?;
        let chunk = match message {
            Message::Placed(placed) => {
                let (mask, priority) = placed?;
                report.placed.push((Role::Io, mask, priority));
                continue;
            }
            Message::Chunk(chunk) => chunk,
        };
        let bytes = chunk.bytes?;
        if chunk.tag == BGM_TAG {
            report.bgm_chunks_during_packs += 1;
            continue;
        }
        let pack = chunk.tag as usize;
        if pack != current {
            return Err(format!("pack {pack} served before pack {current} ended"));
        }
        report.bytes += bytes.len() as u64;
        let size = packs[pack].size as usize;
        let load = pending.get_or_insert_with(|| new_load(inflate, size, &bytes));
        let texture = &mut memory[memory_at..];
        let inflating = now();
        let ready = match load {
            Load::Streaming {
                load,
                staging: None,
                in_place,
                ..
            } => {
                if *in_place {
                    load.push_in_place(&bytes, texture)?;
                } else {
                    load.push(&bytes, texture)?;
                }
                now()
            }
            Load::Streaming {
                load,
                staging: Some(staging),
                copied,
                ..
            } => {
                load.push_in_place(&bytes, staging)?;
                let decoded = now();
                let used = placed_end(load.placed());
                texture
                    .get_mut(*copied..used)
                    .ok_or("texture memory full")?
                    .copy_from_slice(&staging[*copied..used]);
                *copied = used;
                if inflate == Inflate::Cached {
                    decoded
                } else {
                    now()
                }
            }
            Load::Whole(file) => {
                file.extend_from_slice(&bytes);
                if !chunk.last {
                    continue;
                }
                let inflating = now();
                let header = Pack::parse(file, size).map_err(|error| error.to_string())?;
                let (workers, staged) = match inflate {
                    Inflate::StagedWorkers(workers) => (workers, true),
                    Inflate::DirectWorkers(workers) => (workers, false),
                    Inflate::Tile | Inflate::Direct | Inflate::Staged | Inflate::Cached => {
                        (1, false)
                    }
                };
                let placed = inflate_on_workers(
                    file,
                    &header,
                    texture,
                    workers,
                    staged,
                    place,
                    &mut report,
                )?;
                let ready = now();
                report.inflate_us += ready - inflating;
                finish(
                    &mut report,
                    pack,
                    (chunk.ready_at - started, ready - started),
                    header,
                    placed,
                );
                memory_at += placed_end(&report.loads[pack].1).next_multiple_of(16);
                pending = None;
                current += 1;
                continue;
            }
        };
        report.inflate_us += ready - inflating;
        if chunk.last {
            let Some(Load::Streaming { load, .. }) = pending.take() else {
                return Err("no streaming load".to_owned());
            };
            if !load.done() {
                return Err(format!("pack {pack} ended before its last tile"));
            }
            let header = load.pack().ok_or("no pack header")?.clone();
            finish(
                &mut report,
                pack,
                (chunk.ready_at - started, ready - started),
                header,
                load.placed().to_vec(),
            );
            memory_at += placed_end(&report.loads[pack].1).next_multiple_of(16);
            current += 1;
        }
    }
    Ok(report)
}
/// Records pack `pack` done: `(read, ready)` are when its last chunk was read and its last tile placed.
fn finish(
    report: &mut Report,
    pack: usize,
    (read, ready): (u64, u64),
    header: Pack,
    placed: Vec<Placed>,
) {
    report.read_us[pack] = read;
    report.ready_us[pack] = ready;
    report.tiles += placed.len();
    report.loads.push((header, placed));
}

/// A pack's load under `inflate`, sized from its `first` chunk when a staging buffer needs the header.
fn new_load(inflate: Inflate, size: usize, first: &[u8]) -> Load {
    let streaming = |staging, in_place| Load::Streaming {
        load: PackLoad::new(size),
        in_place,
        staging,
        copied: 0,
    };
    match inflate {
        Inflate::Tile => streaming(None, false),
        Inflate::Direct => streaming(None, true),
        Inflate::Staged | Inflate::Cached => {
            // A header past the first chunk leaves the staging buffer empty, and the push reports it as full.
            let bytes = Pack::parse(first, size).map_or(0, |header| textures_len(&header));
            streaming(Some(vec![0; bytes]), true)
        }
        Inflate::DirectWorkers(_) | Inflate::StagedWorkers(_) => {
            Load::Whole(Vec::with_capacity(size))
        }
    }
}

fn textures_len(header: &Pack) -> usize {
    header
        .tiles
        .iter()
        .map(|tile| tile.texture_len().next_multiple_of(TEXTURE_ALIGN))
        .sum()
}

/// Where the last placed tile ends, from the pack's start in texture memory.
fn placed_end(placed: &[Placed]) -> usize {
    placed
        .last()
        .map_or(0, |last| last.offset + last.tile.texture_len())
}

/// As `res::pack`: GXM wants 16-byte aligned texels.
const TEXTURE_ALIGN: usize = 16;

/// Inflates every tile of the whole pack `file` into `memory`, laid out as `PackLoad` lays it out, tile `n` on worker
/// `n % workers`. Each worker is a thread placed as decoder `w`; `staged` workers inflate into their own cached buffer
/// and copy each tile.
fn inflate_on_workers<P>(
    file: &[u8],
    header: &Pack,
    memory: &mut [u8],
    workers: usize,
    staged: bool,
    place: &P,
    report: &mut Report,
) -> Result<Vec<Placed>, String>
where
    P: Fn(Role) -> Result<(i32, i32), String> + Sync,
{
    let mut placed = Vec::with_capacity(header.tiles.len());
    let mut jobs: Vec<Vec<(&[u8], &mut [u8])>> = (0..workers).map(|_| Vec::new()).collect();
    let mut rest = memory;
    let mut at = 0_usize;
    for (n, &tile) in header.tiles.iter().enumerate() {
        let offset = at.next_multiple_of(TEXTURE_ALIGN);
        let skip = offset - at;
        let len = tile.texture_len();
        if rest.len() < skip + len {
            return Err("texture memory full".to_owned());
        }
        let (texture, after) = std::mem::take(&mut rest)[skip..].split_at_mut(len);
        rest = after;
        at = offset + len;
        let start = tile.offset as usize;
        let block = file
            .get(start..start + tile.compressed_len as usize)
            .ok_or_else(|| format!("tile {n} past the pack's end"))?;
        jobs[n % workers].push((block, texture));
        placed.push(Placed { offset, tile });
    }
    let largest = header
        .tiles
        .iter()
        .map(format::pack::Tile::texture_len)
        .max()
        .unwrap_or(0);
    let results: Vec<Result<(i32, i32), String>> = std::thread::scope(|scope| {
        let handles: Vec<_> = jobs
            .into_iter()
            .enumerate()
            .map(|(worker, job)| {
                scope.spawn(move || {
                    let placed = place(Role::Decoder(worker))?;
                    let mut staging = if staged { vec![0; largest] } else { Vec::new() };
                    for (block, texture) in job {
                        if staged {
                            let cached = &mut staging[..texture.len()];
                            inflate_tile(block, cached)?;
                            texture.copy_from_slice(cached);
                        } else {
                            inflate_tile(block, texture)?;
                        }
                    }
                    Ok(placed)
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| {
                handle
                    .join()
                    .unwrap_or_else(|_| Err("an inflate worker panicked".to_owned()))
            })
            .collect()
    });
    for (worker, result) in results.into_iter().enumerate() {
        let (mask, priority) = result?;
        report.placed.push((Role::Decoder(worker), mask, priority));
    }
    Ok(placed)
}

fn inflate_tile(block: &[u8], texture: &mut [u8]) -> Result<(), String> {
    let inflated =
        lz4_flex::block::decompress_into(block, texture).map_err(|error| error.to_string())?;
    if inflated == texture.len() {
        Ok(())
    } else {
        Err(format!(
            "tile inflated to {inflated} of {} bytes",
            texture.len()
        ))
    }
}

#[cfg(test)]
mod tests {
    use format::pack::{BlockFormat, Pack, Tile};

    use super::*;

    struct Files(Vec<Vec<u8>>);

    impl Source for Files {
        fn read(&self, entry: Entry, start: u64, len: usize) -> Result<Vec<u8>, String> {
            let file = &self.0[usize::from(entry.archive)];
            let start = usize::try_from(start).unwrap();
            Ok(file[start..file.len().min(start + len)].to_vec())
        }
    }

    /// A one-tile pack whose 4x4 BC1 texture, both levels, is `byte` repeated.
    fn one_tile_pack(byte: u8) -> Vec<u8> {
        let block = lz4_flex::block::compress(&[byte; 16]);
        let pack = Pack {
            cols: 1,
            rows: 1,
            grid: vec![0],
            tiles: vec![Tile {
                width: 4,
                height: 4,
                format: BlockFormat::Bc1,
                offset: u32::try_from(Pack::header_len(1, 1, 1)).unwrap(),
                compressed_len: u32::try_from(block.len()).unwrap(),
            }],
        };
        let mut file = pack.header();
        file.extend(block);
        file
    }

    #[test]
    fn packs_behind_a_bgm_land_one_after_another_in_texture_memory() {
        let files = Files(vec![one_tile_pack(1), one_tile_pack(2), vec![9; 5000]]);
        let entry = |archive: u8| Entry {
            archive,
            offset: 0,
            size: u32::try_from(files.0[usize::from(archive)].len()).unwrap(),
        };
        let packs = [entry(0), entry(1)];
        let variants = [
            Inflate::Tile,
            Inflate::Direct,
            Inflate::Staged,
            Inflate::Cached,
            Inflate::DirectWorkers(2),
            Inflate::StagedWorkers(1),
        ];
        for inflate in variants {
            let mut memory = vec![0; 64];
            let report = run(
                &files,
                1024,
                &packs,
                Some(entry(2)),
                inflate,
                &|_| Ok((0, 0)),
                &|| 0,
                &mut memory,
            )
            .unwrap();
            assert_eq!(report.tiles, 2, "{inflate:?}");
            assert_eq!(report.loads.len(), 2, "{inflate:?}");
            assert_eq!(&memory[..16], &[1; 16], "{inflate:?}");
            assert_eq!(&memory[16..32], &[2; 16], "{inflate:?}");
        }
    }
}
