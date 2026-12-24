//! Dies irae's title screen as `data4`'s `screen/title/title.nut` runs it (`research/title-flow.md`). The script
//! opens it with `MalieSystem_OpenDialog(441)`. Every opening first runs `showLogo`: the brand logo fades in and out over
//! 6 s. Then a first boot (`g_pro` clear) plays the prologue. Otherwise the title shows its buttons with New Game
//! focused, and a press becomes an [`Action`] for the frame step to carry out.
//!
//! `data4`'s title has six buttons. Story is `data3`'s, with the scenes spliced in from there (scoreboard A6).

/// The `MalieSystem_OpenDialog` id `main@title` opens the title with.
pub const DIALOG: u32 = 441;
/// The label both start buttons run, from its start, with an empty stack.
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

/// `data3`'s `title.nut`'s `buttons` list, in its order: `data4`'s is the same without Story.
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
    /// The SVG id stem: `<id>_btn` is the hit box, `<id>` the art.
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

    /// The button whose `<ui:button>` id `id` is: `<stem>_btn`.
    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        let stem = id.strip_suffix("_btn")?;
        BUTTONS.into_iter().find(|button| button.id() == stem)
    }

    /// `showButtons`: Extra stays disabled until a route is cleared (`g_ex`), Story until a side story is unlocked.
    #[must_use]
    pub const fn enabled(self, unlocked: Unlocked) -> bool {
        match self {
            Self::Extra => unlocked.extra,
            Self::Story => matches!(unlocked.story, Some(true)),
            _ => true,
        }
    }
}

/// A route New Game's dialog can start the story on (`route.svg`'s buttons; research/route-select.md).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    Marie,
    Kasumi,
    Kei,
    Rea,
}

impl Route {
    pub const ALL: [Self; 4] = [Self::Marie, Self::Kasumi, Self::Kei, Self::Rea];

    /// The SVG id stem of its button.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Marie => "marie",
            Self::Kasumi => "kasumi",
            Self::Kei => "kei",
            Self::Rea => "rea",
        }
    }

    /// What the dialog writes in the script's `route` (`0x4f0663`'s table); 0 is New Game's own button.
    #[must_use]
    pub const fn value(self) -> u32 {
        match self {
            Self::Marie => 1,
            Self::Kasumi => 2,
            Self::Kei => 3,
            Self::Rea => 4,
        }
    }

    /// The script's flag its button waits for: the 18+ script's own play-order locks. A route it never locks waits for
    /// `g_ex`, the first ending's flag, so that a first-time reader is offered New Game alone.
    #[must_use]
    pub const fn lock(self) -> &'static str {
        match self {
            Self::Marie | Self::Kasumi | Self::Kei => "g_ex",
            Self::Rea => "g_ma",
        }
    }
}

/// Whose title shows. `data4`'s, until the last route is cleared (`g_ru`); `data3`'s from then on (scoreboard A10).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Edition {
    #[default]
    Fabula,
    Amantes,
}

impl Edition {
    /// When `onComplete` runs, in ms from `showTitle`: hit boxes on, New Game focused. `data3`'s `title.nut` hangs it on
    /// the frame's fade; `data4`'s waits for a second tween of 1 s, 0.2 s after that fade.
    #[must_use]
    pub const fn complete_ms(self) -> u32 {
        match self {
            Self::Fabula => 8200,
            Self::Amantes => SLIDE_MS + SLIDE_LENGTH_MS,
        }
    }
}

/// What the script's flags unlock as the title opens.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Unlocked {
    /// `g_ex`.
    pub extra: bool,
    /// Whether any side story is unlocked; `None` for a script without them, whose title has no Story button.
    pub story: Option<bool>,
    pub edition: Edition,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// `MalieSystem.setFlag("f", f)` then `MalieSystem.playLabel(label)`. `f` 0 runs the prologue, 1 the story.
    PlayLabel { label: &'static str, f: u32 },
    /// End's `openDialog("end")`: the yes/no box, whose Yes ends the game.
    End,
    /// Load's `openDialog("load")`: the Load screen over the title.
    Load,
    /// Config's `openDialog("config")`: the Config screen over the title.
    Config,
    /// Extra's `openDialog("extra")`: the gallery over the title.
    Extra,
    /// Story's `openDialog("story")`: the side stories over the title.
    Story,
}

/// `showLogo`'s end (`showLogo_onComplete`): the prologue plays when `g_pro` is clear; otherwise the title waits for a
/// press with New Game focused (`onComplete`).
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

/// `brand_logo`'s picture in `title.svg`, which `showLogo` fades; `initItem` and `initButton` hold every other picture
/// at [`HIDDEN`] while the logo shows (drawlist-3 run 2 `dl_window`).
pub const LOGO: &str = "./light.png";

/// The dialog's opening: a mask sweep through `mask\center1.png`, over this many ms.
///
/// The sweep is a story `<cg>`'s `EFFECT_overlap`, linear, from the screen the frame before showed to the dialog.
/// `showLogo` follows on the PC step after its last (window-fade-11 run 1: `mask_tick` time 1 s, frames 61-64; `showLogo`'s tweens on frame 65).
pub const OPEN_MASK: &str = "center1";
pub const OPEN_MS: u32 = 1000;

/// When `showLogo` ends, in ms from its start.
pub const LOGO_END_MS: u32 = 6000;

/// The dialog's close into the scenario: a mask sweep through `mask\center2.png`, over this many ms.
///
/// It runs after the logo on a first boot or on a start button, linear, from the dialog's last frame to black. The
/// scenario's first command and input wait for it (window-fade-11 run 1: `mask_tick` time 0.5 s from `play_label`'s
/// frame 241, frames 242-267, `MALIE_LABLE` on frame 268; choice-4 run 1: the same after a New Game click). Showing
/// the title instead follows the logo at once.
pub const CLOSE_MASK: &str = "center2";
pub const CLOSE_MS: u32 = 500;

/// The alpha `initItem` gives every picture: 0 would skip loading it.
pub const HIDDEN: f32 = 0.01;

/// When `brand_logo`'s tweens start, in ms into `showLogo`: to 1, then to 0, each over [`LOGO_FADE_MS`] with
/// Tweener's default `easeOutExpo`. Until the first it holds `initItem`'s [`HIDDEN`].
pub const LOGO_IN_MS: u32 = 1000;
pub const LOGO_OUT_MS: u32 = 4000;
pub const LOGO_FADE_MS: u32 = 1000;

/// `showTitle`'s tweens, in ms from its call (`research/title-flow.md`, "The entrance").
///
/// The title starts centred on
/// the screen at [`TITLE_START_SCALE`] and alpha [`HIDDEN`]; from [`TITLE_IN_MS`] it fades in and shrinks to scale 1
/// over [`TITLE_FADE_MS`] (easeOutExpo); from [`SLIDE_MS`] it slides to its own centre while the frame fades in, both
/// linear over [`SLIDE_LENGTH_MS`]. `onComplete` follows at [`Edition::complete_ms`].
pub const TITLE_IN_MS: u32 = 1000;
pub const TITLE_FADE_MS: u32 = 1000;
pub const TITLE_START_SCALE: f32 = 1.1;
pub const SLIDE_MS: u32 = 2000;
pub const SLIDE_LENGTH_MS: u32 = 5000;
/// The screen's centre, where the title starts, in the page's 1024x576 units. It ends at its own centre in `title.svg`.
pub const TITLE_START_CENTRE: [f32; 2] = [512.0, 288.0];

/// `showButtons(0)`: button `i` of [`BUTTONS`] fades in from `onComplete` + [`BUTTONS_IN_MS`] + `i` x
/// [`BUTTON_STAGGER_MS`] over [`BUTTON_FADE_MS`] (easeOutSine), to 1, or to [`DISABLED`] while disabled.
pub const BUTTONS_IN_MS: u32 = 1000;
pub const BUTTON_STAGGER_MS: u32 = 100;
pub const BUTTON_FADE_MS: u32 = 500;
pub const DISABLED: f32 = 0.5;

/// The title's music, a `bgm/` track.
///
/// `showTitle` tags `<sound type='system' src='title'>`, and `malie.ini`'s `[SYSTEMBGM]` names `TITLE=14`. The PC starts it at `showTitle`'s call at play volume 100 with no fade-in, looping
/// (sound-volume-4 run 1, logo-fix-24 run 1). A first boot never runs `showTitle`, so the prologue opens without it.
pub const MUSIC: &str = "14";
/// A start button's `playLabel` fades the music out over this many seconds, then stops it.
///
/// Measured in sound-volume-4 run 2. Load, Config and Extra only open their dialogs: the music plays on (logo-fix-24 run 1, Load open 79 s).
pub const MUSIC_OUT_S: f32 = 0.3;

/// The button `onComplete` focuses, which Return presses.
pub const FOCUSED: Button = Button::NewGame;

/// A press on an enabled button, as its `<id>_btn.onClick` does.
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
