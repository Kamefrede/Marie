//! `tools chapter-sweep <trace.jsonl> --from <label> --to <label>`: what a `marie` run met between two script labels,
//! from its trace and the `frames.csv` beside it: frames, messages, page clears, picture changes, choices, the tags,
//! message codes and natives not taken yet, missing pictures by reason, fallbacks by name, late starts and the peak resident Vita picture
//! bytes. Labels, names, codes and counts only, never message text. It fails when either label is not reached.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use serde_json::Value;

const SEND_MESSAGE: &str = "FrameLayer_SendMessage";
/// `_ms_clear`: the window's page empties.
const MESSAGE_CLEAR: u64 = 222;

#[derive(Debug, Default, PartialEq, Eq)]
struct Sweep {
    from: u64,
    to: u64,
    messages: usize,
    page_clears: usize,
    picture_changes: usize,
    /// `(frame, options, picked)`.
    choices: Vec<(u64, u64, u64)>,
    /// `(kind, name)` to count.
    unknown: BTreeMap<(String, String), usize>,
    /// `(kind, reason)` to count.
    missing: BTreeMap<(String, &'static str), usize>,
    /// `(kind, name)` no archive holds, drawn as the PC draws the absence, to count.
    fallbacks: BTreeMap<(String, String), usize>,
    /// Late starts: count and the most frames one waited.
    late_starts: usize,
    latest_start: u64,
    /// The highest `vita_bytes` in `frames.csv` over the range, when the file is there.
    peak_picture_bytes: Option<u64>,
}

/// The cause of a missing picture, from the error the platform gave.
fn reason(error: &str) -> &'static str {
    if error.contains("SVG shape not read") {
        "multi-image SVG"
    } else if error.contains("movie layer") {
        "movie"
    } else if error.contains('?') {
        "query-string picture"
    } else if error.contains("not found") {
        "not found"
    } else {
        "other"
    }
}

fn text<'a>(event: &'a Value, key: &str) -> &'a str {
    event.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn number(event: &Value, key: &str) -> u64 {
    event.get(key).and_then(Value::as_u64).unwrap_or_default()
}

fn sweep(trace: &str, frames: Option<&str>, from: &str, to: &str) -> Result<Sweep, String> {
    let mut sweep = Sweep::default();
    let mut start = None;
    let mut end = None;
    for line in trace.lines() {
        let event: Value = serde_json::from_str(line).map_err(|error| format!("trace: {error}"))?;
        let kind = text(&event, "k");
        let frame = number(&event, "f");
        if kind == "label" {
            let name = text(&event, "name");
            if start.is_none() && name == from {
                start = Some(frame);
            } else if start.is_some() && name == to {
                end = Some(frame);
                break;
            }
        }
        if start.is_none() {
            continue;
        }
        match kind {
            "msg" => sweep.messages += 1,
            "tag" if text(&event, "name") == "cg" => sweep.picture_changes += 1,
            "native" if text(&event, "name") == SEND_MESSAGE => {
                let code = event
                    .get("args")
                    .and_then(|args| args.get(1))
                    .and_then(Value::as_u64);
                if code == Some(MESSAGE_CLEAR) {
                    sweep.page_clears += 1;
                }
            }
            "choice" => {
                sweep
                    .choices
                    .push((frame, number(&event, "count"), number(&event, "picked")));
            }
            "unknown" => {
                let key = (
                    text(&event, "kind").to_owned(),
                    text(&event, "name").to_owned(),
                );
                *sweep.unknown.entry(key).or_default() += 1;
            }
            "missing" => {
                let key = (
                    text(&event, "kind").to_owned(),
                    reason(text(&event, "error")),
                );
                *sweep.missing.entry(key).or_default() += 1;
            }
            "fallback" => {
                let key = (
                    text(&event, "kind").to_owned(),
                    text(&event, "name").to_owned(),
                );
                *sweep.fallbacks.entry(key).or_default() += 1;
            }
            "late_start" => {
                sweep.late_starts += 1;
                sweep.latest_start = sweep.latest_start.max(number(&event, "frames"));
            }
            _ => {}
        }
    }
    let (Some(start), Some(end)) = (start, end) else {
        return Err(format!(
            "{from} then {to} not both reached; raise the run's frame limit"
        ));
    };
    sweep.from = start;
    sweep.to = end;
    sweep.peak_picture_bytes = frames.map(|frames| peak(frames, start..end)).transpose()?;
    Ok(sweep)
}

/// The highest `vita_bytes` over `range` in `frames.csv` (`frame,step_us,vita_bytes`).
fn peak(frames: &str, range: std::ops::Range<u64>) -> Result<u64, String> {
    let mut peak = 0;
    for row in frames.lines().skip(1) {
        let fields: Vec<&str> = row.split(',').collect();
        let parse = |at: usize| {
            fields
                .get(at)
                .and_then(|field| field.parse::<u64>().ok())
                .ok_or_else(|| format!("frames.csv: bad row {row}"))
        };
        if range.contains(&parse(0)?) {
            peak = peak.max(parse(2)?);
        }
    }
    Ok(peak)
}

fn report(sweep: &Sweep, from: &str, to: &str) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "{from} frame {} to {to} frame {}: {} frames, {} messages, {} page clears, {} picture changes",
        sweep.from,
        sweep.to,
        sweep.to - sweep.from,
        sweep.messages,
        sweep.page_clears,
        sweep.picture_changes
    );
    for (frame, options, picked) in &sweep.choices {
        let _ = writeln!(
            out,
            "choice at frame {frame}: {options} options, picked {picked}"
        );
    }
    let _ = writeln!(
        out,
        "late starts: {}, the latest {} frames",
        sweep.late_starts, sweep.latest_start
    );
    match sweep.peak_picture_bytes {
        Some(bytes) => {
            let _ = writeln!(out, "peak resident Vita picture bytes: {bytes}");
        }
        None => out.push_str("peak resident Vita picture bytes: no frames.csv beside the trace\n"),
    }
    for ((kind, reason), count) in &sweep.missing {
        let _ = writeln!(out, "missing {kind}, {reason}: {count}");
    }
    for ((kind, name), count) in &sweep.fallbacks {
        let _ = writeln!(out, "fallback {kind} {name}: {count}");
    }
    let mut unknown: Vec<_> = sweep.unknown.iter().collect();
    unknown.sort_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
    for ((kind, name), count) in unknown {
        let _ = writeln!(out, "not taken: {kind} {name} x{count}");
    }
    out
}

/// # Errors
/// An unreadable trace or `frames.csv`, or a label not reached.
pub fn run(trace_path: &Path, from: &str, to: &str) -> Result<(), String> {
    let trace = fs::read_to_string(trace_path)
        .map_err(|error| format!("{}: {error}", trace_path.display()))?;
    let frames_path = trace_path.with_file_name("frames.csv");
    let frames = fs::read_to_string(&frames_path).ok();
    let sweep = sweep(&trace, frames.as_deref(), from, to)?;
    print!("{}", report(&sweep, from, to));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRACE: &str = r#"{"v":1,"producer":"marie"}
{"seq":0,"f":0,"k":"label","name":"main"}
{"seq":1,"f":1,"k":"tag","name":"cg","attrs":{"src":"before"}}
{"seq":2,"f":2,"k":"label","name":"r_1"}
{"seq":3,"f":2,"k":"tag","name":"cg","attrs":{"src":"a"}}
{"seq":4,"f":3,"k":"late_start","change":1,"frames":4}
{"seq":5,"f":3,"k":"msg","i":10,"h":"0"}
{"seq":6,"f":3,"k":"unknown","kind":"tag","name":"se"}
{"seq":7,"f":4,"k":"native","name":"FrameLayer_SendMessage","args":[7,222]}
{"seq":8,"f":4,"k":"native","name":"FrameLayer_SendMessage","args":[7,220]}
{"seq":9,"f":4,"k":"unknown","kind":"message","name":"142"}
{"seq":10,"f":5,"k":"unknown","kind":"tag","name":"se"}
{"seq":11,"f":5,"k":"missing","kind":"picture","error":"layer 1: data/x.svg: an SVG shape not read yet"}
{"seq":12,"f":5,"k":"missing","kind":"picture","error":"layer 2: picture d?id=1 not found"}
{"seq":13,"f":6,"k":"fallback","kind":"mask","name":"m7"}
{"seq":13,"f":6,"k":"choice","count":2,"picked":1}
{"seq":14,"f":6,"k":"msg","i":11,"h":"0"}
{"seq":15,"f":7,"k":"label","name":"r_1_1"}
{"seq":16,"f":9,"k":"label","name":"r_2"}
{"seq":17,"f":9,"k":"msg","i":12,"h":"0"}
"#;

    const FRAMES: &str = "frame,step_us,vita_bytes\n1,5,900\n2,5,100\n8,5,300\n9,5,800\n";

    #[test]
    fn counts_only_what_lies_between_the_labels() {
        let sweep = sweep(TRACE, Some(FRAMES), "r_1", "r_2").unwrap();
        let unknown = [
            (("message".to_owned(), "142".to_owned()), 1),
            (("tag".to_owned(), "se".to_owned()), 2),
        ];
        let missing = [
            (("picture".to_owned(), "multi-image SVG"), 1),
            (("picture".to_owned(), "query-string picture"), 1),
        ];
        assert_eq!(
            sweep,
            Sweep {
                from: 2,
                to: 9,
                messages: 2,
                page_clears: 1,
                picture_changes: 1,
                choices: vec![(6, 2, 1)],
                unknown: unknown.into_iter().collect(),
                missing: missing.into_iter().collect(),
                fallbacks: BTreeMap::from([(("mask".to_owned(), "m7".to_owned()), 1)]),
                late_starts: 1,
                latest_start: 4,
                peak_picture_bytes: Some(300),
            }
        );
        let report = report(&sweep, "r_1", "r_2");
        assert!(report.starts_with("r_1 frame 2 to r_2 frame 9: 7 frames, 2 messages"));
        assert!(report.contains("not taken: tag se x2\nnot taken: message 142 x1\n"));
        assert!(report.contains("fallback mask m7: 1\n"));
    }

    #[test]
    fn a_label_not_reached_fails() {
        assert!(sweep(TRACE, None, "r_1", "r_3").is_err());
        assert!(
            sweep(TRACE, None, "r_2", "r_1").is_err(),
            "the end label must follow the start"
        );
    }
}
