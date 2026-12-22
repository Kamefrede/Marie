//! `tools backlog-atlas <data-dir>`: how big the backlog's glyph atlas must be, counted on data4's own text.
//!
//! The backlog holds the last 32 segments. A message holds one segment or more, so 32 messages in a row hold at least
//! the text of 32 segments in a row: the most distinct characters any 32 messages in table order need is the count.
//! A speaker's name comes from the exec's data strings, not the message table, so every non-ASCII character of every
//! data string is added to each window: an upper bound on any window's names. Then the worst window's glyphs, names
//! included, are packed at the backlog's draw size into a 512 and a 1024 atlas, and each atlas's filled rows are
//! printed. Ruby readings are drawn at half size, so their characters are counted apart, per message (a page's bound)
//! and per window, and the worst window's readings are packed with it. Counts and sizes only, never game text.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use format::exec::Exec;
use scene::text::{DRAW_PPEM, Frame, Item, LAYOUT_PPEM, Typesetter, items};

const WINDOW: usize = 32;

pub fn run(data_dir: &Path) -> Result<(), String> {
    let archives = crate::archives::Archives::open(data_dir)?;
    let exec =
        Exec::parse(&archives.read("data/system/exec.dat")?).map_err(|error| error.to_string())?;
    let font: Arc<[u8]> = archives.read(scene::text::FONT)?.into();

    let mut readings: Vec<BTreeSet<u32>> = Vec::new();
    let messages: Vec<BTreeSet<u32>> = (0..exec.message_index.len())
        .map(|index| {
            let index = u32::try_from(index).unwrap_or(u32::MAX);
            let units = exec.message_utf16(index).unwrap_or_default();
            let items = items(&units).0;
            readings.push(
                items
                    .iter()
                    .filter_map(|item| match *item {
                        Item::Reading(code) => Some(code),
                        _ => None,
                    })
                    .collect(),
            );
            items
                .into_iter()
                .filter_map(|item| match item {
                    Item::Char(code) => Some(code),
                    Item::Newline
                    | Item::Pause
                    | Item::Italic(_)
                    | Item::Ruby
                    | Item::Reading(_) => None,
                })
                .collect()
        })
        .collect();
    let names = data_string_chars(&exec);

    let (mut worst, worst_start) = worst_window(&messages);
    let whole: BTreeSet<u32> = messages.iter().flatten().copied().collect();
    println!("messages: {}", messages.len());
    println!("distinct characters, whole message table: {}", whole.len());
    let block = |low: u32, high: u32| {
        whole
            .iter()
            .filter(|&&code| (low..=high).contains(&code))
            .count()
    };
    println!(
        "by block: ascii {}, kana and punctuation {}, ideographs {}, full-width forms {}, other {}",
        block(0, 0x7F),
        block(0x3000, 0x30FF),
        block(0x4E00, 0x9FFF),
        block(0xFF00, 0xFFEF),
        whole.len()
            - block(0, 0x7F)
            - block(0x3000, 0x30FF)
            - block(0x4E00, 0x9FFF)
            - block(0xFF00, 0xFFEF)
    );
    println!(
        "worst {WINDOW} messages in a row: {} distinct, from message {worst_start}",
        worst.len()
    );
    println!(
        "non-ASCII characters of every data string (names' bound): {}",
        names.len()
    );
    worst.extend(&names);
    println!("worst window with names' bound: {}", worst.len());
    let worst_readings = print_readings(&readings);

    for size in [512, 1024] {
        let mut typesetter = Typesetter::new(Arc::clone(&font), LAYOUT_PPEM, DRAW_PPEM, size)
            .map_err(|error| format!("font: {error:?}"))?;
        let mut chars: Vec<Item> = worst.iter().map(|&code| Item::Char(code)).collect();
        chars.extend([Item::Ruby, Item::Char(u32::from('M'))]);
        chars.extend(worst_readings.iter().map(|&code| Item::Reading(code)));
        let frame = Frame {
            left: 0,
            top: 0,
            height: 0,
            wrap: 1 << 20,
            line_height: LAYOUT_PPEM.cast_signed(),
        };
        let records = typesetter
            .page(&chars, frame, scene::text::Align::Top)
            .map_err(|error| format!("page: {error:?}"))?;
        match typesetter.quads(&records, gfx::TextureId(0), 1.0, [0.0; 2]) {
            Ok(_) => {
                let bottom = typesetter
                    .atlas
                    .slots()
                    .map(|(_, slot)| slot.y + slot.height)
                    .max()
                    .unwrap_or(0);
                println!(
                    "{size} px atlas: {} glyphs, rows filled to {bottom} of {size} ({}%)",
                    typesetter.atlas.slots().count(),
                    bottom * 100 / size
                );
            }
            Err(error) => println!("{size} px atlas: does not hold them ({error:?})"),
        }
    }
    Ok(())
}

/// Prints how many distinct reading characters one message and the worst window need, and returns that window's.
fn print_readings(readings: &[BTreeSet<u32>]) -> BTreeSet<u32> {
    let most_in_one = readings.iter().map(BTreeSet::len).max().unwrap_or(0);
    let (worst_readings, worst_readings_start) = worst_window(readings);
    println!("ruby reading characters at half size, most in one message: {most_in_one}");
    println!(
        "ruby reading characters at half size, worst {WINDOW} messages in a row: {}, from message {worst_readings_start}",
        worst_readings.len()
    );
    worst_readings
}

/// The most distinct characters any [`WINDOW`] messages in a row hold, and the first of them.
fn worst_window(messages: &[BTreeSet<u32>]) -> (BTreeSet<u32>, usize) {
    let mut worst = BTreeSet::new();
    let mut worst_start = 0;
    for start in 0..messages.len().saturating_sub(WINDOW - 1) {
        let window: BTreeSet<u32> = messages[start..start + WINDOW]
            .iter()
            .flatten()
            .copied()
            .collect();
        if window.len() > worst.len() {
            worst = window;
            worst_start = start;
        }
    }
    (worst, worst_start)
}

fn data_string_chars(exec: &Exec) -> BTreeSet<u32> {
    let units: Vec<u16> = exec
        .data
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&pair| u16::from_le_bytes(pair))
        .collect();
    char::decode_utf16(units)
        .filter_map(Result::ok)
        .map(u32::from)
        .filter(|&code| code > 0x7F)
        .collect()
}
