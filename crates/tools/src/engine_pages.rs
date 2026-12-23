//! `tools engine-sweep --pages <data-dir> <start> <picks> <out.jsonl>`: our engine's settled pages, the same `page`
//! records the recorder writes on the PC (`recorder/proxy/src/drawlist/page.rs`), for `tools page-diff`.
//!
//! The engine runs headless from label `<start>` as [`engine_sweep::start`] sets it up, under the skip, until the
//! script ends or [`CAP_FRAMES`]. The k-th choice takes option `<picks>[k]`, a comma-separated list of positions in the
//! choice's enabled options, as the PC's plan presses Down that many times; a choice past the list takes the first.
//! Each `_ms_page` and `_ms_pause` call records the draw list of the frame it ran in, keyed by its label, message index
//! and segment as the PC's record is.
//!
//! Pictures are named by archive path and hashed by [`picture_hash`], as the recorder hashes the PC loader's name:
//! the two names differ in case, separators, a leading `.\` and a filter after `@`, so both hash the common form.
//! The quads go through marie's draw-list record and `drawlist-diff`'s reading of it
//! ([`crate::drawlist_diff::page_pictures`]), so the 1280x720 rect and the colour follow its rules. Our record's
//! `alpha` is the quad's whole colour alpha and `factor` 255. Glyphs are not laid out yet: `glyphs` is null.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::Path;

use format::exec::Exec;
use gfx::{Source, TextureId};
use trace::{Event, Sink};

use crate::archives::Archives;
use crate::engine_sweep::{Log, Measure, start};

/// Frames one run may take before it is cut: 30 minutes at 60 fps.
const CAP_FRAMES: u64 = 108_000;
const SUBPIXEL: f64 = 256.0;
const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0100_0000_01b3;

/// The hash both sides give a picture's name: FNV-1a 64 of its lowercase path with `/` separators, no leading `./`
/// and nothing from its first `@`.
pub fn picture_hash(name: &str) -> u64 {
    let file = name.split('@').next().unwrap_or(name);
    let file = file.replace('\\', "/").to_lowercase();
    let file = file.strip_prefix("./").unwrap_or(&file);
    file.bytes().fold(FNV_OFFSET, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(FNV_PRIME)
    })
}

/// Where a page call stands in the script.
#[derive(Clone, Default)]
struct Key {
    label: Option<String>,
    message: Option<u32>,
    segment: u32,
}

/// Forwards every event to the sweep's [`Log`] and keeps the page calls of the frame.
struct Pager<'l> {
    log: &'l mut Log,
    key: Key,
    calls: Vec<(&'static str, Key)>,
}

impl Sink for Pager<'_> {
    fn event(&mut self, event: &Event<'_>) {
        match event {
            Event::Label { name } => self.key.label = Some((*name).to_owned()),
            Event::Msg { index, .. } => {
                self.key.message = Some(*index);
                self.key.segment = 0;
            }
            Event::Call { name, .. } => {
                let call = match *name {
                    "_ms_page" => Some("_ms_page"),
                    "_ms_pause" => Some("_ms_pause"),
                    _ => None,
                };
                if let Some(call) = call {
                    self.calls.push((call, self.key.clone()));
                    self.key.segment += 1;
                }
            }
            _ => {}
        }
        self.log.event(event);
    }
}

pub fn main(args: &[String]) -> Result<(), String> {
    let [data_dir, label, picks, out] = args else {
        return Err(
            "usage: tools engine-sweep --pages <data-dir> <start> <picks> <out.jsonl>".to_owned(),
        );
    };
    run(data_dir.as_ref(), label, picks, out.as_ref())
}

fn run(data_dir: &Path, label: &str, picks: &str, out: &Path) -> Result<(), String> {
    let picks = picks
        .split(',')
        .filter(|pick| !pick.is_empty())
        .map(|pick| {
            pick.parse::<usize>()
                .map_err(|error| format!("pick {pick}: {error}"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let archives = Archives::open(data_dir)?;
    let exec =
        Exec::parse(&archives.read("data/system/exec.dat")?).map_err(|error| error.to_string())?;
    let text = pages(&exec, &archives, label, &picks)?;
    std::fs::write(out, text).map_err(|error| format!("{}: {error}", out.display()))
}

fn pages(exec: &Exec, archives: &Archives, label: &str, picks: &[usize]) -> Result<String, String> {
    let mut engine = start(exec, archives, label, true)?;
    let mut pictures = Measure::new(archives);
    let mut store = saves::slot::Memory::default();
    let mut log = Log::default();
    label.clone_into(&mut log.target);
    let mut key = Key::default();
    let mut answered = 0;
    let mut out = String::new();
    let mut count = 0;
    while engine.end.is_none() && engine.frame < CAP_FRAMES {
        if let Some(enabled) = engine.choice().map(<[u32]>::to_vec) {
            let at = picks.get(answered).copied().unwrap_or(0);
            let picked = enabled
                .get(at)
                .copied()
                .ok_or_else(|| format!("choice {answered} has no option {at}"))?;
            answered += 1;
            engine.answer(picked, &mut log)?;
        }
        engine.skip.held = log.entered;
        let mut pager = Pager {
            log: &mut log,
            key,
            calls: Vec::new(),
        };
        let list = engine.step(&mut pager, &mut pictures)?;
        key = pager.key;
        let calls = pager.calls;
        engine.file_io(&mut store, &mut pictures)?;
        engine.audio.clear();
        engine.pages.clear();
        if calls.is_empty() {
            continue;
        }
        let folded = fold(&list, engine.frame, &pictures.names, archives);
        for (call, at) in calls {
            count += 1;
            let _ = writeln!(
                out,
                "{{\"ev\":\"page\",\"call\":\"{call}\",\"page\":{count},{},\"frame\":{},\"moving\":null,{folded}}}",
                key_json(&at),
                engine.frame
            );
        }
    }
    Ok(out)
}

fn key_json(key: &Key) -> String {
    let label = key.label.as_deref().map_or_else(
        || "null".to_owned(),
        |label| serde_json::Value::from(label).to_string(),
    );
    let message = key
        .message
        .map_or_else(|| "null".to_owned(), |message| message.to_string());
    format!(
        "\"label\":{label},\"message\":{message},\"segment\":{}",
        key.segment
    )
}

/// The file the PC's loader names for picture `path`: a picture `.svg` wraps the `.dzi` of its stem, and the loader
/// names that (route run 2: ours named 279 `.svg` pictures, the PC's loader none).
fn loaded(path: &str, archives: &Archives) -> String {
    path.strip_suffix(".svg")
        .map(|stem| format!("{stem}.dzi"))
        .filter(|dzi| archives.exists(dzi))
        .unwrap_or_else(|| path.to_owned())
}

/// The record's `pictures`, `glyphs`, `glyph_box` and `glyph_hash` for one frame's list.
fn fold(
    list: &gfx::DrawList,
    frame: u64,
    names: &HashMap<TextureId, String>,
    archives: &Archives,
) -> String {
    let mut lines = String::new();
    trace::drawlist::write(&mut lines, frame, 0, list, |quad| {
        let Source::Texture(texture) = quad.source else {
            return None;
        };
        let path = loaded(names.get(&texture)?, archives);
        Some(trace::drawlist::Named {
            texture: format!("png:{path}"),
            cell: None,
        })
    });
    let pictures: Vec<String> = crate::drawlist_diff::page_pictures(&lines)
        .into_iter()
        .map(|picture| {
            let file = picture.texture.split_once(':').map_or("", |(_, path)| path);
            let [left, top, right, bottom] = picture.dest.map(|edge| {
                #[allow(clippy::cast_possible_truncation, reason = "screen pixels times 256")]
                let snapped = (edge * SUBPIXEL).round() as i64;
                snapped
            });
            format!(
                "[\"{:016x}\",{left},{top},{right},{bottom},{},255,{},{}]",
                picture_hash(file),
                picture.fill >> 24,
                picture.blend[1],
                picture.blend[2]
            )
        })
        .collect();
    format!(
        "\"pictures\":[{}],\"glyphs\":null,\"glyph_box\":null,\"glyph_hash\":null",
        pictures.join(",")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pc_loader_name_and_the_archive_path_hash_alike() {
        let archive = picture_hash("data/picture/a/b_1.dzi");
        assert_eq!(picture_hash(".\\data\\picture\\a\\b_1.dzi"), archive);
        assert_eq!(picture_hash("data\\picture\\A\\B_1.dzi@inv 100"), archive);
        assert_ne!(picture_hash("data/picture/a/b_2.dzi"), archive);
    }
}
