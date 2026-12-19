//! The `pack` step: a picture change from picture packs, one request per pack, optionally behind a streaming BGM.
//!
//! The I/O thread reads each pack in one pass; the measuring thread LZ4-inflates every tile into texture memory as
//! soon as its block has arrived, so the change is ready when the last pack's last tile is.

use std::fmt::Write as _;
use std::sync::mpsc;

use format::libp::Entry;
use res::pack::PackLoad;
use res::{Chunk, Queue, Source};

use crate::scene::{Role, ms};

const BGM_TAG: u32 = u32::MAX;
/// As in the `scene` step: the BGM's chunks fall due a second apart, from a second after it is queued.
const BGM_SLACK_US: u64 = 1_000_000;
const BGM_STEP_US: u64 = 1_000_000;

/// What a pack step measured. Times are microseconds from the packs being queued.
#[derive(Default)]
pub struct Report {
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
    /// Per pack, its load: the header and where each tile sits in texture memory, from the pack's start there.
    pub loads: Vec<PackLoad>,
}

impl Report {
    /// The fields as JSON object members, without braces.
    #[must_use]
    pub fn json_fields(&self) -> String {
        let mut out = format!(
            "\"kind\":\"pack\",\"packs\":{},\"tiles\":{},\"bytes\":{},\"ready_ms\":{},\"inflate_ms\":{},\"bgm_chunks_during_packs\":{},\"read_us\":{:?},\"ready_us\":{:?}",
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
/// inflates them into `memory` one after another.
///
/// # Errors
/// When a read fails, a pack is malformed or `memory` is too small.
pub fn run<S, P, N>(
    source: &S,
    chunk: u32,
    packs: &[Entry],
    bgm: Option<Entry>,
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
        let report = measure(queue, &receiver, packs, bgm, now, memory);
        queue.close();
        report
    })
}

fn measure(
    queue: &Queue,
    receiver: &mpsc::Receiver<Message>,
    packs: &[Entry],
    bgm: Option<Entry>,
    now: &impl Fn() -> u64,
    memory: &mut [u8],
) -> Result<Report, String> {
    if let Some(bgm) = bgm {
        let queued = now();
        queue.request(BGM_TAG, bgm, queued + BGM_SLACK_US, BGM_STEP_US, queued);
    }
    let started = now();
    let tags = (0..).zip(packs.iter().copied());
    queue.request_batch(tags, started, started);

    let mut report = Report::default();
    let mut loads: Vec<PackLoad> = packs
        .iter()
        .map(|pack| PackLoad::new(pack.size as usize))
        .collect();
    report.read_us = vec![0; packs.len()];
    report.ready_us = vec![0; packs.len()];
    let mut memory_at = 0;
    let mut current = 0;
    while current < loads.len() {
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
        let inflating = now();
        let load = &mut loads[pack];
        load.push(&bytes, &mut memory[memory_at..])?;
        let ready = now();
        report.inflate_us += ready - inflating;
        if chunk.last {
            report.read_us[pack] = chunk.ready_at - started;
            if !load.done() {
                return Err(format!("pack {pack} ended before its last tile"));
            }
            report.ready_us[pack] = ready - started;
            report.tiles += load.placed().len();
            memory_at += load
                .placed()
                .last()
                .map_or(0, |last| last.offset + last.tile.texture_len())
                .next_multiple_of(16);
            current += 1;
        }
    }
    report.loads = loads;
    Ok(report)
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

    /// A one-tile pack whose 4x4 BC1 texture is `byte` repeated.
    fn one_tile_pack(byte: u8) -> Vec<u8> {
        let block = lz4_flex::block::compress(&[byte; 8]);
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
        let mut memory = vec![0; 64];
        let report = run(
            &files,
            1024,
            &packs,
            Some(entry(2)),
            &|_| Ok((0, 0)),
            &|| 0,
            &mut memory,
        )
        .unwrap();
        assert_eq!(report.tiles, 2);
        assert_eq!(report.loads.len(), 2);
        assert_eq!(&memory[..8], &[1; 8]);
        assert_eq!(&memory[16..24], &[2; 8]);
    }
}
