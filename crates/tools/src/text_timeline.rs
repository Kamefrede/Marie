//! `tools text-timeline [--frames] <a.jsonl> [<b.jsonl>]`: each page's reveal timeline from the recorder's
//! `text_reveal`, `text_range` and `text_complete` events (`recorder/proxy/src/reveal.rs`): glyphs per reveal frame,
//! pauses, segments and the complete time, all counted from the page's first segment. With two traces, pages pair up
//! by code-point sequence, in order (as `text-diff`), and each pair's timelines are diffed: the time each glyph count is
//! reached, the segments and the complete time. It fails when a pair differs or no page pairs up.
//!
//! Times are engine ms (each event's `ms`, the engine's scaled clock) by default. A Wine run renders at 25-33 fps
//! against Windows' 60 while its reveal follows the engine clock (recorder-wine-2), so a frame count is the wrong unit
//! across machines. In ms, two times match within one frame of the slower trace: its mean ms per frame over its reveal
//! events, as a glyph shows on the first frame after the engine reaches it. A pause is a gap between reveal frames
//! longer than one frame. `--frames` counts Presents instead, with no tolerance.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use serde_json::Value;

/// How many mismatches are printed in full.
const SHOWN: usize = 10;

/// Which time field the timelines read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unit {
    Ms,
    Frames,
}

impl Unit {
    const fn field(self) -> &'static str {
        match self {
            Self::Ms => "ms",
            Self::Frames => "frame",
        }
    }
}

/// One trace's pages and its frame length in the unit read.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Trace {
    pages: Vec<Timeline>,
    frame: i64,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Timeline {
    page: i64,
    codes: Vec<i64>,
    /// `(time, drawn count, highest index)` per frame the drawn set grew.
    reveals: Vec<(i64, i64, i64)>,
    /// `(time, from, to)` per range the page was given.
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

    /// For each drawn count 1..=max, the time (from the origin) it was first reached.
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

    /// The timeline with each time counted from the start of the segment it falls in: every segment starts at 0, and
    /// a reveal or the complete time counts from the last segment that started at or before it.
    fn per_segment(&self) -> Self {
        let since_segment = |time: i64| {
            let start = self
                .segments
                .iter()
                .rev()
                .find(|&&(start, _, _)| start <= time)
                .map_or(time, |&(start, _, _)| start);
            time - start
        };
        Self {
            page: self.page,
            codes: self.codes.clone(),
            reveals: self
                .reveals
                .iter()
                .map(|&(time, count, index)| (since_segment(time), count, index))
                .collect(),
            segments: self
                .segments
                .iter()
                .map(|&(_, from, to)| (0, from, to))
                .collect(),
            complete: self.complete.map(since_segment),
        }
    }

    /// Gaps longer than one `frame` between two reveals: `(glyphs drawn before it, time with no new glyph)`.
    fn pauses(&self, frame: i64) -> Vec<(i64, i64)> {
        self.reveals
            .windows(2)
            .filter(|pair| pair[1].0 - pair[0].0 > frame)
            .map(|pair| (pair[0].1, pair[1].0 - pair[0].0 - frame))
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

fn parse(text: &str, unit: Unit) -> Result<Trace, String> {
    let mut pages: Vec<Timeline> = Vec::new();
    let mut reveal_span: Option<((i64, i64), (i64, i64))> = None;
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
        let time = field(&event, unit.field(), number)?;
        if kind == "text_reveal" {
            let first = reveal_span.map_or((frame, time), |(first, _)| first);
            reveal_span = Some((first, (frame, time)));
        }
        let Some(&slot) = by_number.get(&page) else {
            continue;
        };
        let timeline = &mut pages[slot];
        match kind {
            "text_reveal" => timeline.reveals.push((
                time,
                field(&event, "count", number)?,
                field(&event, "index", number)?,
            )),
            "text_range" => timeline.segments.push((
                time,
                field(&event, "from", number)?,
                field(&event, "to", number)?,
            )),
            _ => timeline.complete = Some(time),
        }
    }
    pages.retain(|page| !page.reveals.is_empty());
    let frame = match (unit, reveal_span) {
        (Unit::Frames, _) | (Unit::Ms, None) => 1,
        (Unit::Ms, Some(((first_frame, first_ms), (last_frame, last_ms)))) => {
            let frames = (last_frame - first_frame).max(1);
            ((last_ms - first_ms) + frames - 1) / frames
        }
    };
    Ok(Trace { pages, frame })
}

fn describe(timeline: &Timeline, frame: i64, unit: &str) -> String {
    let times = timeline.count_frames();
    let mut text = format!(
        "page {} ({} records): {} glyphs drawn over {unit} {}..{}, glyphs per reveal frame {:?}, complete at {}",
        timeline.page,
        timeline.codes.len(),
        times.len(),
        times.first().copied().unwrap_or(0),
        times.last().copied().unwrap_or(0),
        timeline.per_frame(),
        timeline
            .relative_complete()
            .map_or_else(|| "never".to_owned(), |time| time.to_string()),
    );
    for (time, from, to) in timeline.relative_segments() {
        let _ = write!(text, "\n  segment {from}..{to} at {time}");
    }
    for (drawn, time) in timeline.pauses(frame) {
        let _ = write!(text, "\n  pause of {time} {unit} after {drawn} glyphs");
    }
    text
}

/// Whether two segment lists match: the same ranges, each started within `tolerance`.
fn segments_match(a: &[(i64, i64, i64)], b: &[(i64, i64, i64)], tolerance: i64) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(&(ta, fa, xa), &(tb, fb, xb))| {
            (fa, xa) == (fb, xb) && (ta - tb).abs() <= tolerance
        })
}

fn compare_pair(a: &Timeline, b: &Timeline, tolerance: i64, mismatches: &mut Vec<String>) {
    let label = format!("pages {} / {}", a.page, b.page);
    let (times_a, times_b) = (a.count_frames(), b.count_frames());
    let differing: Vec<(usize, i64, i64)> = times_a
        .iter()
        .zip(&times_b)
        .enumerate()
        .filter(|(_, (ta, tb))| (*ta - *tb).abs() > tolerance)
        .map(|(count, (&ta, &tb))| (count + 1, ta, tb))
        .collect();
    if let Some(&(count, ta, tb)) = differing.first() {
        let worst = differing
            .iter()
            .map(|&(_, ta, tb)| (ta - tb).abs())
            .max()
            .unwrap_or(0);
        mismatches.push(format!(
            "{label}: {} glyph counts reached more than {tolerance} apart, first count {count} at {ta} vs {tb}, worst {worst}",
            differing.len()
        ));
    }
    if times_a.len() != times_b.len() {
        mismatches.push(format!(
            "{label}: {} vs {} glyphs drawn",
            times_a.len(),
            times_b.len()
        ));
    }
    if !segments_match(&a.relative_segments(), &b.relative_segments(), tolerance) {
        mismatches.push(format!(
            "{label}: segments {:?} vs {:?}",
            a.relative_segments(),
            b.relative_segments()
        ));
    }
    let complete_match = match (a.relative_complete(), b.relative_complete()) {
        (Some(ta), Some(tb)) => (ta - tb).abs() <= tolerance,
        (ta, tb) => ta == tb,
    };
    if !complete_match {
        mismatches.push(format!(
            "{label}: complete at {:?} vs {:?}",
            a.relative_complete(),
            b.relative_complete()
        ));
    }
}

/// Pairs each page of `a` with the next unused page of `b` holding the same code points; returns the pairs, the
/// unmatched pages of each side and the mismatches.
fn compare(a: &[Timeline], b: &[Timeline], tolerance: i64) -> (usize, usize, usize, Vec<String>) {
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
        compare_pair(page, &b[index], tolerance, &mut mismatches);
    }
    let unmatched_b = used.iter().filter(|&&taken| !taken).count();
    (pairs, unmatched_a, unmatched_b, mismatches)
}

/// Runs `tools text-timeline` with the arguments after its name.
pub fn main(args: &[String]) -> Result<(), String> {
    let (unit, rest) = match args {
        [flag, rest @ ..] if flag == "--frames" => (Unit::Frames, rest),
        rest => (Unit::Ms, rest),
    };
    let (per_segment, traces) = match rest {
        [flag, traces @ ..] if flag == "--segments" => (true, traces),
        traces => (false, traces),
    };
    match traces {
        [a, b @ ..] if b.len() <= 1 => {
            run(unit, per_segment, Path::new(a), b.first().map(Path::new))
        }
        _ => Err(
            "usage: tools text-timeline [--frames] [--segments] <a.jsonl> [<b.jsonl>]".to_owned(),
        ),
    }
}

fn run(unit: Unit, per_segment: bool, a: &Path, b: Option<&Path>) -> Result<(), String> {
    let read = |path: &Path| {
        let mut trace = std::fs::read_to_string(path)
            .map_err(|error| format!("{}: {error}", path.display()))
            .and_then(|text| parse(&text, unit))?;
        if per_segment {
            trace.pages = trace.pages.iter().map(Timeline::per_segment).collect();
        }
        Ok::<_, String>(trace)
    };
    let name = match unit {
        Unit::Ms => "ms",
        Unit::Frames => "frames",
    };
    let trace_a = read(a)?;
    let Some(b) = b else {
        for timeline in &trace_a.pages {
            println!("{}", describe(timeline, trace_a.frame, name));
        }
        println!(
            "{} pages with reveals, one frame {} {name}",
            trace_a.pages.len(),
            trace_a.frame
        );
        return Ok(());
    };
    let trace_b = read(b)?;
    let tolerance = match unit {
        Unit::Ms => trace_a.frame.max(trace_b.frame),
        Unit::Frames => 0,
    };
    let (pairs, unmatched_a, unmatched_b, mismatches) =
        compare(&trace_a.pages, &trace_b.pages, tolerance);
    println!(
        "pages a {} b {}, compared {pairs}, unmatched a {unmatched_a} b {unmatched_b}, tolerance {tolerance} {name} (one frame a {} b {}), mismatches {}",
        trace_a.pages.len(),
        trace_b.pages.len(),
        trace_a.frame,
        trace_b.frame,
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
        let pages = parse(&trace(7, &STEADY), Unit::Frames)
            .expect("parses")
            .pages;
        assert_eq!(pages.len(), 1);
        let page = &pages[0];
        assert_eq!(page.count_frames(), [1, 1, 2, 6]);
        assert_eq!(page.pauses(1), [(3, 3)]);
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
        let a = parse(&trace(1, &STEADY), Unit::Frames)
            .expect("parses")
            .pages;
        let b = parse(&trace(9, &shifted), Unit::Frames)
            .expect("parses")
            .pages;
        let (pairs, unmatched_a, unmatched_b, mismatches) = compare(&a, &b, 0);
        assert_eq!((pairs, unmatched_a, unmatched_b), (1, 0, 0));
        assert_eq!(mismatches, Vec::<String>::new());
    }

    #[test]
    fn a_slower_glyph_is_a_mismatch() {
        let mut slow = STEADY;
        slow[3] = "\"ev\":\"text_reveal\",\"frame\":108,\"ms\":0,\"count\":4,\"index\":3,\"new\":1,\"records\":4";
        let a = parse(&trace(1, &STEADY), Unit::Frames)
            .expect("parses")
            .pages;
        let b = parse(&trace(1, &slow), Unit::Frames).expect("parses").pages;
        let (pairs, _, _, mismatches) = compare(&a, &b, 0);
        assert_eq!(pairs, 1);
        assert_eq!(mismatches.len(), 1, "{mismatches:?}");
        assert!(
            mismatches[0].contains("more than 0 apart, first count 4 at 6 vs 8, worst 2"),
            "{mismatches:?}"
        );
    }

    #[test]
    fn per_segment_times_count_from_each_segments_start() {
        let events = [
            "\"ev\":\"text_range\",\"frame\":10,\"ms\":0,\"from\":0,\"to\":2",
            "\"ev\":\"text_reveal\",\"frame\":11,\"ms\":0,\"count\":2,\"index\":1,\"new\":2,\"records\":4",
            "\"ev\":\"text_range\",\"frame\":50,\"ms\":0,\"from\":2,\"to\":4",
            "\"ev\":\"text_reveal\",\"frame\":52,\"ms\":0,\"count\":4,\"index\":3,\"new\":2,\"records\":4",
            "\"ev\":\"text_complete\",\"frame\":53,\"ms\":0,\"records\":4",
        ];
        let page = &parse(&trace(1, &events), Unit::Frames)
            .expect("parses")
            .pages[0];
        let segments = page.per_segment();
        assert_eq!(segments.count_frames(), [1, 1, 2, 2]);
        assert_eq!(segments.relative_segments(), [(0, 0, 2), (0, 2, 4)]);
        assert_eq!(segments.relative_complete(), Some(3));
    }

    #[test]
    fn a_reveal_without_a_frame_is_an_error() {
        let error =
            parse(&trace(1, &["\"ev\":\"text_reveal\",\"count\":1"]), Unit::Ms).expect_err("fails");
        assert!(error.contains("lacks frame"), "{error}");
    }

    /// Page 2's first glyphs as Windows (60 fps, 17 ms frames) and Wine (25 fps, 40 ms frames) logged them.
    fn engine_clock(frame_ms: i64, reveals: &[i64]) -> Vec<String> {
        let mut events =
            vec!["\"ev\":\"text_range\",\"frame\":0,\"ms\":1000,\"from\":0,\"to\":4".to_owned()];
        for (count, &ms) in (1..).zip(reveals) {
            let frame = (ms + frame_ms - 1) / frame_ms;
            events.push(format!(
                "\"ev\":\"text_reveal\",\"frame\":{frame},\"ms\":{},\"count\":{count},\"index\":{},\"new\":1,\"records\":4",
                1000 + frame * frame_ms,
                count - 1
            ));
        }
        events
    }

    fn parse_events(events: &[String], unit: Unit) -> Trace {
        let events: Vec<&str> = events.iter().map(String::as_str).collect();
        parse(&trace(2, &events), unit).expect("parses")
    }

    #[test]
    fn engine_ms_match_within_one_frame_of_the_slower_trace() {
        let reveals = [20, 70, 120, 400];
        let windows = parse_events(&engine_clock(17, &reveals), Unit::Ms);
        let wine = parse_events(&engine_clock(40, &reveals), Unit::Ms);
        assert_eq!((windows.frame, wine.frame), (17, 40));
        assert_eq!(windows.pages[0].count_frames(), [34, 85, 136, 408]);
        assert_eq!(wine.pages[0].count_frames(), [40, 80, 120, 400]);
        assert_eq!(wine.pages[0].pauses(wine.frame), [(3, 240)]);
        let (pairs, _, _, mismatches) = compare(&windows.pages, &wine.pages, 40);
        assert_eq!((pairs, mismatches), (1, Vec::<String>::new()));

        let frames_windows = parse_events(&engine_clock(17, &reveals), Unit::Frames);
        let frames_wine = parse_events(&engine_clock(40, &reveals), Unit::Frames);
        let (_, _, _, mismatches) = compare(&frames_windows.pages, &frames_wine.pages, 0);
        assert_eq!(mismatches.len(), 1, "{mismatches:?}");

        let late = parse_events(&engine_clock(40, &[20, 70, 120, 500]), Unit::Ms);
        let (_, _, _, mismatches) = compare(&windows.pages, &late.pages, 40);
        assert_eq!(mismatches.len(), 1, "{mismatches:?}");
        assert!(
            mismatches[0].contains("first count 4 at 408 vs 520"),
            "{mismatches:?}"
        );
    }
}
