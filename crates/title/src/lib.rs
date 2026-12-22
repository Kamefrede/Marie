//! Dies irae's title screen as `data4`'s `screen/title/title.nut` runs it (`research/title-flow.md`). The script
//! opens it with `MalieSystem_OpenDialog(441)`. Every opening first runs `showLogo`: the brand logo fades in and out over
//! 6 s. Then a first boot (`g_pro` clear) plays the prologue. Otherwise the title shows six buttons with New Game
//! focused, and a press becomes an [`Action`] for the frame step to carry out.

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
}

/// A button's hit box: `title.svg`'s `<id>_btn` rectangle, in the 1280x720 space `title.nut` lays out in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    #[must_use]
    pub fn contains(self, x: f32, y: f32) -> bool {
        (self.x..self.x + self.width).contains(&x) && (self.y..self.y + self.height).contains(&y)
    }
}

/// `title.nut`'s `buttons` list, in its order.
pub const BUTTONS: [Button; 6] = [
    Button::Prologue,
    Button::NewGame,
    Button::Load,
    Button::Config,
    Button::Extra,
    Button::End,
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
        }
    }

    #[must_use]
    pub const fn rect(self) -> Rect {
        let y = match self {
            Self::Prologue => 360.0,
            Self::NewGame => 410.0,
            Self::Load => 460.0,
            Self::Config => 510.0,
            Self::Extra => 560.0,
            Self::End => 610.0,
        };
        Rect {
            x: 527.0,
            y,
            width: 226.0,
            height: 41.0,
        }
    }

    /// `showButtons`: Extra stays disabled until a route is cleared (`g_ex`).
    #[must_use]
    pub const fn enabled(self, g_ex: bool) -> bool {
        !matches!(self, Self::Extra) || g_ex
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// `MalieSystem.setFlag("f", f)` then `MalieSystem.playLabel(label)`. `f` 0 runs the prologue, 1 the story.
    PlayLabel { label: &'static str, f: u32 },
    /// A button whose dialog Marie lacks so far: Load, Config, Extra and End open their own dialogs.
    NotYet(Button),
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

/// What the dialog draws while the logo shows, bottom first in the PC's draw order (drawlist-3 run 2 `dl_window`).
///
/// Each `title.svg` picture is a DZI name in `screen/title` with its place in the 1280x720 art. [`LOGO`] is
/// `brand_logo`, `title.svg`'s `light` image; `initItem` and `initButton` hold every other picture at [`HIDDEN`].
pub const LOGO_PHASE: [(&str, Rect); 9] = [
    ("frame", rect(0.0, 0.0, 1280.0, 720.0)),
    (LOGO, rect(564.0, 328.0, 152.0, 64.0)),
    ("title", rect(264.0, 12.0, 756.0, 340.0)),
    ("prologue_n", rect(524.0, 360.0, 232.0, 44.0)),
    ("newgame_n", rect(524.0, 408.0, 232.0, 44.0)),
    ("load_n", rect(524.0, 460.0, 232.0, 44.0)),
    ("config_n", rect(524.0, 508.0, 232.0, 44.0)),
    ("extra_n", rect(524.0, 560.0, 232.0, 44.0)),
    ("end_n", rect(524.0, 608.0, 232.0, 44.0)),
];

/// `brand_logo`'s picture in [`LOGO_PHASE`].
pub const LOGO: &str = "light";

const fn rect(x: f32, y: f32, width: f32, height: f32) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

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
/// linear over [`SLIDE_LENGTH_MS`]. `onComplete` runs at [`COMPLETE_MS`]: hit boxes on, New Game focused.
pub const TITLE_IN_MS: u32 = 1000;
pub const TITLE_FADE_MS: u32 = 1000;
pub const TITLE_START_SCALE: f32 = 1.1;
pub const SLIDE_MS: u32 = 2000;
pub const SLIDE_LENGTH_MS: u32 = 5000;
pub const COMPLETE_MS: u32 = 8200;
/// The screen's centre, where the title starts, and the title's own centre in `title.svg`, where it ends, in the
/// 1280x720 space.
pub const TITLE_START_CENTRE: [f32; 2] = [640.0, 360.0];
pub const TITLE_CENTRE: [f32; 2] = [642.0, 182.0];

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
        Button::Load | Button::Config | Button::Extra | Button::End => Action::NotYet(button),
    }
}

/// The enabled button under a point in the 1280x720 title space, if any.
#[must_use]
pub fn hit(x: f32, y: f32, g_ex: bool) -> Option<Button> {
    BUTTONS
        .into_iter()
        .find(|button| button.enabled(g_ex) && button.rect().contains(x, y))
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

    #[test]
    fn new_game_at_its_logged_centre_starts_the_story() {
        // The reference logs each button's centre from `showButtons`: New Game at 640, 430.5.
        let button = hit(640.0, 430.5, false);
        assert_eq!(button, Some(Button::NewGame));
        assert_eq!(
            press(FOCUSED),
            Action::PlayLabel {
                label: SCENARIO,
                f: 1
            }
        );
    }

    #[test]
    fn extra_needs_a_cleared_route() {
        let centre = Button::Extra.rect();
        let (x, y) = (centre.x + 113.0, centre.y + 20.5);
        assert_eq!(hit(x, y, false), None);
        assert_eq!(hit(x, y, true), Some(Button::Extra));
        assert_eq!(press(Button::Extra), Action::NotYet(Button::Extra));
    }
}
