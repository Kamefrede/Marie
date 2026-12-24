//! `log.txt`, the file a player sends with a report: one line a fault, with the app's version. A run without one writes
//! nothing. The same line comes at most once a minute, so a fault met each frame neither fills the file nor wears the
//! card. Past [`CAP`] the file keeps its first [`FIRST`] bytes, as the first fault is often the cause, and its newest
//! lines.

use std::collections::HashMap;
use std::fs;
use std::io::Write as _;

pub const CAP: usize = 64 * 1024;
const FIRST: usize = 16 * 1024;
/// The newest lines a trim keeps: with [`FIRST`] it leaves a quarter of [`CAP`] free, so trims are rare.
const NEWEST: usize = 32 * 1024;
const REPEAT_US: u64 = 60_000_000;

/// The lines written in the last minute, and when.
#[derive(Default)]
pub struct Repeats(HashMap<String, u64>);

impl Repeats {
    /// Whether `line` is to be written at `now_us`: it was not in the last minute.
    pub fn due(&mut self, line: &str, now_us: u64) -> bool {
        self.0.retain(|_, written| now_us - *written < REPEAT_US);
        if self.0.contains_key(line) {
            return false;
        }
        self.0.insert(line.to_owned(), now_us);
        true
    }
}

/// Adds `line` to the file at `path`, trimmed first when it is past [`CAP`].
pub fn append(path: &str, line: &str) -> std::io::Result<()> {
    let full = fs::metadata(path).is_ok_and(|meta| meta.len() >= CAP as u64);
    // On a full card the trim cannot be written: the line then still goes to the file as it is.
    let trimmed = if full { trim(path) } else { Ok(()) };
    let mut file = fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(path)?;
    writeln!(file, "{}", line.replace('\n', " "))?;
    trimmed
}

fn trim(path: &str) -> std::io::Result<()> {
    let bytes = fs::read(path)?;
    let new = format!("{path}.new");
    fs::write(&new, trimmed(&bytes))?;
    fs::rename(new, path)
}

/// The whole lines in the first [`FIRST`] bytes, then those in the last [`NEWEST`].
fn trimmed(bytes: &[u8]) -> Vec<u8> {
    let line_end = |bytes: &[u8]| bytes.iter().position(|&byte| byte == b'\n');
    let first = &bytes[..bytes.len().min(FIRST)];
    let first_end = first
        .iter()
        .rposition(|&byte| byte == b'\n')
        .map_or(0, |at| at + 1);
    let rest = &bytes[first_end..];
    // Starts one byte early, so a line that begins right at the cut stays.
    let cut = rest.len().saturating_sub(NEWEST + 1);
    let newest = if cut == 0 {
        rest
    } else {
        let tail = &rest[cut..];
        &tail[line_end(tail).map_or(tail.len(), |at| at + 1)..]
    };
    [&first[..first_end], newest].concat()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_repeated_line_is_due_once_a_minute() {
        let mut repeats = Repeats::default();
        assert!(repeats.due("a", 5));
        assert!(!repeats.due("a", 5 + REPEAT_US - 1));
        assert!(repeats.due("b", 6));
        assert!(repeats.due("a", 5 + REPEAT_US));
        assert!(!repeats.due("a", 6 + REPEAT_US));
    }

    /// Thousands of lines: the file stays within its cap and a line, its first lines and its newest stand, and no line
    /// is cut.
    #[test]
    fn a_long_log_keeps_its_first_and_its_newest_lines() {
        let folder = format!("{}/../../target", env!("CARGO_MANIFEST_DIR"));
        let path = format!("{folder}/error-log-{}.txt", std::process::id());
        let line = |number: u32| format!("line {number:05} of a fault\nin a file");
        let written = |number| line(number).replace('\n', " ");
        for number in 0..5000 {
            append(&path, &line(number)).unwrap();
            let len = fs::metadata(&path).unwrap().len();
            assert!(len <= (CAP + 64) as u64, "{len} bytes at line {number}");
        }
        let text = fs::read_to_string(&path).unwrap();
        fs::remove_file(&path).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        let first_lines = u32::try_from(FIRST / (written(0).len() + 1)).unwrap();
        for number in 0..first_lines {
            assert_eq!(lines[number as usize], written(number));
        }
        let newest = lines.len() - first_lines as usize;
        for (index, shown) in lines.iter().rev().take(newest).enumerate() {
            assert_eq!(*shown, written(4999 - u32::try_from(index).unwrap()));
        }
        assert!(newest * (written(0).len() + 1) >= NEWEST - 64);
    }

    #[test]
    fn a_log_without_line_ends_is_dropped_past_its_first_part() {
        assert_eq!(trimmed(&vec![b'x'; CAP]), b"");
    }
}
