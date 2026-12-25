//! The PC colours a route that is owned. Here a route is coloured once the 18+ script's locks are off.

use scene::screen::Paint;
use scene::{Layer, Micros, Tween};
use title::Route;

use crate::dialog::{Buttons, Dialog};
use crate::title_screen::layer;
use crate::{Input, Pictures, SystemSe};

const SVG: &str = "screen/route/route.svg";
const ORIGIN: [f32; 2] = [0.0, 0.0];
const CLOSE: &str = "close_btn";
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Close,
    Start(Option<Route>),
}

pub struct RouteScreen {
    dialog: Option<Dialog>,
    buttons: Buttons<Button>,
    open: Vec<Route>,
    reported: Vec<String>,
    layers: Vec<Layer>,
}

impl RouteScreen {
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

    /// The caller plays a start's own `ok`.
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

    #[must_use]
    pub fn tap_targets(&self) -> Vec<(String, [f32; 4])> {
        self.dialog
            .iter()
            .flat_map(|dialog| dialog.boxes(ORIGIN))
            .filter(|(id, _)| Button::from_id(id).is_some_and(|button| self.is_enabled(button)))
            .map(|(id, rect)| (id.to_owned(), rect))
            .collect()
    }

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

const fn press(button: Option<Button>) -> (Option<SystemSe>, Option<Command>) {
    match button {
        Some(Button::Close) => (Some(SystemSe::Cancel), Some(Command::Close)),
        Some(Button::Start(route)) => (None, Some(Command::Start(route))),
        None => (None, None),
    }
}
