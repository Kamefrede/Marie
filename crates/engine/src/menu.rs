//! The menu, `menu/menu.svg`, as the PC opens it at a page wait (research/screens.md, "The menu, drawn"): a bar of
//! buttons over the story, which runs on under it. What a picked button does is the engine's.

use scene::screen::Paint;
use scene::{Ease, Layer, Micros, Tween};

use crate::dialog::{Buttons, Dialog};
use crate::title_screen::layer;
use crate::{Input, Pictures, SystemSe};

pub const SVG: &str = "screen/menu/menu.svg";
/// The close fade: every menu window shares one alpha, `2^(-10 t / 300 ms)` (screens-8, frames 2181-2183).
const CLOSE: Micros = 300_000;
const ORIGIN: [f32; 2] = [0.0, 0.0];

/// A menu button, from its `<name>_btn` id, in the bar's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Save,
    Load,
    QSave,
    QLoad,
    Auto,
    Voice,
    Skip,
    Backlog,
    Config,
    Title,
}

impl Command {
    const ALL: [(Self, &'static str); 10] = [
        (Self::Save, "save_btn"),
        (Self::Load, "load_btn"),
        (Self::QSave, "qsave_btn"),
        (Self::QLoad, "qload_btn"),
        (Self::Auto, "auto_btn"),
        (Self::Voice, "voice_btn"),
        (Self::Skip, "skip_btn"),
        (Self::Backlog, "backlog_btn"),
        (Self::Config, "config_btn"),
        (Self::Title, "title_btn"),
    ];

    fn of(id: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .find(|(_, each)| *each == id)
            .map(|(command, _)| *command)
    }

    #[must_use]
    pub fn id(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|(each, _)| *each == self)
            .map_or("", |(_, id)| id)
    }

    /// The sound its click plays as the close starts (screens-8, screens-10, screens-11): the PC's Load, Auto, Skip and
    /// Backlog are silent. Voice and quick load were not seen: `ok` is assumed.
    const fn sound(self) -> Option<SystemSe> {
        match self {
            Self::Load | Self::Auto | Self::Skip | Self::Backlog => None,
            _ => Some(SystemSe::Ok),
        }
    }
}

pub struct Menu {
    dialog: Option<Dialog>,
    buttons: Buttons<Command>,
    /// The first frame every picture of the menu was loaded: it shows whole from there, no fade.
    opened: Option<Micros>,
    /// What closed it, none for Escape or a click under the bar, and when its close fade started.
    closed: Option<(Option<Command>, Micros)>,
    resident: Vec<(String, Layer)>,
    /// What failed to load, reported once each.
    reported: Vec<String>,
}

impl Default for Menu {
    fn default() -> Self {
        Self {
            dialog: None,
            buttons: Buttons::new([], None, 0),
            opened: None,
            closed: None,
            resident: Vec::new(),
            reported: Vec::new(),
        }
    }
}

impl Menu {
    /// The command it closed with, once its close fade has ended by `time`: `Some(None)` for a close with none.
    #[must_use]
    pub fn done(&self, time: Micros) -> Option<Option<Command>> {
        self.closed
            .filter(|(_, at)| time >= at + CLOSE)
            .map(|(command, _)| command)
    }

    /// The command the menu closes with, known from the click while its close fade runs.
    #[must_use]
    pub fn leads_to(&self) -> Option<Command> {
        self.closed.and_then(|(command, _)| command)
    }

    /// The pictures the menu holds resident.
    pub fn layers(&self) -> impl Iterator<Item = &Layer> {
        self.resident.iter().map(|(_, layer)| layer)
    }

    /// The menu's alpha at `time`: 1 from its first drawn frame, then `2^(-10 t / 300 ms)` from the close.
    #[must_use]
    pub fn alpha(&self, time: Micros) -> f32 {
        if self.opened.is_none() {
            return 0.0;
        }
        self.closed.map_or(1.0, |(_, at)| {
            Tween {
                start: at,
                duration: CLOSE,
                from: 1.0,
                to: 0.0,
                ease: Ease::OutExpo,
            }
            .at(time)
        })
    }

    /// Takes one input at `time`; returns the sound it plays. Input once the close has started is dropped. Escape,
    /// the menu's own button and a click under the bar close it with no command; input before the pictures load
    /// waits for nothing, as the PC keeps only an Escape then.
    pub fn input(&mut self, time: Micros, input: Input) -> Option<SystemSe> {
        if self.closed.is_some() {
            return None;
        }
        if matches!(input, Input::Cancel | Input::Menu) {
            self.closed = Some((None, time));
            return Some(SystemSe::Check);
        }
        let dialog = self.dialog.as_ref()?;
        self.opened?;
        let command = match input {
            Input::Hover { x, y } => {
                let over = dialog.hits(ORIGIN, x, y).find_map(Command::of);
                self.buttons.hover(time, over);
                return None;
            }
            Input::Back | Input::Forward | Input::Left | Input::Right => {
                let stops: Vec<Command> = dialog.tab_stops().filter_map(Command::of).collect();
                let moves = self.buttons.step(time, &stops, input.forward());
                return moves.then_some(SystemSe::Focus);
            }
            Input::Tap { x, y } => {
                let mut hits = dialog.hits(ORIGIN, x, y);
                let hit = hits.next()?;
                if hit == "close_btn" {
                    None
                } else {
                    Command::of(hit)
                }
            }
            Input::Confirm => self.buttons.focus(),
            Input::Skip
            | Input::Hide
            | Input::Auto
            | Input::Voice
            | Input::Press { .. }
            | Input::Cancel
            | Input::Menu
            | Input::PagePrev
            | Input::PageNext => {
                return None;
            }
        };
        if input == Input::Confirm && command.is_none() {
            return None;
        }
        self.closed = Some((command, time));
        command.map_or(Some(SystemSe::Check), Command::sound)
    }

    fn state(&self, id: &str, time: Micros) -> (&'static str, f32) {
        let Some(command) = Command::of(id) else {
            return ("off", 0.0);
        };
        // The focus pulse runs from the SVG's build, not from the first drawn frame, which shows it whole (screens-8:
        // frames 2168-2180 fit a phase 305 ms before frame 2167, which draws 1).
        let (name, since) = self.buttons.state(command, time, true);
        let since = if self.opened == Some(time) { 0 } else { since };
        #[expect(
            clippy::cast_precision_loss,
            reason = "an animate's seconds, far below 2^24 us"
        )]
        let seconds = since as f32 / 1_000_000.0;
        (name, seconds)
    }

    /// Loads what `time` shows and returns its layers over the story; `opens` is set on the frame it first shows,
    /// the PC's `setFocus`. Failures join `missing` once.
    pub fn draw(
        &mut self,
        frame: u64,
        time: Micros,
        pictures: &mut impl Pictures,
        missing: &mut Vec<(u64, String)>,
    ) -> (Vec<Layer>, bool) {
        let mut report = |reported: &mut Vec<String>, error: String| {
            if !reported.contains(&error) {
                missing.push((frame, format!("menu: {error}")));
                reported.push(error);
            }
        };
        if self.dialog.is_none() {
            match Dialog::load(pictures, SVG) {
                Ok(Some(dialog)) => {
                    let stops: Vec<Command> = dialog.tab_stops().filter_map(Command::of).collect();
                    self.buttons =
                        Buttons::new(stops.iter().copied(), stops.first().copied(), time);
                    self.dialog = Some(dialog);
                }
                Ok(None) => return (Vec::new(), false),
                Err(error) => {
                    report(&mut self.reported, error);
                    return (Vec::new(), false);
                }
            }
        }
        let Some(dialog) = &self.dialog else {
            return (Vec::new(), false);
        };
        let placed = dialog.resolve(|id| self.state(id, time));
        let mut waiting = false;
        let mut resident = Vec::new();
        for placed in &placed {
            let Paint::Picture(href) = placed.paint else {
                continue;
            };
            let path = dialog.picture(href);
            if resident.iter().any(|(loaded, _)| *loaded == path) {
                continue;
            }
            match pictures.screen_picture(&path) {
                Ok(Some(picture)) => resident.push((path, picture)),
                Ok(None) => waiting = true,
                Err(error) => report(&mut self.reported, error),
            }
        }
        let opens = !waiting && self.opened.is_none();
        if opens {
            self.opened = Some(time);
        }
        self.resident = resident;
        (self.layers_at(time), opens)
    }

    /// The menu's layers as they show at `time`, a time the last [`Menu::draw`]'s frame shows.
    #[must_use]
    pub fn layers_at(&self, time: Micros) -> Vec<Layer> {
        let (Some(dialog), Some(_)) = (&self.dialog, self.opened) else {
            return Vec::new();
        };
        let placed = dialog.resolve(|id| self.state(id, time));
        let alpha = self.alpha(time);
        placed
            .iter()
            .filter_map(|placed| {
                let Paint::Picture(href) = placed.paint else {
                    return None;
                };
                let path = dialog.picture(href);
                let (_, picture) = self.resident.iter().find(|(loaded, _)| *loaded == path)?;
                Some(layer(
                    placed,
                    placed.rect,
                    Tween::constant(placed.opacity * alpha),
                    picture.clone(),
                ))
            })
            .collect()
    }
}
