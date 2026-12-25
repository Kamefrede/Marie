//! The `film` step's variants: what may set the pace of `SceAvPlayer`'s clock.

pub const HEADER: &str =
    "clock_us,count,shown,video_ms,player_ms,audio_frames,audio_samples,takes,act\n";

#[derive(Debug, PartialEq, Eq)]
pub enum Out {
    Main,
    SecondBgm,
    Unplayed,
}

#[derive(Debug, PartialEq)]
pub struct Variant {
    pub is_mixer_on: bool,
    pub out: Out,
    pub gain: f32,
    pub holds: bool,
    pub takes_every_vblank: bool,
}

impl Variant {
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

const FAR_US: u64 = 66_667;
const NEAR_US: u64 = 33_333;

#[derive(Default)]
pub struct Hold {
    is_paused: bool,
}

impl Hold {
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
