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
    pub const fn new(start: Micros, scenario: bool, logo: bool) -> Self {
        let show_step = pc_steps(title::OPEN_MS) + 1;
        let end_step = if logo {
            show_step + pc_steps(title::LOGO_END_MS)
        } else {
            show_step
        };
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

    /// Whether `showLogo` runs: a return from a scenario opens the dialog straight into `showTitle`.
    #[must_use]
    pub const fn shows_logo(&self) -> bool {
        self.end_step > self.show_step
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
        let starts = due && !self.called && self.shows_logo();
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
            let opacity = if name == title::LOGO && self.shows_logo() {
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
                turn: 0.0,
                offset: [rect.x * to_display, rect.y.mul_add(to_display, TOP)],
                opacity,
                blend: Blend::Alpha,
                content: picture.content,
                filter: None,
            });
        }
        &self.layers
    }
}

const fn ms(ms: u32) -> Micros {
    ms as Micros * 1000
}

/// `brand_logo`'s alpha as a tween of the time, so a draw between frames still gets its own alpha: the fade-in until
/// it has ended, then the fade-out, which holds the fade-in's end until it starts.
const fn logo_tween(show_logo: Micros, time: Micros) -> Tween {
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
    /// When `showTitle` ran: the entrance's times count from this PC step.
    start: Micros,
    /// The button the pad and Return act on, from `onComplete`.
    pub focus: Button,
    /// The button under the pointer.
    pub over: Option<Button>,
    /// When each button of [`BUTTONS`] entered its state; its animates run from there.
    entered: [Micros; BUTTONS.len()],
    /// The pictures the last frame asked for and got, by path, each as its picture's layer.
    resident: Vec<(String, Layer)>,
    /// What failed to load, reported once each.
    reported: Vec<String>,
    /// The layers last drawn, so their textures stay resident.
    pub layers: Vec<Layer>,
    /// The script's `g_ex` as the title opened: Extra is enabled once a route is cleared.
    g_ex: bool,
    /// `brand_logo`'s alpha: 0 after `showLogo`, `initItem`'s [`title::HIDDEN`] on a return from a scenario.
    brand_logo: f32,
    /// Whether `onComplete`'s first focus has played its sound.
    first_focus: bool,
}

impl TitleScreen {
    /// The title as `showTitle` starts it at `start`, after `showLogo` when `logo`: New Game takes the focus at
    /// `onComplete`.
    #[must_use]
    pub const fn new(start: Micros, g_ex: bool, logo: bool) -> Self {
        Self {
            g_ex,
            brand_logo: if logo { 0.0 } else { title::HIDDEN },
            screen: None,
            start,
            focus: title::FOCUSED,
            over: None,
            entered: [start + ms(title::COMPLETE_MS); BUTTONS.len()],
            resident: Vec::new(),
            reported: Vec::new(),
            layers: Vec::new(),
            first_focus: false,
        }
    }

    /// True once, at the first `time` the title is [`ready`](Self::ready): New Game takes the focus then.
    pub const fn take_first_focus(&mut self, time: Micros) -> bool {
        let first = !self.first_focus && self.ready(time);
        self.first_focus |= first;
        first
    }

    /// Whether `onComplete` has run by `time`: hit boxes and the focus are live, and input is taken.
    #[must_use]
    pub const fn ready(&self, time: Micros) -> bool {
        time >= self.start + ms(title::COMPLETE_MS)
    }

    /// Loads what `time` shows and keeps its layers. Pictures still loading are left out; failures join `missing`
    /// once.
    pub fn draw(
        &mut self,
        frame: u64,
        time: Micros,
        pictures: &mut impl Pictures,
        missing: &mut Vec<(u64, String)>,
    ) -> &[Layer] {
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
        let paths: Vec<String> = self
            .screen
            .iter()
            .flat_map(|parsed| scene::screen::resolve(parsed, |id| (self.state(id, time).0, 0.0)))
            .filter_map(|placed| match placed.paint {
                scene::screen::Paint::Picture(href) => Some(path(href)),
                scene::screen::Paint::Fill(_) => None,
            })
            .collect();
        // Asked for every frame: an unasked picture may be freed, so no layer outlives the frame that asked for it.
        self.resident.clear();
        for path in paths {
            if self.resident.iter().any(|(loaded, _)| *loaded == path) {
                continue;
            }
            match pictures.screen_picture(&path) {
                Ok(Some(picture)) => self.resident.push((path, picture)),
                Ok(None) => {}
                Err(error) => report(&mut self.reported, error),
            }
        }
        self.layers = self.layers_at(time);
        &self.layers
    }

    /// The layers the title shows at `time`, top last, from the pictures already loaded: `showTitle`'s tweens, the
    /// buttons' fade-ins and each button state's animates, all at `time` itself.
    #[must_use]
    pub fn layers_at(&self, time: Micros) -> Vec<Layer> {
        let Some(parsed) = &self.screen else {
            return Vec::new();
        };
        let tween = |from_ms: u32, length_ms: u32, from: f32, to: f32, ease: Ease| {
            Tween {
                start: self.start + ms(from_ms),
                duration: ms(length_ms),
                from,
                to,
                ease,
            }
            .at(time)
        };
        let title_alpha = tween(
            title::TITLE_IN_MS,
            title::TITLE_FADE_MS,
            title::HIDDEN,
            1.0,
            Ease::OutExpo,
        );
        let title_scale = tween(
            title::TITLE_IN_MS,
            title::TITLE_FADE_MS,
            title::TITLE_START_SCALE,
            1.0,
            Ease::OutExpo,
        );
        let centre = [0, 1].map(|axis| {
            tween(
                title::SLIDE_MS,
                title::SLIDE_LENGTH_MS,
                title::TITLE_START_CENTRE[axis],
                title::TITLE_CENTRE[axis],
                Ease::Linear,
            )
        });
        let frame_alpha = tween(
            title::SLIDE_MS,
            title::SLIDE_LENGTH_MS,
            title::HIDDEN,
            1.0,
            Ease::Linear,
        );
        let mut layers = Vec::new();
        for placed in scene::screen::resolve(parsed, |id| self.state(id, time)) {
            let scene::screen::Paint::Picture(href) = placed.paint else {
                continue;
            };
            let path = path(href);
            let Some((_, picture)) = self.resident.iter().find(|(loaded, _)| *loaded == path)
            else {
                continue;
            };
            let mut rect = placed.rect;
            let element = match placed.button.and_then(button_of) {
                Some(index) => self.button_alpha(index, time),
                None => match href {
                    "./title.png" => {
                        let [width, height] =
                            [rect[2] - rect[0], rect[3] - rect[1]].map(|side| side * title_scale);
                        let [x, y] = centre.map(|value| value * ART_SCALE);
                        rect = [
                            x - width / 2.0,
                            y - height / 2.0,
                            x + width / 2.0,
                            y + height / 2.0,
                        ];
                        title_alpha
                    }
                    "./frame.png" => frame_alpha,
                    // The PC draws nothing at alpha 0.
                    "./light.png" if self.brand_logo == 0.0 => continue,
                    "./light.png" => self.brand_logo,
                    _ => 1.0,
                },
            };
            let [left, top, right, _] = rect;
            layers.push(Layer {
                scale: picture.scale.map(|scale| (right - left) * SCALE * scale),
                turn: 0.0,
                offset: [left * SCALE, top.mul_add(SCALE, TOP)],
                opacity: Tween::constant(placed.opacity * element),
                blend: if placed.add {
                    Blend::Screen
                } else {
                    Blend::Alpha
                },
                content: picture.content.clone(),
                filter: None,
            });
        }
        layers
    }

    /// Button `index`'s alpha at `time`: `initButtonEx`'s [`title::HIDDEN`] until `showButtons` fades it in.
    fn button_alpha(&self, index: usize, time: Micros) -> f32 {
        let to = if BUTTONS[index].enabled(self.g_ex) {
            1.0
        } else {
            title::DISABLED
        };
        let stagger = title::BUTTON_STAGGER_MS * u32::try_from(index).unwrap_or(0);
        Tween {
            start: self.start + ms(title::COMPLETE_MS + title::BUTTONS_IN_MS + stagger),
            duration: ms(title::BUTTON_FADE_MS),
            from: title::HIDDEN,
            to,
            ease: Ease::OutSine,
        }
        .at(time)
    }

    /// Button `id`'s state at `time`, with the seconds since it entered it. Before `onComplete` no button has the
    /// focus.
    fn state(&self, id: &str, time: Micros) -> (&'static str, f32) {
        let Some(index) = button_of(id) else {
            return ("off", 0.0);
        };
        let button = BUTTONS[index];
        let ready = self.ready(time);
        let name = match (
            ready && self.focus == button,
            ready && self.over == Some(button),
        ) {
            (false, false) => "off",
            (true, false) => "off_focus",
            (false, true) => "off_over",
            (true, true) => "off_focusover",
        };
        let since = time.saturating_sub(self.entered[index]);
        (name, to_f32(since) / 1_000_000.0)
    }

    /// The enabled button at display point `x`, `y`, mapped back to the 1280x720 space `title.nut` lays out in.
    #[must_use]
    pub fn at(&self, x: f32, y: f32) -> Option<Button> {
        let to_title = |value: f32| value / SCALE / ART_SCALE;
        title::hit(to_title(x), to_title(y - TOP), self.g_ex)
    }

    /// The enabled button one place from the focus in `title.nut`'s order, wrapping at both ends as the PC's
    /// arrows do (logo-fix-24 run 1: Up from Prologue focuses End, Down from End focuses Prologue).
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
        let step = if forward { 1 } else { enabled.len() - 1 };
        enabled[(at + step) % enabled.len()]
    }

    /// Moves the focus or the pointer's button; a button whose state changes restarts its animates at `time`.
    pub fn set(&mut self, time: Micros, focus: Button, over: Option<Button>) {
        for (index, button) in BUTTONS.into_iter().enumerate() {
            let was = (self.focus == button, self.over == Some(button));
            let now = (focus == button, over == Some(button));
            if was != now {
                self.entered[index] = time;
            }
        }
        self.focus = focus;
        self.over = over;
    }
}

/// The index in [`BUTTONS`] of `<ui:button>` id `id` (`<stem>_btn`).
fn button_of(id: &str) -> Option<usize> {
    let stem = id.strip_suffix("_btn")?;
    BUTTONS.iter().position(|button| button.id() == stem)
}

/// A `title.svg` href's DZI path.
fn path(href: &str) -> String {
    let name = href.trim_start_matches("./").trim_end_matches(".png");
    format!("{DIR}/{name}.dzi")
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
