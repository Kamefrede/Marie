//! The `film` step's variants: what may set the pace of `SceAvPlayer`'s clock.

/// The columns of `film-STEP-VARIANT.csv`.
///
/// Microseconds since the resume, the packet due and the packet shown, the
/// timestamp of the frame taken last (empty for none), the player's own time, the sound's frames taken from the player and
/// its samples given to a port, the takes, and what was asked of the player.
pub const HEADER: &str =
    "clock_us,count,shown,video_ms,player_ms,audio_frames,audio_samples,takes,act\n";

#[derive(Debug, PartialEq, Eq)]
pub enum Out {
    /// The product's MAIN port.
    Main,
    /// A second BGM port, the sound thrown away as fast as it comes when the system refuses it.
    SecondBgm,
    /// No port, the sound taken at its own pace.
    Unplayed,
}

#[derive(Debug, PartialEq)]
pub struct Variant {
    /// The mixer's BGM port is held and fed.
    pub is_mixer_on: bool,
    pub out: Out,
    pub gain: f32,
    /// The player is paused while its frames lead the clock ([`Hold`]).
    pub holds: bool,
    pub takes_every_vblank: bool,
}

impl Variant {
    /// # Errors
    /// When no variant has this name.
    pub fn parse(name: &str) -> Result<Self, String> {
        let main = Self {
            is_mixer_on: true,
            out: Out::Main,
            gain: 1.0,
            holds: false,
            takes_every_vblank: false,
        };
        Ok(match name {
            "main" => main,
            "mute" => Self { gain: 0.0, ..main },
            "second-bgm" => Self {
                out: Out::SecondBgm,
                ..main
            },
            "only-bgm" => Self {
                is_mixer_on: false,
                out: Out::SecondBgm,
                ..main
            },
            "unplayed" => Self {
                out: Out::Unplayed,
                ..main
            },
            "hold" => Self {
                holds: true,
                ..main
            },
            "every-vblank" => Self {
                takes_every_vblank: true,
                ..main
            },
            _ => return Err(format!("no film variant {name}")),
        })
    }
}

/// Two pictures: the lead that pauses the player.
const FAR_US: u64 = 66_667;
/// One picture: the lead at which it goes on.
const NEAR_US: u64 = 33_333;

/// Pauses the player while the frame it gave last leads the clock.
#[derive(Default)]
pub struct Hold {
    is_paused: bool,
}

impl Hold {
    /// Whether to pause (true) or resume (false) the player whose last frame is for `video_us`, `None` to leave it.
    pub fn frame(&mut self, video_us: u64, clock_us: u64) -> Option<bool> {
        let lead = video_us.saturating_sub(clock_us);
        let pauses = lead > if self.is_paused { NEAR_US } else { FAR_US };
        (std::mem::replace(&mut self.is_paused, pauses) != pauses).then_some(pauses)
    }
}

#[cfg(test)]
mod tests {
    use super::{Hold, Variant};

    #[test]
    fn a_leading_player_waits_until_a_picture_is_left() {
        let mut hold = Hold::default();
        assert_eq!(hold.frame(66_000, 0), None);
        assert_eq!(hold.frame(133_000, 33_000), Some(true));
        assert_eq!(hold.frame(133_000, 66_000), None);
        assert_eq!(hold.frame(133_000, 100_000), Some(false));
        assert_eq!(hold.frame(133_000, 133_000), None);
    }

    #[test]
    fn an_unknown_variant_is_refused() {
        assert!(Variant::parse("main").is_ok());
        assert!(Variant::parse("man").is_err());
    }
}
