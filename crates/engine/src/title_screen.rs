//! The title dialog drawn from `data4`'s `screen/title/title.svg`: its pictures with each button in its state, placed
//! in the display by architecture §2.5's logical space.

use format::screen;
use gfx::Blend;
use scene::{Ease, Layer, Micros, Tween};
use title::{BUTTONS, Button};

use crate::Pictures;

const SVG: &str = "screen/title/title.svg";
const DIR: &str = "screen/title";
/// The title lays out in 1024x576 units (its 1280x720 art under the root's `scale(0.8)`), drawn at 960x540 below a
/// 2 px bar (architecture §2.5, an assumption until the reference's title frame is captured).
const SCALE: f32 = 960.0 / 1024.0;
const TOP: f32 = 2.0;
/// The root group's `scale(0.8)` over the 1280x720 art.
const ART_SCALE: f32 = 0.8;
/// [`crate::frame_time`]'s rate.
const FPS: f32 = 30.0;

/// The PC's steps per second on a 60 Hz display: `malie_fabula.exe` presents with interval one (`0x517160`), so each
/// step's `Present` waits for a vblank, and the next step's clock is the time after it (`0x517be0`). Nothing else
/// paces a step (logo-fix-13).
const PC_STEPS_PER_S: u64 = 60;

/// The time of the PC step `steps` after one at `origin`.
#[must_use]
pub const fn pc_step(origin: Micros, steps: u64) -> Micros {
    origin + steps * 1_000_000 / PC_STEPS_PER_S
}

/// The steps from a phase's start to its end: the first PC step at or after its `ms`.
#[must_use]
pub const fn pc_steps(ms: u32) -> u64 {
    (ms as u64 * PC_STEPS_PER_S).div_ceil(1000)
}

/// The title dialog from its opening through `showLogo`: `title.nut` shows the logo each time the dialog opens, on a
/// black screen.
pub struct Logo {
    /// When the dialog opened, on the PC step that runs `setFocus`.
    start: Micros,
    /// `showLogo` runs one PC step after the opening sweep's last.
    show_step: u64,
    /// The PC step where `showLogo` ends: the title shows, or the dialog closes into the scenario on the next step.
    end_step: u64,
    /// When `showLogo` ends.
    pub end: Micros,
    /// Whether the opening has been reported, as the PC logs `setFocus` on the dialog's first frame.
    opened: bool,
    /// Whether `showLogo` has started.
    called: bool,
    /// Whether the scenario follows (`g_pro` clear) rather than the title.
    pub scenario: bool,
    /// What failed to load, reported once each.
    reported: Vec<String>,
    /// The layers last drawn, so their textures stay resident.
    pub layers: Vec<Layer>,
}

impl Logo {
    #[must_use]
    pub const fn new(start: Micros, scenario: bool) -> Self {
        let show_step = pc_steps(title::OPEN_MS) + 1;
        let end_step = show_step + pc_steps(title::LOGO_END_MS);
        Self {
            start,
            show_step,
            end_step,
            end: pc_step(start, end_step),
            scenario,
            opened: false,
            called: false,
            reported: Vec::new(),
            layers: Vec::new(),
        }
    }

    /// Whether the dialog opens now: true once, on its first frame.
    pub const fn opens(&mut self) -> bool {
        !std::mem::replace(&mut self.opened, true)
    }

    /// When the close into the scenario starts: the PC step after the logo's end.
    #[must_use]
    pub const fn close(&self) -> Micros {
        pc_step(self.start, self.end_step + 1)
    }

    /// When `showLogo` starts, its PC step, once: on the first frame at or after that step.
    pub const fn calls_show_logo(&mut self, time: Micros) -> Option<Micros> {
        let step = pc_step(self.start, self.show_step);
        let due = time >= step;
        let starts = due && !self.called;
        self.called |= due;
        if starts { Some(step) } else { None }
    }

    /// [`title::LOGO_PHASE`]'s pictures at `time`, bottom first, each once resident. A failed load joins `missing`
    /// once.
    pub fn draw(
        &mut self,
        frame: u64,
        time: Micros,
        pictures: &mut impl Pictures,
        missing: &mut Vec<(u64, String)>,
    ) -> &[Layer] {
        let logo = logo_tween(pc_step(self.start, self.show_step), time);
        self.layers.clear();
        for (name, rect) in title::LOGO_PHASE {
            let opacity = if name == title::LOGO {
                logo
            } else {
                Tween::constant(title::HIDDEN)
            };
            let path = format!("{DIR}/{name}.dzi");
            let picture = match pictures.screen_picture(&path) {
                Ok(Some(picture)) => picture,
                Ok(None) => continue,
                Err(error) => {
                    if !self.reported.contains(&error) {
                        missing.push((frame, format!("title logo: {error}")));
                        self.reported.push(error);
                    }
                    continue;
                }
            };
            let to_display = ART_SCALE * SCALE;
            self.layers.push(Layer {
                scale: picture.scale.map(|scale| rect.width * to_display * scale),
                offset: [rect.x * to_display, rect.y.mul_add(to_display, TOP)],
                opacity,
                blend: Blend::Alpha,
                content: picture.content,
            });
        }
        &self.layers
    }
}

fn ms(ms: u32) -> Micros {
    Micros::from(ms) * 1000
}

/// `brand_logo`'s alpha as a tween of the time, so a draw between frames still gets its own alpha: the fade-in until
/// it has ended, then the fade-out, which holds the fade-in's end until it starts.
fn logo_tween(show_logo: Micros, time: Micros) -> Tween {
    let fade_in = Tween {
        start: show_logo + ms(title::LOGO_IN_MS),
        duration: ms(title::LOGO_FADE_MS),
        from: title::HIDDEN,
        to: 1.0,
        ease: Ease::OutExpo,
    };
    if time < fade_in.start + fade_in.duration {
        return fade_in;
    }
    Tween {
        start: show_logo + ms(title::LOGO_OUT_MS),
        from: 1.0,
        to: 0.0,
        ..fade_in
    }
}

/// The title dialog's opening or closing mask sweep.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sweep {
    /// Starts once its mask has loaded, at `at` or, without one, on the frame that finds it due.
    Due {
        mask: &'static str,
        ms: u32,
        at: Option<Micros>,
    },
    /// The script and input wait until `end`: the PC step after the one that draws the sweep's end.
    Running { end: Micros },
}

impl Sweep {
    pub const OPEN: Self = Self::Due {
        mask: title::OPEN_MASK,
        ms: title::OPEN_MS,
        at: None,
    };
    pub const CLOSE: Self = Self::Due {
        mask: title::CLOSE_MASK,
        ms: title::CLOSE_MS,
        at: None,
    };

    /// The close after the logo, which starts on the PC step after the logo's end.
    #[must_use]
    pub const fn close_at(at: Micros) -> Self {
        Self::Due {
            mask: title::CLOSE_MASK,
            ms: title::CLOSE_MS,
            at: Some(at),
        }
    }
}

pub struct TitleScreen {
    /// `title.svg`, parsed once: in `Vita3K` a parse took 544 us against 89 us for a frame's resolve.
    screen: Option<screen::Screen>,
    /// The button the pad and Return act on.
    pub focus: Button,
    /// The button under the pointer.
    pub over: Option<Button>,
    /// The frame each button of [`BUTTONS`] entered its state on; its animates run from there.
    entered: [u64; BUTTONS.len()],
    /// What failed to load, reported once each.
    reported: Vec<String>,
    /// The layers last drawn, so their textures stay resident.
    pub layers: Vec<Layer>,
    /// The script's `g_ex` as the title opened: Extra is enabled once a route is cleared.
    g_ex: bool,
}

impl TitleScreen {
    /// The title as `onComplete` leaves it: New Game focused.
    #[must_use]
    pub const fn new(frame: u64, g_ex: bool) -> Self {
        Self {
            g_ex,
            screen: None,
            focus: title::FOCUSED,
            over: None,
            entered: [frame; BUTTONS.len()],
            reported: Vec::new(),
            layers: Vec::new(),
        }
    }

    /// The layers frame `frame` shows, top last. Pictures still loading are left out; failures join `missing` once.
    pub fn draw(
        &mut self,
        frame: u64,
        pictures: &mut impl Pictures,
        missing: &mut Vec<(u64, String)>,
    ) -> &[Layer] {
        self.layers.clear();
        let mut report = |reported: &mut Vec<String>, error: String| {
            if !reported.contains(&error) {
                missing.push((frame, format!("title screen: {error}")));
                reported.push(error);
            }
        };
        if self.screen.is_none() {
            match pictures.screen(SVG) {
                Ok(Some(text)) => match screen::parse(&text) {
                    Ok(parsed) => self.screen = Some(parsed),
                    Err(error) => report(&mut self.reported, format!("{SVG}: {error}")),
                },
                Ok(None) => {}
                Err(error) => report(&mut self.reported, error),
            }
        }
        let Some(parsed) = &self.screen else {
            return &self.layers;
        };
        let state = |id: &str| {
            let Some(index) = id
                .strip_suffix("_btn")
                .and_then(|stem| BUTTONS.iter().position(|button| button.id() == stem))
            else {
                return ("off", 0.0);
            };
            let button = BUTTONS[index];
            let name = match (self.focus == button, self.over == Some(button)) {
                (false, false) => "off",
                (true, false) => "off_focus",
                (false, true) => "off_over",
                (true, true) => "off_focusover",
            };
            let frames = frame.saturating_sub(self.entered[index]);
            (name, to_f32(frames) / FPS)
        };
        for placed in scene::screen::resolve(parsed, state) {
            let scene::screen::Paint::Picture(href) = placed.paint else {
                continue;
            };
            let name = href.trim_start_matches("./").trim_end_matches(".png");
            let path = format!("{DIR}/{name}.dzi");
            let picture = match pictures.screen_picture(&path) {
                Ok(Some(picture)) => picture,
                Ok(None) => continue,
                Err(error) => {
                    report(&mut self.reported, error);
                    continue;
                }
            };
            let [left, top, right, _] = placed.rect;
            self.layers.push(Layer {
                scale: picture.scale.map(|scale| (right - left) * SCALE * scale),
                offset: [left * SCALE, top.mul_add(SCALE, TOP)],
                opacity: Tween::constant(placed.opacity),
                blend: if placed.add {
                    Blend::Screen
                } else {
                    Blend::Alpha
                },
                content: picture.content,
            });
        }
        &self.layers
    }

    /// The enabled button at display point `x`, `y`, mapped back to the 1280x720 space `title.nut` lays out in.
    #[must_use]
    pub fn at(&self, x: f32, y: f32) -> Option<Button> {
        let to_title = |value: f32| value / SCALE / ART_SCALE;
        title::hit(to_title(x), to_title(y - TOP), self.g_ex)
    }

    /// The enabled button one place from the focus in `title.nut`'s order, held at either end (**assumed**:
    /// whether the PC's dialog focus wraps is not traced).
    #[must_use]
    pub fn step_focus(&self, forward: bool) -> Button {
        let enabled: Vec<Button> = BUTTONS
            .into_iter()
            .filter(|button| button.enabled(self.g_ex))
            .collect();
        let at = enabled
            .iter()
            .position(|button| *button == self.focus)
            .unwrap_or(0);
        let next = if forward {
            (at + 1).min(enabled.len() - 1)
        } else {
            at.saturating_sub(1)
        };
        enabled[next]
    }

    /// Moves the focus or the pointer's button; a button whose state changes restarts its animates at `frame`.
    pub fn set(&mut self, frame: u64, focus: Button, over: Option<Button>) {
        for (index, button) in BUTTONS.into_iter().enumerate() {
            let was = (self.focus == button, self.over == Some(button));
            let now = (focus == button, over == Some(button));
            if was != now {
                self.entered[index] = frame;
            }
        }
        self.focus = focus;
        self.over = over;
    }
}

#[allow(clippy::cast_precision_loss, reason = "values stay below 2^24")]
const fn to_f32(value: u64) -> f32 {
    value as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_logo_follows_the_pcs_logged_alphas_between_whole_ms() {
        // PC drawlist-3 run-2 logo window alphas, at ms since each tween's start (2,633.9 and 5,633.3 ms after `run`).
        let show_logo = 7_000_000;
        let alpha = |us: Micros| logo_tween(show_logo, show_logo + us).at(show_logo + us);
        let fade_in = [
            (1, 0.0168),
            (8, 0.0635),
            (100, 0.5055),
            (266, 0.8442),
            (839, 0.9982),
        ];
        for (t, logged) in fade_in {
            assert!((alpha(ms(1000 + t)) - logged).abs() < 5e-4, "in +{t}");
        }
        let fade_out = [(3, 0.9794), (75, 0.5942), (555, 0.0204), (843, 0.0019)];
        for (t, logged) in fade_out {
            assert!((alpha(ms(4000 + t)) - logged).abs() < 5e-4, "out +{t}");
        }
        assert!((alpha(0) - title::HIDDEN).abs() < 1e-6);
        assert!((alpha(ms(3000)) - 1.0).abs() < 1e-6);
        assert!(alpha(ms(5000)).abs() < 1e-6);
        // A frame drawn a third of a ms on gets its own alpha, not its whole ms's.
        assert!(alpha(ms(1100) + 333) > alpha(ms(1100)));
    }
}
