//! `tools line-breaks <data-dir> <out.txt>`: where every message's lines start when the scene lays it out in the
//! message window at the default text size, one message per line: its index, then the record index that starts each
//! line after the first. Two builds' files diffed count the lines a change to the line breaker moves. Indexes only,
//! never game text.

use std::fmt::Write as _;
use std::path::Path;
use std::sync::Arc;

use format::exec::Exec;
use scene::text::{ATLAS_SIZE, Align, DRAW_PPEM, LAYOUT_PPEM, MESSAGE, Typesetter, items};

pub fn run(data_dir: impl AsRef<Path>, out: impl AsRef<Path>) -> Result<(), String> {
    let archives = crate::archives::Archives::open(data_dir.as_ref())?;
    let exec =
        Exec::parse(&archives.read("data/system/exec.dat")?).map_err(|error| error.to_string())?;
    let font: Arc<[u8]> = archives.read(scene::text::FONT)?.into();
    let mut typesetter = Typesetter::new(font, LAYOUT_PPEM, DRAW_PPEM, ATLAS_SIZE)
        .map_err(|error| format!("{error:?}"))?;
    let mut text = String::new();
    let mut lines = 0;
    for index in 0..exec.message_index.len() {
        let index = u32::try_from(index).unwrap_or(u32::MAX);
        let units = exec.message_utf16(index).unwrap_or_default();
        let records = typesetter
            .page(&items(&units).0, MESSAGE, Align::Top)
            .map_err(|error| format!("message {index}: {error:?}"))?;
        let base: Vec<_> = records
            .iter()
            .filter(|record| record.draw_ppem == DRAW_PPEM)
            .collect();
        let starts: Vec<String> = base
            .windows(2)
            .enumerate()
            .filter(|(_, pair)| pair[1].pen[1] != pair[0].pen[1])
            .map(|(at, _)| (at + 1).to_string())
            .collect();
        lines += starts.len() + usize::from(!base.is_empty());
        let _ = writeln!(text, "{index}: {}", starts.join(" "));
    }
    std::fs::write(out.as_ref(), text).map_err(|error| error.to_string())?;
    println!("messages: {}, lines: {lines}", exec.message_index.len());
    Ok(())
}
