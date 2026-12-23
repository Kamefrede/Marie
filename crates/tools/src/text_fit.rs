//! `tools text-fit <data-dir>`: how much of the script's text each reader's face (scoreboard A1) holds in the `novel`
//! message window at the default text size. Each message is laid out alone, so a message that overflows is a page
//! that overflows, and the counts are a lower bound on overflowing pages: a page holds one message or more. Counts
//! only, never game text.

use std::collections::BTreeMap;
use std::sync::Arc;

use format::exec::Exec;
use scene::text::{
    ATLAS_SIZE, Align, DRAW_PPEM, LAYOUT_PPEM, MESSAGE, TextFace, Typesetter, items,
};

pub fn run(data_dir: &str) -> Result<(), String> {
    let archives = crate::archives::Archives::open(data_dir.as_ref())?;
    let exec =
        Exec::parse(&archives.read("data/system/exec.dat")?).map_err(|error| error.to_string())?;
    let bottom = MESSAGE.top + MESSAGE.height;
    for face in TextFace::ALL {
        let font: Arc<[u8]> = archives.read(face.font())?.into();
        let mut typesetter = Typesetter::new(font, LAYOUT_PPEM, DRAW_PPEM, ATLAS_SIZE)
            .map_err(|error| format!("{error:?}"))?;
        typesetter.set_face(face);
        let mut lines_total = 0;
        let mut most_lines = 0;
        let mut overflowing = 0;
        let mut lines_over = BTreeMap::<i32, u32>::new();
        for index in 0..exec.message_index.len() {
            let index = u32::try_from(index).unwrap_or(u32::MAX);
            let units = exec.message_utf16(index).unwrap_or_default();
            let records = typesetter
                .page(&items(&units).0, MESSAGE, Align::TOP)
                .map_err(|error| format!("message {index}: {error:?}"))?;
            let base_ppem = records.iter().map(|record| record.draw_ppem).max();
            let mut tops: Vec<i32> = records
                .iter()
                .filter(|record| Some(record.draw_ppem) == base_ppem)
                .map(|record| record.pen[1])
                .collect();
            tops.sort_unstable();
            tops.dedup();
            lines_total += tops.len();
            most_lines = most_lines.max(tops.len());
            let Some(lowest) = records.iter().map(|record| record.pen[3]).max() else {
                continue;
            };
            if lowest <= bottom {
                continue;
            }
            overflowing += 1;
            let line_pitch = match tops.as_slice() {
                [first, second, ..] => second - first,
                _ => 1,
            };
            let past = lowest - bottom;
            *lines_over
                .entry((past + line_pitch - 1) / line_pitch)
                .or_default() += 1;
        }
        let over: Vec<String> = lines_over
            .iter()
            .map(|(lines, count)| format!("{lines}:{count}"))
            .collect();
        println!(
            "{}: messages {}, lines {lines_total}, most lines in one message {most_lines}, overflowing {overflowing}, \
             lines over (lines:messages) {}",
            face.name(),
            exec.message_index.len(),
            over.join(" ")
        );
    }
    Ok(())
}
