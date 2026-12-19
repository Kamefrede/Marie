//! `tools trace-align <marie.jsonl> <reference.jsonl>`: lines Marie's script calls, natives and `tag` strings up
//! against a recorder trace of the PC reference, in order, and reports per-kind matched counts and the first mismatch.
//! Both sides also yield `label`, `msg` and `choice` anchors, derived alike from the natives both traces log, and the
//! matched `MALIE_WAIT`s are timed against the reference's clock.
//!
//! Native arguments compare as `VM_DATA` offsets, plain integers, or opaque host handles. The reference passes
//! `VM_DATA` constants as host pointers; its base is the pointer its first native received minus the offset Marie's
//! first native received, which both traces push from the same `out_debug` call in `run`.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::Value;

/// Integers at or above this are host pointers on the PC (screen handles) and opaque handles in Marie.
const HANDLE_MIN: u64 = 0x0100_0000;
/// Events of context printed on each side of the first mismatch.
const CONTEXT: usize = 5;

/// `FrameLayer_SendMessage` codes the anchors come from. `MALIE_LABLE` sends `LABEL` with the label name's `VM_DATA`
/// offset in its fourth argument, `_ms_message` sends `MESSAGE` with the message index there. A choice is `CHOICE_OPEN`,
/// one `CHOICE_OPTION` per option, `CHOICE_SHOW`, then `System_GetResult`, whose return value is the pick.
const SEND_MESSAGE: &str = "FrameLayer_SendMessage";
const LABEL: &str = "250";
const MESSAGE: &str = "224";
const CHOICE_OPEN: &str = "115";
const CHOICE_OPTION: &str = "116";
const CHOICE_SHOW: &str = "117";
const GET_RESULT: &str = "System_GetResult";
/// `MALIE_WAIT` sends this code with the declared wait in ms as its third argument.
const WAIT: &str = "106";
/// The recorder's scaled `timeGetTime` import, whose `iat` event carries the clock scale.
const CLOCK_IMPORT: &str = "WINMM.dll!timeGetTime";

#[derive(Debug, Clone, PartialEq, Eq)]
struct Item {
    kind: &'static str,
    text: String,
    /// The event's `seq` in its own trace.
    seq: u64,
    /// The reference's real time stamp in µs; Marie's items carry none.
    t_us: Option<u64>,
    /// A `MALIE_WAIT` native's declared ms.
    wait_ms: Option<u64>,
}

impl Item {
    const fn new(kind: &'static str, text: String, seq: u64) -> Self {
        Self {
            kind,
            text,
            seq,
            t_us: None,
            wait_ms: None,
        }
    }
}

/// Derives the anchors both traces share from their natives, so neither side needs the other's bookkeeping events.
#[derive(Default)]
struct Anchors {
    /// Options added since the last `CHOICE_OPEN`.
    building: Option<u32>,
    /// The option count of the choice on screen, until `System_GetResult`.
    shown: Option<u32>,
    /// The option count of the choice whose `System_GetResult` came last, until its pick is known.
    answering: Option<u32>,
}

impl Anchors {
    /// The `label` or `msg` anchor a native carries, and the choice bookkeeping.
    fn native(&mut self, name: &str, args: &[String], seq: u64) -> Option<Item> {
        if name == GET_RESULT {
            self.answering = self.shown.take();
            return None;
        }
        self.answering = None;
        if name != SEND_MESSAGE {
            return None;
        }
        let code = args.get(1).map(String::as_str);
        let value = args.get(3).cloned().unwrap_or_default();
        match code {
            Some(LABEL) => return Some(Item::new("label", value, seq)),
            Some(MESSAGE) => return Some(Item::new("msg", value, seq)),
            Some(CHOICE_OPEN) => self.building = Some(0),
            Some(CHOICE_OPTION) => {
                if let Some(count) = &mut self.building {
                    *count += 1;
                }
            }
            Some(CHOICE_SHOW) => self.shown = self.building.take(),
            _ => {}
        }
        None
    }

    /// The `choice` anchor once the pick of the choice just answered is known.
    fn pick(&mut self, picked: u64, seq: u64) -> Option<Item> {
        let count = self.answering.take()?;
        Some(Item::new(
            "choice",
            format!("{count} options, picked {picked}"),
            seq,
        ))
    }
}

fn arg_text(value: &Value, data_base: Option<u64>, data_len: u64) -> String {
    if let Some(offset) = value.get("data").and_then(Value::as_u64) {
        return format!("d{offset}");
    }
    let Some(number) = value.as_u64() else {
        return value.to_string();
    };
    if let Some(base) = data_base
        && number >= base
        && number < base + data_len
    {
        return format!("d{}", number - base);
    }
    if number >= HANDLE_MIN {
        return "handle".to_owned();
    }
    number.to_string()
}

fn tag_item(text: &str, seq: u64) -> Item {
    let (name, mut attrs) = crate::tag_text::parse(text);
    attrs.sort_unstable();
    let attrs: Vec<String> = attrs
        .iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect();
    Item::new(
        "tag",
        format!("{} {}", name.to_ascii_lowercase(), attrs.join(" ")),
        seq,
    )
}

fn native_items(
    items: &mut Vec<Item>,
    anchors: &mut Anchors,
    name: &str,
    args: &[String],
    seq: u64,
) {
    let anchor = anchors.native(name, args, seq);
    let mut native = Item::new("native", format!("{name}({})", args.join(",")), seq);
    if name == SEND_MESSAGE && args.get(1).map(String::as_str) == Some(WAIT) {
        native.wait_ms = args.get(2).and_then(|ms| ms.parse().ok());
    }
    items.push(native);
    items.extend(anchor);
}

fn read_lines(path: &Path) -> Result<Vec<Value>, String> {
    let text =
        std::fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    text.lines()
        .map(|line| {
            serde_json::from_str(line).map_err(|error| format!("{}: {error}", path.display()))
        })
        .collect()
}

fn marie_items(lines: &[Value]) -> (Vec<Item>, Option<u64>, u64) {
    let data_len = lines
        .first()
        .and_then(|header| header.get("vm_data_len"))
        .and_then(Value::as_str)
        .and_then(|len| len.parse().ok())
        .unwrap_or(0);
    let mut first_data = None;
    let mut items = Vec::new();
    let mut anchors = Anchors::default();
    for line in lines {
        let seq = line.get("seq").and_then(Value::as_u64).unwrap_or(0);
        let name = line.get("name").and_then(Value::as_str).unwrap_or("");
        match line.get("k").and_then(Value::as_str) {
            Some("call") => items.push(Item::new("call", name.to_owned(), seq)),
            Some("native") => {
                let args = line
                    .get("args")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                if first_data.is_none() {
                    first_data = args
                        .first()
                        .and_then(|arg| arg.get("data"))
                        .and_then(Value::as_u64);
                }
                let args: Vec<String> = args
                    .iter()
                    .map(|arg| arg_text(arg, None, data_len))
                    .collect();
                native_items(&mut items, &mut anchors, name, &args, seq);
            }
            Some("choice") => {
                let picked = line.get("picked").and_then(Value::as_u64).unwrap_or(0);
                items.extend(anchors.pick(picked, seq));
            }
            Some("tag") => {
                let mut attrs: Vec<String> = line
                    .get("attrs")
                    .and_then(Value::as_object)
                    .map_or_else(Vec::new, |attrs| {
                        attrs
                            .iter()
                            .map(|(key, value)| format!("{key}={}", value.as_str().unwrap_or("")))
                            .collect()
                    });
                attrs.sort_unstable();
                items.push(Item::new(
                    "tag",
                    format!("{} {}", name.to_ascii_lowercase(), attrs.join(" ")),
                    seq,
                ));
            }
            _ => {}
        }
    }
    (items, first_data, data_len)
}

/// The reference's items, and its clock scale: how many engine ms pass per real ms.
fn reference_items(lines: &[Value], first_data: Option<u64>, data_len: u64) -> (Vec<Item>, u64) {
    let data_base = lines
        .iter()
        .find(|line| line.get("ev").and_then(Value::as_str) == Some("native"))
        .and_then(|line| line.get("args")?.as_array()?.first()?.as_u64())
        .zip(first_data)
        .map(|(pointer, offset)| pointer - offset);
    let mut scale = 1;
    let mut items = Vec::new();
    let mut anchors = Anchors::default();
    for line in lines {
        let seq = line.get("seq").and_then(Value::as_u64).unwrap_or(0);
        let t_us = line.get("t_us").and_then(Value::as_u64);
        let name = line.get("name").and_then(Value::as_str).unwrap_or("");
        let at = items.len();
        match line.get("ev").and_then(Value::as_str) {
            Some("iat") if line.get("import").and_then(Value::as_str) == Some(CLOCK_IMPORT) => {
                scale = line.get("scale").and_then(Value::as_u64).unwrap_or(1);
            }
            Some("script_call") => items.push(Item::new("call", name.to_owned(), seq)),
            Some("native") => {
                let args =
                    line.get("args")
                        .and_then(Value::as_array)
                        .map_or_else(Vec::new, |args| {
                            args.iter()
                                .map(|arg| arg_text(arg, data_base, data_len))
                                .collect()
                        });
                native_items(&mut items, &mut anchors, name, &args, seq);
            }
            Some("native_ret") => {
                let value = line.get("value").and_then(Value::as_u64).unwrap_or(0);
                items.extend(anchors.pick(value, seq));
            }
            Some("tag") if line.get("source").and_then(Value::as_str) == Some("native") => {
                items.push(tag_item(
                    line.get("text").and_then(Value::as_str).unwrap_or(""),
                    seq,
                ));
            }
            _ => {}
        }
        for item in &mut items[at..] {
            item.t_us = t_us;
        }
    }
    (items, scale)
}

/// A matched `MALIE_WAIT`: the ms Marie's script declared, and the engine ms the reference spent from that native to
/// its next item (real µs times the clock scale).
#[derive(Debug, PartialEq, Eq)]
struct WaitTiming {
    position: usize,
    declared_ms: u64,
    measured_ms: u64,
}

#[derive(Debug)]
struct Alignment {
    matched: usize,
    /// Per kind: items in Marie's trace, in the reference, and matched in order.
    kinds: BTreeMap<&'static str, [usize; 3]>,
    waits: Vec<WaitTiming>,
}

fn align(ours: &[Item], theirs: &[Item], scale: u64) -> Alignment {
    let matched = ours
        .iter()
        .zip(theirs)
        .take_while(|(a, b)| a.kind == b.kind && a.text == b.text)
        .count();
    let mut kinds: BTreeMap<&'static str, [usize; 3]> = BTreeMap::new();
    for (side, items) in [(0, ours), (1, theirs), (2, &ours[..matched])] {
        for item in items {
            kinds.entry(item.kind).or_default()[side] += 1;
        }
    }
    let waits = ours[..matched]
        .iter()
        .enumerate()
        .filter_map(|(position, ours)| {
            let declared_ms = ours.wait_ms?;
            let start = theirs[position].t_us?;
            let next = theirs.get(position + 1)?.t_us?;
            Some(WaitTiming {
                position,
                declared_ms,
                measured_ms: next.saturating_sub(start) * scale / 1000,
            })
        })
        .collect();
    Alignment {
        matched,
        kinds,
        waits,
    }
}

pub fn run(marie: &Path, reference: &Path) -> Result<(), String> {
    let (ours, first_data, data_len) = marie_items(&read_lines(marie)?);
    let (theirs, scale) = reference_items(&read_lines(reference)?, first_data, data_len);
    let alignment = align(&ours, &theirs, scale);
    println!(
        "MALIE_WAIT timing (reference clock scale {scale}): {} matched waits",
        alignment.waits.len()
    );
    for wait in &alignment.waits {
        let delta = i128::from(wait.measured_ms) - i128::from(wait.declared_ms);
        println!(
            "  #{} declared {} ms, reference {} ms, delta {delta:+} ms",
            wait.position, wait.declared_ms, wait.measured_ms
        );
    }
    report(["marie", "reference"], &ours, &theirs, &alignment)
}

/// Lines two recorder traces up with each other. Their `VM_DATA` pointers differ per run, so each side's base comes
/// from its own first native and Marie's trace, which gives the offset that native received and the data length.
pub fn run_references(marie: &Path, a: &Path, b: &Path) -> Result<(), String> {
    let (_, first_data, data_len) = marie_items(&read_lines(marie)?);
    let (a_items, a_scale) = reference_items(&read_lines(a)?, first_data, data_len);
    let (b_items, b_scale) = reference_items(&read_lines(b)?, first_data, data_len);
    println!("clock scale: a {a_scale}, b {b_scale}");
    let alignment = align(&a_items, &b_items, b_scale);
    report(["a", "b"], &a_items, &b_items, &alignment)
}

fn report(
    sides: [&str; 2],
    ours: &[Item],
    theirs: &[Item],
    alignment: &Alignment,
) -> Result<(), String> {
    let [mine_name, their_name] = sides;
    let matched = alignment.matched;
    println!(
        "{mine_name} items {}, {their_name} items {}, matched in order {matched}",
        ours.len(),
        theirs.len()
    );
    println!("per kind: {mine_name} / {their_name} / matched");
    for (kind, [mine, reference, both]) in &alignment.kinds {
        println!("  {kind:<7} {mine:>7} {reference:>7} {both:>7}");
    }
    if matched == ours.len().min(theirs.len()) {
        println!("no mismatch: the shorter trace ends first");
        return Ok(());
    }
    let from = matched.saturating_sub(CONTEXT);
    for (side, items) in [(mine_name, ours), (their_name, theirs)] {
        println!("{side}:");
        for (position, item) in items.iter().enumerate().skip(from).take(2 * CONTEXT + 1) {
            let marker = if position == matched { ">>" } else { "  " };
            println!(
                "{marker} #{position} seq {} {} {}",
                item.seq, item.kind, item.text
            );
        }
    }
    Err(format!("first mismatch at item {matched}"))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const BASE: u64 = 0x0b00_0000;

    fn send(code: u64, third: u64, fourth: &Value) -> Value {
        json!({"k": "native", "name": SEND_MESSAGE, "args": [7, code, third, fourth]})
    }

    fn reference_send(t_us: u64, code: u64, third: u64, fourth: u64) -> Value {
        json!({"ev": "native", "t_us": t_us, "name": SEND_MESSAGE, "args": [7, code, third, fourth]})
    }

    /// The first native's first argument fixes the reference's `VM_DATA` base on both sides.
    fn traces(pick: u64) -> (Vec<Value>, Vec<Value>) {
        let marie = vec![
            json!({"vm_data_len": "4096"}),
            json!({"k": "native", "name": "out_debug", "args": [{"data": 16}]}),
            send(250, 0, &json!({"data": 64})),
            send(224, 0, &json!(3)),
            send(106, 1500, &json!(0)),
            send(115, 0, &json!(0)),
            send(116, 0x1_0000, &json!({"data": 80})),
            send(116, 0x1_0001, &json!({"data": 96})),
            send(117, 0, &json!(0)),
            json!({"k": "native", "name": GET_RESULT, "args": []}),
            json!({"k": "choice", "count": 2, "picked": 1}),
        ];
        let reference = vec![
            json!({"ev": "iat", "import": CLOCK_IMPORT, "scale": 4}),
            json!({"ev": "native", "t_us": 0, "name": "out_debug", "args": [BASE + 16]}),
            reference_send(10, 250, 0, BASE + 64),
            reference_send(20, 224, 0, 3),
            reference_send(1_000, 106, 1500, 0),
            reference_send(376_000, 115, 0, 0),
            reference_send(376_010, 116, 0x1_0000, BASE + 80),
            reference_send(376_020, 116, 0x1_0001, BASE + 96),
            reference_send(376_030, 117, 0, 0),
            json!({"ev": "native", "t_us": 900_000, "name": GET_RESULT, "args": []}),
            json!({"ev": "native_ret", "t_us": 900_000, "id": 9, "value": pick}),
        ];
        (marie, reference)
    }

    fn aligned(pick: u64) -> Alignment {
        let (marie, reference) = traces(pick);
        let (ours, first_data, data_len) = marie_items(&marie);
        let (theirs, scale) = reference_items(&reference, first_data, data_len);
        align(&ours, &theirs, scale)
    }

    #[test]
    fn matches_label_msg_and_choice_anchors_and_times_the_wait() {
        let alignment = aligned(1);
        assert_eq!(alignment.matched, 12);
        assert_eq!(alignment.kinds["label"], [1, 1, 1]);
        assert_eq!(alignment.kinds["msg"], [1, 1, 1]);
        assert_eq!(alignment.kinds["choice"], [1, 1, 1]);
        assert_eq!(
            alignment.waits,
            [WaitTiming {
                position: 5,
                declared_ms: 1500,
                measured_ms: 1500,
            }]
        );
    }

    /// Two runs of the reference place `VM_DATA` at different host addresses, and still match.
    #[test]
    fn two_references_match_through_their_own_data_bases() {
        let (marie, reference) = traces(1);
        let (_, first_data, data_len) = marie_items(&marie);
        let shifted: Vec<Value> = reference
            .iter()
            .map(|line| {
                let mut line = line.clone();
                if let Some(args) = line.get_mut("args").and_then(Value::as_array_mut) {
                    for arg in args {
                        if let Some(pointer) = arg.as_u64().filter(|&pointer| pointer >= BASE) {
                            *arg = json!(pointer + 0x40_0000);
                        }
                    }
                }
                line
            })
            .collect();
        let (a, scale) = reference_items(&reference, first_data, data_len);
        let (b, _) = reference_items(&shifted, first_data, data_len);
        let alignment = align(&a, &b, scale);
        assert_eq!(alignment.matched, a.len());
        assert_eq!(a.len(), 12);
    }

    #[test]
    fn a_different_pick_stops_the_match_at_the_choice() {
        let alignment = aligned(0);
        assert_eq!(alignment.matched, 11);
        assert_eq!(alignment.kinds["choice"], [1, 1, 0]);
    }
}
