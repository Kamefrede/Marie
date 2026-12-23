//! `trace.jsonl`: one hand-formatted JSON object per line, flushed per line so a killed host loses nothing.

use std::fmt::Write as _;
use std::fs::File;
use std::io::{self, Write as _};
use std::path::Path;
use std::sync::{Mutex, PoisonError};
use std::time::Instant;

struct Trace {
    file: File,
    opened: Instant,
    seq: u64,
}

static TRACE: Mutex<Option<Trace>> = Mutex::new(None);

pub fn open(path: &Path) -> io::Result<()> {
    let file = File::create(path)?;
    *TRACE.lock().unwrap_or_else(PoisonError::into_inner) = Some(Trace {
        file,
        opened: Instant::now(),
        seq: 0,
    });
    Ok(())
}

/// Microseconds since the trace opened, as each line's `t_us`; 0 before it opens.
pub fn now_us() -> u128 {
    TRACE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .map_or(0, |trace| trace.opened.elapsed().as_micros())
}

/// Writes `fields`, a comma-separated list of JSON members, after the line's `seq` and `t_us`.
pub fn event(fields: &str) {
    let mut guard = TRACE.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(trace) = guard.as_mut() else { return };
    let line = format!(
        "{{\"seq\":{},\"t_us\":{},{fields}}}\n",
        trace.seq,
        trace.opened.elapsed().as_micros()
    );
    trace.seq += 1;
    // A lost line must not take the host down; the run script counts lines and reports the gap.
    let _ = trace.file.write_all(line.as_bytes());
    drop(guard);
}

pub fn call(function: &str, args: &[u32], result: u32) {
    let args = args
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(",");
    event(&format!(
        "\"ev\":\"call\",\"fn\":{},\"args\":[{args}],\"result\":{result}",
        string(function)
    ));
}

/// Quotes and escapes `text` as a JSON string.
pub fn string(text: &str) -> String {
    let mut quoted = String::with_capacity(text.len() + 2);
    quoted.push('"');
    for c in text.chars() {
        match c {
            '"' => quoted.push_str("\\\""),
            '\\' => quoted.push_str("\\\\"),
            c if c.is_control() => {
                let _ = write!(quoted, "\\u{:04x}", u32::from(c));
            }
            c => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}
