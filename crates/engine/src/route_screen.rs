//! The route dialog New Game opens, `route/route.svg`, as the PC's `dcsRoute` runs it (`0x4f0540` to `0x4f0c13`;
//! research/route-select.md): New Game, one button a route, Close.
//!
//! The PC draws a route's coloured picture when it is owned. Here it is coloured once the 18+ script's locks are off.

use scene::screen::Paint;
use scene::{Layer, Micros, Tween};
use title::Route;

use crate::dialog::{Buttons, Dialog};
use crate::title_screen::layer;
use crate::{Input, Pictures, SystemSe};

const SVG: &str = "screen/route/route.svg";
const ORIGIN: [f32; 2] = [0.0, 0.0];
const CLOSE: &str = "close_btn";
/// The open and the close: `<effect class='overlap' mask='center1' type='system' time='0.5'>`, `center2` on the close
/// (`0x4f0b9a`, `0x4f0be5`).
pub const MASK_MS: u32 = 500;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Button {
    /// `None` is New Game's own button.
    Start(Option<Route>),
    Close,
}

impl Button {
    fn from_id(id: &str) -> Option<Self> {
        if id == CLOSE {
            return Some(Self::Close);
        }
        let name = id.strip_suffix("_chk")?;
        if name == "newgame" {
            return Some(Self::Start(None));
        }
        let route = Route::ALL.into_iter().find(|route| route.id() == name)?;
        Some(Self::Start(Some(route)))
    }
}

/// What an input asks of the screen's caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Close,
    /// The story starts, on this route or on none.
    Start(Option<Route>),
}

pub struct RouteScreen {
    dialog: Option<Dialog>,
    buttons: Buttons<Button>,
    open: Vec<Route>,
    /// What failed to load, reported once each.
    reported: Vec<String>,
    /// The layers last drawn, so their textures stay resident.
    layers: Vec<Layer>,
}

impl RouteScreen {
    /// The dialog as it opens at `time` with the routes of `open` lit: New Game takes the focus (`0x4f0bc6`).
    #[must_use]
    pub fn new(time: Micros, open: Vec<Route>) -> Self {
        let starts = Route::ALL.map(|route| Button::Start(Some(route)));
        let new_game = Button::Start(None);
        Self {
            dialog: None,
            buttons: Buttons::new(
                starts.into_iter().chain([new_game, Button::Close]),
                Some(new_game),
                time,
            ),
            open,
            reported: Vec::new(),
            layers: Vec::new(),
        }
    }

    /// Takes one input at `time`: the sound it plays and what it asks of the caller, which plays a start's own `ok`.
    pub fn input(&mut self, time: Micros, input: Input) -> (Option<SystemSe>, Option<Command>) {
        match input {
            Input::Hover { x, y } => {
                let over = self.at(x, y);
                let enters = self.buttons.hover(time, over);
                (enters.then_some(SystemSe::Mouseover), None)
            }
            Input::Back | Input::Forward | Input::Left | Input::Right => {
                let stops = self.stops();
                let moves = self.buttons.step(time, &stops, input.forward());
                (moves.then_some(SystemSe::Focus), None)
            }
            Input::Tap { x, y } => press(self.at(x, y)),
            Input::Confirm => press(self.buttons.focus()),
            Input::Cancel | Input::Menu => press(Some(Button::Close)),
            _ => (None, None),
        }
    }

    /// Every place a tap takes: an id and its hit box in display pixels.
    #[must_use]
    pub fn tap_targets(&self) -> Vec<(String, [f32; 4])> {
        self.dialog
            .iter()
            .flat_map(|dialog| dialog.boxes(ORIGIN))
            .filter(|(id, _)| Button::from_id(id).is_some_and(|button| self.is_enabled(button)))
            .map(|(id, rect)| (id.to_owned(), rect))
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
            for placed in dialog.resolve(|id| self.state(id, time)) {
                let Paint::Picture(href) = placed.paint else {
                    continue;
                };
                match pictures.screen_picture(&dialog.picture(href)) {
                    Ok(Some(picture)) => self.layers.push(layer(
                        &placed,
                        placed.rect,
                        Tween::constant(placed.opacity),
                        picture,
                    )),
                    Ok(None) => {}
                    Err(error) => failed.push(error),
                }
            }
        }
        for error in failed {
            if !self.reported.contains(&error) {
                missing.push((frame, format!("route screen: {error}")));
                self.reported.push(error);
            }
        }
        &self.layers
    }

    #[must_use]
    pub fn drawn(&self) -> &[Layer] {
        &self.layers
    }

    fn is_enabled(&self, button: Button) -> bool {
        match button {
            Button::Start(Some(route)) => self.open.contains(&route),
            Button::Start(None) | Button::Close => true,
        }
    }

    /// The button's drawn state: the check-buttons of what can start are checked, which draws them coloured.
    fn state(&self, id: &str, time: Micros) -> (&'static str, f32) {
        let Some(button) = Button::from_id(id) else {
            return ("off", 0.0);
        };
        let (name, since) = self.buttons.state(button, time, true);
        let name = match name {
            _ if button == Button::Close || !self.is_enabled(button) => name,
            "off_focus" => "on_focus",
            "off_over" => "on_over",
            "off_focusover" => "on_focusover",
            _ => "on",
        };
        (name, crate::story_screen::seconds(since))
    }

    /// The pad's stops in the file's order: a locked route takes no focus.
    fn stops(&self) -> Vec<Button> {
        self.dialog
            .iter()
            .flat_map(Dialog::tab_stops)
            .filter_map(Button::from_id)
            .filter(|button| self.is_enabled(*button))
            .collect()
    }

    fn at(&self, x: f32, y: f32) -> Option<Button> {
        let dialog = self.dialog.as_ref()?;
        dialog
            .hits(ORIGIN, x, y)
            .filter_map(Button::from_id)
            .find(|button| self.is_enabled(*button))
    }
}

/// A press on `button`: Close plays `cancel` (`0x4f07b4`).
const fn press(button: Option<Button>) -> (Option<SystemSe>, Option<Command>) {
    match button {
        Some(Button::Close) => (Some(SystemSe::Cancel), Some(Command::Close)),
        Some(Button::Start(route)) => (None, Some(Command::Start(route))),
        None => (None, None),
    }
}
