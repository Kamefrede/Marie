//! The exact copies' policy: which shown pictures get the PC's uncompressed texels, in which order, and when a copy
//! goes. Bytes are made up: a BC picture takes 100, its exact copy 400 (RGBA8 is 4 to 8 times BC).

use engine::residency::Residency;
use gfx::TextureId;

const BC: usize = 100;
const EXACT: usize = 400;

fn bc(key: &str) -> TextureId {
    TextureId(u32::from(key.as_bytes()[0]))
}

fn exact(key: &str) -> TextureId {
    TextureId(1000 + u32::from(key.as_bytes()[0]))
}

/// Loads `key` as a BC picture of `bytes` on `frame`.
fn load(residency: &mut Residency, key: &str, bytes: usize, frame: u64) {
    residency.request(key, bytes);
    residency.insert(key, bytes, vec![bc(key)], frame);
}

/// Decodes and swaps in `key`'s exact copy.
fn make_exact(residency: &mut Residency, key: &str) {
    assert!(residency.admit_exact(key, EXACT), "{key} admitted");
    assert!(
        residency.exact_ready(key, EXACT, vec![exact(key)]),
        "{key} ready"
    );
}

#[test]
fn shown_pictures_decode_before_the_lookahead_and_the_larger_first() {
    let mut residency = Residency::new(10_000).with_exact(true);
    load(&mut residency, "c", 3 * BC, 0);
    load(&mut residency, "b", BC, 0);
    load(&mut residency, "a", 2 * BC, 0);
    load(&mut residency, "z", BC, 0);
    residency.begin_look_ahead();
    assert!(residency.admit_ahead("c", 3 * BC));
    residency.end_frame(0, [bc("a"), bc("b")]);
    residency.end_frame(1, [bc("a"), bc("b"), bc("z")]);
    residency.begin_look_ahead();
    assert!(residency.admit_ahead("c", 3 * BC));

    assert_eq!(residency.exact_wanted(), ["a", "b", "z", "c"]);
    make_exact(&mut residency, "a");
    assert_eq!(residency.exact_wanted(), ["b", "z", "c"]);
    assert!(residency.is_exact("a"));
}

#[test]
fn the_lookahead_s_pictures_decode_nearest_first() {
    let mut residency = Residency::new(10_000).with_exact(true);
    for key in ["y", "a", "m"] {
        load(&mut residency, key, BC, 0);
    }
    load(&mut residency, "b", 3 * BC, 0);
    residency.end_frame(0, [bc("b")]);
    residency.begin_look_ahead();
    for key in ["y", "a", "m", "y"] {
        assert!(residency.admit_ahead(key, BC));
    }

    assert_eq!(residency.exact_wanted(), ["b", "y", "a", "m"]);
}

#[test]
fn only_shown_or_next_pictures_get_an_exact_copy() {
    let mut residency = Residency::new(10_000).with_exact(true);
    load(&mut residency, "a", BC, 0);
    load(&mut residency, "old", BC, 0);
    residency.end_frame(0, [bc("a"), bc("old")]);
    residency.end_frame(1, [bc("a")]);
    assert_eq!(residency.exact_wanted(), ["a"]);
    assert!(!residency.admit_exact("old", EXACT));
    assert!(!residency.admit_exact("absent", EXACT));
}

#[test]
fn the_budget_evicts_every_exact_copy_before_a_bc_picture_and_never_holds_back_a_bc_load() {
    let mut residency = Residency::new(1000).with_exact(true);
    load(&mut residency, "old", BC, 0);
    residency.end_frame(0, [bc("old")]);
    load(&mut residency, "a", BC, 1);
    residency.end_frame(1, [bc("a")]);
    make_exact(&mut residency, "a");
    load(&mut residency, "b", 3 * BC, 2);
    residency.end_frame(2, [bc("a")]);
    assert_eq!(residency.resident(), 900);

    // The next picture is admitted on the BC bytes alone: the exact copy never makes it late.
    residency.begin_look_ahead();
    assert!(residency.admit_ahead("c", 3 * BC));
    load(&mut residency, "c", 3 * BC, 3);
    let evicted = residency.end_frame(3, [bc("a")]);

    assert!(evicted.is_empty(), "no BC picture goes: {evicted:?}");
    assert!(residency.is_resident("old"));
    assert!(!residency.is_exact("a"));
    assert_eq!(residency.take_exact_dropped(), ["a"]);
    assert_eq!(residency.resident(), 800);
    // The exact texels were drawn on frame 3; the BC pack takes over from frame 4.
    assert_eq!(residency.fenced(2), []);
    assert_eq!(residency.fenced(3), [exact("a")]);
}

#[test]
fn an_exact_copy_starts_only_within_the_budget_and_lands_only_if_it_still_fits() {
    let mut residency = Residency::new(600).with_exact(true);
    load(&mut residency, "a", BC, 0);
    load(&mut residency, "b", BC, 0);
    residency.end_frame(0, [bc("a"), bc("b")]);
    assert!(residency.admit_exact("a", EXACT));
    assert!(
        !residency.admit_exact("b", EXACT),
        "200 BC + 400 decoding + 400 > 600"
    );

    load(&mut residency, "c", 2 * BC, 1);
    residency.end_frame(1, [bc("a"), bc("b"), bc("c")]);
    assert!(
        !residency.exact_ready("a", EXACT, vec![exact("a")]),
        "400 BC + 400 > 600: the caller frees the upload"
    );
    assert!(!residency.is_exact("a"));
    assert_eq!(residency.resident(), 400);
}

#[test]
fn skipping_cancels_every_decode_and_starts_none() {
    let mut residency = Residency::new(10_000).with_exact(true);
    load(&mut residency, "a", BC, 0);
    residency.end_frame(0, [bc("a")]);
    assert!(residency.admit_exact("a", EXACT));

    residency.set_skipping(true);
    assert_eq!(residency.take_exact_dropped(), ["a"]);
    assert_eq!(residency.exact_wanted(), [] as [&str; 0]);
    assert!(!residency.admit_exact("a", EXACT));
    assert!(!residency.exact_ready("a", EXACT, vec![exact("a")]));

    residency.set_skipping(false);
    assert_eq!(residency.exact_wanted(), ["a"]);
}

#[test]
fn a_picture_leaving_the_screen_cancels_its_decode_and_takes_its_exact_copy_along() {
    let mut residency = Residency::new(10_000).with_exact(true);
    load(&mut residency, "a", BC, 0);
    load(&mut residency, "b", BC, 0);
    residency.end_frame(0, [bc("a"), bc("b")]);
    assert!(residency.admit_exact("a", EXACT));
    make_exact(&mut residency, "b");

    residency.end_frame(1, [bc("b")]);
    assert_eq!(residency.take_exact_dropped(), ["a"]);
    assert!(!residency.exact_ready("a", EXACT, vec![exact("a")]));

    // A key loaded again (a filter change reloads it) drops its exact copy with its BC pack.
    load(&mut residency, "b", BC, 2);
    assert_eq!(residency.take_exact_dropped(), ["b"]);
    assert_eq!(residency.resident(), 2 * BC);
    let mut freed = residency.fenced(2);
    freed.sort_by_key(|texture| texture.0);
    assert_eq!(freed, [bc("b"), exact("b")]);
}

#[test]
fn exact_copies_off_leave_every_picture_bc() {
    let mut residency = Residency::new(10_000).with_exact(false);
    load(&mut residency, "a", BC, 0);
    residency.end_frame(0, [bc("a")]);
    assert_eq!(residency.exact_wanted(), [] as [&str; 0]);
    assert!(!residency.admit_exact("a", EXACT));
}

#[test]
fn a_failed_decode_frees_its_reserved_bytes() {
    let mut residency = Residency::new(BC + EXACT).with_exact(true);
    load(&mut residency, "a", BC, 0);
    residency.end_frame(0, [bc("a")]);
    assert!(residency.admit_exact("a", EXACT));
    assert!(!residency.admit_exact("a", EXACT), "already decoding");

    residency.exact_failed("a");
    assert!(!residency.is_exact("a"));
    assert!(
        residency.admit_exact("a", EXACT),
        "the bytes are free again"
    );
}

#[test]
fn a_shown_or_asked_picture_is_missing_its_exact_copy_until_it_is_swapped_in() {
    let mut residency = Residency::new(10_000).with_exact(true);
    load(&mut residency, "a", BC, 0);
    load(&mut residency, "b", BC, 0);
    load(&mut residency, "next", BC, 0);
    residency.end_frame(0, [bc("a")]);
    residency.begin_look_ahead();
    assert!(residency.admit_ahead("next", BC));
    assert_eq!(residency.exact_missing_on_screen(), ["a"]);
    residency.ask("b");
    assert_eq!(residency.exact_missing_on_screen(), ["a", "b"]);
    assert!(residency.admit_exact("a", EXACT));
    assert_eq!(residency.exact_missing_on_screen(), ["a", "b"]);
    assert!(residency.exact_ready("a", EXACT, vec![exact("a")]));
    make_exact(&mut residency, "b");
    assert_eq!(residency.exact_missing_on_screen(), [] as [&str; 0]);
}

/// A copy that lands on a still page would show the picture sharpen, so it waits for the first frame of the next picture
/// change; a picture no frame draws takes its copy at once.
#[test]
fn a_copy_landing_on_a_still_page_waits_for_the_next_picture_change() {
    let mut residency = Residency::new(10_000).with_exact(true);
    load(&mut residency, "a", BC, 0);
    load(&mut residency, "b", BC, 0);
    residency.end_frame(0, [bc("a")]);
    assert!(residency.swap_unseen("a"), "its own first frame");
    residency.end_frame(1, [bc("a")]);
    assert!(!residency.swap_unseen("a"), "the still page");
    assert!(residency.swap_unseen("b"), "not drawn");
    residency.end_frame(2, [bc("a"), bc("b")]);
    assert!(residency.swap_unseen("a"), "b appears");
    residency.end_frame(3, [bc("a"), bc("b")]);
    residency.end_frame(4, [bc("a")]);
    assert!(
        !residency.swap_unseen("a"),
        "b leaving ends a change, on a page still again"
    );
    let menu = "data/screen/menu/frame.dzi";
    load(&mut residency, menu, BC, 5);
    residency.end_frame(5, [bc("a"), bc(menu)]);
    assert!(
        !residency.swap_unseen("a"),
        "the menu comes up over a picture still in view"
    );
}

/// The Vita swaps an evicted copy out of its picture's ids by the copy's own ids, so they must still be there. A copy
/// undrawn for some frames was freed as it was evicted, and the swap ended the game with "unknown texture".
#[test]
fn an_evicted_copy_long_undrawn_is_freed_only_once_the_caller_took_its_key() {
    let mut residency = Residency::new(BC + EXACT).with_exact(true);
    load(&mut residency, "a", BC, 0);
    residency.end_frame(0, [bc("a")]);
    make_exact(&mut residency, "a");
    residency.end_frame(1, []);
    load(&mut residency, "b", BC, 9);
    assert_eq!(residency.end_frame(9, [bc("b")]), Vec::<String>::new());

    assert_eq!(residency.fenced(8), [], "still swapped in");
    assert_eq!(residency.take_exact_dropped(), ["a"]);
    assert_eq!(residency.fenced(8), [exact("a")]);
}
