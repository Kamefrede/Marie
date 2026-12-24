//! Which movie gets the one player `SceAvPlayer` has. A movie the worker found it taken for is asked for again: by a
//! lookahead once it is free, by the script at once, which closes the movie before it first.

use std::collections::BTreeSet;

/// What to do with a request for a picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    Open,
    /// The player plays another movie, which the script has not left.
    Wait,
    /// The script moved on to this movie: the PC's skip ends the first one's wait and its next tag opens the second.
    CloseFirst,
}

#[derive(Default)]
pub struct OnePlayer {
    refused: BTreeSet<String>,
}

impl OnePlayer {
    /// The worker found the player taken as it came to open `key`.
    pub fn refuse(&mut self, key: String) {
        self.refused.insert(key);
    }

    /// What to do with a request for `key`, from a lookahead (`ahead`) or the script, while the player is `taken`.
    pub fn ask(&mut self, key: &str, ahead: bool, taken: bool) -> Turn {
        if !self.refused.contains(key) {
            return Turn::Open;
        }
        if taken && ahead {
            return Turn::Wait;
        }
        self.refused.remove(key);
        if taken { Turn::CloseFirst } else { Turn::Open }
    }
}

#[cfg(test)]
mod tests {
    use super::{OnePlayer, Turn};

    /// A player that holds one movie, and a loader asking it as `Loader::poll` and the worker do.
    #[derive(Default)]
    struct Fake {
        turns: OnePlayer,
        playing: Option<String>,
    }

    impl Fake {
        /// Whether `key` plays after this request.
        fn ask(&mut self, key: &str, ahead: bool) -> bool {
            if self.playing.as_deref() == Some(key) {
                return true;
            }
            match self.turns.ask(key, ahead, self.playing.is_some()) {
                Turn::Wait => return false,
                Turn::CloseFirst => self.playing = None,
                Turn::Open => {}
            }
            if self.playing.is_some() {
                self.turns.refuse(key.to_owned());
                return false;
            }
            self.playing = Some(key.to_owned());
            true
        }
    }

    #[test]
    fn a_movie_right_after_another_plays_once_the_script_reaches_it() {
        let mut player = Fake::default();
        assert!(player.ask("mv_51", true));
        assert!(!player.ask("mv_52", true), "the lookahead leaves the first");
        assert!(!player.ask("mv_52", true));
        assert!(player.ask("mv_51", false), "the first still plays");
        assert!(player.ask("mv_52", false));
    }

    #[test]
    fn a_movie_never_looked_ahead_for_plays_on_the_ask_after_its_refusal() {
        let mut player = Fake::default();
        assert!(player.ask("mv_51", false));
        assert!(!player.ask("mv_52", false));
        assert!(player.ask("mv_52", false));
    }
}
