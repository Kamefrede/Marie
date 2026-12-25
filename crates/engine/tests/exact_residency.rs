//! The exact copies' policy: which pictures get the PC's uncompressed texels, in which order, when a copy goes in and when
//! it goes. Bytes are made up: a BC picture takes 100, its exact copy 400 (RGBA8 is 4 to 8 times BC).

use std::collections::{BTreeMap, BTreeSet};

use engine::residency::{ExactViews, Residency};
use gfx::{Filter, TextureId};

const BC: usize = 100;
const EXACT: usize = 400;
const PLENTY: usize = 100_000;
const SEPIA: Filter = Filter::Inv { weight: 255 };

fn bc(key: &str) -> TextureId {
    TextureId(u32::from(key.as_bytes()[0]))
}

fn exact(key: &str) -> TextureId {
    TextureId(1000 + u32::from(key.as_bytes()[0]))
}

/// The platform's part: it swaps what the residency tells it to, and holds each drawn frame against the one before.
struct Screen {
    residency: Residency,
    frame: u64,
    /// The pictures drawn from their exact texels.
    exact: BTreeSet<String>,
    /// What the last frame the player saw showed: each picture, and whether exact.
    seen: BTreeMap<String, bool>,
    changed_in_view: usize,
    skipping: bool,
    covered: bool,
    drawn: bool,
    /// The pictures whose copies the platform is not ready to put in.
    unready: BTreeSet<String>,
}

impl Screen {
    fn new(budget: usize) -> Self {
        Self {
            residency: Residency::new(budget).with_exact(true),
            frame: 0,
            exact: BTreeSet::new(),
            seen: BTreeMap::new(),
            changed_in_view: 0,
            skipping: false,
            covered: false,
            drawn: true,
            unready: BTreeSet::new(),
        }
    }

    fn load(&mut self, keys: &[&str]) {
        for key in keys {
            self.residency.request(key, BC);
            self.residency.insert(key, BC, vec![bc(key)], self.frame);
            self.residency.compressed(key);
        }
    }

    fn look_ahead(&mut self, keys: &[&str]) {
        self.residency.begin_look_ahead();
        for key in keys {
            assert!(self.residency.admit_ahead(key, BC), "{key} ahead");
        }
    }

    /// Runs a frame that draws `keys`; the evicted keys.
    fn show(&mut self, keys: &[&str]) -> Vec<String> {
        self.frame += 1;
        let evicted = self
            .residency
            .end_frame(self.frame, keys.iter().map(|key| bc(key)));
        self.residency.set_skipping(self.skipping);
        self.residency
            .view(keys.iter().map(|key| bc(key)), self.drawn, self.covered);
        for key in self.residency.take_exact_dropped() {
            if self.exact.remove(&key) {
                self.residency.swapped(&key);
            }
        }
        for (key, _) in self
            .residency
            .exact_to_show(|key, _| !self.unready.contains(key))
        {
            self.residency.swapped(&key);
            self.exact.insert(key);
        }
        if self.drawn {
            let hidden = self.covered;
            let shown: BTreeMap<String, bool> = keys
                .iter()
                .filter(|_| !hidden)
                .map(|key| ((*key).to_owned(), self.exact.contains(*key)))
                .collect();
            self.changed_in_view += shown
                .iter()
                .filter(|(key, exact)| self.seen.get(*key).is_some_and(|before| before != *exact))
                .count();
            self.seen = shown;
        }
        evicted
    }

    fn start(&mut self, key: &str) {
        assert!(self.residency.admit_exact(key, EXACT), "{key} admitted");
    }

    fn finish(&mut self, key: &str) -> bool {
        self.residency.exact_ready(key, vec![exact(key)])
    }

    fn make(&mut self, key: &str) {
        self.start(key);
        assert!(self.finish(key), "{key} ready");
    }

    fn views(&self) -> ExactViews {
        assert_eq!(self.residency.views().swaps_in_view, self.changed_in_view);
        self.residency.views()
    }
}

#[test]
fn a_copy_ready_before_its_picture_shows_from_the_first_frame() {
    let mut screen = Screen::new(PLENTY);
    screen.load(&["a", "b"]);
    screen.look_ahead(&["b"]);
    screen.show(&["a"]);
    screen.make("b");
    screen.show(&["a"]);
    screen.show(&["a", "b"]);
    assert!(screen.seen["b"]);
    screen.show(&["b"]);
    let views = screen.views();
    assert_eq!((views.exact, views.compressed), (1, 1));
    assert_eq!((views.late, views.swaps_in_view), (0, 0));
}

#[test]
fn a_late_copy_waits_until_its_picture_left_and_is_there_when_it_returns() {
    let mut screen = Screen::new(PLENTY);
    screen.load(&["a", "b"]);
    screen.look_ahead(&["a"]);
    screen.show(&["b"]);
    screen.start("a");
    screen.show(&["a", "b"]);
    screen.look_ahead(&[]);
    assert!(screen.finish("a"));
    for _ in 0..100 {
        screen.show(&["a", "b"]);
        assert!(!screen.seen["a"], "the compressed one stays");
    }
    screen.show(&["b"]);
    screen.show(&["a", "b"]);
    assert!(screen.seen["a"], "the first frame of its next stay");
    assert_eq!(screen.views().late, 1);
    assert_eq!(screen.views().swaps_in_view, 0);
}

/// A frame the clock skips is never seen: the picture it leaves out has not left the screen.
#[test]
fn a_picture_missing_from_an_undrawn_frame_alone_is_still_in_view() {
    let mut screen = Screen::new(PLENTY);
    screen.load(&["a"]);
    screen.look_ahead(&["a"]);
    screen.show(&["a"]);
    screen.make("a");
    screen.drawn = false;
    screen.show(&[]);
    screen.show(&[]);
    screen.drawn = true;
    screen.show(&["a"]);
    assert!(!screen.seen["a"]);
    assert_eq!(screen.views().swaps_in_view, 0);
    screen.show(&[]);
    screen.show(&["a"]);
    assert!(screen.seen["a"]);
}

#[test]
fn a_shown_copy_stays_whatever_the_screen_loads_or_the_platform_wants() {
    let mut screen = Screen::new(2 * EXACT);
    screen.load(&["a"]);
    screen.look_ahead(&["a"]);
    screen.show(&[]);
    screen.make("a");
    screen.show(&[]);
    screen.look_ahead(&[]);
    screen.show(&["a"]);
    for key in ["b", "c", "d"] {
        screen.residency.ask(key);
        screen.residency.request(key, BC);
    }
    screen.show(&["a"]);
    screen.load(&["b", "c", "d"]);
    screen.show(&["a", "b", "c", "d"]);
    screen.residency.make_room(EXACT);
    screen.show(&["a", "b", "c", "d"]);
    assert!(screen.seen["a"]);
    assert_eq!(screen.views().swaps_in_view, 0);
    screen.residency.make_room(PLENTY);
    screen.show(&["b"]);
    screen.residency.make_room(PLENTY);
    screen.show(&["b"]);
    assert!(!screen.residency.is_exact("a"), "gone from view, it may go");
}

/// Pictures come, stay, cross and return while copies start, land and are pushed out: none changes in view.
#[test]
fn over_a_long_run_no_drawn_texture_changes_under_its_id() {
    let names = ["a", "b", "c", "d", "e", "f", "g"];
    let mut screen = Screen::new(1700);
    let mut decoding: Option<(&str, u64)> = None;
    for turn in 0..400_u64 {
        let pick =
            |step: u64| names[usize::try_from((turn + step) * (turn + step + 3) % 7).unwrap()];
        for key in [pick(0), pick(1), pick(2)] {
            if !screen.residency.is_resident(key) {
                screen.load(&[key]);
            }
        }
        screen.residency.begin_look_ahead();
        for key in [pick(1), pick(2)] {
            screen.residency.admit_ahead(key, BC);
        }
        for step in 0..8 {
            screen.drawn = (turn + step) % 5 != 0;
            // The old picture stays under the new one for the turn's first frames.
            let crossing = [pick(0), names[usize::try_from(turn % 7).unwrap()]];
            let shown: Vec<&str> = crossing
                .into_iter()
                .filter(|key| screen.residency.is_resident(key))
                .take(if step < 3 { 2 } else { 1 })
                .collect();
            screen.show(&shown);
            if let Some((key, _)) = decoding.filter(|&(_, due)| due <= screen.frame) {
                screen.finish(key);
                decoding = None;
            }
            let wanted: Vec<String> = screen
                .residency
                .exact_wanted()
                .into_iter()
                .map(str::to_owned)
                .collect();
            if decoding.is_none()
                && let Some(key) = wanted.first()
            {
                screen.residency.make_exact_room(key, EXACT);
                if screen.residency.admit_exact(key, EXACT) {
                    let name = names.iter().find(|name| *name == key).unwrap();
                    decoding = Some((name, screen.frame + 3 + turn % 9));
                }
            }
        }
    }
    let views = screen.views();
    assert_eq!(views.swaps_in_view, 0);
    assert!(views.exact > 50 && views.late > 5, "{views:?}");
}

#[test]
fn a_load_s_black_lets_the_copies_of_what_it_hides_start_first_and_go_in() {
    let mut screen = Screen::new(PLENTY);
    screen.load(&["a", "b", "c"]);
    screen.look_ahead(&["c"]);
    screen.covered = true;
    screen.show(&["a", "b"]);
    assert_eq!(screen.residency.exact_wanted(), ["a", "b", "c"]);
    screen.make("a");
    screen.show(&["a", "b"]);
    screen.covered = false;
    screen.show(&["a", "b"]);
    assert_eq!((screen.seen["a"], screen.seen["b"]), (true, false));
    assert_eq!(screen.residency.exact_wanted(), ["c"]);
    assert_eq!(screen.views().swaps_in_view, 0);
}

/// Run 09-long-skip: a copy that went in under the black before its filtered copies were baked stopped the frame for
/// 60 ms. The black holds for one that waits for them.
#[test]
fn a_copy_under_a_loads_black_goes_in_once_the_platform_is_ready() {
    let mut screen = Screen::new(PLENTY);
    screen.load(&["a"]);
    screen.covered = true;
    screen.unready.insert("a".to_owned());
    screen.show(&["a"]);
    screen.make("a");
    screen.show(&["a"]);
    assert!(screen.exact.is_empty());
    assert_eq!(screen.residency.exact_missing_on_screen(), ["a"]);
    screen.unready.clear();
    screen.show(&["a"]);
    assert!(screen.exact.contains("a"));
    assert_eq!(screen.residency.exact_missing_on_screen(), [] as [&str; 0]);
}

#[test]
fn only_what_the_lookahead_names_gets_a_copy_soonest_first() {
    let mut screen = Screen::new(PLENTY);
    screen.load(&["a", "b", "y", "m", "u"]);
    screen.look_ahead(&["y", "a", "m"]);
    screen.show(&["a", "b"]);
    assert_eq!(screen.residency.exact_wanted(), ["y", "a", "m"]);
    assert!(
        !screen.residency.admit_exact("b", EXACT),
        "in view for good"
    );
    assert!(!screen.residency.admit_exact("u", EXACT), "undrawn");
    screen.make("y");
    assert_eq!(screen.residency.exact_wanted(), ["a", "m"]);
}

#[test]
fn a_skip_starts_no_copy_and_cancels_those_decoding() {
    let mut screen = Screen::new(PLENTY);
    screen.load(&["a", "b"]);
    screen.look_ahead(&["b"]);
    screen.show(&["a"]);
    screen.start("b");
    screen.skipping = true;
    screen.show(&["a"]);
    assert_eq!(screen.residency.exact_wanted(), [] as [&str; 0]);
    assert!(!screen.finish("b"));
    screen.skipping = false;
    screen.show(&["a"]);
    assert_eq!(screen.residency.exact_wanted(), ["b"]);
}

#[test]
fn a_picture_leaving_the_screen_and_the_lookahead_cancels_its_decode() {
    let mut screen = Screen::new(PLENTY);
    screen.load(&["a", "b"]);
    screen.look_ahead(&["a"]);
    screen.show(&["b"]);
    screen.start("a");
    screen.look_ahead(&[]);
    screen.show(&["b"]);
    assert!(!screen.finish("a"));
}

#[test]
fn a_copy_takes_the_room_of_undrawn_keys_then_waiting_copies_then_later_ones() {
    let mut screen = Screen::new(2 * 900);
    screen.load(&["w", "n", "l", "u"]);
    screen.look_ahead(&["w", "l"]);
    screen.show(&["w"]);
    screen.make("w");
    screen.make("l");
    screen.look_ahead(&["n", "l"]);
    screen.show(&["w"]);
    assert!(screen.residency.is_exact("w") && screen.residency.is_exact("l"));
    assert!(!screen.residency.admit_exact("n", EXACT), "half the budget");
    assert_eq!(
        screen.residency.make_exact_room("n", EXACT),
        [] as [String; 0]
    );
    assert!(!screen.residency.is_exact("w"), "the one that waits first");
    assert!(screen.residency.is_exact("l"));
    screen.make("n");
    // The nearer copies stay before a later one.
    screen.load(&["z"]);
    screen.look_ahead(&["n", "l", "z"]);
    screen.show(&["w"]);
    screen.residency.make_exact_room("z", EXACT);
    assert!(!screen.residency.admit_exact("z", EXACT));
    assert!(screen.residency.is_exact("n") && screen.residency.is_exact("l"));

    let mut full = Screen::new(1000);
    let names = ["a", "b", "c", "d", "e", "f", "g", "h"];
    full.load(&names);
    full.show(&["a"]);
    full.look_ahead(&["b"]);
    full.show(&["a"]);
    assert_eq!(full.residency.make_exact_room("b", EXACT), ["c", "d"]);
    full.make("b");
}

#[test]
fn a_refused_copy_evicts_and_starts_again_once_memory_came_back() {
    let mut screen = Screen::new(PLENTY);
    screen.load(&["s", "a", "b", "c", "d", "e"]);
    screen.look_ahead(&["s"]);
    screen.show(&["s"]);
    screen.show(&["s"]);
    screen.start("s");
    screen.residency.exact_refused("s");
    assert_eq!(
        screen.residency.make_exact_room("s", EXACT),
        ["a", "b", "c", "d"]
    );
    assert!(!screen.residency.admit_exact("s", EXACT), "not back yet");
    assert_eq!(
        screen.residency.make_exact_room("s", EXACT),
        [] as [String; 0]
    );
    assert_eq!(screen.residency.fenced(9).len(), 4);
    screen.make("s");
}

/// A copy baked from the exact texels comes and goes with them; the BC picture's own stay counted with it.
#[test]
fn the_filtered_copies_of_both_kinds_are_counted_and_go_with_their_texels() {
    let mut screen = Screen::new(PLENTY);
    screen.load(&["a"]);
    screen.look_ahead(&["a"]);
    screen.show(&[]);
    screen.residency.copy(bc("a"), SEPIA, 10);
    screen.make("a");
    screen.show(&[]);
    screen.residency.copy(bc("a"), SEPIA, 40);
    screen.residency.copy(bc("a"), SEPIA, 40);
    assert_eq!(screen.residency.resident(), BC + 10 + EXACT + 40);
    screen.residency.make_room(EXACT);
    screen.show(&[]);
    assert_eq!(screen.residency.resident(), BC + 10);
    assert_eq!(screen.residency.fenced(9), [exact("a")]);
}

#[test]
fn exact_copies_off_leave_every_picture_bc() {
    let mut residency = Residency::new(PLENTY).with_exact(false);
    residency.insert("a", BC, vec![bc("a")], 1);
    residency.admit_ahead("a", BC);
    residency.end_frame(1, [bc("a")]);
    assert_eq!(residency.exact_wanted(), [] as [&str; 0]);
    assert!(!residency.admit_exact("a", EXACT));
}
