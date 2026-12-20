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

/// From the dialog's opening to `showLogo`, in ms.
///
/// The engine's opening transition (`EFFECT_overlap`) runs this long once `title.svg` is loaded, then calls
/// `showLogo` (PC drawlist-1/3/4 runs: `setFocus` to `showLogo` 1,008-1,030 ms).
pub const OPEN_MS: u32 = 1000;

/// When `showLogo` ends, in ms from its start.
pub const LOGO_END_MS: u32 = 6000;

/// From `showLogo`'s end to the scenario's first command, in ms.
///
/// The dialog closes through mask `center2` over a black screen (PC trace movies-gate-2 run-1, seq 3217 to 3247).
/// Showing the title instead follows at once.
pub const LOGO_CLOSE_MS: u32 = 508;

/// The alpha `initItem` gives every picture: 0 would skip loading it.
pub const HIDDEN: f32 = 0.01;

/// Tweener's default transition, `easeOutExpo`, in the caurina form the PC runs: `t` ms of `d` move `b` by `c`. The
/// 1.001 factor is the PC's (each logged logo alpha solves to a whole-ms `t` only with it).
#[must_use]
pub fn ease_out_expo(t: u32, b: f32, c: f32, d: u32) -> f32 {
    if t >= d {
        return b + c;
    }
    #[allow(
        clippy::cast_precision_loss,
        reason = "tween times are under a minute of ms"
    )]
    let progress = 1.0 - (-10.0 * t as f32 / d as f32).exp2();
    (c * 1.001).mul_add(progress, b)
}

/// `brand_logo`'s alpha `ms` into `showLogo`: `initItem`'s [`HIDDEN`] until its tweens, to 1 over 1-2 s and to 0
/// over 4-5 s, both `easeOutExpo`.
#[must_use]
pub fn logo_opacity(ms: u32) -> f32 {
    match ms {
        0..1000 => HIDDEN,
        1000..4000 => ease_out_expo(ms - 1000, HIDDEN, 1.0 - HIDDEN, 1000),
        _ => ease_out_expo(ms - 4000, 1.0, -1.0, 1000).max(0.0),
    }
}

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
    fn the_logo_follows_the_pcs_logged_alphas() {
        // PC drawlist-3 run-2 logo window alphas, at ms since each tween's start (2,633.9 and 5,633.3 ms after `run`).
        let fade_in = [
            (1, 0.0168),
            (8, 0.0635),
            (100, 0.5055),
            (266, 0.8442),
            (839, 0.9982),
        ];
        for (t, alpha) in fade_in {
            assert!((logo_opacity(1000 + t) - alpha).abs() < 5e-4, "in +{t}");
        }
        let fade_out = [(3, 0.9794), (75, 0.5942), (555, 0.0204), (843, 0.0019)];
        for (t, alpha) in fade_out {
            assert!((logo_opacity(4000 + t) - alpha).abs() < 5e-4, "out +{t}");
        }
        assert!((logo_opacity(0) - HIDDEN).abs() < 1e-6);
        assert!((logo_opacity(3000) - 1.0).abs() < 1e-6);
        assert!(logo_opacity(5000).abs() < 1e-6);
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
