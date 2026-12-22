//! A script choice drawn as the PC draws it.
//!
//! One `screen/select/select.svg` per enabled option, stacked to end at page y 400, each button in its state, and the
//! option's text over it for the platform to typeset (`research/system-screens.md`, "The choice screen").

use format::screen;
use gfx::Blend;
use scene::text::Label;
use scene::{Layer, Tween};

use crate::Pictures;

const SVG: &str = "screen/select/select.svg";
const DIR: &str = "screen/select";
/// The page's logical width and the display's scale and bar, as the title's (architecture §2.5).
const PAGE_WIDTH: f32 = 1024.0;
const SCALE: f32 = 960.0 / PAGE_WIDTH;
const TOP: f32 = 2.0;
/// The template's `width` and `height`: an option's place and step on the page.
const OPTION_WIDTH: f32 = 749.0;
const OPTION_HEIGHT: f32 = 58.0;
/// Where the stack of options ends on the page.
const STACK_END: f32 = 400.0;
/// The template's `scale(0.8)` over its 1280x720-scale art.
const ART_SCALE: f32 = 0.8;
/// The button and the richtext boxes in the art's units: x, y, width, height.
const BOX: [f32; 4] = [2.0, 10.0, 931.0, 69.0];
/// `text` and `text_focus`'s `color`: SVG white and red.
const WHITE: [f32; 4] = [1.0; 4];
const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
/// The options' fade in, easeOutExpo over 0.5 s from the tween pass before their first drawn frame (choice-opacity
/// run 2: the option windows' alpha 0.987, 0.999, 1 at 308, 448 and 608 ms of a 500 ms `0x63f860` tween). Shown, the
/// option pictures and text draw at alpha 1: `MessageOpacity` does not reach them.
const FADE_SECONDS: f32 = 0.5;
/// After a pick the options fade out on easeOutExpo over 0.5 s, the picked one focused, and the script waits for the
/// fade's end (choice-6, PC frames 4479-4483: tween `0x63f860` 0 to 500 ms, every option at alpha 0.7576 20 ms in;
/// `System_GetResult` runs only after the pass 676 ms in).
const ANSWER_FADE_FRAMES: u64 = 15;

/// [`crate::frame_time`]'s rate.
const FPS: f32 = 30.0;

#[derive(Default)]
pub struct ChoiceScreen {
    /// `select.svg`, parsed once.
    screen: Option<screen::Screen>,
    /// The option under the pointer, an index into the enabled options.
    pub over: Option<usize>,
    /// Each option's focus and over flags and the frame it entered them on; its animates run from there.
    entered: Vec<((bool, bool), u64)>,
    /// The frame the options were first drawn on; their fade in runs from the frame before.
    shown: Option<u64>,
    /// The answered choice's option texts, the picked option and the frame of the pick; its fade out runs from there.
    answered: Option<(Vec<String>, usize, u64)>,
    /// What failed to load, reported once each.
    reported: Vec<String>,
    /// The layers last drawn, so their textures stay resident.
    pub layers: Vec<Layer>,
    /// The option texts last drawn, for the platform to typeset.
    pub labels: Vec<Label>,
}

impl ChoiceScreen {
    /// The layers frame `frame` shows for a choice of `texts` with option `focus` focused, if any, top last. Pictures still
    /// loading are left out; failures join `missing` once.
    pub fn draw(
        &mut self,
        frame: u64,
        texts: &[&str],
        focus: Option<usize>,
        pictures: &mut impl Pictures,
        missing: &mut Vec<(u64, String)>,
    ) -> &[Layer] {
        self.layers.clear();
        self.labels.clear();
        self.entered.resize(texts.len(), ((false, false), frame));
        for (index, entered) in self.entered.iter_mut().enumerate() {
            let now = (focus == Some(index), self.over == Some(index));
            if entered.0 != now {
                *entered = (now, frame);
            }
        }
        let mut report = |reported: &mut Vec<String>, error: String| {
            if !reported.contains(&error) {
                missing.push((frame, format!("choice screen: {error}")));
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
        let shown = self.shown.unwrap_or(frame);
        let opacity = fade_in(to_f32(frame + 1 - shown) / FPS) * self.fade_out(frame);
        for (index, (&text, &((focused, over), since))) in
            texts.iter().zip(&self.entered).enumerate()
        {
            let [x, y] = place(index, texts.len());
            let state = match (focused, over) {
                (false, false) => "off",
                (true, false) => "off_focus",
                (false, true) => "off_over",
                (true, true) => "off_focusover",
            };
            // As the show fade, a state's animates run from the tween pass before the frame it entered on: the PC's
            // hover fade drew alpha 0x3d, 0x88, 0xc5, 0xff at 120, 268, 388 and 508 ms past that pass (choice-opacity
            // run 2), `button_over`'s linear 0.5 s.
            let seconds = to_f32(frame + 1 - since) / FPS;
            for placed in scene::screen::resolve(parsed, |_| (state, seconds)) {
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
                    turn: 0.0,
                    offset: [(x + left) * SCALE, (y + top).mul_add(SCALE, TOP)],
                    opacity: Tween::constant(placed.opacity * opacity),
                    blend: if placed.add {
                        Blend::Screen
                    } else {
                        Blend::Alpha
                    },
                    content: picture.content,
                    filter: None,
                });
            }
            self.shown.get_or_insert(frame);
            self.labels.push(Label {
                text: text.to_owned(),
                rect: display_box(x, y),
                colour: if focused { RED } else { WHITE },
                opacity,
            });
        }
        &self.layers
    }

    /// Forgets the drawn choice, so the next one fades in from its own first frame.
    pub fn close(&mut self) {
        self.shown = None;
        self.answered = None;
        self.labels.clear();
    }

    /// Starts the fade out of a choice of `texts` answered with option `picked` on `frame`.
    pub fn answer(&mut self, texts: Vec<String>, picked: usize, frame: u64) {
        self.answered = Some((texts, picked, frame));
    }

    /// The answered choice's texts and picked option while its fade out runs on `frame`.
    #[must_use]
    pub fn closing(&self, frame: u64) -> Option<(Vec<String>, usize)> {
        let (texts, picked, at) = self.answered.as_ref()?;
        (frame < at + ANSWER_FADE_FRAMES).then(|| (texts.clone(), *picked))
    }

    /// The options' alpha factor on `frame` from the answer's fade out, 1 before any answer.
    fn fade_out(&self, frame: u64) -> f32 {
        self.answered.as_ref().map_or(1.0, |&(_, _, at)| {
            let seconds = to_f32(frame.saturating_sub(at)) / FPS;
            1.0 - fade_in(seconds)
        })
    }

    /// The option of a choice of `count` whose button holds display point `x`, `y`.
    #[must_use]
    pub fn at(x: f32, y: f32, count: usize) -> Option<usize> {
        (0..count).find(|&index| {
            let [px, py] = place(index, count);
            let [left, top, right, bottom] = display_box(px, py);
            (left..right).contains(&x) && (top..bottom).contains(&y)
        })
    }
}

/// The options' alpha `seconds` into their fade in.
fn fade_in(seconds: f32) -> f32 {
    crate::message_window::out_expo(seconds / FADE_SECONDS).min(1.0)
}

/// Option `index`'s top-left on the page in a stack of `count`, truncated as the PC's `0x571140` does.
fn place(index: usize, count: usize) -> [f32; 2] {
    let x = ((PAGE_WIDTH - OPTION_WIDTH) / 2.0).trunc();
    let top = OPTION_HEIGHT
        .mul_add(-to_f32_usize(count), STACK_END)
        .max(0.0);
    [x, OPTION_HEIGHT.mul_add(to_f32_usize(index), top)]
}

/// [`BOX`] of the option at page point `x`, `y`, in display pixels. The over state's 1.01x grows the box about its
/// own centre, (467.5, 44.5), so the centred text keeps its place; its glyphs are not grown (0.2 display pixels).
fn display_box(x: f32, y: f32) -> [f32; 4] {
    let [left, top, width, height] = BOX.map(|value| value * ART_SCALE);
    [
        (x + left) * SCALE,
        (y + top).mul_add(SCALE, TOP),
        (x + left + width) * SCALE,
        (y + top + height).mul_add(SCALE, TOP),
    ]
}

#[allow(clippy::cast_precision_loss, reason = "values stay below 2^24")]
const fn to_f32(value: u64) -> f32 {
    value as f32
}

#[allow(clippy::cast_precision_loss, reason = "option counts stay small")]
const fn to_f32_usize(value: usize) -> f32 {
    value as f32
}

#[cfg(test)]
mod tests {
    use super::{ChoiceScreen, fade_in, place};

    #[test]
    fn options_fade_in_on_the_pcs_out_expo() {
        for (seconds, pc) in [(0.308, 0.987_001_3), (0.448, 0.998_99), (0.608, 1.0)] {
            let got = fade_in(seconds);
            assert!(
                (got - pc).abs() < 1e-5,
                "{seconds} s: {got} vs the PC's {pc}"
            );
        }
    }

    #[test]
    fn answered_options_fade_out_on_the_pcs_out_expo() {
        let mut screen = ChoiceScreen::default();
        screen.answer(vec!["a".into(), "b".into()], 1, 100);
        // PC frame 4481: every option window at 0.7576, 20 ms into the fade.
        let pc = 1.0 - fade_in(0.020);
        assert!((pc - 0.7576).abs() < 1e-3, "{pc}");
        assert!(
            (screen.fade_out(100) - 1.0).abs() < f32::EPSILON,
            "the pick's frame draws whole"
        );
        assert!(screen.fade_out(101) < 0.65, "{}", screen.fade_out(101));
        assert!(screen.closing(114).is_some());
        assert_eq!(screen.closing(115), None, "the fade ends 0.5 s on");
    }

    #[test]
    fn two_options_stack_to_end_at_400_and_hit_their_own_boxes() {
        assert_eq!(place(0, 2), [137.0, 284.0]);
        assert_eq!(place(1, 2), [137.0, 342.0]);
        let centre = |index: usize| {
            let [x, y] = place(index, 2);
            [(x + 374.0) * 0.9375, (y + 30.0).mul_add(0.9375, 2.0)]
        };
        for index in 0..2 {
            let [x, y] = centre(index);
            assert_eq!(ChoiceScreen::at(x, y, 2), Some(index));
        }
        assert_eq!(ChoiceScreen::at(10.0, 10.0, 2), None);
    }
}
