//! Keeps `SceAvPlayer`'s clock with the story's. A film's sound is stretched to the story's pace and its player's clock
//! follows, so only a suspend parts them. A film with no sound runs on real time, 0.1 % faster than the story: it is held
//! for a frame each time that has made it lead too far.
//!
//! The suspend pauses the player where it stands and the
//! story's clock never runs through one, so the first frame back lets the player go on. A lead it still has is waited
//! out with the player paused. A jump back would land on a key frame, up to 250 frames from the time asked for (x264's
//! default), so it is never made; a player behind is left behind.

use scene::Micros;

/// The lead left alone: a film starts one to two packets ahead ([`opens_on`]), and the player steps in its own time.
const NEAR_US: i64 = 100_000;
/// The lead a held player goes on at: one frame's hold brings [`NEAR_US`] under it, with the next packet still ready.
const GOES_ON_US: i64 = 70_000;
/// How long past its picture's time a player must be before it waits paused on it, so that the time a resume takes does
/// not leave each later picture just short of its frame.
const MARGIN_US: Micros = 10_000;
/// Frames run with the player held and no resume heard before it goes on all the same: the suspend never came.
const HELD_FRAMES: u32 = 30;
/// A gap between two frames that is taken for a suspend nobody told of.
const GAP_US: u64 = 1_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Pause,
    Resume,
}

#[derive(Default)]
pub struct FilmSync {
    /// A resume was heard, or a gap seen, and the clocks are still to be compared.
    woken: bool,
    /// Paused here until the story catches up.
    waiting: bool,
    held_frames: u32,
    last_us: Option<u64>,
}

impl FilmSync {
    /// The device came back.
    pub const fn resumed(&mut self) {
        self.woken = true;
    }

    /// What to do with the player on the frame at `now_us`: resume it before the frame's pictures are taken, pause it
    /// after. `held` tells that a suspend paused it, `lead_us` how far its clock is ahead of the story's ([`lead`]),
    /// `silent` that no sound sets its pace.
    pub fn frame(&mut self, now_us: u64, held: bool, lead_us: i64, silent: bool) -> Option<Act> {
        let last_us = self.last_us.replace(now_us).unwrap_or(now_us);
        self.woken |= now_us.saturating_sub(last_us) > GAP_US;
        if held {
            self.held_frames += 1;
            if !self.woken && self.held_frames < HELD_FRAMES {
                return None;
            }
            self.held_frames = 0;
            self.woken = true;
            self.waiting = false;
            return Some(Act::Resume);
        }
        self.held_frames = 0;
        if self.waiting {
            self.waiting = lead_us > GOES_ON_US;
            return (!self.waiting).then_some(Act::Resume);
        }
        self.waiting = (std::mem::take(&mut self.woken) || silent) && lead_us > NEAR_US;
        self.waiting.then_some(Act::Pause)
    }
}

/// How far a player at `player` is ahead of a story clock at `story`, both from the film's start. A looping film of
/// `length` starts the player's time over each round, so its lead is the shorter way round.
pub const fn lead(player: Micros, story: Micros, length: Micros, once: bool) -> i64 {
    if once || length == 0 {
        return player.cast_signed() - story.cast_signed();
    }
    let ahead = (player % length + length - story % length) % length;
    if ahead > length / 2 {
        ahead.cast_signed() - length.cast_signed()
    } else {
        ahead.cast_signed()
    }
}

/// The packet a film waits paused on for its layer's clock to start, given the player's next picture, stamped `since`
/// past the first; none while the film plays on to it.
///
/// It is the second. The PC draws each packet at the time of the one before ([`scene::movie_packet`]), so the second is
/// due as the clock starts, and the player hands a packet out only once its own clock is there: one paused on the first
/// trails the PC by a packet to its end.
pub fn opens_on(packets: &[Micros], since: Micros) -> Option<u64> {
    let shown = scene::movie_shown(packets, 0, since);
    (shown > 0 || packets.len() < 2).then_some(shown)
}

/// Whether a player at `player` only just reached its picture of `since`, both past the first packet: it plays on for a
/// frame before it waits on it.
pub const fn just_reached(player: Micros, since: Micros) -> bool {
    player < since + MARGIN_US
}

#[cfg(test)]
mod tests {
    use super::{Act, FilmSync, just_reached, lead, opens_on};

    const FRAME: u64 = 33_333;

    /// A film and its player, one story frame a step.
    #[derive(Default)]
    struct Fake {
        sync: FilmSync,
        now: u64,
        story: u64,
        player: u64,
        paused: bool,
        held: bool,
    }

    impl Fake {
        fn frames(&mut self, count: u32) -> Vec<Act> {
            let mut acts = Vec::new();
            for _ in 0..count {
                self.now += FRAME;
                self.story += FRAME;
                if !self.paused {
                    self.player += FRAME;
                }
                let lead = lead(self.player, self.story, 60_000_000, true);
                let act = self.sync.frame(self.now, self.held, lead, false);
                if let Some(act) = act {
                    self.paused = act == Act::Pause;
                    self.held = false;
                    acts.push(act);
                }
            }
            acts
        }

        fn suspend(&mut self) {
            self.paused = true;
            self.held = true;
        }
    }

    #[test]
    fn a_film_held_over_a_suspend_goes_on_at_the_first_frame_back() {
        let mut film = Fake::default();
        assert_eq!(film.frames(30), []);
        film.suspend();
        film.sync.resumed();
        assert_eq!(film.frames(30), [Act::Resume]);
        assert!(film.story - film.player <= FRAME);
    }

    #[test]
    fn a_player_that_ran_through_the_suspend_waits_for_the_story() {
        let mut film = Fake::default();
        film.frames(30);
        film.player += 2_000_000;
        film.sync.resumed();
        assert_eq!(film.frames(58), [Act::Pause]);
        assert_eq!(film.frames(30), [Act::Resume]);
        assert!(film.player - film.story <= 70_000);
    }

    #[test]
    fn a_suspend_seen_only_as_a_gap_is_compared_too() {
        let mut film = Fake::default();
        film.frames(30);
        film.now += 5_000_000;
        film.player += 5_000_000;
        assert_eq!(film.frames(1), [Act::Pause]);
    }

    #[test]
    fn a_suspend_that_never_comes_lets_the_player_go_on_after_a_second() {
        let mut film = Fake::default();
        film.frames(30);
        film.suspend();
        assert_eq!(film.frames(29), []);
        assert_eq!(film.frames(1), [Act::Resume]);
    }

    #[test]
    fn a_lead_without_a_suspend_is_left_alone() {
        let mut film = Fake::default();
        film.frames(30);
        film.player += 500_000;
        assert_eq!(film.frames(30), []);
    }

    #[test]
    fn a_looping_film_leads_the_shorter_way_round() {
        assert_eq!(lead(100, 9_900, 10_000, false), 200);
        assert_eq!(lead(9_900, 20_100, 10_000, false), -200);
        assert_eq!(lead(300, 40_100, 10_000, false), 200);
        assert_eq!(lead(300, 100, 10_000, true), 200);
    }

    /// A story frame on the screen, in ns.
    const SCREEN_FRAME: u64 = 33_366_667;
    /// What a resume holds the player's clock back by, in ns.
    const RESUME: u64 = 5_000_000;

    /// Plays a film of `count` pictures through its opening and to its end, as `Loader` does, on a player whose clock is
    /// `player_us` at the first look and which hands out the oldest picture it has reached. Returns the frames that did
    /// not show the PC's picture, the pictures shown, and the furthest the player's clock was from the story's.
    fn play(count: u64, silent: bool, player_us: u64) -> (usize, usize, u64) {
        let picture_us = |k: u64| (k * 1_000_000 + 15) / 30;
        let packets: Vec<u64> = (0..count).map(picture_us).collect();
        let length = picture_us(count);
        // The player's clock follows its sound, stretched to the screen's pace, or real time.
        let step = if silent {
            SCREEN_FRAME
        } else {
            SCREEN_FRAME * 48_000 / u64::from(codec::at_screen_pace(48_000))
        };
        let mut player = player_us * 1_000;
        let mut left = packets.iter().copied().peekable();
        let mut take = |player: u64| left.next_if(|&time| time <= player / 1_000);
        let mut shown = loop {
            if let Some(shown) = take(player).and_then(|since| opens_on(&packets, since)) {
                break shown;
            }
            player += step;
        };
        if just_reached(player / 1_000, packets[1]) {
            player += step;
        }
        player -= RESUME;
        let (mut sync, mut paused, mut empty_gap) = (FilmSync::default(), false, 0);
        let (mut wrong, mut apart, mut seen) = (0, 0, vec![shown]);
        for frame in 0..count {
            let clock = frame * 1_000_000 / 30 + 500;
            let now = frame * SCREEN_FRAME / 1_000;
            let ahead = lead(player / 1_000, clock, length, true);
            apart = ahead.unsigned_abs().max(apart);
            let act = sync.frame(now, false, ahead, silent);
            paused &= act != Some(Act::Resume);
            let due = scene::movie_packet(&packets, length, clock, true);
            scene::take_movie_frames::<()>(
                &packets,
                due,
                &mut shown,
                &mut empty_gap,
                u64::from(silent),
                |_| Ok(if paused { None } else { take(player) }),
            )
            .unwrap();
            wrong += usize::from(shown != due);
            if seen.last() != Some(&shown) {
                seen.push(shown);
            }
            paused |= act == Some(Act::Pause);
            if !paused {
                player += step;
            }
        }
        (wrong, seen.len(), apart)
    }

    /// Where the player's clock may stand when its first picture is first looked for.
    const FIRST_LOOKS: [u64; 5] = [0, 100, 9_900, 16_000, 33_000];

    #[test]
    fn a_film_of_276_s_shows_the_pcs_picture_on_every_frame_with_its_sound() {
        for player_us in FIRST_LOOKS {
            let (wrong, seen, apart) = play(8_280, false, player_us);
            assert_eq!((wrong, seen), (0, 8_279), "from {player_us} us");
            assert!(apart <= 77_000, "{apart} us apart");
        }
    }

    #[test]
    fn a_silent_film_is_held_to_the_story_without_missing_a_picture() {
        for player_us in FIRST_LOOKS {
            let (wrong, seen, apart) = play(18_000, true, player_us);
            assert_eq!((wrong, seen), (0, 17_999), "from {player_us} us");
            assert!(apart <= 101_000, "{apart} us apart");
        }
    }
}
