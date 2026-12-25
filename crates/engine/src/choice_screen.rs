//! A script choice drawn as the PC draws it.
//!
//! One `screen/select/select.svg` per enabled option, stacked to end at page y 400, each button in its state, and the
//! option's text over it for the platform to typeset (`research/system-screens.md`, "The choice screen"), in the story
//! text's font and not the PC's.

use gfx::Blend;
use scene::story::OptionText;
use scene::{Layer, Tween};

use crate::Pictures;
use crate::config::READ_COLOUR;
use crate::dialog::{Buttons, Dialog, SCALE, TOP};

pub const SVG: &str = "screen/select/select.svg";
/// Where the stack of options ends on the page.
const STACK_END: f32 = 400.0;
/// The page's logical width.
const PAGE_WIDTH: f32 = 1024.0;
/// The options' fade in, easeOutExpo over 0.5 s from the tween pass before their first drawn frame (choice-opacity
/// run 2: the option windows' alpha 0.987, 0.999, 1 at 308, 448 and 608 ms of a 500 ms `0x63f860` tween). Shown, the
/// option pictures and text draw at alpha 1: `MessageOpacity` does not reach them.
const FADE_SECONDS: f32 = 0.5;
/// After a pick the options fade out on easeOutExpo over 0.5 s, the picked one focused, and the script waits for the
/// fade's end (choice-6, PC frames 4479-4483: tween `0x63f860` 0 to 500 ms, every option at alpha 0.7576 20 ms in;
/// `System_GetResult` runs only after the pass 676 ms in).
const ANSWER_FADE_FRAMES: u64 = 15;

/// One pass of the PC's 60 Hz loop.
const PC_PASS_SECONDS: f32 = 1.0 / 60.0;

/// [`crate::frame_time`]'s rate.
const FPS: f32 = 30.0;

/// An enabled option as the screen draws it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChoiceOption {
    pub text: String,
    /// Its text takes [`READ_COLOUR`] until focused: the player picked it before.
    pub marked: bool,
}

pub struct ChoiceScreen {
    /// `select.svg`, loaded once.
    dialog: Option<Dialog>,
    /// The option under the pointer, an index into the enabled options.
    pub over: Option<usize>,
    /// Each option's state and the frame it entered it on, set as a frame is drawn; its animates run from there.
    buttons: Buttons<usize>,
    /// The frame the options were first drawn on; their fade in runs from the frame before.
    shown: Option<u64>,
    /// A skip ran into the choice, so its options show whole from their first frame.
    whole: bool,
    /// The open choice's options were not on screen yet at the last draw: they wait for their scene or their plates.
    waits: bool,
    /// The answered choice's options, the picked option and the frame of the pick; its fade out runs from there.
    answered: Option<(Vec<ChoiceOption>, usize, u64)>,
    /// The plates of every state, held resident from the story's first page wait on, so a choice waits for none.
    plates: Vec<(String, Layer)>,
    /// `select.svg` and every plate are in or failed: asked for no more.
    ready: bool,
    /// The plates that failed: the options draw without them.
    failed: Vec<String>,
    /// The failures the next choice reports: a story that opens none misses nothing.
    unreported: Vec<String>,
    /// The layers last drawn, so their textures stay resident.
    pub layers: Vec<Layer>,
    /// The option texts last drawn, for the platform to typeset.
    pub texts: Vec<OptionText>,
}

impl Default for ChoiceScreen {
    fn default() -> Self {
        Self {
            dialog: None,
            over: None,
            buttons: Buttons::new([], None, 0),
            shown: None,
            whole: false,
            waits: false,
            answered: None,
            plates: Vec::new(),
            ready: false,
            failed: Vec::new(),
            unreported: Vec::new(),
            layers: Vec::new(),
            texts: Vec::new(),
        }
    }
}

impl ChoiceScreen {
    /// Every place a tap takes: an id and its hit box in display pixels.
    #[must_use]
    pub fn tap_targets(&self, count: usize) -> Vec<(String, [f32; 4])> {
        let Some(dialog) = &self.dialog else {
            return Vec::new();
        };
        (0..count)
            .filter_map(|index| {
                Some((
                    format!("option{index}"),
                    dialog.button_box(place(dialog.size(), index, count), 0)?,
                ))
            })
            .collect()
    }

    /// Asks for `select.svg` and the plates of every state a button takes, until each is in or failed.
    pub fn ask(&mut self, pictures: &mut impl Pictures) {
        if self.ready {
            return;
        }
        if self.dialog.is_none() {
            match Dialog::load(pictures, SVG) {
                Ok(Some(dialog)) => self.dialog = Some(dialog),
                Ok(None) => return,
                Err(error) => {
                    self.ready = true;
                    self.unreported.push(error);
                }
            }
        }
        let Some(dialog) = &self.dialog else {
            return;
        };
        let mut waiting = false;
        for state in ["off", "off_over", "off_focus", "off_focusover"] {
            for placed in dialog.resolve(|_| (state, 0.0)) {
                let scene::screen::Paint::Picture(href) = placed.paint else {
                    continue;
                };
                let path = dialog.picture(href);
                if self.failed.contains(&path) || self.plates.iter().any(|(held, _)| *held == path)
                {
                    continue;
                }
                match pictures.screen_picture(&path) {
                    Ok(Some(plate)) => self.plates.push((path, plate)),
                    Ok(None) => waiting = true,
                    Err(error) => {
                        self.failed.push(path);
                        self.unreported.push(error);
                    }
                }
            }
        }
        self.ready = !waiting;
    }

    /// The plates held resident.
    pub fn plates(&self) -> impl Iterator<Item = &Layer> {
        self.plates.iter().map(|(_, plate)| plate)
    }

    /// Draws none of the open choice's options: the scene it belongs to is not on screen yet.
    pub fn wait(&mut self) {
        self.layers.clear();
        self.texts.clear();
        self.waits = true;
    }

    /// The layers frame `frame` shows for a choice of `options` with option `focus` focused, if any, top last: none
    /// until every plate is in, so an option never shows its text alone. Failures join
    /// `missing` once.
    pub fn draw(
        &mut self,
        frame: u64,
        options: &[ChoiceOption],
        focus: Option<usize>,
        pictures: &mut impl Pictures,
        missing: &mut Vec<(u64, String)>,
    ) -> &[Layer] {
        self.ask(pictures);
        let failures = self.unreported.drain(..);
        missing.extend(failures.map(|error| (frame, format!("choice screen: {error}"))));
        self.wait();
        if !self.ready {
            return &self.layers;
        }
        self.waits = false;
        self.buttons.resize(0..options.len(), frame);
        self.buttons.set(frame, focus, self.over);
        let Some(dialog) = &self.dialog else {
            return &self.layers;
        };
        let shown = self.shown.unwrap_or(frame);
        let shown_in = if self.whole {
            1.0
        } else {
            fade_in(to_f32(frame + 1 - shown) / FPS)
        };
        let opacity = shown_in * self.fade_out(frame);
        for (index, option) in options.iter().enumerate() {
            let [x, y] = place(dialog.size(), index, options.len());
            let (state, since) = self.buttons.state(index, frame, true);
            // As the show fade, a state's animates run from the tween pass before the frame it entered on: the PC's
            // hover fade drew alpha 0x3d, 0x88, 0xc5, 0xff at 120, 268, 388 and 508 ms past that pass (choice-opacity
            // run 2), `button_over`'s linear 0.5 s.
            let seconds = to_f32(since + 1) / FPS;
            let focused = focus == Some(index);
            let mut colour = None;
            for placed in dialog.resolve(|_| (state, seconds)) {
                let href = match placed.paint {
                    scene::screen::Paint::Picture(href) => href,
                    scene::screen::Paint::Text { colour: text, .. } => {
                        colour = text.map(|own| {
                            let [red, green, blue, _] = own.map(|value| f32::from(value) / 255.0);
                            if option.marked && !focused {
                                READ_COLOUR
                            } else {
                                [red, green, blue]
                            }
                        });
                        continue;
                    }
                    scene::screen::Paint::Fill(_) => continue,
                };
                let path = dialog.picture(href);
                let Some((_, picture)) = self.plates.iter().find(|(held, _)| *held == path) else {
                    continue;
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
                    content: picture.content.clone(),
                    filter: None,
                    standard: None,
                });
            }
            self.shown.get_or_insert(frame);
            if let (Some(colour), Some(button)) = (colour, dialog.button_box([x, y], 0)) {
                self.texts.push(OptionText {
                    text: option.text.clone(),
                    button,
                    colour,
                    opacity,
                });
            }
        }
        &self.layers
    }

    /// Whether the options drawn on `frame` stand at the end of their fade in.
    #[must_use]
    pub fn faded_in(&self, frame: u64) -> bool {
        self.shown.is_some_and(|shown| {
            frame >= shown && (self.whole || fade_in(to_f32(frame + 1 - shown) / FPS) >= 1.0)
        })
    }

    /// Whether options are drawn on `frame` and still fade in: the PC's choice takes no key then (leftovers-10 runs e2,
    /// e3). A screen that failed to load draws none and leaves the keys working.
    #[must_use]
    pub fn fading_in(&self, frame: u64) -> bool {
        self.shown.is_some() && !self.faded_in(frame)
    }

    /// Shows the options whole from their first frame, with no fade in, when `skipping` before any has drawn: a skip
    /// held into the choice (saves-7 run a2, Ctrl held: every option quad at alpha 0xff on the first frame with them).
    /// A toggled skip fades them in (saves-8 run d2: 0.199 on the first frame).
    pub const fn skip_fade_in(&mut self, skipping: bool) {
        if skipping && self.shown.is_none() {
            self.whole = true;
        }
    }

    /// Whether the open choice's options are still to show: the PC's choice takes no key or click before its first
    /// frame with them. A screen that failed to load leaves the cursor keys working.
    #[must_use]
    pub const fn waits(&self) -> bool {
        self.waits
    }

    /// Forgets the drawn choice, so the next one fades in from its own first frame.
    pub fn close(&mut self) {
        self.shown = None;
        self.whole = false;
        self.answered = None;
        self.texts.clear();
    }

    /// Starts the fade out of a choice of `options` answered with option `picked` on `frame`.
    pub fn answer(&mut self, options: Vec<ChoiceOption>, picked: usize, frame: u64) {
        self.answered = Some((options, picked, frame));
    }

    /// The answered choice's options and picked option while its fade out runs on `frame`.
    #[must_use]
    pub fn closing(&self, frame: u64) -> Option<(Vec<ChoiceOption>, usize)> {
        let (options, picked, at) = self.answered.as_ref()?;
        (frame < at + ANSWER_FADE_FRAMES).then(|| (options.clone(), *picked))
    }

    /// The options' alpha factor on `frame` from the answer's fade out, 1 before any answer. The fade runs from one PC
    /// pass before the pick's frame, which draws its first step: the PC draws it 17-33 ms after the press, and a press
    /// reaches ours half a frame old on average (main-1, main-2).
    fn fade_out(&self, frame: u64) -> f32 {
        self.answered.as_ref().map_or(1.0, |&(_, _, at)| {
            let seconds = to_f32(frame.saturating_sub(at)) / FPS + PC_PASS_SECONDS;
            1.0 - fade_in(seconds)
        })
    }

    /// The option of a choice of `count` whose button holds display point `x`, `y`; none before `select.svg` has
    /// loaded.
    #[must_use]
    pub fn at(&self, x: f32, y: f32, count: usize) -> Option<usize> {
        let dialog = self.dialog.as_ref()?;
        (0..count).find(|&index| {
            dialog
                .hits(place(dialog.size(), index, count), x, y)
                .next()
                .is_some()
        })
    }
}

/// The options' alpha `seconds` into their fade in.
fn fade_in(seconds: f32) -> f32 {
    crate::message_window::out_expo(seconds / FADE_SECONDS).min(1.0)
}

/// Option `index`'s top-left on the page in a stack of `count` templates of `size`, truncated as the PC's `0x571140`
/// does.
fn place([width, height]: [f32; 2], index: usize, count: usize) -> [f32; 2] {
    let x = ((PAGE_WIDTH - width) / 2.0).trunc();
    let top = height.mul_add(-to_f32_usize(count), STACK_END).max(0.0);
    [x, height.mul_add(to_f32_usize(index), top)]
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

    const SIZE: [f32; 2] = [749.0, 58.0];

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
        screen.answer(Vec::new(), 1, 100);
        // PC frame 4481: every option window at 0.7576, 20 ms into the fade.
        let pc = 1.0 - fade_in(0.020);
        assert!((pc - 0.7576).abs() < 1e-3, "{pc}");
        let first = 1.0 - fade_in(1.0 / 60.0);
        assert!(
            (screen.fade_out(100) - first).abs() < 1e-6,
            "the pick's frame draws the fade one PC pass in: {}",
            screen.fade_out(100)
        );
        assert!(screen.fade_out(101) < 0.6, "{}", screen.fade_out(101));
        assert!(screen.closing(114).is_some());
        assert_eq!(screen.closing(115), None, "the fade ends 0.5 s on");
    }

    #[test]
    fn two_options_stack_to_end_at_400() {
        assert_eq!(place(SIZE, 0, 2), [137.0, 284.0]);
        assert_eq!(place(SIZE, 1, 2), [137.0, 342.0]);
    }
}
