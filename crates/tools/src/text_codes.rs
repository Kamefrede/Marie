//! `tools text-codes <data-dir>`: how often each inline text code the scene does not draw yet appears in data4's
//! exec, and where a run of the PC can meet it soonest.
//!
//! Per code: the messages holding it and its runs. Then, of the labels holding it, the one where it shows in the
//! fewest messages from the label's start: that message's place in its label, and the label. A message belongs to the
//! label whose code calls `_ms_message` with its index: `push index; call _ms_message`, found by a byte scan of the
//! code (`0D u32` or `11 u8`, then `2D u32`). Then the label where an italic run and a ruby reading both show soonest.
//! Last, every `r_` and `re_` label holding a ruby reading (the recorder starts those), by its first such message.
//! Labels, indexes and counts only, never game text.

use std::collections::BTreeMap;
use std::path::Path;

use format::exec::Exec;

/// The codes counted: a name and the test on a message's units at a position, which returns the units the code's
/// opening spans, or 0.
const CODES: [&str; 9] = [
    "07 0F italic on",
    "07 10 italic off",
    "07 01 ruby",
    "06 n inline image",
    "07 02 n align",
    "07 03 align reset",
    "01-04 colour or size",
    "07 09 voice end",
    "07 08 voice start",
];

/// The code at `units[at]`, as an index into [`CODES`], and the units it spans.
fn code_at(units: &[u16], at: usize) -> Option<(usize, usize)> {
    let next = units.get(at + 1).copied();
    match (units[at], next) {
        (0x07, Some(0x0F)) => Some((0, 2)),
        (0x07, Some(0x10)) => Some((1, 2)),
        (0x07, Some(0x01)) => {
            let end = units[at..]
                .iter()
                .position(|&unit| unit == 0)
                .map_or(units.len(), |end| at + end);
            Some((2, end - at + 1))
        }
        (0x06, _) => Some((3, 2)),
        (0x07, Some(0x02)) => Some((4, 3)),
        (0x07, Some(0x03)) => Some((5, 2)),
        (0x01..=0x04, _) => Some((6, 1)),
        (0x07, Some(0x09)) => Some((7, 2)),
        (0x07, Some(0x08)) => {
            let end = units[at..]
                .iter()
                .position(|&unit| unit == 0)
                .map_or(units.len(), |end| at + end);
            Some((8, end - at + 1))
        }
        (0x07, Some(_)) => Some((usize::MAX, 2)),
        _ => None,
    }
}

/// Runs of each code in one message.
fn runs(units: &[u16]) -> [usize; CODES.len()] {
    let mut counts = [0; CODES.len()];
    let mut at = 0;
    while at < units.len() {
        if units[at] == 0 && at + 1 == units.len() {
            break;
        }
        match code_at(units, at) {
            Some((code, span)) => {
                if let Some(count) = counts.get_mut(code) {
                    *count += 1;
                }
                at += span.max(1);
            }
            None => at += 1,
        }
    }
    counts
}

/// Each message index's label and place in it (0 is the label's first message), from the code's message calls.
fn message_places(exec: &Exec) -> BTreeMap<u32, (String, usize)> {
    let Some(call) = exec.function("_ms_message").map(|function| function.id) else {
        return BTreeMap::new();
    };
    let call = [&[0x2D][..], &call.to_le_bytes()].concat();
    let mut labels: Vec<_> = exec.labels.iter().collect();
    labels.sort_by_key(|label| label.offset);
    let mut places = BTreeMap::new();
    let mut seen_in_label: BTreeMap<&str, usize> = BTreeMap::new();
    let code = &exec.code;
    for at in 0..code.len() {
        let pushed = if at >= 5 && code[at - 5] == 0x0D && code[at..].starts_with(&call) {
            Some(u32::from_le_bytes([
                code[at - 4],
                code[at - 3],
                code[at - 2],
                code[at - 1],
            ]))
        } else if at >= 2 && code[at - 2] == 0x11 && code[at..].starts_with(&call) {
            Some(u32::from(code[at - 1]))
        } else {
            None
        };
        let Some(index) = pushed else { continue };
        let offset = u32::try_from(at).unwrap_or(u32::MAX);
        let Some(label) = labels.iter().rev().find(|label| label.offset <= offset) else {
            continue;
        };
        let place = seen_in_label.entry(label.name.as_str()).or_default();
        places
            .entry(index)
            .or_insert_with(|| (label.name.clone(), *place));
        *place += 1;
    }
    places
}

pub fn run(data_dir: &Path) -> Result<(), String> {
    let archives = crate::archives::Archives::open(data_dir)?;
    let exec =
        Exec::parse(&archives.read("data/system/exec.dat")?).map_err(|error| error.to_string())?;
    let places = message_places(&exec);
    println!(
        "messages: {}, placed in a label by the code scan: {}",
        exec.message_index.len(),
        places.len()
    );
    let mut messages = [0usize; CODES.len()];
    let mut total = [0usize; CODES.len()];
    let mut soonest: [Option<(usize, u32, String)>; CODES.len()] = Default::default();
    let mut labels: [BTreeMap<String, usize>; CODES.len()] = Default::default();
    let mut ruby_messages: BTreeMap<String, (usize, u32)> = BTreeMap::new();
    for index in 0..exec.message_index.len() {
        let index = u32::try_from(index).unwrap_or(u32::MAX);
        let units = exec.message_utf16(index).unwrap_or_default();
        let counts = runs(&units);
        for (code, &count) in counts.iter().enumerate() {
            if count == 0 {
                continue;
            }
            messages[code] += 1;
            total[code] += count;
            let Some((label, place)) = places.get(&index) else {
                continue;
            };
            let first = labels[code].entry(label.clone()).or_insert(*place);
            *first = (*first).min(*place);
            if code == 2 {
                let first = ruby_messages
                    .entry(label.clone())
                    .or_insert((*place, index));
                *first = (*first).min((*place, index));
            }
            if soonest[code].as_ref().is_none_or(|(best, ..)| place < best) {
                soonest[code] = Some((*place, index, label.clone()));
            }
        }
    }
    for (code, name) in CODES.iter().enumerate() {
        let at = soonest[code].as_ref().map_or_else(
            || "none".to_owned(),
            |(place, index, label)| format!("{label} message {index}, its label's message {place}"),
        );
        println!(
            "{name}: {} runs in {} messages, {} labels; soonest: {at}",
            total[code],
            messages[code],
            labels[code].len()
        );
    }
    let both = labels[0]
        .iter()
        .filter_map(|(label, &italic)| Some((italic.max(*labels[2].get(label)?), label)))
        .min();
    println!(
        "italic and ruby in one label, soonest: {}",
        both.map_or_else(
            || "none".to_owned(),
            |(place, label)| format!("{label}, both by its message {place}")
        )
    );
    // The recorder starts `r_` and `re_` labels; `ma_` ones did not reach their pages (text-forms-1).
    let mut ruby: Vec<((usize, u32), &String)> = ruby_messages
        .iter()
        .filter(|(label, _)| label.starts_with("r_") || label.starts_with("re_"))
        .map(|(label, &first)| (first, label))
        .collect();
    ruby.sort();
    let listed: Vec<String> = ruby
        .iter()
        .map(|((place, index), label)| format!("{label}@{place}#{index}"))
        .collect();
    println!(
        "ruby in r_ and re_ labels, label@its label's message#message: {}",
        listed.join(" ")
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn counts_each_code_once_and_skips_a_ruby_or_voice_body() {
        let text: Vec<u16> = "a\u{7}\u{f}b\u{7}\u{10}\u{7}\u{1}x\ny\0\u{6}\u{c}\u{7}\u{2}\u{1}\u{7}\u{3}\u{3}\u{7}\u{8}v\u{2}\0\u{7}\u{9}\0"
            .encode_utf16()
            .collect();
        assert_eq!(super::runs(&text), [1, 1, 1, 1, 1, 1, 1, 1, 1]);
    }
}
