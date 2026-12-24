//! Keeps `SceAvPlayer`'s clock with the story's over a suspend. The suspend pauses the player where it stands and the
//! story's clock never runs through one, so the first frame back lets the player go on. A lead it still has is waited
//! out with the player paused. A jump back would land on a key frame, up to 250 frames from the time asked for (x264's
//! default), so it is never made; a player behind is left behind.

use scene::Micros;

/// The lead left alone: two frames' times and the player's own steps.
const NEAR_US: i64 = 100_000;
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

    /// What to do with the player on the frame at `now_us`. `held` tells that a suspend paused it, `lead_us` how far
    /// its clock is ahead of the story's ([`lead`]).
    pub fn frame(&mut self, now_us: u64, held: bool, lead_us: i64) -> Option<Act> {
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
            self.waiting = lead_us > 0;
            return (!self.waiting).then_some(Act::Resume);
        }
        self.waiting = std::mem::take(&mut self.woken) && lead_us > NEAR_US;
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

#[cfg(test)]
mod tests {
    use super::{Act, FilmSync, lead};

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
                let act = self.sync.frame(self.now, self.held, lead);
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
        assert_eq!(film.frames(59), [Act::Pause]);
        assert_eq!(film.frames(30), [Act::Resume]);
        assert!(film.story.abs_diff(film.player) <= FRAME);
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
}
