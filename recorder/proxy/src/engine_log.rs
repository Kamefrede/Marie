//! The engine's debug-log lines as trace events. Each line then goes to the input plan's `on-log` and `on-tag`
//! triggers, repeats included.
//!
//! - `tag`, `"source":"log"`: a line of the form `<name ...>`. The engine logs every tag it runs, whichever way it came:
//!   the `tag` native, or the script's `FrameLayer_SendMessage` (run 8: 14 tags, all this way, none by the native).
//! - `log`: any other line, the first time it appears in the current one-second window.
//! - `log_repeat`: per line, how many more times it appeared in that window. The engine logs a cycle of 6 lookup
//!   errors every frame (run 8: 80,964 of 86,352 trace lines), so its consecutive lines never match; a window does.
//!   The counts come out when the first line after the window arrives, so a killed run loses at most its last window.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::{input, trace};

const WINDOW: Duration = Duration::from_secs(1);

struct Repeats {
    started: Instant,
    counts: HashMap<String, u64>,
}

static REPEATS: Mutex<Option<Repeats>> = Mutex::new(None);

fn is_tag(line: &str) -> bool {
    let mut chars = line.chars();
    chars.next() == Some('<')
        && chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && line.ends_with('>')
}

/// A tag line's kind: `layerwait` for `<layerwait id='bg'>`.
fn tag_kind(tag: &str) -> &str {
    let inner = &tag[1..tag.len() - 1];
    let end = inner
        .find(|c: char| c.is_whitespace() || c == '/')
        .unwrap_or(inner.len());
    &inner[..end]
}

pub fn line(text: &str) {
    if crate::drawlist::enabled() {
        crate::drawlist::page_log_line(text);
    }
    if is_tag(text) {
        trace::event(&format!(
            "\"ev\":\"tag\",\"source\":\"log\",\"text\":{}",
            trace::string(text)
        ));
        input::on_log(text, Some(tag_kind(text)));
        return;
    }
    let (flushed, first) = count(text);
    for (repeated, count) in flushed {
        trace::event(&format!(
            "\"ev\":\"log_repeat\",\"text\":{},\"count\":{count}",
            trace::string(&repeated)
        ));
    }
    if first {
        trace::event(&format!("\"ev\":\"log\",\"text\":{}", trace::string(text)));
    }
    input::on_log(text, None);
}

/// Counts `text` in the current window. Returns the repeat counts of a window that has just ended, and whether
/// `text` is new in the current one.
fn count(text: &str) -> (Vec<(String, u64)>, bool) {
    let mut guard = REPEATS.lock().unwrap_or_else(PoisonError::into_inner);
    let now = Instant::now();
    let repeats = guard.get_or_insert_with(|| Repeats {
        started: now,
        counts: HashMap::new(),
    });
    let mut flushed = Vec::new();
    if now.duration_since(repeats.started) >= WINDOW {
        flushed = repeats
            .counts
            .drain()
            .filter(|&(_, count)| count > 0)
            .collect();
        repeats.started = now;
    }
    let repeat = repeats.counts.get_mut(text);
    let first = repeat.is_none();
    if let Some(count) = repeat {
        *count += 1;
    } else {
        repeats.counts.insert(text.to_owned(), 0);
    }
    drop(guard);
    (flushed, first)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_are_lines_of_the_form_angle_name() {
        assert!(is_tag("<layerclear parent='chara'>"));
        assert!(is_tag("<movie src='a'>"));
        assert!(!is_tag("< stack 1"));
        assert!(!is_tag("insert(1): 0"));
        assert!(!is_tag("<open"));
        assert_eq!(tag_kind("<layerwait id='bg' parent='back'>"), "layerwait");
        assert_eq!(tag_kind("<layerclear>"), "layerclear");
        assert_eq!(tag_kind("<msgframe/>"), "msgframe");
    }

    #[test]
    fn a_frame_cycle_logs_once_then_counts_until_the_window_ends() {
        let cycle = ["test-cycle a", "test-cycle b"];
        let firsts: Vec<bool> = (0..3)
            .flat_map(|_| cycle.map(|text| count(text).1))
            .collect();
        assert_eq!(firsts, [true, true, false, false, false, false]);

        REPEATS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_mut()
            .expect("counted above")
            .started -= WINDOW;
        let (mut flushed, first) = count("test-cycle a");
        flushed.sort();
        assert_eq!(
            flushed,
            [
                ("test-cycle a".to_owned(), 2),
                ("test-cycle b".to_owned(), 2)
            ]
        );
        assert!(first);
    }
}
