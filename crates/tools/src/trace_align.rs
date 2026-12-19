//! `tools trace-align <marie.jsonl> <reference.jsonl>`: lines Marie's script calls, natives and `tag` strings up
//! against a recorder trace of the PC reference, in order, and reports the matched count and the first mismatch.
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

#[derive(Debug, Clone, PartialEq, Eq)]
struct Item {
    kind: &'static str,
    text: String,
    /// The event's `seq` in its own trace.
    seq: u64,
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
    Item {
        kind: "tag",
        text: format!("{} {}", name.to_ascii_lowercase(), attrs.join(" ")),
        seq,
    }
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
    for line in lines {
        let seq = line.get("seq").and_then(Value::as_u64).unwrap_or(0);
        let name = line.get("name").and_then(Value::as_str).unwrap_or("");
        match line.get("k").and_then(Value::as_str) {
            Some("call") => items.push(Item {
                kind: "call",
                text: name.to_owned(),
                seq,
            }),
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
                items.push(Item {
                    kind: "native",
                    text: format!("{name}({})", args.join(",")),
                    seq,
                });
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
                items.push(Item {
                    kind: "tag",
                    text: format!("{} {}", name.to_ascii_lowercase(), attrs.join(" ")),
                    seq,
                });
            }
            _ => {}
        }
    }
    (items, first_data, data_len)
}

fn reference_items(lines: &[Value], first_data: Option<u64>, data_len: u64) -> Vec<Item> {
    let data_base = lines
        .iter()
        .find(|line| line.get("ev").and_then(Value::as_str) == Some("native"))
        .and_then(|line| line.get("args")?.as_array()?.first()?.as_u64())
        .zip(first_data)
        .map(|(pointer, offset)| pointer - offset);
    let mut items = Vec::new();
    for line in lines {
        let seq = line.get("seq").and_then(Value::as_u64).unwrap_or(0);
        let name = line.get("name").and_then(Value::as_str).unwrap_or("");
        match line.get("ev").and_then(Value::as_str) {
            Some("script_call") => items.push(Item {
                kind: "call",
                text: name.to_owned(),
                seq,
            }),
            Some("native") => {
                let args: Vec<String> =
                    line.get("args")
                        .and_then(Value::as_array)
                        .map_or_else(Vec::new, |args| {
                            args.iter()
                                .map(|arg| arg_text(arg, data_base, data_len))
                                .collect()
                        });
                items.push(Item {
                    kind: "native",
                    text: format!("{name}({})", args.join(",")),
                    seq,
                });
            }
            Some("tag") if line.get("source").and_then(Value::as_str) == Some("native") => {
                items.push(tag_item(
                    line.get("text").and_then(Value::as_str).unwrap_or(""),
                    seq,
                ));
            }
            _ => {}
        }
    }
    items
}

pub fn run(marie: &Path, reference: &Path) -> Result<(), String> {
    let (ours, first_data, data_len) = marie_items(&read_lines(marie)?);
    let theirs = reference_items(&read_lines(reference)?, first_data, data_len);
    let matched = ours
        .iter()
        .zip(&theirs)
        .take_while(|(a, b)| a.kind == b.kind && a.text == b.text)
        .count();
    let mut per_kind: BTreeMap<&str, usize> = BTreeMap::new();
    for item in &ours[..matched] {
        *per_kind.entry(item.kind).or_default() += 1;
    }
    println!(
        "marie items {}, reference items {}, matched in order {matched} {per_kind:?}",
        ours.len(),
        theirs.len()
    );
    if matched == ours.len().min(theirs.len()) {
        println!("no mismatch: the shorter trace ends first");
        return Ok(());
    }
    let from = matched.saturating_sub(CONTEXT);
    for (side, items) in [("marie", &ours), ("reference", &theirs)] {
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
