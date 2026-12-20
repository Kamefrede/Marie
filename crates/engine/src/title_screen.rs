//! The title dialog drawn from `data4`'s `screen/title/title.svg`: its pictures with each button in its state, placed
//! in the display by architecture §2.5's logical space.

use format::screen;
use gfx::Blend;
use scene::{Layer, Micros, Tween};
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
/// Extra opens once a route is cleared; Marie reads no route-clear flag yet, so it stays disabled.
const G_EX: bool = false;
/// [`crate::frame_time`]'s rate.
const FPS: f32 = 30.0;

/// The title dialog from its opening through `showLogo`: `title.nut` shows the logo each time the dialog opens, on a
/// black screen.
pub struct Logo {
    /// When the dialog opened; `showLogo` starts [`title::OPEN_MS`] later.
    start: Micros,
    /// When the script resumes, or the title shows.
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
    pub fn new(start: Micros, scenario: bool) -> Self {
        let close = if scenario { title::LOGO_CLOSE_MS } else { 0 };
        Self {
            start,
            end: start + Micros::from(title::OPEN_MS + title::LOGO_END_MS + close) * 1000,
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

    /// Whether `showLogo` starts at `time`: true once, on the first frame at or after [`title::OPEN_MS`].
    pub fn calls_show_logo(&mut self, time: Micros) -> bool {
        let due = time >= self.start + Micros::from(title::OPEN_MS) * 1000;
        let starts = due && !self.called;
        self.called |= due;
        starts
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
        let ms = u32::try_from((time - self.start) / 1000).unwrap_or(u32::MAX);
        let logo = ms
            .checked_sub(title::OPEN_MS)
            .map_or(title::HIDDEN, title::logo_opacity);
        self.layers.clear();
        for (name, rect) in title::LOGO_PHASE {
            let opacity = if name == title::LOGO {
                logo
            } else {
                title::HIDDEN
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
                opacity: Tween::constant(opacity),
                blend: Blend::Alpha,
                content: picture.content,
            });
        }
        &self.layers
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
}

impl TitleScreen {
    /// The title as `onComplete` leaves it: New Game focused.
    #[must_use]
    pub const fn new(frame: u64) -> Self {
        Self {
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
    pub fn at(x: f32, y: f32) -> Option<Button> {
        let to_title = |value: f32| value / SCALE / ART_SCALE;
        title::hit(to_title(x), to_title(y - TOP), G_EX)
    }

    /// The enabled button one place from the focus in `title.nut`'s order, held at either end (**assumed**:
    /// whether the PC's dialog focus wraps is not traced).
    #[must_use]
    pub fn step_focus(&self, forward: bool) -> Button {
        let enabled: Vec<Button> = BUTTONS
            .into_iter()
            .filter(|button| button.enabled(G_EX))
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
