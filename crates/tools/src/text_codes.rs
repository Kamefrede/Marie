//! `tools text-codes <data-dir> <message>...`: each message's label, its place in that label and the runs of each code
//! it holds, nothing else.
//!
//! `tools text-codes <data-dir>`: how often each inline text code the scene does not draw yet appears in data4's
//! exec, and where a run of the PC can meet it soonest.
//!
//! Per code: the messages holding it and its runs. Then, of the labels holding it, the one where it shows in the
//! fewest messages from the label's start: that message's place in its label, and the label. A message belongs to the
//! label whose code calls `_ms_message` with its index: `push index; call _ms_message`, found by a byte scan of the
//! code (`0D u32` or `11 u8`, then `2D u32`). Then the label where an italic run and a ruby reading both show soonest.
//! Last, every `r_` and `re_` label holding a ruby reading (the recorder starts those), by its first such message,
//! and each `<message color>` value in the exec's string constants with the strings that hold it. Then each inline
//! image `06 n` the messages name, with its runs and the bytes and pixel size of the picture the PC loads for it.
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

pub fn places(data_dir: &Path, messages: &[String]) -> Result<(), String> {
    let archives = crate::archives::Archives::open(data_dir)?;
    let exec =
        Exec::parse(&archives.read("data/system/exec.dat")?).map_err(|error| error.to_string())?;
    let places = message_places(&exec);
    for message in messages {
        let index: u32 = message
            .parse()
            .map_err(|error| format!("message {message}: {error}"))?;
        let place = places.get(&index).map_or_else(
            || "in no label".to_owned(),
            |(label, place)| format!("{label}, its label's message {place}"),
        );
        let units = exec.message_utf16(index).unwrap_or_default();
        let mut codes: Vec<String> = CODES
            .iter()
            .zip(runs(&units))
            .filter(|&(_, count)| count > 0)
            .map(|(code, count)| format!("{code} x{count}"))
            .collect();
        let mut unknown: BTreeMap<u16, usize> = BTreeMap::new();
        for at in 0..units.len() {
            if units[at] == 0x07 && code_at(&units, at).is_some_and(|(code, _)| code == usize::MAX)
            {
                *unknown.entry(units[at + 1]).or_default() += 1;
            }
        }
        codes.extend(
            unknown
                .iter()
                .map(|(second, count)| format!("07 {second:02X} (not named) x{count}")),
        );
        println!("message {index}: {place}; codes: {}", codes.join(", "));
    }
    Ok(())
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
    print_images(&exec, &archives);
    let colours: Vec<String> = message_colours(&exec.data)
        .iter()
        .map(|(colour, strings)| format!("{colour}: {strings}"))
        .collect();
    println!(
        "<message color> values, value: string constants: {}",
        colours.join(", ")
    );
    Ok(())
}

/// The inline images `06 n` inside an italic run `07 0F` .. `07 10` of one message, and whether the message ends with
/// its italic run still open.
fn images_in_italic(units: &[u16]) -> (usize, bool) {
    let mut italic = false;
    let mut images = 0;
    let mut at = 0;
    while at < units.len() {
        let Some((code, span)) = code_at(units, at) else {
            at += 1;
            continue;
        };
        match code {
            0 => italic = true,
            1 => italic = false,
            3 if italic => images += 1,
            _ => {}
        }
        at += span.max(1);
    }
    (images, italic)
}

/// Each inline image `06 n` the messages name, with its runs, and the bytes, PNG size, depth and colour type of `screen/char/NN.png`, the
/// picture the PC loads for it at start (`0x62bbc0`).
fn print_images(exec: &Exec, archives: &crate::archives::Archives) {
    let mut images: BTreeMap<u16, usize> = BTreeMap::new();
    let (mut italic_images, mut italic_messages, mut open_italic) = (0, 0, 0);
    for index in 0..exec.message_index.len() {
        let units = exec
            .message_utf16(u32::try_from(index).unwrap_or(u32::MAX))
            .unwrap_or_default();
        let (inside, open) = images_in_italic(&units);
        italic_images += inside;
        italic_messages += usize::from(inside > 0);
        open_italic += usize::from(open);
        let mut at = 0;
        while at < units.len() {
            let Some((code, span)) = code_at(&units, at) else {
                at += 1;
                continue;
            };
            if code == 3
                && let Some(&number) = units.get(at + 1)
            {
                *images.entry(number).or_default() += 1;
            }
            at += span.max(1);
        }
    }
    println!(
        "inline images inside an italic run: {italic_images} in {italic_messages} messages; messages ending in an open italic run: {open_italic}"
    );
    for (number, runs) in &images {
        let path = format!("data/screen/char/{number:02}.png");
        let picture = archives.read(&path).map_or_else(
            |error| format!("unread: {error}"),
            |bytes| {
                let size = bytes.get(16..26).map_or_else(String::new, |header| {
                    let width = u32::from_be_bytes([header[0], header[1], header[2], header[3]]);
                    let height = u32::from_be_bytes([header[4], header[5], header[6], header[7]]);
                    let (depth, colour) = (header[8], header[9]);
                    format!("{width}x{height}, depth {depth}, colour type {colour}")
                });
                format!("{} bytes, {size}", bytes.len())
            },
        );
        println!("inline image {number}: {runs} runs; {path}: {picture}");
    }
}

/// Each `<message color='…'>` value in the UTF-16LE constants of `data`, with how many constants carry it.
fn message_colours(data: &[u8]) -> BTreeMap<String, usize> {
    let opening: Vec<u8> = "<message "
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let mut colours = BTreeMap::new();
    for at in 0..data.len().saturating_sub(opening.len()) {
        if !data[at..].starts_with(&opening) {
            continue;
        }
        let units: Vec<u16> = data[at..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| u16::from_le_bytes(pair))
            .take_while(|&unit| unit != 0 && unit != u16::from(b'>'))
            .collect();
        let tag = format!("{}>", String::from_utf16_lossy(&units));
        let (_, attrs) = crate::tag_text::parse(&tag);
        if let Some((_, colour)) = attrs.iter().find(|(key, _)| *key == "color") {
            *colours.entry((*colour).to_owned()).or_default() += 1;
        }
    }
    colours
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

    #[test]
    fn counts_an_inline_image_only_inside_an_italic_run() {
        let text: Vec<u16> =
            "\u{6}\u{1}\u{7}\u{f}a\u{6}\u{2}\u{7}\u{10}\u{6}\u{3}\u{7}\u{f}\u{6}\u{4}"
                .encode_utf16()
                .collect();
        assert_eq!(super::images_in_italic(&text), (2, true));
    }

    #[test]
    fn counts_message_colours_in_the_string_constants() {
        let data: Vec<u8> =
            "x<message color='red'>\0<message color=\"white\">\0<message color='red'>\0<msgframe>"
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect();
        let colours = super::message_colours(&data);
        assert_eq!(
            colours.into_iter().collect::<Vec<_>>(),
            [("red".to_owned(), 2), ("white".to_owned(), 1)]
        );
    }
}
