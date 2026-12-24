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
    assert!(residency.exact_ready(key, vec![exact(key)]), "{key} ready");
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

/// A shown copy that goes turns its picture back to the BC pack in view, so all that nobody draws goes before it.
#[test]
fn a_shown_copy_outlives_undrawn_pictures_and_copies_and_goes_only_for_the_script_s_own_load() {
    let mut residency = Residency::new(1200).with_exact(true);
    load(&mut residency, "old", BC, 0);
    residency.end_frame(0, [bc("old")]);
    load(&mut residency, "a", BC, 1);
    load(&mut residency, "next", BC, 1);
    residency.begin_look_ahead();
    assert!(residency.admit_ahead("next", BC));
    residency.end_frame(1, [bc("a")]);
    make_exact(&mut residency, "a");
    make_exact(&mut residency, "next");
    assert_eq!(residency.resident(), 1100);

    residency.ask("b");
    residency.request("b", 2 * BC);
    assert_eq!(residency.end_frame(2, [bc("a")]), ["old"]);
    assert!(residency.is_exact("a") && residency.is_exact("next"));

    residency.ask("b");
    residency.request("b", 4 * BC);
    assert_eq!(residency.end_frame(3, [bc("a")]), [] as [String; 0]);
    assert!(residency.is_exact("a") && !residency.is_exact("next"));

    residency.ask("b");
    residency.request("b", 7 * BC);
    assert_eq!(residency.end_frame(4, [bc("a")]), ["next"]);
    assert!(residency.is_exact("a"));

    residency.ask("b");
    residency.request("b", 11 * BC);
    assert_eq!(residency.end_frame(5, [bc("a")]), [] as [String; 0]);
    assert!(!residency.is_exact("a"), "no other room is left");
    assert!(residency.is_resident("a"));
    assert_eq!(residency.take_exact_dropped(), ["next", "a"]);
    // The exact texels were drawn on frame 5; the BC pack takes over from frame 6.
    assert!(!residency.fenced(4).contains(&exact("a")));
    assert_eq!(residency.fenced(5), [exact("a")]);
}

#[test]
fn a_lookahead_s_load_at_a_full_budget_never_takes_a_shown_copy() {
    let mut residency = Residency::new(700).with_exact(true);
    load(&mut residency, "a", BC, 0);
    residency.end_frame(0, [bc("a")]);
    make_exact(&mut residency, "a");
    residency.begin_look_ahead();
    assert!(
        !residency.admit_ahead("large", 3 * BC),
        "500 shown + 300 > 700"
    );
    assert!(residency.admit_ahead("next", 2 * BC));
    residency.request("next", 2 * BC);
    assert_eq!(residency.end_frame(1, [bc("a")]), [] as [String; 0]);

    // It takes more than it was expected to, and then the platform refuses another its memory.
    residency.insert("next", 3 * BC, vec![bc("next")], 2);
    assert_eq!(residency.end_frame(2, [bc("a")]), ["next"]);
    residency.request("later", BC);
    assert_eq!(residency.end_frame(3, [bc("a")]), [] as [String; 0]);
    assert_eq!(residency.make_room(BC), [] as [String; 0]);
    assert!(residency.is_exact("a"));

    residency.ask("later");
    assert_eq!(residency.end_frame(4, [bc("a")]), [] as [String; 0]);
    assert_eq!(residency.make_room(BC), [] as [String; 0]);
    assert!(!residency.is_exact("a"), "the script needs it now");
}

/// The PC always shows the exact picture, so a copy is not held back until the page changes.
#[test]
fn a_copy_ready_on_a_still_page_is_the_picture_s_from_then_on() {
    let mut residency = Residency::new(10_000).with_exact(true);
    load(&mut residency, "a", BC, 0);
    residency.end_frame(0, [bc("a")]);
    assert!(residency.admit_exact("a", EXACT));
    for frame in 1..20 {
        residency.end_frame(frame, [bc("a")]);
        assert_eq!(residency.exact_missing_on_screen(), ["a"]);
    }
    assert!(residency.exact_ready("a", vec![exact("a")]));
    for frame in 20..200 {
        residency.end_frame(frame, [bc("a")]);
        assert_eq!(residency.exact_missing_on_screen(), [] as [&str; 0]);
        assert_eq!(residency.take_exact_dropped(), [] as [&str; 0]);
    }
}

#[test]
fn a_shown_picture_s_copy_takes_the_room_of_the_lookahead_s_copy() {
    let mut residency = Residency::new(BC + BC + EXACT).with_exact(true);
    load(&mut residency, "a", BC, 0);
    load(&mut residency, "next", BC, 0);
    residency.begin_look_ahead();
    assert!(residency.admit_ahead("next", BC));
    residency.end_frame(0, []);
    make_exact(&mut residency, "next");
    residency.end_frame(1, [bc("a")]);
    assert_eq!(residency.make_exact_room("a", EXACT), [] as [String; 0]);
    make_exact(&mut residency, "a");
    assert!(residency.is_resident("next"));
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
        !residency.exact_ready("a", vec![exact("a")]),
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
    assert!(!residency.exact_ready("a", vec![exact("a")]));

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
    assert!(!residency.exact_ready("a", vec![exact("a")]));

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
    assert!(residency.exact_ready("a", vec![exact("a")]));
    make_exact(&mut residency, "b");
    assert_eq!(residency.exact_missing_on_screen(), [] as [&str; 0]);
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

/// The kernel can refuse a copy its memory with bytes to spare in the budget (0x80024804, no address range).
#[test]
fn a_shown_picture_s_refused_copy_evicts_the_longest_undrawn_and_becomes_exact() {
    let mut residency = Residency::new(10_000).with_exact(true);
    for (frame, key) in (0..).zip(["a", "b", "c", "d", "e", "shown"]) {
        load(&mut residency, key, BC, frame);
        residency.end_frame(frame, [bc(key)]);
    }
    assert_eq!(residency.make_exact_room("shown", EXACT), [] as [String; 0]);
    assert!(residency.admit_exact("shown", EXACT));
    residency.exact_refused("shown");

    assert_eq!(
        residency.make_exact_room("shown", EXACT),
        ["a", "b", "c", "d"],
        "as many bytes as the copy takes"
    );
    assert!(
        !residency.admit_exact("shown", EXACT),
        "their memory is not back yet"
    );
    assert_eq!(
        residency.make_exact_room("shown", EXACT),
        [] as [String; 0],
        "nor does more go while it is on its way"
    );
    assert_eq!(residency.end_frame(6, [bc("shown")]), Vec::<String>::new());
    assert_eq!(residency.fenced(5).len(), 4);

    assert_eq!(residency.make_exact_room("shown", EXACT), [] as [String; 0]);
    make_exact(&mut residency, "shown");
    assert!(residency.is_resident("e"), "one refusal, one copy's bytes");
}

#[test]
fn a_refused_copy_with_nothing_left_to_evict_waits_for_memory_to_come_back() {
    let mut residency = Residency::new(10_000).with_exact(true);
    load(&mut residency, "shown", BC, 0);
    load(&mut residency, "leaves", BC, 0);
    load(&mut residency, "next", BC, 0);
    residency.begin_look_ahead();
    assert!(residency.admit_ahead("next", BC));
    residency.end_frame(0, [bc("shown"), bc("leaves")]);
    assert!(residency.admit_exact("shown", EXACT));
    residency.exact_refused("shown");
    for frame in 1..100 {
        residency.end_frame(frame, [bc("shown"), bc("leaves")]);
        assert_eq!(residency.make_exact_room("shown", EXACT), [] as [String; 0]);
        assert!(!residency.admit_exact("shown", EXACT), "no try each frame");
        assert_eq!(residency.fenced(frame), []);
    }
    residency.end_frame(100, [bc("shown")]);
    assert_eq!(residency.make_exact_room("shown", EXACT), ["leaves"]);
    assert_eq!(residency.fenced(100), [bc("leaves")]);
    make_exact(&mut residency, "shown");
    assert!(residency.is_resident("next"), "the lookahead's stays");
}

#[test]
fn a_copy_only_the_lookahead_names_evicts_nothing() {
    let mut residency = Residency::new(10_000).with_exact(true);
    load(&mut residency, "old", BC, 0);
    residency.end_frame(0, [bc("old")]);
    load(&mut residency, "next", BC, 1);
    residency.begin_look_ahead();
    assert!(residency.admit_ahead("next", BC));
    residency.end_frame(1, []);
    assert!(residency.admit_exact("next", EXACT));
    residency.exact_refused("next");
    assert_eq!(residency.make_exact_room("next", EXACT), [] as [String; 0]);
    assert!(!residency.admit_exact("next", EXACT));

    residency.end_frame(2, [bc("next")]);
    assert_eq!(
        residency.make_exact_room("next", EXACT),
        ["old"],
        "on screen, it outranks a picture nobody draws"
    );
}

/// Such a copy was decoded, found no room beside pictures nobody drew, was thrown away, and was decoded again.
#[test]
fn a_full_budget_makes_room_for_a_shown_picture_s_copy_before_it_decodes() {
    let keys = ["a", "b", "c", "d", "e", "f", "g", "shown"];
    let mut residency = Residency::new(keys.len() * BC).with_exact(true);
    for (frame, key) in (0..).zip(keys) {
        load(&mut residency, key, BC, frame);
        residency.end_frame(frame, [bc(key)]);
    }
    assert!(
        !residency.admit_exact("shown", EXACT),
        "no decode that cannot land"
    );
    assert_eq!(
        residency.make_exact_room("shown", EXACT),
        ["a", "b", "c", "d"]
    );
    make_exact(&mut residency, "shown");
}

#[test]
fn a_copy_the_pinned_pictures_leave_no_room_for_evicts_nothing() {
    let mut residency = Residency::new(6 * BC).with_exact(true);
    load(&mut residency, "old", BC, 0);
    residency.end_frame(0, [bc("old")]);
    load(&mut residency, "a", BC, 1);
    load(&mut residency, "b", 2 * BC, 1);
    residency.end_frame(1, [bc("a"), bc("b")]);
    assert_eq!(residency.make_exact_room("a", EXACT), [] as [String; 0]);
    assert!(residency.is_resident("old"));
}

/// The soak's run-0094: loads the lookahead asked for landed during each decode, and the copy was made ten times over.
#[test]
fn a_shown_picture_s_copy_keeps_its_place_from_loads_that_land_while_it_decodes() {
    let mut residency = Residency::new(6 * BC).with_exact(true);
    load(&mut residency, "shown", BC, 0);
    residency.end_frame(0, [bc("shown")]);
    assert!(residency.admit_exact("shown", EXACT));
    residency.begin_look_ahead();
    for key in ["near", "far"] {
        assert!(residency.admit_ahead(key, BC));
        load(&mut residency, key, BC, 1);
    }
    assert_eq!(residency.end_frame(1, [bc("shown")]), [] as [String; 0]);

    assert!(residency.exact_ready("shown", vec![exact("shown")]));
    residency.begin_look_ahead();
    for key in ["near", "far"] {
        residency.admit_ahead(key, BC);
    }
    assert_eq!(residency.end_frame(2, [bc("shown")]), ["far"]);
    assert!(residency.is_exact("shown"));
    assert!(residency.is_resident("near"));
}
