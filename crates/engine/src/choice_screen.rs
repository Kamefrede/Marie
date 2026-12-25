use gfx::Blend;
use scene::story::OptionText;
use scene::{Layer, Tween};

use crate::Pictures;
use crate::config::READ_COLOUR;
use crate::dialog::{Buttons, Dialog, SCALE, TOP};

pub const SVG: &str = "screen/select/select.svg";
const STACK_END: f32 = 400.0;
const PAGE_WIDTH: f32 = 1024.0;
/// `MessageOpacity` does not reach the options, as on the PC.
const FADE_SECONDS: f32 = 0.5;
const ANSWER_FADE_FRAMES: u64 = 15;

const PC_PASS_SECONDS: f32 = 1.0 / 60.0;

const FPS: f32 = 30.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChoiceOption {
    pub text: String,
    /// The player picked it before.
    pub marked: bool,
}

pub struct ChoiceScreen {
    dialog: Option<Dialog>,
    pub over: Option<usize>,
    buttons: Buttons<usize>,
    /// The frame the options were first drawn on.
    shown: Option<u64>,
    /// A skip ran into the choice, so its options show whole from their first frame.
    whole: bool,
    /// The options wait for their scene or their plates.
    waits: bool,
    /// The options, the picked one and the frame of the pick.
    answered: Option<(Vec<ChoiceOption>, usize, u64)>,
    /// The plates of every state, held resident so a choice never waits for them.
    plates: Vec<(String, Layer)>,
    ready: bool,
    failed: Vec<String>,
    /// Reported by the next choice: a story that opens none misses nothing.
    unreported: Vec<String>,
    /// The layers last drawn, so their textures stay resident.
    pub layers: Vec<Layer>,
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

    pub fn plates(&self) -> impl Iterator<Item = &Layer> {
        self.plates.iter().map(|(_, plate)| plate)
    }

    pub fn wait(&mut self) {
        self.layers.clear();
        self.texts.clear();
        self.waits = true;
    }

    /// Nothing shows until every plate is in, so an option never shows its text alone.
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
            // A state's animations run from the tween pass before the frame it entered on, as on the PC.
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

    #[must_use]
    pub fn faded_in(&self, frame: u64) -> bool {
        self.shown.is_some_and(|shown| {
            frame >= shown && (self.whole || fade_in(to_f32(frame + 1 - shown) / FPS) >= 1.0)
        })
    }

    /// The PC's choice takes no key while its options fade in. A screen that failed to load leaves the keys working.
    #[must_use]
    pub fn fading_in(&self, frame: u64) -> bool {
        self.shown.is_some() && !self.faded_in(frame)
    }

    /// A held skip shows the options whole. A toggled one fades them in, as on the PC.
    pub const fn skip_fade_in(&mut self, skipping: bool) {
        if skipping && self.shown.is_none() {
            self.whole = true;
        }
    }

    /// The PC's choice takes no input before its options show. A screen that failed to load leaves the keys working.
    #[must_use]
    pub const fn waits(&self) -> bool {
        self.waits
    }

    pub fn close(&mut self) {
        self.shown = None;
        self.whole = false;
        self.answered = None;
        self.texts.clear();
    }

    pub fn answer(&mut self, options: Vec<ChoiceOption>, picked: usize, frame: u64) {
        self.answered = Some((options, picked, frame));
    }

    #[must_use]
    pub fn closing(&self, frame: u64) -> Option<(Vec<ChoiceOption>, usize)> {
        let (options, picked, at) = self.answered.as_ref()?;
        (frame < at + ANSWER_FADE_FRAMES).then(|| (options.clone(), *picked))
    }

    /// The fade runs from one PC pass before the pick's frame, to match the PC's delay after a press.
    fn fade_out(&self, frame: u64) -> f32 {
        self.answered.as_ref().map_or(1.0, |&(_, _, at)| {
            let seconds = to_f32(frame.saturating_sub(at)) / FPS + PC_PASS_SECONDS;
            1.0 - fade_in(seconds)
        })
    }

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

fn fade_in(seconds: f32) -> f32 {
    crate::message_window::out_expo(seconds / FADE_SECONDS).min(1.0)
}

/// Truncated to whole px, as on the PC.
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
