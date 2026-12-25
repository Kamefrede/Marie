//! Eviction end to end: a run of picture changes under a budget of two and a half pictures. Each frame the scene
//! draws one picture, a lookahead names the next, and the GPU finishes a frame one frame behind. Every frame checks
//! that resident bytes stay in budget, that no drawn texture is ever freed, and that a texture is freed only after
//! the GPU finished the last frame that drew it.

use std::collections::{BTreeMap, HashMap};

use engine::residency::Residency;
use gfx::{Blend, DrawList, Pass, Program, Quad, Source, Target, TextureId};

const PICTURE: usize = 100;
const BUDGET: usize = 250;

/// The picture each frame draws, in order; a picture comes back after it was evicted.
const SHOWN: [&str; 8] = ["a", "a", "b", "c", "c", "d", "a", "e"];

fn texture(name: &str, load: u32) -> TextureId {
    TextureId(u32::from(name.as_bytes()[0]) * 100 + load)
}

#[test]
fn a_run_of_picture_changes_stays_in_budget_and_frees_only_finished_textures() {
    let mut residency = Residency::new(BUDGET);
    let mut loads: BTreeMap<&str, u32> = BTreeMap::new();
    let mut last_drawn: HashMap<TextureId, u64> = HashMap::new();
    let mut freed = Vec::new();
    for (frame, &shown) in (0..).zip(&SHOWN) {
        if !residency.is_resident(shown) {
            let load = loads.entry(shown).or_default();
            *load += 1;
            residency.request(shown, PICTURE);
            residency.insert(shown, PICTURE, vec![texture(shown, *load)], frame);
        }
        residency.ask(shown);
        residency.begin_look_ahead();
        if let Some(next) = SHOWN.get(usize::try_from(frame).unwrap_or(usize::MAX) + 1)
            && residency.admit_ahead(next, PICTURE)
            && !residency.is_resident(next)
        {
            let load = loads.entry(next).or_default();
            *load += 1;
            residency.insert(next, PICTURE, vec![texture(next, *load)], frame);
        }
        let drawn = texture(shown, loads[shown]);
        last_drawn.insert(drawn, frame);
        residency.end_frame(frame, [drawn]);
        assert!(
            residency.resident() <= BUDGET,
            "frame {frame}: {} bytes resident",
            residency.resident()
        );

        let completed = frame.saturating_sub(1);
        for texture in residency.fenced(completed) {
            assert_ne!(texture, drawn, "frame {frame}: freed the drawn texture");
            let last = last_drawn.get(&texture).copied().unwrap_or(0);
            assert!(
                last <= completed,
                "frame {frame}: freed {texture:?} last drawn on {last}, GPU done to {completed}"
            );
            freed.push(texture);
        }
    }
    assert_eq!(loads.get("a"), Some(&2), "a was evicted and loaded again");
    assert!(freed.contains(&texture("a", 1)), "a's first load was freed");
    assert!(
        !freed.contains(&texture("e", 1)),
        "the last picture drawn stays resident"
    );
}

#[test]
fn a_lookahead_stops_before_the_budget() {
    let mut residency = Residency::new(BUDGET);
    residency.insert("shown", PICTURE, vec![TextureId(1)], 0);
    residency.ask("shown");
    residency.begin_look_ahead();
    assert!(residency.admit_ahead("next", PICTURE));
    residency.request("next", PICTURE);
    assert!(
        !residency.admit_ahead("after", PICTURE),
        "shown and next pinned, a third picture would pass the budget"
    );
    residency.end_frame(0, [TextureId(1)]);
    assert!(residency.is_resident("shown"));
}

const INV: gfx::Filter = gfx::Filter::Inv { weight: 255 };

#[test]
fn a_baked_copy_counts_with_its_picture_and_goes_with_it() {
    let mut residency = Residency::new(BUDGET);
    residency.insert("old", PICTURE, vec![TextureId(1)], 0);
    residency.end_frame(0, [TextureId(1)]);
    residency.insert("shown", PICTURE, vec![TextureId(2)], 1);
    residency.ask("shown");
    residency.copy(TextureId(2), INV, 2 * PICTURE);
    residency.copy(TextureId(2), INV, 2 * PICTURE);
    assert_eq!(residency.resident(), 4 * PICTURE, "a copy counts once");
    residency.end_frame(1, [TextureId(2)]);
    assert!(
        !residency.is_resident("old"),
        "the copy's bytes push the unpinned picture out"
    );
    assert_eq!(residency.resident(), 3 * PICTURE);
    residency.insert("next", PICTURE, vec![TextureId(3)], 2);
    residency.ask("next");
    residency.copy(TextureId(3), INV, 2 * PICTURE);
    residency.end_frame(2, [TextureId(3)]);
    assert!(!residency.is_resident("shown"));
    assert_eq!(
        residency.resident(),
        3 * PICTURE,
        "the left picture's copy went with it"
    );
}

#[test]
fn a_bake_ahead_stops_before_the_budget() {
    let mut residency = Residency::new(BUDGET);
    residency.insert("shown", PICTURE, vec![TextureId(1)], 0);
    residency.ask("shown");
    assert!(
        !residency.admit_copy(TextureId(1), INV, 2 * PICTURE),
        "the copy would push the shown picture past the budget"
    );
    assert!(
        !residency.admit_copy(TextureId(9), INV, 1),
        "no resident picture holds texture 9"
    );
    assert!(residency.admit_copy(TextureId(1), INV, PICTURE));
    assert_eq!(residency.resident(), 2 * PICTURE);
    assert!(
        residency.admit_copy(TextureId(1), INV, PICTURE),
        "counted already"
    );
    assert_eq!(residency.resident(), 2 * PICTURE);
}

/// A closed movie takes no budget, so only [`Residency::forget`] makes room for it to open anew.
#[test]
fn a_forgotten_key_goes_once_no_frame_draws_it() {
    let mut residency = Residency::new(BUDGET);
    let movie = TextureId(7);
    residency.request("movie", 0);
    residency.insert("movie", 0, vec![movie], 0);
    residency.end_frame(1, [movie]);
    assert!(!residency.forget("movie"), "drawn on the last frame");
    residency.end_frame(2, []);
    assert!(residency.forget("movie"));
    assert!(!residency.is_resident("movie"));
    assert_eq!(residency.fenced(1), [movie]);
}

#[test]
fn a_load_evicts_before_its_bytes_arrive() {
    let mut residency = Residency::new(BUDGET);
    residency.insert("a", PICTURE, vec![TextureId(1)], 0);
    residency.insert("b", PICTURE, vec![TextureId(2)], 0);
    residency.request("c", PICTURE);
    assert_eq!(residency.end_frame(1, [TextureId(2)]), ["a"]);
    assert_eq!(residency.resident(), PICTURE);
}

/// A bake reads its picture on the frame that draws the copy. The queue outlives the lookahead that filled it, so the
/// picture may be on no screen and in no lookahead by then: evicted on the next frame, it was freed under that draw.
#[test]
fn a_picture_baked_ahead_after_its_lookahead_left_it_waits_for_the_bakes_draw() {
    let mut residency = Residency::new(BUDGET * 10);
    residency.insert("left", PICTURE, vec![TextureId(1)], 0);
    residency.end_frame(0, []);
    residency.end_frame(1, []);
    residency.end_frame(2, []);
    assert!(residency.admit_copy(TextureId(1), INV, PICTURE));
    residency.end_frame(3, []);
    assert_eq!(residency.make_room(PICTURE), ["left"]);
    assert_eq!(residency.fenced(1), [], "frame 2's draw reads it");
    assert_eq!(residency.fenced(2), [TextureId(1)]);
}

#[test]
fn room_for_a_refused_load_comes_from_the_longest_undrawn_and_never_from_the_screen() {
    let mut residency = Residency::new(BUDGET * 10);
    for (id, key) in (1..).zip(["old", "older", "ahead", "shown"]) {
        residency.insert(key, PICTURE, vec![TextureId(id)], 0);
    }
    residency.end_frame(1, [TextureId(1)]);
    residency.begin_look_ahead();
    assert!(residency.admit_ahead("ahead", PICTURE));
    residency.end_frame(2, [TextureId(4)]);
    assert_eq!(residency.make_room(PICTURE), ["older"]);
    assert_eq!(residency.make_room(PICTURE * 2), ["old", "ahead"]);
    assert_eq!(residency.make_room(PICTURE), Vec::<String>::new());
    assert!(residency.is_resident("shown"));
    let mut freed = residency.fenced(1);
    freed.sort_by_key(|texture| texture.0);
    assert_eq!(freed, [TextureId(1), TextureId(2)]);
    assert_eq!(residency.fenced(2), [TextureId(3)], "the lookahead's fence");
}

/// The soak's run-0005: a quick load took a film's scene away after the step had built the frame's list, which still drew
/// the film. Counted as last used the frame before, the film was freed while the GPU read it.
#[test]
fn what_a_loads_frame_still_draws_is_freed_only_after_that_frame() {
    let film = TextureId(1);
    let list = DrawList {
        passes: vec![Pass {
            target: Target::Display,
            clear: [0; 4],
            quads: vec![Quad {
                source: Source::Texture(film),
                uv: [0.0, 0.0, 1.0, 1.0],
                corners: [[0.0; 2]; 4],
                colour: [1.0; 4],
                program: Program::Texture,
                blend: Blend::Alpha,
                pc_texels: None,
            }],
        }],
    };
    let mut residency = Residency::new(BUDGET);
    residency.insert("film", PICTURE, vec![film], 0);
    residency.end_frame(0, [film]);
    let after_the_load: [TextureId; 0] = [];
    residency.end_frame(1, after_the_load.into_iter().chain(list.textures()));
    residency.end_frame(2, []);
    assert!(residency.forget("film"));
    assert_eq!(residency.fenced(0), [], "frame 1 draws it");
    assert_eq!(residency.fenced(1), [film]);
}

/// A film's or a save's end leaves tens of MiB to free at once, 0.5 to 0.7 ms a MiB on the Vita. A frame frees a few
/// pictures and the next ones the rest; a load short of memory gets them all.
#[test]
fn evicted_pictures_are_freed_a_few_a_frame_unless_memory_is_short() {
    let evicted = || {
        let mut residency = Residency::new(8 * PICTURE);
        for number in 0..8 {
            residency.insert(
                &number.to_string(),
                PICTURE,
                vec![TextureId(number), TextureId(100 + number)],
                0,
            );
        }
        residency.end_frame(1, []);
        assert_eq!(residency.make_room(8 * PICTURE).len(), 8);
        residency
    };
    let mut residency = evicted();
    let mut freed = Vec::new();
    for _ in 0..4 {
        let textures = residency.fenced_up_to(1, 2 * PICTURE);
        assert_eq!(textures.len(), 2 * 2, "two pictures of two textures");
        freed.extend(textures);
    }
    assert_eq!(residency.fenced_up_to(1, 2 * PICTURE), []);
    freed.sort_unstable_by_key(|texture| texture.0);
    freed.dedup();
    assert_eq!(freed.len(), 16, "each once");

    let mut residency = evicted();
    assert_eq!(
        residency.fenced_up_to(1, 1).len(),
        2,
        "one picture at least"
    );
    assert_eq!(residency.fenced(1).len(), 7 * 2);
}
