//! `tools text-timeline <a.jsonl> [<b.jsonl>]`: each page's reveal timeline from the recorder's `text_reveal`,
//! `text_range` and `text_complete` events (`recorder/proxy/src/reveal.rs`): frames per glyph, pauses, segments and
//! the complete frame, all counted from the page's first segment. With two traces, pages pair up by code-point
//! sequence, in order (as `text-diff`), and each pair's timelines are diffed: the frame each glyph count is reached, the
//! segments and the complete frame. It fails when a pair differs or no page pairs up.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use serde_json::Value;

/// How many mismatches are printed in full.
const SHOWN: usize = 10;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Timeline {
    page: i64,
    codes: Vec<i64>,
    /// `(frame, drawn count, highest index)` per frame the drawn set grew.
    reveals: Vec<(i64, i64, i64)>,
    /// `(frame, from, to)` per range the page was given.
    segments: Vec<(i64, i64, i64)>,
    complete: Option<i64>,
}

impl Timeline {
    /// The frame the page's timeline counts from: its first segment, else its first reveal.
    fn origin(&self) -> i64 {
        self.segments
            .first()
            .or_else(|| self.reveals.first())
            .map_or(0, |&(frame, _, _)| frame)
    }

    /// For each drawn count 1..=max, the frame (from the origin) it was first reached.
    fn count_frames(&self) -> Vec<i64> {
        let origin = self.origin();
        let mut frames = Vec::new();
        for &(frame, count, _) in &self.reveals {
            while i64::try_from(frames.len()).is_ok_and(|reached| reached < count) {
                frames.push(frame - origin);
            }
        }
        frames
    }

    fn relative_segments(&self) -> Vec<(i64, i64, i64)> {
        let origin = self.origin();
        self.segments
            .iter()
            .map(|&(frame, from, to)| (frame - origin, from, to))
            .collect()
    }

    fn relative_complete(&self) -> Option<i64> {
        self.complete.map(|frame| frame - self.origin())
    }

    /// Frames with no new glyph between two reveals: `(glyphs drawn before it, frames)`.
    fn pauses(&self) -> Vec<(i64, i64)> {
        self.reveals
            .windows(2)
            .filter(|pair| pair[1].0 - pair[0].0 > 1)
            .map(|pair| (pair[0].1, pair[1].0 - pair[0].0 - 1))
            .collect()
    }

    /// Glyphs drawn per reveal frame → how many frames.
    fn per_frame(&self) -> BTreeMap<i64, usize> {
        let mut histogram = BTreeMap::new();
        let mut before = 0;
        for &(_, count, _) in &self.reveals {
            *histogram.entry(count - before).or_default() += 1;
            before = count;
        }
        histogram
    }
}

fn field(event: &Value, name: &str, line: usize) -> Result<i64, String> {
    event[name]
        .as_i64()
        .ok_or_else(|| format!("line {line}: {} lacks {name}", event["ev"]))
}

fn parse(text: &str) -> Result<Vec<Timeline>, String> {
    let mut pages: Vec<Timeline> = Vec::new();
    let mut by_number: BTreeMap<i64, usize> = BTreeMap::new();
    for (index, line) in text.lines().enumerate() {
        let number = index + 1;
        if !line.contains("\"ev\":\"text_") {
            continue;
        }
        let event: Value =
            serde_json::from_str(line).map_err(|error| format!("line {number}: {error}"))?;
        let kind = event["ev"].as_str().unwrap_or_default();
        if kind == "text_page" {
            let page = field(&event, "page", number)?;
            let codes = event["glyphs"]
                .as_array()
                .ok_or_else(|| format!("line {number}: text_page lacks glyphs"))?
                .iter()
                .map(|glyph| glyph[0].as_i64())
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| format!("line {number}: malformed text_page"))?;
            by_number.insert(page, pages.len());
            pages.push(Timeline {
                page,
                codes,
                ..Timeline::default()
            });
            continue;
        }
        if !matches!(kind, "text_reveal" | "text_range" | "text_complete") {
            continue;
        }
        let page = field(&event, "page", number)?;
        let frame = field(&event, "frame", number)?;
        let Some(&slot) = by_number.get(&page) else {
            continue;
        };
        let timeline = &mut pages[slot];
        match kind {
            "text_reveal" => timeline.reveals.push((
                frame,
                field(&event, "count", number)?,
                field(&event, "index", number)?,
            )),
            "text_range" => timeline.segments.push((
                frame,
                field(&event, "from", number)?,
                field(&event, "to", number)?,
            )),
            _ => timeline.complete = Some(frame),
        }
    }
    pages.retain(|page| !page.reveals.is_empty());
    Ok(pages)
}

fn describe(timeline: &Timeline) -> String {
    let frames = timeline.count_frames();
    let mut text = format!(
        "page {} ({} records): {} glyphs drawn over frames {}..{}, glyphs per reveal frame {:?}, complete at {}",
        timeline.page,
        timeline.codes.len(),
        frames.len(),
        frames.first().copied().unwrap_or(0),
        frames.last().copied().unwrap_or(0),
        timeline.per_frame(),
        timeline
            .relative_complete()
            .map_or_else(|| "never".to_owned(), |frame| frame.to_string()),
    );
    for (frame, from, to) in timeline.relative_segments() {
        let _ = write!(text, "\n  segment {from}..{to} at frame {frame}");
    }
    for (drawn, frames) in timeline.pauses() {
        let _ = write!(text, "\n  pause of {frames} frames after {drawn} glyphs");
    }
    text
}

fn compare_pair(a: &Timeline, b: &Timeline, mismatches: &mut Vec<String>) {
    let label = format!("pages {} / {}", a.page, b.page);
    let (frames_a, frames_b) = (a.count_frames(), b.count_frames());
    let differing: Vec<(usize, i64, i64)> = frames_a
        .iter()
        .zip(&frames_b)
        .enumerate()
        .filter(|(_, (fa, fb))| fa != fb)
        .map(|(count, (&fa, &fb))| (count + 1, fa, fb))
        .collect();
    if let Some(&(count, fa, fb)) = differing.first() {
        let worst = differing
            .iter()
            .map(|&(_, fa, fb)| (fa - fb).abs())
            .max()
            .unwrap_or(0);
        mismatches.push(format!(
            "{label}: {} glyph counts reached at other frames, first count {count} at {fa} vs {fb}, worst {worst} frames",
            differing.len()
        ));
    }
    if frames_a.len() != frames_b.len() {
        mismatches.push(format!(
            "{label}: {} vs {} glyphs drawn",
            frames_a.len(),
            frames_b.len()
        ));
    }
    if a.relative_segments() != b.relative_segments() {
        mismatches.push(format!(
            "{label}: segments {:?} vs {:?}",
            a.relative_segments(),
            b.relative_segments()
        ));
    }
    if a.relative_complete() != b.relative_complete() {
        mismatches.push(format!(
            "{label}: complete at {:?} vs {:?}",
            a.relative_complete(),
            b.relative_complete()
        ));
    }
}

/// Pairs each page of `a` with the next unused page of `b` holding the same code points; returns the pairs, the
/// unmatched pages of each side and the mismatches.
fn compare(a: &[Timeline], b: &[Timeline]) -> (usize, usize, usize, Vec<String>) {
    let mut used = vec![false; b.len()];
    let (mut pairs, mut unmatched_a, mut mismatches) = (0, 0, Vec::new());
    for page in a {
        let partner = (0..b.len()).find(|&index| !used[index] && b[index].codes == page.codes);
        let Some(index) = partner else {
            unmatched_a += 1;
            continue;
        };
        used[index] = true;
        pairs += 1;
        compare_pair(page, &b[index], &mut mismatches);
    }
    let unmatched_b = used.iter().filter(|&&taken| !taken).count();
    (pairs, unmatched_a, unmatched_b, mismatches)
}

pub fn run(a: &Path, b: Option<&Path>) -> Result<(), String> {
    let read = |path: &Path| {
        std::fs::read_to_string(path)
            .map_err(|error| format!("{}: {error}", path.display()))
            .and_then(|text| parse(&text))
    };
    let pages_a = read(a)?;
    let Some(b) = b else {
        for timeline in &pages_a {
            println!("{}", describe(timeline));
        }
        println!("{} pages with reveals", pages_a.len());
        return Ok(());
    };
    let pages_b = read(b)?;
    let (pairs, unmatched_a, unmatched_b, mismatches) = compare(&pages_a, &pages_b);
    println!(
        "pages a {} b {}, compared {pairs}, unmatched a {unmatched_a} b {unmatched_b}, mismatches {}",
        pages_a.len(),
        pages_b.len(),
        mismatches.len()
    );
    for mismatch in mismatches.iter().take(SHOWN) {
        println!("  {mismatch}");
    }
    if pairs == 0 {
        return Err("no page pairs: nothing was compared".to_owned());
    }
    if mismatches.is_empty() {
        Ok(())
    } else {
        Err(format!("{} timing mismatches", mismatches.len()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trace(page: i64, events: &[&str]) -> String {
        let mut lines = vec![
            "{\"seq\":0,\"t_us\":1,\"ev\":\"attach\"}".to_owned(),
            format!(
                "{{\"seq\":1,\"t_us\":2,\"ev\":\"text_page\",\"page\":{page},\"object\":\"0x10\",\"rect\":[0,0,600,200],\"count\":4,\"glyphs\":[[65],[66],[67],[68]]}}"
            ),
        ];
        lines.extend(events.iter().map(|event| {
            format!("{{\"seq\":2,\"t_us\":3,{event},\"page\":{page},\"object\":\"0x10\"}}")
        }));
        lines.join("\n")
    }

    const STEADY: [&str; 5] = [
        "\"ev\":\"text_range\",\"frame\":100,\"ms\":0,\"from\":0,\"to\":4",
        "\"ev\":\"text_reveal\",\"frame\":101,\"ms\":0,\"count\":2,\"index\":1,\"new\":2,\"records\":4",
        "\"ev\":\"text_reveal\",\"frame\":102,\"ms\":0,\"count\":3,\"index\":2,\"new\":1,\"records\":4",
        "\"ev\":\"text_reveal\",\"frame\":106,\"ms\":0,\"count\":4,\"index\":3,\"new\":1,\"records\":4",
        "\"ev\":\"text_complete\",\"frame\":107,\"ms\":0,\"records\":4",
    ];

    #[test]
    fn a_timeline_counts_from_its_first_segment() {
        let pages = parse(&trace(7, &STEADY)).expect("parses");
        assert_eq!(pages.len(), 1);
        let page = &pages[0];
        assert_eq!(page.count_frames(), [1, 1, 2, 6]);
        assert_eq!(page.pauses(), [(3, 3)]);
        assert_eq!(page.per_frame(), BTreeMap::from([(1, 2), (2, 1)]));
        assert_eq!(page.relative_complete(), Some(7));
        assert_eq!(page.relative_segments(), [(0, 0, 4)]);
    }

    #[test]
    fn the_same_timeline_elsewhere_in_the_run_matches() {
        let shifted: Vec<String> = STEADY
            .iter()
            .map(|event| event.replace("\"frame\":10", "\"frame\":50"))
            .collect();
        let shifted: Vec<&str> = shifted.iter().map(String::as_str).collect();
        let a = parse(&trace(1, &STEADY)).expect("parses");
        let b = parse(&trace(9, &shifted)).expect("parses");
        let (pairs, unmatched_a, unmatched_b, mismatches) = compare(&a, &b);
        assert_eq!((pairs, unmatched_a, unmatched_b), (1, 0, 0));
        assert_eq!(mismatches, Vec::<String>::new());
    }

    #[test]
    fn a_slower_glyph_is_a_mismatch() {
        let mut slow = STEADY;
        slow[3] = "\"ev\":\"text_reveal\",\"frame\":108,\"ms\":0,\"count\":4,\"index\":3,\"new\":1,\"records\":4";
        let a = parse(&trace(1, &STEADY)).expect("parses");
        let b = parse(&trace(1, &slow)).expect("parses");
        let (pairs, _, _, mismatches) = compare(&a, &b);
        assert_eq!(pairs, 1);
        assert_eq!(mismatches.len(), 1, "{mismatches:?}");
        assert!(mismatches[0].contains("first count 4 at 6 vs 8, worst 2 frames"));
    }

    #[test]
    fn a_reveal_without_a_frame_is_an_error() {
        let error = parse(&trace(1, &["\"ev\":\"text_reveal\",\"count\":1"])).expect_err("fails");
        assert!(error.contains("lacks frame"), "{error}");
    }
}
