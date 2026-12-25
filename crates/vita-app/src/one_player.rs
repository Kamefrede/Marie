//! Decides which movie gets the only player `SceAvPlayer` has.

use std::collections::{BTreeMap, BTreeSet};

const TRIES_AGAIN: u8 = 2;

/// The most frames the script waits for a closing player's memory. After them the movie is given up, so the story goes
/// on.
const LONGEST_WAIT: u64 = 90;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Player {
    Free,
    Open,
    Closing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    Open,
    Wait,
    Close,
    GiveUp,
}

struct Waiting {
    key: String,
    since: u64,
    asked: u64,
}

#[derive(Default)]
pub struct OnePlayer {
    refused: BTreeSet<String>,
    waiting: Option<Waiting>,
    empty: BTreeMap<String, u8>,
    pub pictures: BTreeMap<String, (u32, u32)>,
}

impl OnePlayer {
    pub fn refuse(&mut self, key: String) {
        self.refused.insert(key);
    }

    pub fn gave_none(&mut self, key: &str) -> bool {
        let opens = self.empty.entry(key.to_owned()).or_default();
        *opens += 1;
        *opens <= TRIES_AGAIN
    }

    pub fn plays(&mut self, key: &str) {
        self.empty.remove(key);
    }

    pub fn stepped(&mut self, key: &str, is_new: bool, is_due: bool) {
        let (shown, due) = self.pictures.entry(key.to_owned()).or_default();
        *shown += u32::from(is_new);
        *due += u32::from(is_due);
    }

    pub fn ask(&mut self, key: &str, ahead: bool, player: Player, frame: u64) -> Turn {
        if !self.refused.contains(key) {
            return Turn::Open;
        }
        match player {
            Player::Free => {
                self.refused.remove(key);
                self.waiting = None;
                Turn::Open
            }
            _ if ahead => Turn::Wait,
            Player::Open => Turn::Close,
            Player::Closing => {
                let since = self
                    .waiting
                    .as_ref()
                    .filter(|waiting| waiting.key == key && frame <= waiting.asked + 1)
                    .map_or(frame, |waiting| waiting.since);
                self.waiting = Some(Waiting {
                    key: key.to_owned(),
                    since,
                    asked: frame,
                });
                if frame - since < LONGEST_WAIT {
                    return Turn::Wait;
                }
                self.refused.remove(key);
                self.waiting = None;
                Turn::GiveUp
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use texture_memory::FilmPool;

    use super::{LONGEST_WAIT, OnePlayer, Player, Turn};

    const MIB: usize = 1 << 20;
    const CLOSE: u64 = 3;
    const OPEN: u64 = 17;

    struct Film {
        key: String,
        id: u32,
        ready: u64,
    }

    #[derive(Default)]
    struct Fake {
        turns: OnePlayer,
        pool: FilmPool,
        frame: u64,
        films: u32,
        open: Option<Film>,
        closing: Option<(u32, u64)>,
        shown: Option<u32>,
        refusals: usize,
    }

    impl Fake {
        fn player(&self) -> Player {
            if self.open.is_some() {
                Player::Open
            } else if self.closing.is_none() && self.pool.has_room() {
                Player::Free
            } else {
                Player::Closing
            }
        }

        fn step(&mut self) {
            self.frame += 1;
            if let Some((id, _)) = self.closing.take_if(|(_, done)| *done <= self.frame) {
                self.pool.close(id);
                if self.shown != Some(id) {
                    self.pool.forget(id);
                }
            }
        }

        fn close(&mut self) {
            if let Some(film) = self.open.take() {
                self.closing = Some((film.id, self.frame + CLOSE));
            }
        }

        fn ask(&mut self, key: &str, ahead: bool) -> bool {
            if let Some(film) = self.open.as_ref().filter(|film| film.key == key) {
                if film.ready > self.frame {
                    return false;
                }
                let id = film.id;
                if !ahead
                    && self.shown != Some(id)
                    && let Some(last) = self.shown.replace(id)
                {
                    self.pool.forget(last);
                }
                return true;
            }
            match self.turns.ask(key, ahead, self.player(), self.frame) {
                Turn::Open if self.player() == Player::Free => self.start(key),
                Turn::Open => self.turns.refuse(key.to_owned()),
                Turn::Close => self.close(),
                Turn::Wait => {}
                Turn::GiveUp => panic!("{key} given up"),
            }
            false
        }

        fn start(&mut self, key: &str) {
            self.films += 1;
            let blocks = [3_648_000, MIB, 15 * MIB].map(|size| self.pool.take(self.films, size));
            self.refusals += blocks.iter().filter(|block| block.is_none()).count();
            if let Some(frames) = blocks[0] {
                self.pool.show(frames);
            }
            self.open = Some(Film {
                key: key.to_owned(),
                id: self.films,
                ready: self.frame + OPEN,
            });
        }

        fn wait_for(&mut self, key: &str) -> u64 {
            let asked = self.frame;
            while !self.ask(key, false) {
                self.step();
            }
            self.frame - asked
        }
    }

    #[test]
    fn a_film_that_runs_ahead_shows_fewer_pictures_than_came_due() {
        let mut one = OnePlayer::default();
        for frame in 0..30 {
            one.stepped("picture:a", frame % 5 == 0, true);
        }
        one.stepped("picture:b", true, true);
        assert_eq!(one.pictures["picture:a"], (6, 30));
        assert_eq!(one.pictures["picture:b"], (1, 1));
    }

    #[test]
    fn films_right_after_each_other_each_find_a_whole_films_memory() {
        let mut fake = Fake::default();
        assert_eq!(fake.wait_for("mv_44"), OPEN);
        for key in ["mv_206", "mv_21", "title11_ke", "mv_02", "mv_06", "mv_201"] {
            let waited = fake.wait_for(key);
            assert!(waited <= CLOSE + OPEN + 2, "{key} waited {waited} frames");
        }
        assert_eq!(fake.refusals, 0);
    }

    #[test]
    fn a_film_the_script_leaves_as_it_opens_gives_its_memory_to_the_next() {
        let mut fake = Fake::default();
        fake.wait_for("mv_44");
        for _ in 0..8 {
            fake.ask("mv_206", false);
            fake.step();
        }
        assert!(fake.open.as_ref().is_some_and(|film| film.key == "mv_206"));
        fake.wait_for("mv_21");
        assert_eq!(fake.refusals, 0);
    }

    #[test]
    fn a_lookahead_leaves_the_film_that_plays() {
        let mut fake = Fake::default();
        fake.wait_for("mv_51");
        for _ in 0..200 {
            assert!(!fake.ask("mv_52", true));
            fake.step();
        }
        assert!(fake.ask("mv_51", false), "the first still plays");
        fake.wait_for("mv_52");
    }

    #[test]
    fn a_film_whose_memory_never_comes_is_given_up() {
        let mut player = OnePlayer::default();
        player.refuse("mv_52".to_owned());
        for frame in 7..7 + LONGEST_WAIT {
            assert_eq!(
                player.ask("mv_52", false, Player::Closing, frame),
                Turn::Wait
            );
        }
        let last = 7 + LONGEST_WAIT;
        assert_eq!(
            player.ask("mv_52", false, Player::Closing, last + 9),
            Turn::Wait,
            "the script came back to it"
        );
        for frame in last + 10..last + 9 + LONGEST_WAIT {
            player.ask("mv_52", false, Player::Closing, frame);
        }
        let last = last + 9 + LONGEST_WAIT;
        assert_eq!(
            player.ask("mv_52", false, Player::Closing, last),
            Turn::GiveUp
        );
    }

    #[test]
    fn a_movie_with_no_first_frame_is_opened_twice_more() {
        let mut player = OnePlayer::default();
        assert!(player.gave_none("mv_40"));
        assert!(player.gave_none("mv_40"));
        assert!(!player.gave_none("mv_40"), "a line in the log");
        assert!(player.gave_none("mv_38"), "each its own");
        player.plays("mv_38");
        assert!(player.gave_none("mv_38"));
        assert!(player.gave_none("mv_38"));
    }
}
