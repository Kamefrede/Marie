//! The Story screen, `story/story.svg`: the five Amantes amentes side stories over the title, as the PC's `dcsStory`
//! runs it (`0x4f19f0` to `0x4f3dfd`; research/screens.md, "The Story screen").
//!
//! A locked story shows nothing in its column. The screen opens and closes silent of music: the title's track plays on.

use scene::screen::Paint;
use scene::{Ease, Layer, Micros, Tween};

use crate::dialog::{Buttons, Dialog, SCALE, to_display};
use crate::title_screen::layer;
use crate::{Input, Pictures, SystemSe};

const SVG: &str = "screen/story/story.svg";
const ORIGIN: [f32; 2] = [0.0, 0.0];
const BACK: &str = "back_btn";
/// The open and the close: `<effect class='overlap' mask='center1' time='0.5'>`, `center2` on the close (`0x4f24df`,
/// `0x4f251a`).
pub const MASK_MS: u32 = 500;

/// `list`'s five `ui:item`s in the SVG's 1280x720 frame: the list's corner, an item's size and the step between two.
const LIST: [f32; 2] = [50.0, 86.0];
const ITEM: [f32; 2] = [225.0, 564.0];
const ITEM_STEP: f32 = 239.0;
/// The SVG root's `scale(0.8)`, from its frame to the page's units.
const TO_PAGE: f32 = 0.8;

/// The focused story's glow rises over this (`0x4f29d0`, easeOutSine), then falls to [`PULSE_LOW`] and back, each half
/// over [`PULSE_HALF`] (`0x4f2e90`, easeInOutSine). It fades over [`RISE`] too when the focus leaves (`0x4f2590`,
/// easeInOutSine).
const RISE: Micros = 250_000;
const PULSE_HALF: Micros = 500_000;
const PULSE_LOW: f32 = 0.5;
/// The pointer's glow rises over [`RISE`] (`0x4f3a50`) and fades over this (`0x4f3810`).
const LEAVE: Micros = 500_000;

/// What an input asks of the screen's caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Close,
    /// The story of this row plays: the caller closes the screen and the title and starts the row's label.
    Play(usize),
}

/// A story's glow: a tween, then the focus's pulse when it holds the focus.
#[derive(Clone, Copy)]
struct Glow {
    tween: Tween,
    pulses: bool,
}

impl Glow {
    const OFF: Self = Self {
        tween: Tween::constant(0.0),
        pulses: false,
    };

    fn at(&self, time: Micros) -> f32 {
        let settled = self.tween.start + self.tween.duration;
        if !self.pulses || time < settled {
            return self.tween.at(time);
        }
        let into = (time - settled) % (2 * PULSE_HALF);
        let (from, to) = if into < PULSE_HALF {
            (1.0, PULSE_LOW)
        } else {
            (PULSE_LOW, 1.0)
        };
        Tween {
            start: 0,
            duration: PULSE_HALF,
            from,
            to,
            ease: Ease::InOutSine,
        }
        .at(into % PULSE_HALF)
    }
}

pub struct StoryScreen {
    dialog: Option<Dialog>,
    back: Buttons<()>,
    /// Whether each `story.csv` row is unlocked.
    open: Vec<bool>,
    glows: Vec<Glow>,
    focus: Option<usize>,
    over: Option<usize>,
    /// What failed to load, reported once each.
    reported: Vec<String>,
    /// The layers last drawn, so their textures stay resident.
    layers: Vec<Layer>,
}

impl StoryScreen {
    /// The screen as it opens at `time`, `open` telling each row's lock: the first unlocked story takes the focus
    /// (`0x4f2370`).
    #[must_use]
    pub fn new(time: Micros, open: Vec<bool>) -> Self {
        let mut screen = Self {
            dialog: None,
            back: Buttons::new([()], None, time),
            glows: vec![Glow::OFF; open.len()],
            focus: None,
            over: None,
            reported: Vec::new(),
            layers: Vec::new(),
            open,
        };
        let first = screen.open.iter().position(|open| *open);
        screen.focus_on(time, first);
        screen
    }

    /// Takes one input at `time`: the sound it plays and what it asks of the caller.
    pub fn input(&mut self, time: Micros, input: Input) -> (Option<SystemSe>, Option<Command>) {
        match input {
            Input::Hover { x, y } => {
                let on_back = self.on_back(x, y).then_some(());
                let story = self.story_at(x, y).filter(|row| self.is_open(*row));
                let enters = self.back.hover(time, on_back) | self.hover_story(time, story);
                (enters.then_some(SystemSe::Mouseover), None)
            }
            Input::Left | Input::Right => {
                let next = self.beside_focus(input == Input::Right);
                if next.is_none() {
                    return (None, None);
                }
                self.focus_on(time, next);
                (Some(SystemSe::Focus), None)
            }
            Input::Tap { x, y } if self.on_back(x, y) => {
                (Some(SystemSe::Cancel), Some(Command::Close))
            }
            Input::Tap { x, y } => self
                .story_at(x, y)
                .map_or((None, None), |row| self.pick(time, row)),
            Input::Confirm => self.focus.map_or((None, None), |row| self.pick(time, row)),
            Input::Cancel | Input::Menu => (Some(SystemSe::Cancel), Some(Command::Close)),
            _ => (None, None),
        }
    }

    /// Every place a tap takes: an id and its hit box in display pixels.
    #[must_use]
    pub fn tap_targets(&self) -> Vec<(String, [f32; 4])> {
        let stories = (0..self.open.len()).map(|row| (format!("story{row}"), item(row)));
        self.dialog
            .iter()
            .flat_map(|dialog| dialog.boxes(ORIGIN))
            .map(|(id, rect)| (id.to_owned(), rect))
            .chain(stories)
            .collect()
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
        self.layers.clear();
        let mut failed = Vec::new();
        if self.dialog.is_none() {
            match Dialog::load(pictures, SVG) {
                Ok(dialog) => self.dialog = dialog,
                Err(error) => failed.push(error),
            }
        }
        if let Some(dialog) = &self.dialog {
            let back = |id: &str| {
                if id != BACK {
                    return ("off", 0.0);
                }
                let (name, since) = self.back.state((), time, true);
                (name, seconds(since))
            };
            for placed in dialog.resolve(back) {
                let Paint::Picture(href) = placed.paint else {
                    continue;
                };
                let alpha = match self.story_of(dialog, placed.rect) {
                    // The PC gives a locked story's picture alpha 0 (`0x4f2259`).
                    Some(row) if !self.is_open(row) => continue,
                    Some(row) if placed.add => self.glows[row].at(time),
                    _ => 1.0,
                };
                match pictures.screen_picture(&dialog.picture(href)) {
                    Ok(Some(picture)) => self.layers.push(layer(
                        &placed,
                        placed.rect,
                        Tween::constant(placed.opacity * alpha),
                        picture,
                    )),
                    Ok(None) => {}
                    Err(error) => failed.push(error),
                }
            }
        }
        for error in failed {
            if !self.reported.contains(&error) {
                missing.push((frame, format!("story screen: {error}")));
                self.reported.push(error);
            }
        }
        &self.layers
    }

    #[must_use]
    pub fn drawn(&self) -> &[Layer] {
        &self.layers
    }

    fn is_open(&self, row: usize) -> bool {
        self.open.get(row).is_some_and(|open| *open)
    }

    /// A pick on story `row` (`0x4f1d30`): a locked one plays `error`; the caller plays an open one's `ok` as its label
    /// starts.
    fn pick(&mut self, time: Micros, row: usize) -> (Option<SystemSe>, Option<Command>) {
        if !self.is_open(row) {
            return (Some(SystemSe::Error), None);
        }
        self.focus_on(time, Some(row));
        (None, Some(Command::Play(row)))
    }

    /// The next unlocked story past the focused one, wrapping at the list's ends: the PC's list steps a horizontal row
    /// modulo its count (`0x66e760`, `0x66e772`), as `align='horizontal'` clears its flags (`0x648d35`).
    fn beside_focus(&self, right: bool) -> Option<usize> {
        let focus = self.focus?;
        let open = |row: &usize| self.is_open(*row);
        if right {
            (focus + 1..self.open.len()).chain(0..focus).find(open)
        } else {
            let before = (0..focus).rev();
            before.chain((focus + 1..self.open.len()).rev()).find(open)
        }
    }

    fn focus_on(&mut self, time: Micros, row: Option<usize>) {
        if self.focus == row {
            return;
        }
        let left = std::mem::replace(&mut self.focus, row);
        if let Some(left) = left {
            self.glow(time, left, 0.0, RISE, Ease::InOutSine);
        }
        if let Some(row) = row {
            self.glow(time, row, 1.0, RISE, Ease::OutSine);
        }
    }

    /// Puts the pointer on story `row`, or on none, at `time`; true when it entered another one.
    fn hover_story(&mut self, time: Micros, row: Option<usize>) -> bool {
        if self.over == row {
            return false;
        }
        let left = std::mem::replace(&mut self.over, row);
        if let Some(left) = left {
            if self.focus == Some(left) {
                self.glow(time, left, 1.0, RISE, Ease::OutSine);
            } else {
                self.glow(time, left, 0.0, LEAVE, Ease::OutExpo);
            }
        }
        if let Some(row) = row {
            self.glow(time, row, 1.0, RISE, Ease::OutExpo);
        }
        row.is_some()
    }

    /// Runs story `row`'s glow from where it stands to `to`. The focus's glow pulses on unless the pointer holds it.
    fn glow(&mut self, time: Micros, row: usize, to: f32, duration: Micros, ease: Ease) {
        let from = self.glows[row].at(time);
        self.glows[row] = Glow {
            tween: Tween {
                start: time,
                duration,
                from,
                to,
                ease,
            },
            pulses: self.focus == Some(row) && self.over != Some(row),
        };
    }

    fn on_back(&self, x: f32, y: f32) -> bool {
        self.dialog
            .as_ref()
            .is_some_and(|dialog| dialog.hits(ORIGIN, x, y).any(|id| id == BACK))
    }

    fn story_at(&self, x: f32, y: f32) -> Option<usize> {
        (0..self.open.len()).find(|&row| {
            let [left, top, right, bottom] = item(row);
            (left..right).contains(&x) && (top..bottom).contains(&y)
        })
    }

    /// The story whose picture or glow sits at `rect`: `other<nn>_n` and `other<nn>_o` share a place, and the fifth's
    /// glow is the first's picture.
    fn story_of(&self, dialog: &Dialog, rect: [f32; 4]) -> Option<usize> {
        (0..self.open.len())
            .find(|row| dialog.rect(&format!("other{:02}_n", row + 1)) == Some(rect))
    }
}

/// Row `row`'s `ui:item` in display pixels.
fn item(row: usize) -> [f32; 4] {
    let row = f32::from(u16::try_from(row).unwrap_or(u16::MAX));
    let [left, top] = to_display([ITEM_STEP.mul_add(row, LIST[0]) * TO_PAGE, LIST[1] * TO_PAGE]);
    let [width, height] = ITEM.map(|side| side * TO_PAGE * SCALE);
    [left, top, left + width, top + height]
}

#[expect(
    clippy::cast_precision_loss,
    reason = "a screen's time stays below 2^24 ms"
)]
pub(crate) const fn seconds(micros: Micros) -> f32 {
    (micros / 1_000) as f32 / 1_000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_arrows_wrap_at_the_ends_and_skip_locked_stories() {
        let mut screen = StoryScreen::new(0, vec![false, true, false, true, false]);
        assert_eq!(screen.focus, Some(1));
        for (key, row) in [
            (Input::Right, 3),
            (Input::Right, 1),
            (Input::Left, 3),
            (Input::Left, 1),
        ] {
            assert_eq!(screen.input(0, key), (Some(SystemSe::Focus), None));
            assert_eq!(screen.focus, Some(row));
        }
        let mut alone = StoryScreen::new(0, vec![false, true]);
        assert_eq!(alone.input(0, Input::Right), (None, None));
        assert_eq!(alone.focus, Some(1));
    }
}
