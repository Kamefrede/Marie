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
    BacklogText {
        items,
        name: None,
        voices: Vec::new(),
    }
}

#[test]
fn an_entry_is_27_svg_px_past_its_lines_and_the_last_one_2() {
    let Some(mut backlog) = backlog() else {
        return;
    };
    // 34 full-width characters of 25 px fill one line of the 869 px column.
    let entries: Vec<BacklogText> = [30, 60, 90, 130, 60]
        .iter()
        .map(|&count| text(count, 0, 50))
        .collect();
    let heights = backlog
        .lay_out(&entries, &mut NoRenderer)
        .expect("lays out");
    // backlog-1 run1: 64, 101, 138, 175 for one to four lines; f3112's last entry, two lines, 76.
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
    let glyphs: usize = (0..32)
        .map(|index| backlog.view(index..index + 1, 100.0, 1.0).len())
        .sum();
    eprintln!(
        "backlog 32x244 letters, 86 distinct: first {first:?}, unchanged {again:?}, {glyphs} glyphs"
    );
    assert_eq!(glyphs, 32 * 244 * 9);
}

#[test]
fn each_glyph_is_drawn_as_eight_black_edge_copies_then_its_white_fill() {
    let Some(mut backlog) = backlog() else {
        return;
    };
    backlog
        .lay_out(&[text(3, 0, 50)], &mut NoRenderer)
        .expect("lays out");
    let quads = backlog.view(0..1, 100.0, 1.0);
    // backlog-10 pc-open: every backlog glyph is flags 0x0, fill 0xffffffff, edge 0xff000000.
    assert_eq!(quads.len(), 3 * 9);
    for glyph in quads.chunks(9) {
        let colours: Vec<[u32; 4]> = glyph
            .iter()
            .map(|quad| quad.colour.map(f32::to_bits))
            .collect();
        let black = [0.0, 0.0, 0.0, 1.0f32].map(f32::to_bits);
        assert_eq!(colours[..8], [black; 8]);
        assert_eq!(colours[8], [1.0f32; 4].map(f32::to_bits));
    }
}

#[test]
fn a_name_is_laid_out_at_20_px_beside_its_25_px_message() {
    let Some(mut backlog) = backlog() else {
        return;
    };
    let entry = BacklogText {
        name: Some("\u{3042}".into()),
        ..text(1, 1, 50)
    };
    backlog
        .lay_out(&[entry], &mut NoRenderer)
        .expect("lays out");
    let sizes: Vec<f32> = backlog
        .view(0..1, 100.0, 1.0)
        .iter()
        .skip(8)
        .step_by(9)
        .map(|quad| quad.corners[3][1] - quad.corners[0][1])
        .collect();
    let [message, name] = sizes[..] else {
        panic!("{} glyphs", sizes.len());
    };
    assert!(
        (name / message - 0.8).abs() < 0.08,
        "{name} beside {message}"
    );
}

#[test]
fn a_glyph_that_starts_below_the_view_is_left_out() {
    let Some(mut backlog) = backlog() else {
        return;
    };
    backlog
        .lay_out(&[text(60, 0, 50)], &mut NoRenderer)
        .expect("lays out");
    let bottom = 671.0f32.mul_add(0.75, 2.0);
    let whole = backlog.view(0..1, 100.0, 1.0).len();
    // The entry's second line starts 49 SVG px below its top.
    let cut = backlog
        .view(0..1, 40.0f32.mul_add(-0.75, bottom), 1.0)
        .len();
    assert!(
        cut > 0 && cut < whole,
        "{cut} of {whole}: the first line alone"
    );
    assert_eq!(backlog.view(0..1, bottom, 1.0), []);
}

/// The backlog's marks and hit test take each line's box from the layout itself: the pen top, 25 px high, from the
/// first letter's pen to the last one's end.
#[test]
fn each_entrys_lines_are_boxed_from_the_layout() {
    let Some(mut backlog) = backlog() else {
        return;
    };
    backlog
        .lay_out(&[text(60, 0, 50), text(10, 0, 50)], &mut NoRenderer)
        .expect("lays out");
    let lines = backlog.lines();
    println!("line boxes: {lines:?}");
    assert_eq!(lines.len(), 2);
    let [first, second] = [&lines[0][0], &lines[0][1]];
    assert_eq!(lines[0].len(), 2);
    assert_eq!([first[0], first[1], first[3]], [275.0, 12.0, 37.0]);
    assert_eq!([second[0], second[1], second[3]], [275.0, 49.0, 74.0]);
    assert!(first[2] <= 275.0 + 869.0 && first[2] > second[2]);
    assert_eq!(lines[1].len(), 1);
}

/// An entry with two voices (leftovers-3: message 6584, the one such segment): each voice's text is an item of its own,
/// its lines from the line of its first letter to that of its last.
#[test]
fn an_entry_with_two_voices_is_one_item_a_voice() {
    let page: Vec<Item> = (0..5)
        .map(|_| Item::Char(u32::from('a')))
        .chain([Item::Newline])
        .chain((0..5).map(|_| Item::Char(u32::from('b'))))
        .collect();
    let two = BacklogText::of_page(&page, &[0, 6], (0, 10), None);
    assert_eq!(
        two.voices,
        [5],
        "the second voice starts on the sixth letter"
    );
    let Some(mut backlog) = backlog() else {
        return;
    };
    backlog
        .lay_out(&[two, text(10, 0, 50)], &mut NoRenderer)
        .expect("lays out");
    assert_eq!(backlog.lines()[0].len(), 2);
    assert_eq!(backlog.items(), [vec![[0, 0], [1, 1]], vec![[0, 0]]]);
}
