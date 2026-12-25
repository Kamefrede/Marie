//! The title screen, as `data4`'s `screen/title/title.nut` runs it. Every opening first plays `showLogo`. A first boot
//! (`g_pro` clear) then plays the prologue, and any other shows the buttons.

pub const DIALOG: u32 = 441;
pub const SCENARIO: &str = "maliescenario";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Prologue,
    NewGame,
    Load,
    Config,
    Extra,
    End,
    Story,
}

pub const BUTTONS: [Button; 7] = [
    Button::Prologue,
    Button::NewGame,
    Button::Load,
    Button::Config,
    Button::Extra,
    Button::End,
    Button::Story,
];

impl Button {
    /// The SVG id stem: `<id>_btn` is the hit box and `<id>` the art.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Prologue => "prologue",
            Self::NewGame => "newgame",
            Self::Load => "load",
            Self::Config => "config",
            Self::Extra => "extra",
            Self::End => "end",
            Self::Story => "story",
        }
    }

    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        let stem = id.strip_suffix("_btn")?;
        BUTTONS.into_iter().find(|button| button.id() == stem)
    }

    #[must_use]
    pub const fn enabled(self, unlocked: Unlocked) -> bool {
        match self {
            Self::Extra => unlocked.extra,
            Self::Story => matches!(unlocked.story, Some(true)),
            _ => true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    Marie,
    Kasumi,
    Kei,
    Rea,
}

impl Route {
    pub const ALL: [Self; 4] = [Self::Marie, Self::Kasumi, Self::Kei, Self::Rea];

    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Marie => "marie",
            Self::Kasumi => "kasumi",
            Self::Kei => "kei",
            Self::Rea => "rea",
        }
    }

    /// What the dialog writes in the script's `route`. 0 is New Game's own button.
    #[must_use]
    pub const fn value(self) -> u32 {
        match self {
            Self::Marie => 1,
            Self::Kasumi => 2,
            Self::Kei => 3,
            Self::Rea => 4,
        }
    }

    /// The script's flag the button waits for. A route the script never locks waits for the first ending's flag, so a
    /// new reader is offered New Game alone.
    #[must_use]
    pub const fn lock(self) -> &'static str {
        match self {
            Self::Marie | Self::Kasumi | Self::Kei => "g_ex",
            Self::Rea => "g_ma",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Edition {
    #[default]
    Fabula,
    Amantes,
}

impl Edition {
    /// When `onComplete` runs, in ms from `showTitle`: the hit boxes turn on, New Game focused.
    #[must_use]
    pub const fn complete_ms(self) -> u32 {
        match self {
            Self::Fabula => 8200,
            Self::Amantes => SLIDE_MS + SLIDE_LENGTH_MS,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Unlocked {
    pub extra: bool,
    pub story: Option<bool>,
    pub edition: Edition,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// `f` 0 runs the prologue, 1 the story.
    PlayLabel {
        label: &'static str,
        f: u32,
    },
    End,
    Load,
    Config,
    Extra,
    Story,
}

#[must_use]
pub const fn open(g_pro: bool) -> Option<Action> {
    if g_pro {
        None
    } else {
        Some(Action::PlayLabel {
            label: SCENARIO,
            f: 0,
        })
    }
}

pub const LOGO: &str = "./light.png";

pub const OPEN_MASK: &str = "center1";
pub const OPEN_MS: u32 = 1000;

pub const LOGO_END_MS: u32 = 6000;

/// The dialog closes into the scenario with a linear mask sweep to black. The scenario's first command and input wait
/// for it.
pub const CLOSE_MASK: &str = "center2";
pub const CLOSE_MS: u32 = 500;

/// The alpha the script gives every picture, since 0 would skip loading it.
pub const HIDDEN: f32 = 0.01;

pub const LOGO_IN_MS: u32 = 1000;
pub const LOGO_OUT_MS: u32 = 4000;
pub const LOGO_FADE_MS: u32 = 1000;

pub const TITLE_IN_MS: u32 = 1000;
pub const TITLE_FADE_MS: u32 = 1000;
pub const TITLE_START_SCALE: f32 = 1.1;
pub const SLIDE_MS: u32 = 2000;
pub const SLIDE_LENGTH_MS: u32 = 5000;
/// In the page's 1024x576 units.
pub const TITLE_START_CENTRE: [f32; 2] = [512.0, 288.0];

pub const BUTTONS_IN_MS: u32 = 1000;
pub const BUTTON_STAGGER_MS: u32 = 100;
pub const BUTTON_FADE_MS: u32 = 500;
pub const DISABLED: f32 = 0.5;

/// A `bgm/` track, `malie.ini`'s `TITLE`. It starts at `showTitle`, so a first boot's prologue opens without it.
pub const MUSIC: &str = "14";
pub const MUSIC_OUT_S: f32 = 0.3;

pub const FOCUSED: Button = Button::NewGame;

#[must_use]
pub const fn press(button: Button) -> Action {
    match button {
        Button::Prologue => Action::PlayLabel {
            label: SCENARIO,
            f: 0,
        },
        Button::NewGame => Action::PlayLabel {
            label: SCENARIO,
            f: 1,
        },
        Button::End => Action::End,
        Button::Load => Action::Load,
        Button::Config => Action::Config,
        Button::Extra => Action::Extra,
        Button::Story => Action::Story,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_boot_plays_the_prologue_and_a_later_boot_waits() {
        assert_eq!(
            open(false),
            Some(Action::PlayLabel {
                label: SCENARIO,
                f: 0
            })
        );
        assert_eq!(open(true), None);
    }
}
