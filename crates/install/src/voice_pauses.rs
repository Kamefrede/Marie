//! The pauses auto mode leaves a split page's first screens in ([`engine::voice_pauses`]), found in the voices of the
//! pages our own split cuts.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use engine::voice_pauses::{Cut, VoicePauses};
use format::exec::Exec;
use res::{Storage, Vfs};
use scene::story::{Fonts, SHORT, Style, TALL};

/// The rate the voices are decoded at to look for their pauses.
const RATE: u32 = 48_000;
const WINDOW_MS: usize = 10;
const WINDOW: usize = RATE as usize / 1000 * WINDOW_MS;
/// A window is silent under this share of the voice's loud level, which a tenth of its windows pass.
const QUIET: f64 = 0.06;
/// The shortest silence that is a pause between two sentences, in windows.
const PAUSE: usize = 300 / WINDOW_MS;
/// How far a pause's middle may lie from the letters' share, in the voice's length.
const NEAR: f64 = 0.15;

/// A cut whose voice was looked at: where its screen leaves by the letters' share, and by the voice's pause.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub message: u32,
    pub record: usize,
    pub share_ms: u32,
    pub pause_ms: Option<u32>,
}

/// The cuts our split makes in the pages of `exec` that one voice reads, each with its pause: a page whose frame the
/// script walks do not tell is split in both boxes.
///
/// # Errors
/// When the script, its font or a voice's file cannot be read or decoded.
pub fn find(vfs: &Vfs<impl Storage>, exec: &Exec, threads: usize) -> Result<Vec<Found>, String> {
    let read = |path: &str| {
        let entry = vfs.lookup(path).ok_or_else(|| format!("{path}: missing"))?;
        crate::read(vfs, entry)
    };
    let pictures = scene::text::pictures(|path| {
        let mut rgba = Vec::new();
        let image = codec::decode_png(&read(&format!("data/{path}")).ok()?, &mut rgba).ok()?;
        Some(scene::text::picture(image.width, image.height, &rgba))
    });
    let mut fonts = Fonts::new(
        std::sync::Arc::<[u8]>::from(read(scene::text::FONT)?),
        pictures,
    )
    .map_err(|error| error.to_string())?;

    let cuts = page_cuts(exec, &mut fonts)?;
    in_voices(vfs, &cuts, threads)
}

/// Each page's voice and its cuts, by message.
fn page_cuts(exec: &Exec, fonts: &mut Fonts) -> Result<BTreeMap<u32, (String, Vec<Cut>)>, String> {
    let shown: BTreeSet<_> = crate::walk::pages(exec)?.into_iter().flatten().collect();
    let mut frames: BTreeMap<u32, BTreeSet<String>> = BTreeMap::new();
    for page in &shown {
        if let &[message] = page.messages.as_slice() {
            frames
                .entry(message)
                .or_default()
                .extend(page.frame.clone());
        }
    }
    let mut pages: BTreeMap<u32, (String, Vec<Cut>)> = BTreeMap::new();
    for page in &shown {
        let (&[message], [voice]) = (page.messages.as_slice(), page.voices.as_slice()) else {
            continue;
        };
        let columns = if frames[&message].is_empty() {
            vec![SHORT, TALL]
        } else {
            frames[&message]
                .iter()
                .map(|frame| engine::message_window::frame_column(frame))
                .collect()
        };
        for column in columns {
            let style = Style::new(page.font_size);
            let cuts = engine::voice_pauses::cuts(exec, fonts, &[message], column, style);
            if cuts.is_empty() {
                continue;
            }
            let (_, known) = pages
                .entry(message)
                .or_insert_with(|| (voice.clone(), Vec::new()));
            known.extend(cuts);
        }
    }
    for (_, cuts) in pages.values_mut() {
        cuts.sort_by_key(|cut| cut.record);
        cuts.dedup_by_key(|cut| cut.record);
    }
    Ok(pages)
}

/// Looks for the pauses at the cuts of `pages`, each a message with its one voice's name, over `threads` threads.
///
/// Ordered by message and cut. A voice whose file is missing is left out, as the game plays none.
fn in_voices(
    vfs: &Vfs<impl Storage>,
    pages: &BTreeMap<u32, (String, Vec<Cut>)>,
    threads: usize,
) -> Result<Vec<Found>, String> {
    let pages: Vec<_> = pages.iter().collect();
    let next = AtomicUsize::new(0);
    let found = Mutex::new(Ok(Vec::new()));
    std::thread::scope(|scope| {
        for _ in 0..threads.max(1) {
            scope.spawn(|| {
                while let Some(&(&message, (voice, cuts))) =
                    pages.get(next.fetch_add(1, Ordering::Relaxed))
                {
                    let looked = look(vfs, message, voice, cuts);
                    let mut found = found
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    match (looked, found.as_mut()) {
                        (Ok(more), Ok(found)) => found.extend(more),
                        (Err(error), Ok(_)) => *found = Err(error),
                        (_, Err(_)) => return,
                    }
                }
            });
        }
    });
    let mut found = found
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner)?;
    found.sort_by_key(|cut| (cut.message, cut.record));
    Ok(found)
}

/// The table of those `found` that have a pause.
#[must_use]
pub fn table(found: &[Found]) -> VoicePauses {
    let mut table = VoicePauses::default();
    for cut in found {
        if let Some(ms) = cut.pause_ms {
            table.insert(cut.message, cut.record, ms);
        }
    }
    table
}

fn look(
    vfs: &Vfs<impl Storage>,
    message: u32,
    voice: &str,
    cuts: &[Cut],
) -> Result<Vec<Found>, String> {
    let entry = voice
        .get(2..4)
        .and_then(|folder| vfs.lookup(&format!("data/voice/{folder}/{voice}.ogg")));
    let Some(entry) = entry else {
        return Ok(Vec::new());
    };
    let mut samples = Vec::new();
    let pcm = codec::decode_vorbis(&crate::read(vfs, entry)?, RATE, |packet| {
        samples.extend_from_slice(packet);
    })
    .map_err(|error| format!("{voice}: {error}"))?;
    let levels = levels(&samples, usize::from(pcm.channels));
    let shares: Vec<f64> = cuts.iter().map(|cut| cut.share.into()).collect();
    Ok(cuts
        .iter()
        .zip(leaves(&levels, &shares))
        .map(|(cut, (share_ms, pause_ms))| Found {
            message,
            record: cut.record,
            share_ms,
            pause_ms,
        })
        .collect())
}

/// Each whole window's level, its root mean square with the `channels` mixed to one.
#[expect(
    clippy::cast_precision_loss,
    reason = "a window holds a few hundred frames"
)]
fn levels(samples: &[i16], channels: usize) -> Vec<f64> {
    samples
        .chunks_exact(WINDOW * channels)
        .map(|window| {
            let power: f64 = window
                .chunks_exact(channels)
                .map(|frame| {
                    let sum: f64 = frame.iter().map(|&sample| f64::from(sample)).sum();
                    (sum / channels as f64).powi(2)
                })
                .sum();
            (power / WINDOW as f64).sqrt()
        })
        .collect()
}

/// For each of the cuts at `shares` of a voice, in order: the ms of its share, and of the middle of the longest pause
/// near it. A pause lies between the cut before's place and the next cut's share, so no screen leaves as it comes.
#[expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a voice lasts minutes at most"
)]
fn leaves(levels: &[f64], shares: &[f64]) -> Vec<(u32, Option<u32>)> {
    let length = (levels.len() * WINDOW_MS) as f64;
    let pauses = pauses(levels);
    let mut from = 0.0;
    shares
        .iter()
        .enumerate()
        .map(|(at, share)| {
            let to = shares.get(at + 1).copied().unwrap_or(1.0) * length;
            let pause = pauses
                .iter()
                .filter(|(_, middle)| {
                    (middle / length - share).abs() <= NEAR && *middle > from && *middle < to
                })
                .max_by_key(|(windows, _)| *windows)
                .map(|&(_, middle)| middle);
            from = pause.unwrap_or(share * length);
            ((share * length) as u32, pause.map(|ms| ms as u32))
        })
        .collect()
}

/// The windows and the middle's ms of each silence long enough to be a pause and touching neither end of the voice.
#[expect(
    clippy::cast_precision_loss,
    reason = "a voice has a few thousand windows"
)]
fn pauses(levels: &[f64]) -> Vec<(usize, f64)> {
    let mut sorted = levels.to_vec();
    sorted.sort_by(f64::total_cmp);
    let loud = sorted.get(sorted.len() * 9 / 10).copied().unwrap_or(0.0);
    let mut start = 0;
    let mut pauses = Vec::new();
    for run in levels.chunk_by(|a, b| (*a < loud * QUIET) == (*b < loud * QUIET)) {
        let end = start + run.len();
        let silent = run[0] < loud * QUIET;
        if silent && run.len() >= PAUSE && start > 0 && end < levels.len() {
            pauses.push((run.len(), ((start + end) * WINDOW_MS) as f64 / 2.0));
        }
        start = end;
    }
    pauses
}

#[cfg(test)]
mod tests {
    use super::{WINDOW, leaves, levels};

    /// A made-up stereo voice: `(ms, speaks)` stretches of a square wave or of faint noise.
    fn voice(stretches: &[(usize, bool)]) -> Vec<f64> {
        let mut samples = Vec::new();
        for &(ms, speaks) in stretches {
            for frame in 0..ms * WINDOW / 10 {
                let level = if speaks { 8_000 } else { 100 };
                let sample = if frame / 50 % 2 == 0 { level } else { -level };
                samples.extend([sample, sample]);
            }
        }
        levels(&samples, 2)
    }

    fn pause(stretches: &[(usize, bool)], share: f64) -> Option<u32> {
        leaves(&voice(stretches), &[share])[0].1
    }

    #[test]
    fn a_screen_leaves_in_the_middle_of_the_longest_pause_near_its_share() {
        let one = [(4_000, true), (400, false), (5_600, true)];
        assert_eq!(leaves(&voice(&one), &[0.5]), [(5_000, Some(4_200))]);
        let two = [
            (4_000, true),
            (400, false),
            (1_000, true),
            (600, false),
            (4_000, true),
        ];
        assert_eq!(pause(&two, 0.45), Some(5_700));
        assert_eq!(pause(&[(10_000, true)], 0.5), None, "none");
        let short = [(4_900, true), (290, false), (4_810, true)];
        assert_eq!(pause(&short, 0.5), None, "a breath, not a pause");
        let far = [(3_000, true), (400, false), (6_600, true)];
        assert_eq!(pause(&far, 0.5), None, "too far");
        assert_eq!(pause(&far, 0.46), Some(3_200));
        let end = [(9_000, true), (1_000, false)];
        assert_eq!(pause(&end, 0.9), None, "the voice's own end");
        let start = [(1_000, false), (9_000, true)];
        assert_eq!(pause(&start, 0.1), None, "the voice's own start");
    }

    #[test]
    fn two_cuts_of_a_voice_never_leave_in_one_pause() {
        let one = [(4_700, true), (600, false), (4_700, true)];
        assert_eq!(
            leaves(&voice(&one), &[0.4, 0.6]),
            [(4_000, Some(5_000)), (6_000, None)]
        );
        // The pause lies past the second cut's share: the first screen would leave after the second should.
        assert_eq!(
            leaves(&voice(&one), &[0.4, 0.45]),
            [(4_000, None), (4_500, Some(5_000))]
        );
    }
}
