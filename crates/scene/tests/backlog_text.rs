//! The backlog's layout: each entry's height against the PC's, and its cost and atlas for a full log. Needs the
//! game's font, kept out of git: `MARIE_GLYPH_FONT` names it; the tests skip without it.

use gfx::TextureId;
use scene::text::{Backlog, BacklogText, Item};

struct NoRenderer;

impl gfx::Renderer for NoRenderer {
    type Error = ();

    fn upload(&mut self, _: u32, _: u32, _: &[u8]) -> Result<TextureId, ()> {
        Ok(TextureId(0))
    }

    fn update(&mut self, _: TextureId, _: &[u8]) -> Result<(), ()> {
        Ok(())
    }

    fn submit(&mut self, _: &gfx::DrawList) -> Result<(), ()> {
        Ok(())
    }

    fn read_frame(&mut self) -> Result<Vec<u8>, ()> {
        Ok(Vec::new())
    }
}

fn backlog() -> Option<Backlog> {
    let Some(font) = std::env::var_os("MARIE_GLYPH_FONT") else {
        eprintln!("skipped: set MARIE_GLYPH_FONT to lay the backlog out");
        return None;
    };
    let font: std::sync::Arc<[u8]> = std::fs::read(font).expect("the font reads").into();
    Some(Backlog::new(font, &mut NoRenderer).expect("the font opens"))
}

/// `count` full-width kana from a pool of `pool` (at most 86 hiragana), starting at `from`: the font lacks parts of
/// the ideograph block.
fn text(count: usize, from: u32, pool: u32) -> BacklogText {
    let items = (0..count)
        .map(|index| {
            let index = u32::try_from(index).expect("small");
            Item::Char(0x3041 + (from + index) % pool)
        })
        .collect();
    BacklogText { items, name: None }
}

#[test]
fn an_entry_is_27_svg_px_past_its_lines_and_the_current_one_12_more() {
    let Some(mut backlog) = backlog() else {
        return;
    };
    // 34 full-width characters of 25 px fill one line of the 869 px column.
    let entries: Vec<BacklogText> = [30, 60, 90, 130, 30]
        .iter()
        .map(|&count| text(count, 0, 50))
        .collect();
    let heights = backlog
        .lay_out(&entries, &mut NoRenderer)
        .expect("lays out");
    // backlog-1 run1: 64, 101, 138, 175 for one to four lines; its last entry, one line, 76.
    assert_eq!(heights, [64.0, 101.0, 138.0, 175.0, 76.0]);
}

#[test]
fn thirty_two_long_entries_lay_out_once_and_fit_the_atlas() {
    let Some(mut backlog) = backlog() else {
        return;
    };
    let entries: Vec<BacklogText> = (0..32).map(|index| text(244, index * 7, 86)).collect();
    let start = std::time::Instant::now();
    backlog
        .lay_out(&entries, &mut NoRenderer)
        .expect("lays out");
    let first = start.elapsed();
    let start = std::time::Instant::now();
    backlog
        .lay_out(&entries, &mut NoRenderer)
        .expect("lays out");
    let again = start.elapsed();
    let glyphs = backlog.view(0..32, 0.0, 1.0).len();
    eprintln!(
        "backlog 32x244 letters, 86 distinct: first {first:?}, unchanged {again:?}, {glyphs} glyphs"
    );
    assert_eq!(glyphs, 32 * 244);
}
