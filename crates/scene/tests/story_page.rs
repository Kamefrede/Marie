//! The story text as [`Story`] draws it, on made-up pages: which quads, in what order, how opaque, and what is baked when.

use std::sync::Arc;

use format::exec::Exec;
use gfx::{DrawList, Pass, Quad, Target, TextureId};
use scene::page::{BAKES_AHEAD, Logged, OPTION_SHEET_SIZE, Shown, Story};
use scene::story::{OptionText, SHORT, Style};
use scene::text::{Align, FONT_SIZE, Labels, Reveal};
use scene::{Mark, Text};

const PAGE: u32 = 0;
const NAME: &str = "Anna";
const WHOLE: Reveal = Reveal {
    from: 0,
    to: usize::MAX,
    progress: 1.0,
};

#[derive(Default)]
struct Writes(usize);

impl gfx::Renderer for Writes {
    type Error = ();

    fn upload(&mut self, _: u32, _: u32, _: &[u8]) -> Result<TextureId, ()> {
        Ok(TextureId(0))
    }

    fn update(&mut self, _: TextureId, _: &[u8]) -> Result<(), ()> {
        Ok(())
    }

    fn write(&mut self, _: TextureId, _: [u32; 2], _: [u32; 2], _: &[u8]) -> Result<(), ()> {
        self.0 += 1;
        Ok(())
    }

    fn bake_ahead(&mut self, _: TextureId, _: gfx::Filter) -> Result<(), ()> {
        Ok(())
    }

    fn submit(&mut self, _: &DrawList) -> Result<(), ()> {
        Ok(())
    }

    fn read_frame(&mut self) -> Result<Vec<u8>, ()> {
        Ok(Vec::new())
    }
}

fn exec(messages: &[&str]) -> Exec {
    let mut bytes = Vec::new();
    let mut index = Vec::new();
    for message in messages {
        let start = u32::try_from(bytes.len()).unwrap();
        bytes.extend(message.encode_utf16().flat_map(u16::to_le_bytes));
        index.push(start..u32::try_from(bytes.len()).unwrap());
    }
    Exec {
        variables: Vec::new(),
        memory_size: 0,
        functions: Vec::new(),
        labels: Vec::new(),
        data: Vec::new(),
        code: Vec::new(),
        message_index: index,
        messages: bytes,
    }
}

fn shown(name: Option<&str>) -> Shown {
    Shown {
        messages: vec![PAGE],
        column: SHORT,
        style: Style::new(None),
        align: Align::TOP,
        name: name.map(str::to_owned),
    }
}

/// A page at a size the drawer's stock of glyphs does not hold.
fn shown_large(name: Option<&str>) -> Shown {
    Shown {
        style: Style::new(Some(FONT_SIZE + 5)),
        ..shown(name)
    }
}

fn story() -> (Story, Labels) {
    let font: Arc<[u8]> = glyph::story::UPRIGHT.into();
    (
        Story::new(Arc::clone(&font), Arc::new([]), &mut Writes::default()).unwrap(),
        Labels::new(font, &mut Writes::default()).unwrap(),
    )
}

/// The quads `text` draws on a frame.
fn draw((story, labels): &mut (Story, Labels), text: Text, reveal: Reveal) -> Vec<Quad> {
    let mut list = DrawList {
        passes: vec![Pass {
            target: Target::Display,
            clear: [0; 4],
            quads: Vec::new(),
        }],
    };
    let marks = [Mark {
        pass: 0,
        index: 0,
        text,
    }];
    story
        .draw(
            &mut list,
            &marks,
            (reveal, 1.0),
            labels,
            &mut Writes::default(),
        )
        .unwrap();
    list.passes.remove(0).quads
}

fn bits(colour: [f32; 4]) -> [u32; 4] {
    colour.map(f32::to_bits)
}

#[test]
fn every_shadow_lies_under_every_letter_two_quads_a_glyph() {
    let exec = exec(&["one two"]);
    let mut text = story();
    text.0.colour = [1.0, 0.5, 0.25];
    text.0.show(&exec, &shown(Some(NAME)), 0..7).unwrap();

    let quads = draw(&mut text, Text::Page, WHOLE);

    let glyphs = "onetwo".len() + NAME.len();
    assert_eq!(quads.len(), 2 * glyphs, "none for the space");
    let (shadows, letters) = quads.split_at(glyphs);
    assert!(
        shadows
            .iter()
            .all(|quad| bits(quad.colour) == bits([0.0, 0.0, 0.0, 1.0]))
    );
    assert!(
        letters
            .iter()
            .all(|quad| bits(quad.colour) == bits([1.0, 0.5, 0.25, 1.0]))
    );
}

#[test]
fn a_glyph_is_drawn_one_texel_to_a_pixel_on_whole_pixels() {
    let exec = exec(&["one two"]);
    let mut text = story();
    text.0.show(&exec, &shown(None), 0..7).unwrap();
    let quads = draw(&mut text, Text::Page, WHOLE);

    let (_, side, cells) = text.0.letters();
    #[expect(clippy::cast_precision_loss, reason = "a sheet's side")]
    let side = side as f32;
    for quad in quads {
        let [left, top] = quad.corners[0];
        let [right, bottom] = quad.corners[3];
        let [from_x, from_y, to_x, to_y] = quad.uv.map(|part| part * side);
        assert_eq!(left.fract().to_bits(), 0.0f32.to_bits());
        assert_eq!(top.fract().to_bits(), 0.0f32.to_bits());
        assert_eq!((right - left).to_bits(), (to_x - from_x).to_bits());
        assert_eq!((bottom - top).to_bits(), (to_y - from_y).to_bits());
        assert!(!cells.is_empty());
    }
}

/// The cursor goes over the page after its last letter shown, at the window's opacity, and moves none of the page's quads.
#[test]
fn a_cursor_stands_after_the_last_letter_shown() {
    let exec = exec(&["one two"]);
    let mut text = story();
    text.0.show(&exec, &shown(Some(NAME)), 0..7).unwrap();
    let paused = Reveal { to: 3, ..WHOLE };
    let whole = draw(&mut text, Text::Page, WHOLE);
    let first = draw(&mut text, Text::Page, paused);
    let part = Quad {
        corners: [[3.0, -9.0], [3.0, 0.0], [20.0, -9.0], [20.0, 0.0]],
        colour: [1.0, 1.0, 1.0, 0.5],
        ..whole[0].clone()
    };

    text.0.cursor = Some([part.clone(), part]);

    for (reveal, page, last) in [(WHOLE, whole, "onetwo".len()), (paused, first, "one".len())] {
        let quads = draw(&mut text, Text::Page, reveal);
        let (letters, cursor) = quads.split_at(quads.len() - 2);
        assert_eq!(letters, page);
        // The page's letters come after every shadow, the name's after them.
        let end = page[page.len() / 2 + last - 1].corners[3][0];
        let gap = cursor[0].corners[0][0] - end;
        assert!(
            (1.0..6.0).contains(&gap),
            "{gap} px after the last letter's ink"
        );
        assert_eq!(bits(cursor[0].colour), bits([1.0, 1.0, 1.0, 0.5]));
    }
    let mut hidden = Vec::new();
    text.0.extend(&mut hidden, WHOLE, 0.0);
    assert!(hidden.is_empty(), "gone with the window");
}

#[test]
fn open_face_off_leaves_the_letters_alone() {
    let exec = exec(&["one two"]);
    let mut text = story();
    text.0.show(&exec, &shown(None), 0..7).unwrap();
    let both = draw(&mut text, Text::Page, WHOLE);

    text.0.open_face = false;

    assert_eq!(draw(&mut text, Text::Page, WHOLE), both[both.len() / 2..]);
}

#[test]
fn the_reveal_fades_the_page_and_not_the_name() {
    let exec = exec(&["abcdefgh"]);
    let mut text = story();
    text.0.show(&exec, &shown(Some(NAME)), 0..8).unwrap();
    let reveal = Reveal {
        from: 2,
        to: 8,
        progress: 0.5,
    };

    let quads = draw(&mut text, Text::Page, reveal);

    let page: Vec<f32> = (0..8)
        .map(|index| reveal.alpha(index))
        .filter(|&alpha| alpha > 0.0)
        .collect();
    assert!(
        page.len() > 2 && page.len() < 8,
        "{} letters show",
        page.len()
    );
    assert!(page.iter().any(|&alpha| alpha < 1.0));
    let expected = [page, vec![1.0; NAME.len()]].concat().repeat(2);
    assert_eq!(quads.len(), expected.len());
    for (quad, alpha) in quads.iter().zip(expected) {
        // The PC's alpha is a byte.
        assert!((quad.colour[3] - alpha).abs() <= 1.0 / 255.0);
    }
}

#[test]
fn a_page_prepared_ahead_bakes_nothing_on_the_frame_that_shows_it() {
    let exec = exec(&["The quick brown fox jumps over the lazy dog."]);
    let page = shown_large(Some(NAME));
    let mut text = story();
    let mut renderer = Writes::default();
    for _ in 0..60 {
        let before = renderer.0;
        text.0
            .prepare(
                &exec,
                std::slice::from_ref(&page),
                std::iter::empty(),
                BAKES_AHEAD,
                &mut renderer,
            )
            .unwrap();
        assert!(renderer.0 - before <= 2 * BAKES_AHEAD);
    }

    text.0.show(&exec, &page, 0..usize::MAX).unwrap();
    let glyphs = "Thequickbrownfoxjumpsoverthelazydog.".len() + NAME.len();
    assert_eq!(draw(&mut text, Text::Page, WHOLE).len(), 2 * glyphs);

    assert!(text.0.bakes.ahead > 0);
    assert_eq!(text.0.bakes.late, 0);
}

/// A turn drops the page read and keeps the others: nothing is laid out again, not even to show the next page.
#[test]
fn a_turned_page_leaves_the_pages_after_it_laid_out() {
    let exec = exec(&["one two", "Three four.", "Five, six!"]);
    let pages = [0, 1, 2].map(|message| Shown {
        messages: vec![message],
        ..shown_large(Some(NAME))
    });
    let mut text = story();
    let prepare = |text: &mut Story, coming: &[Shown]| {
        text.prepare(
            &exec,
            coming,
            std::iter::empty(),
            BAKES_AHEAD,
            &mut Writes::default(),
        )
        .unwrap();
    };
    for _ in 0..60 {
        prepare(&mut text.0, &pages);
    }
    let work = text.0.work();

    text.0.show(&exec, &pages[1], 0..usize::MAX).unwrap();
    for _ in 0..60 {
        prepare(&mut text.0, &pages[1..]);
    }

    assert_eq!(text.0.work(), work);
    let glyphs = "Threefour.".len() + NAME.len();
    assert_eq!(draw(&mut text, Text::Page, WHOLE).len(), 2 * glyphs);
    assert_eq!(text.0.bakes.late, 0);
}

/// A skip turns pages faster than the frames ahead of them bake, so idle frames bake the italics' letters beforehand.
#[test]
fn a_page_of_italics_skipped_to_after_idle_frames_bakes_nothing() {
    let exec = exec(&["\u{7}\u{f}slanted words"]);
    let mut text = story();
    for _ in 0..150 {
        text.0
            .prepare(
                &exec,
                &[],
                std::iter::empty(),
                BAKES_AHEAD,
                &mut Writes::default(),
            )
            .unwrap();
    }

    text.0.show(&exec, &shown(None), 0..usize::MAX).unwrap();
    assert_eq!(
        draw(&mut text, Text::Page, WHOLE).len(),
        2 * "slantedwords".len()
    );
    assert_eq!(text.0.bakes.late, 0);
}

/// A page the turn finds half baked goes on from there.
#[test]
fn a_turn_keeps_what_a_coming_page_still_has_to_bake() {
    let exec = exec(&["abcdefghijkl"]);
    let page = shown_large(None);
    let mut text = story();
    let gone = Shown {
        name: Some(NAME.to_owned()),
        ..page.clone()
    };
    let coming = [gone, page];
    for frame in 0..60 {
        let from = usize::from(frame >= 8);
        text.0
            .prepare(
                &exec,
                &coming[from..],
                std::iter::empty(),
                BAKES_AHEAD,
                &mut Writes::default(),
            )
            .unwrap();
    }

    text.0.show(&exec, &coming[1], 0..usize::MAX).unwrap();
    assert_eq!(draw(&mut text, Text::Page, WHOLE).len(), 2 * 12);
    assert_eq!(text.0.bakes.late, 0);
}

fn option(text: &str, colour: [f32; 3]) -> OptionText {
    OptionText {
        text: text.to_owned(),
        button: [100.5, 200.25, 800.5, 254.625],
        colour,
        opacity: 1.0,
    }
}

/// A choice's options stand as the page's glyphs do: one texel to a pixel, on whole pixels, one line in the middle of the
/// button, each in its own colour over the shadow, which `OpenFace` does not take away.
#[test]
fn a_choices_options_are_drawn_with_the_story_texts_glyphs() {
    let purple = [0.75, 0.5, 1.0];
    let mut text = story();
    text.0.open_face = false;
    let options = Text::Options(vec![option("go left", [1.0; 3]), option("stay", purple)]);
    let quads = draw(&mut text, options, WHOLE);

    let (left, stay) = ("goleft".len(), "stay".len());
    assert_eq!(quads.len(), 2 * (left + stay));
    let colours: Vec<_> = quads.iter().map(|quad| bits(quad.colour)).collect();
    let [black, white, read] =
        [[0.0; 3], [1.0; 3], purple].map(|[red, green, blue]| bits([red, green, blue, 1.0]));
    let expected = [(black, left), (white, left), (black, stay), (read, stay)];
    let expected = expected.map(|(colour, count)| vec![colour; count]).concat();
    assert_eq!(colours, expected);
    #[expect(clippy::cast_precision_loss, reason = "a sheet's side")]
    let side = OPTION_SHEET_SIZE as f32;
    for quad in &quads {
        let ([left, top], [right, bottom]) = (quad.corners[0], quad.corners[3]);
        let [from_x, from_y, to_x, to_y] = quad.uv.map(|part| part * side);
        assert_eq!([left.fract(), top.fract()].map(f32::to_bits), [0; 2]);
        assert_eq!((right - left).to_bits(), (to_x - from_x).to_bits());
        assert_eq!((bottom - top).to_bits(), (to_y - from_y).to_bits());
    }
    let letters = &quads[left..2 * left];
    let ink = letters.iter().fold([f32::MAX, f32::MIN], |ink, quad| {
        [
            ink[0].min(quad.corners[0][0]),
            ink[1].max(quad.corners[3][0]),
        ]
    });
    let middle = f32::midpoint(ink[0], ink[1]);
    assert!((middle - 450.5).abs() <= 1.5, "{middle}");
}

/// A held skip shows a choice whole on a frame nothing prepared.
#[test]
fn a_choice_on_the_first_frame_bakes_nothing() {
    let mut text = story();
    let options = vec![
        option("Stay, then?", [1.0; 3]),
        option("Don't go!", [1.0; 3]),
    ];
    let quads = draw(&mut text, Text::Options(options), WHOLE);
    assert_eq!(quads.len(), 2 * "Stay,then?Don'tgo!".len());
    assert_eq!(text.0.bakes.late, 0);
}

#[test]
fn an_option_with_letters_no_other_has_still_shows_whole() {
    let mut text = story();
    let options = Text::Options(vec![option("Quiz 7", [1.0; 3])]);
    assert_eq!(draw(&mut text, options, WHOLE).len(), 2 * "Quiz7".len());
    assert!(text.0.bakes.late > 0);
}

#[test]
fn a_plain_page_on_the_first_frame_bakes_nothing() {
    let exec = exec(&[
        "\u{201c}Is it 7 o\u{2019}clock?\u{201d} \u{2014} The quick brown fox jumps, over the lazy dog\u{2026}",
    ]);
    let mut text = story();
    text.0
        .show(&exec, &shown(Some(NAME)), 0..usize::MAX)
        .unwrap();

    assert!(draw(&mut text, Text::Page, WHOLE).len() > 2 * NAME.len());

    assert_eq!(text.0.bakes.late, 0);
}

#[test]
fn a_page_shown_unprepared_still_shows_whole() {
    let exec = exec(&["one two"]);
    let mut text = story();
    text.0.show(&exec, &shown_large(None), 0..7).unwrap();

    assert_eq!(draw(&mut text, Text::Page, WHOLE).len(), 12);

    assert!(text.0.bakes.late > 0);
}

#[test]
fn the_backlog_stacks_its_entries_by_their_lines() {
    let exec = exec(&["one", "two"]);
    let mut text = story();
    let entry = |message, name| Logged {
        messages: message,
        name,
        flags: 0,
    };
    let laid = text
        .0
        .open_log(
            &exec,
            [entry(&[0], Some(NAME)), entry(&[1], None)].into_iter(),
            true,
        )
        .unwrap();
    assert_eq!(laid.heights.len(), 2);

    let view = |entries| Text::Backlog {
        entries,
        shift: 100.0,
        alpha: 1.0,
    };
    let quads = draw(&mut text, view(0..2), WHOLE);
    let second = draw(&mut text, view(1..2), WHOLE);

    assert_eq!(quads.len(), 2 * ("onetwo".len() + NAME.len()));
    // Where the second entry alone starts at the shift, it stands the first one's height, a line and the gap, lower here.
    let lower = quads.last().unwrap().corners[0][1] - second.last().unwrap().corners[0][1];
    assert_eq!(lower.to_bits(), 55.0f32.to_bits());
}

#[test]
fn the_name_keeps_its_size_when_the_script_sets_the_pages() {
    let exec = exec(&["one"]);
    let mut text = story();
    let mut name = |shown: &Shown| {
        text.0.show(&exec, shown, 0..3).unwrap();
        let quads = draw(&mut text, Text::Page, WHOLE);
        quads[quads.len() - NAME.len()..].to_vec()
    };

    assert_eq!(name(&shown_large(Some(NAME))), name(&shown(Some(NAME))));
}

#[test]
fn a_backlog_entry_boxes_each_line_and_centres_a_centred_pages() {
    let long = "The jolly fjord keeps going by. ".repeat(3);
    let exec = exec(&[&long, "one"]);
    let mut text = story();
    let entry = |messages, flags| Logged {
        messages,
        name: None,
        flags,
    };
    let entries = [
        entry(&[0], 0),
        entry(&[1], 0),
        entry(&[1], Align::CENTRED.flags()),
    ];
    let laid = text.0.open_log(&exec, entries.into_iter(), true).unwrap();

    assert_eq!(
        laid.lines.iter().map(Vec::len).collect::<Vec<_>>(),
        [2, 1, 1]
    );
    let [[left, _, right, _], [centred_left, _, centred_right, _]] =
        [laid.lines[1][0], laid.lines[2][0]];
    assert!(centred_left > left);
    assert!(((centred_right - centred_left) - (right - left)).abs() < 2.0);
}

#[test]
fn a_page_names_its_characters_in_the_reveals_order() {
    let items = scene::text::items(&"a\u{7}\u{1}bc\nxy\0d".encode_utf16().collect::<Vec<_>>());
    let page = scene::story::Page::new(&items.0);

    let codes: Vec<u32> = "abcxyd".chars().map(u32::from).collect();
    assert_eq!(page.codes(), codes);
    assert_eq!(page.records(), codes.len());
}

/// A skip's frame, which typesets a page no frame before had, leaves the backlog's entry to a frame that shows it again.
#[test]
fn a_backlog_entry_waits_while_a_new_page_is_laid_out() {
    let exec = exec(&["ab", "cd"]);
    let mut text = story();
    let logged = [scene::page::Logged {
        messages: &[1],
        name: None,
        flags: 0,
    }];
    let mut layouts = Vec::new();
    for _ in 0..2 {
        let before = text.0.work().layouts;
        text.0.show(&exec, &shown(None), 0..usize::MAX).unwrap();
        let page = text.0.work().layouts;
        text.0
            .prepare(&exec, &[], logged.iter().copied(), 0, &mut Writes(0))
            .unwrap();
        layouts.push((page > before, text.0.work().layouts > page));
    }
    assert_eq!(layouts, [(true, false), (false, true)]);
}
