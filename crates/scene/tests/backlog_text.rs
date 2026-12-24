//! The backlog's layout: each entry's height against the PC's, and its cost and atlas for a full log. Needs the
//! game's font, kept out of git: `MARIE_GLYPH_FONT` names it; the tests skip without it.

use gfx::TextureId;
use scene::text::{Backlog, BacklogItem, BacklogRange, BacklogText, Item};

struct NoRenderer;

impl gfx::Renderer for NoRenderer {
    type Error = ();

    fn upload(&mut self, _: u32, _: u32, _: &[u8]) -> Result<TextureId, ()> {
        Ok(TextureId(0))
    }

    fn update(&mut self, _: TextureId, _: &[u8]) -> Result<(), ()> {
        Ok(())
    }

    fn write(&mut self, _: gfx::TextureId, _: [u32; 2], _: [u32; 2], _: &[u8]) -> Result<(), ()> {
        Ok(())
    }

    fn bake_ahead(&mut self, _: gfx::TextureId, _: gfx::Filter) -> Result<(), ()> {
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
    BacklogText::of_page(items, &[], &[], None)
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

/// An entry's items are the PC's ranges (reader-2, walker `0x69a720` in mode 5): a range ends at a `0A` and at a voice
/// code, not at a `07 04` line break or a click pause, one holding only U+3000 is none, and each replays the voice
/// sounding at its start.
#[test]
fn an_entrys_items_end_at_a_0a_and_at_a_voice() {
    let chars = |c: char, n| (0..n).map(move |_| Item::Char(u32::from(c)));
    // Voice, a a a, 0A, b b, 07 04, b b, pause, b, voice, c c, 0A, U+3000, 0A, d.
    let page: Vec<Item> = chars('a', 3)
        .chain([Item::Newline])
        .chain(chars('b', 2))
        .chain([Item::Newline])
        .chain(chars('b', 2))
        .chain([Item::Pause])
        .chain(chars('b', 1))
        .chain(chars('c', 2))
        .chain([Item::Newline])
        .chain(chars('\u{3000}', 1))
        .chain([Item::Newline])
        .chain(chars('d', 1))
        .collect();
    let range = |letters, voice| BacklogRange { letters, voice };
    let page = BacklogText::of_page(page, &[0, 11], &[3, 13, 15], None);
    assert_eq!(
        page.ranges,
        [
            range([0, 3], Some(0)),
            range([3, 8], Some(0)),
            range([8, 10], Some(1)),
            range([11, 12], Some(1)),
        ]
    );
    let Some(mut backlog) = backlog() else {
        return;
    };
    backlog.lay_out(&[page], &mut NoRenderer).expect("lays out");
    let item = |lines, voice| BacklogItem { lines, voice };
    assert_eq!(
        backlog.items(),
        [vec![
            item([0, 0], Some(0)),
            item([1, 2], Some(0)),
            item([2, 2], Some(1)),
            item([4, 4], Some(1)),
        ]]
    );
}

/// reader-1 a: the PC marks a line holding a reading as one box from the reading's top to the base's bottom.
#[test]
fn a_line_with_a_reading_is_one_line_with_its_room() {
    let kana = |code: u32| Item::Char(code);
    let mut items = vec![kana(0x3042), Item::Ruby, kana(0x3044), kana(0x3046)];
    items.extend([0x3048, 0x304A].map(Item::Reading));
    items.extend([kana(0x304B), kana(0x304D)]);
    let page = BacklogText::of_page(items, &[], &[], None);
    let Some(mut backlog) = backlog() else {
        return;
    };
    let plain = text(6, 0, 50);
    backlog
        .lay_out(&[page, plain], &mut NoRenderer)
        .expect("lays out");
    let [with, without] = [&backlog.lines()[0], &backlog.lines()[1]];
    assert_eq!((with.len(), without.len()), (1, 1));
    assert_eq!(with[0][3], without[0][3], "the base's bottom");
    assert!(with[0][1] < without[0][1], "the reading's room above");
    assert_eq!(backlog.items()[0][0].lines, [0, 0]);
}

/// A base that runs onto a second line leaves two lines, each with its own reading's room, though the first line's
/// reading comes after the second line's letters.
#[test]
fn a_base_on_two_lines_marks_two_lines_each_with_its_readings_room() {
    let mut items = vec![Item::Char(0x3044), Item::Ruby];
    items.extend([0x3042; 60].map(Item::Char));
    items.extend([0x3048; 40].map(Item::Reading));
    let page = BacklogText::of_page(items, &[], &[], None);
    let Some(mut backlog) = backlog() else {
        return;
    };
    backlog
        .lay_out(&[page, text(60, 0, 50)], &mut NoRenderer)
        .expect("lays out");
    let [with, plain] = [&backlog.lines()[0], &backlog.lines()[1]];
    assert!(with.len() >= 2, "{with:?}");
    let height = plain[0][3] - plain[0][1];
    for line in with {
        assert!(line[3] - line[1] > height, "a reading's room: {line:?}");
        assert!(line[3] - line[1] < 2.0 * height, "one line's: {line:?}");
    }
    assert_eq!(backlog.items()[0][0].lines, [0, with.len() - 1]);
}

/// `count` made-up Latin words, `abc` six times each, with a space after each but the last.
fn words(count: usize) -> BacklogText {
    let items = (0..count)
        .flat_map(|index| {
            let space = (index + 1 < count).then_some(Item::Char(u32::from(' ')));
            "abc"
                .repeat(6)
                .chars()
                .map(|c| Item::Char(u32::from(c)))
                .chain(space)
                .collect::<Vec<_>>()
        })
        .collect();
    BacklogText::of_page(items, &[], &[], None)
}

/// reader-6: a line whose pens run past the 869 px column, here its trailing space after the justify's gaps, is boxed to
/// the column's right edge, as the PC's marks end at 1144 (`re_10_re_10f`, `re_13_13_e`).
#[test]
fn a_line_running_past_the_column_is_boxed_to_its_edge() {
    let Some(mut backlog) = backlog() else {
        return;
    };
    backlog
        .lay_out(&[words(4), words(1)], &mut NoRenderer)
        .expect("lays out");
    let word = backlog.lines()[1][0][2] - 275.0;
    let lines = &backlog.lines()[0];
    assert_eq!(lines.len(), 2, "three words, then one");
    // Three words and two spaces of 8, four gaps of floor((867 - natural) / 5), then the trailing space and its gap.
    let natural = 3.0f32.mul_add(word, 16.0);
    let gap = ((867.0 - natural) / 5.0).floor();
    assert!(
        5.0f32.mul_add(gap, natural) + 8.0 > 869.0,
        "word {word}: the line runs past"
    );
    assert_eq!(lines[0][2], 275.0 + 869.0);
}

/// A centred page's entry centres each line across the backlog's 867 px wrap, as the PC's backlog lays it out from
/// the entry's text flags (`0x652a0b`-`0x652a1c`, `0x670ed0`): pages-8's PC run drew `r_1_1_d` 589.0's 551 px line at
/// 433 to 984, `275 + (867 - 551) / 2` on; ours drew it at 275.
#[test]
fn a_centred_pages_entry_centres_its_line_across_the_column() {
    let Some(mut backlog) = backlog() else {
        return;
    };
    let plain = text(10, 0, 50);
    let centred = BacklogText {
        align: scene::text::Align::from_flags(0x01),
        ..plain.clone()
    };
    backlog
        .lay_out(&[plain, centred], &mut NoRenderer)
        .expect("lays out");
    let [[plain_line], [centred_line]] = [0, 1].map(|entry| {
        <[[f32; 4]; 1]>::try_from(backlog.lines()[entry].as_slice()).expect("one line")
    });
    let width = plain_line[2] - plain_line[0];
    assert!((centred_line[2] - centred_line[0] - width).abs() < 0.01);
    let shift = ((867.0 - width) / 2.0).trunc();
    assert!(
        (centred_line[0] - plain_line[0] - shift).abs() < 0.01,
        "{centred_line:?} against {plain_line:?}, {shift} on"
    );
}
