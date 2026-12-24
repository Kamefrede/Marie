//! A backlog entry's items, as the PC counts them.

use scene::text::{BacklogRange, BacklogText, Item};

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
}
