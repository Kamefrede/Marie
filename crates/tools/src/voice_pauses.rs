//! `tools voice-pauses <steam-data-dir> <data4.dat>`: where auto mode leaves each screen cut inside its page's one voice,
//! and the table of them `vita-install` puts in `game.dat`. Message ids and times only, never game text.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Instant;

use engine::voice_pauses::Cut;
use format::exec::Exec;
use install::voice_pauses::Found;
use res::{Source as _, Storage, Vfs};
use scene::story::{Fonts, SHORT, Style, TALL};

/// Prints a line a cut: its message, the record it falls at, and the ms of its share and of its pause, `-` for none.
pub fn run(steam_dir: &Path, data4: &Path) -> Result<(), String> {
    let vfs = install::mount(steam_dir, data4)?;
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    for cut in find(&vfs, &install::script(&vfs)?, threads)? {
        let pause = cut
            .pause_ms
            .map_or_else(|| "-".to_owned(), |ms| ms.to_string());
        println!("{} {} {} {pause}", cut.message, cut.record, cut.share_ms);
    }
    Ok(())
}

/// The table's name and bytes in `game.dat`.
pub fn file(vfs: &Vfs<impl Storage>, threads: usize) -> Result<(&'static str, Vec<u8>), String> {
    let started = Instant::now();
    let exec = install::script(vfs)?;
    let found = find(vfs, &exec, threads)?;
    let table = install::voice_pauses::table(&found);
    println!(
        "voice pauses: {} of {} cuts, {:.1} s",
        table.len(),
        found.len(),
        started.elapsed().as_secs_f64()
    );
    Ok((engine::voice_pauses::FILE, table.to_bytes(&exec)))
}

/// The cuts our split makes in the pages of `exec` that one voice reads, each with its pause: a page whose frame the
/// script walks do not tell is split in both boxes.
fn find(vfs: &Vfs<impl Storage>, exec: &Exec, threads: usize) -> Result<Vec<Found>, String> {
    let read = |path: &str| {
        let entry = vfs.lookup(path).ok_or_else(|| format!("{path}: missing"))?;
        let len = usize::try_from(entry.read_len()).map_err(|_| format!("{path}: too large"))?;
        vfs.read(entry, 0, len)
    };
    let pictures = scene::text::pictures(|path| {
        let mut rgba = Vec::new();
        let image = codec::decode_png(&read(&format!("data/{path}")).ok()?, &mut rgba).ok()?;
        Some(scene::text::picture(image.width, image.height, &rgba))
    });
    let mut fonts = Fonts::new(
        std::sync::Arc::<[u8]>::from(read(scene::text::FONT)?),
        pictures,
    )
    .map_err(|error| error.to_string())?;

    let cuts = page_cuts(exec, &mut fonts)?;
    install::voice_pauses::find(vfs, &cuts, threads)
}

/// Each page's voice and its cuts, by message.
fn page_cuts(exec: &Exec, fonts: &mut Fonts) -> Result<BTreeMap<u32, (String, Vec<Cut>)>, String> {
    let shown: BTreeSet<_> = crate::script_sweep::pages(exec)?
        .into_iter()
        .flatten()
        .collect();
    let mut frames: BTreeMap<u32, BTreeSet<String>> = BTreeMap::new();
    for page in &shown {
        if let &[message] = page.messages.as_slice() {
            frames
                .entry(message)
                .or_default()
                .extend(page.frame.clone());
        }
    }
    let mut pages: BTreeMap<u32, (String, Vec<Cut>)> = BTreeMap::new();
    for page in &shown {
        let (&[message], [voice]) = (page.messages.as_slice(), page.voices.as_slice()) else {
            continue;
        };
        let columns = if frames[&message].is_empty() {
            vec![SHORT, TALL]
        } else {
            frames[&message]
                .iter()
                .map(|frame| engine::message_window::frame_column(frame))
                .collect()
        };
        for column in columns {
            let style = Style::new(page.font_size);
            let cuts = engine::voice_pauses::cuts(exec, fonts, &[message], column, style);
            if cuts.is_empty() {
                continue;
            }
            let (_, known) = pages
                .entry(message)
                .or_insert_with(|| (voice.clone(), Vec::new()));
            known.extend(cuts);
        }
    }
    for (_, cuts) in pages.values_mut() {
        cuts.sort_by_key(|cut| cut.record);
        cuts.dedup_by_key(|cut| cut.record);
    }
    Ok(pages)
}
