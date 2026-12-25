//! The menu, `menu/menu.svg`, as the PC opens it at a page wait (research/screens.md, "The menu, drawn"): a bar of
//! buttons over the story, which runs on under it. What a picked button does is the engine's.

use scene::screen::Paint;
use scene::{Content, Ease, Layer, Micros, Tween};

use crate::dialog::{self, Buttons, Dialog};
use crate::title_screen::layer;
use crate::{Input, Pictures, SystemSe};

pub const SVG: &str = "screen/menu/menu.svg";
/// The close fade: every menu window shares one alpha, `2^(-10 t / 300 ms)` (screens-8, frames 2181-2183).
const CLOSE: Micros = 300_000;
const ORIGIN: [f32; 2] = [0.0, 0.0];
/// The bar's picture, every button's word painted into it, and the focused quick load's word alone.
const FRAME: &str = "./frame.png";
const QLOAD_WORD: &str = "./qload_o.png";
/// The quick load's word in [`FRAME`], in its pixels: the word spans about x 430 to 522 and y 38 to 62.
const QLOAD_BOX: [f32; 4] = [424.0, 32.0, 528.0, 68.0];
/// The bar's rows just above and below the word, stretched over it.
const BARE_ROWS: f32 = 2.0;
/// What is left of the word while no quick save is there to load. Ours: the PC's looks alive and does nothing.
const GREY: f32 = 0.3;
/// Where `menu.svg` puts [`QLOAD_WORD`] and how wide, in its units, and what its root scales them by.
const WORD_AT: [f32; 2] = [428.0, 36.0];
const WORD_WIDTH: f32 = 96.0;
const MENU_SCALE: f32 = 0.8;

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
    /// Whether there is a quick save to load: without one the button is grey, and no input reaches it.
    quick_load: bool,
    dialog: Option<Dialog>,
    /// The dialog [`Ahead`] loaded, taken on the first draw.
    ready: Option<Dialog>,
    buttons: Buttons<Command>,
    /// The first frame every picture of the menu was loaded: it shows whole from there, no fade.
    opened: Option<Micros>,
    /// What closed it, none for Escape or a click under the bar, and when its close fade started.
    closed: Option<(Option<Command>, Micros)>,
    resident: Vec<(String, Layer)>,
    /// What failed to load, reported once each.
    reported: Vec<String>,
}

/// The menu's pictures, asked for from the story's first page wait on and held resident from then.
///
/// The menu opens on pictures already in (851,968 bytes, vita-checks-9). Once every one is in it asks no more.
#[derive(Default)]
pub struct Ahead {
    dialog: Option<Dialog>,
    held: Vec<(String, Layer)>,
    /// The pictures that failed, reported once and asked for no more.
    failed: Vec<String>,
    /// Every picture is in or failed: asked no more.
    done: bool,
}

impl Ahead {
    /// Asks for the pictures the menu's open shows: its first tab stop focused, the rest at rest. Failures join
    /// `missing`.
    pub fn ask(
        &mut self,
        frame: u64,
        pictures: &mut impl Pictures,
        missing: &mut Vec<(u64, String)>,
    ) {
        if self.done {
            return;
        }
        if self.dialog.is_none() {
            match Dialog::load(pictures, SVG) {
                Ok(Some(dialog)) => self.dialog = Some(dialog),
                Ok(None) => return,
                Err(error) => {
                    missing.push((frame, format!("menu ahead: {error}")));
                    self.done = true;
                    return;
                }
            }
        }
        let Some(dialog) = &self.dialog else {
            return;
        };
        let first = dialog.tab_stops().next();
        let mut paths: Vec<String> = Vec::new();
        let opening = |id: &str| {
            (
                if Some(id) == first {
                    "off_focus"
                } else {
                    "off"
                },
                0.0,
            )
        };
        for placed in dialog.resolve(opening) {
            let Paint::Picture(href) = placed.paint else {
                continue;
            };
            let path = dialog.picture(href);
            if !paths.contains(&path) {
                paths.push(path);
            }
        }
        let mut waiting = false;
        for path in paths {
            if self.failed.contains(&path) || self.held.iter().any(|(each, _)| *each == path) {
                continue;
            }
            match pictures.screen_picture(&path) {
                Ok(Some(picture)) => self.held.push((path, picture)),
                Ok(None) => waiting = true,
                Err(error) => {
                    missing.push((frame, format!("menu ahead: {error}")));
                    self.failed.push(path);
                }
            }
        }
        self.done = !waiting;
    }

    /// The pictures held resident.
    pub fn layers(&self) -> impl Iterator<Item = &Layer> {
        self.held.iter().map(|(_, layer)| layer)
    }

    /// A menu to open on the dialog `ahead` already loaded, or one that loads its own.
    #[must_use]
    pub fn open(ahead: Option<&Self>, quick_load: bool) -> Menu {
        Menu {
            quick_load,
            ready: ahead.and_then(|ahead| ahead.dialog.clone()),
            ..Menu::default()
        }
    }
}

impl Default for Menu {
    fn default() -> Self {
        Self {
            quick_load: true,
            dialog: None,
            ready: None,
            buttons: Buttons::new([], None, 0),
            opened: None,
            closed: None,
            resident: Vec::new(),
            reported: Vec::new(),
        }
    }
}

impl Menu {
    /// Every place a tap takes: an id and its hit box in display pixels.
    #[must_use]
    pub fn tap_targets(&self) -> Vec<(String, [f32; 4])> {
        self.dialog
            .iter()
            .flat_map(|dialog| dialog.boxes(ORIGIN))
            .map(|(id, rect)| (id.to_owned(), rect))
            .collect()
    }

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
                let over = over.filter(|&command| self.takes(command));
                self.buttons.hover(time, over);
                return None;
            }
            Input::Back | Input::Forward | Input::Left | Input::Right => {
                let stops: Vec<Command> = dialog
                    .tab_stops()
                    .filter_map(Command::of)
                    .filter(|&command| self.takes(command))
                    .collect();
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
            | Input::Shortcut(_)
            | Input::ScrollUp
            | Input::ScrollDown
            | Input::Press { .. }
            | Input::Cancel
            | Input::Menu
            | Input::PagePrev
            | Input::PageNext => {
                return None;
            }
        };
        if input == Input::Confirm && command.is_none()
            || command.is_some_and(|command| !self.takes(command))
        {
            return None;
        }
        self.closed = Some((command, time));
        command.map_or(Some(SystemSe::Check), Command::sound)
    }

    fn takes(&self, command: Command) -> bool {
        self.quick_load || command != Command::QLoad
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
            let loaded = self
                .ready
                .take()
                .map_or_else(|| Dialog::load(pictures, SVG), |dialog| Ok(Some(dialog)));
            match loaded {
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
        let word = (!self.quick_load).then_some(QLOAD_WORD);
        let shown = placed.iter().filter_map(|placed| match placed.paint {
            Paint::Picture(href) => Some(href),
            _ => None,
        });
        for href in shown.chain(word) {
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

    /// The bar, `frame`, with its quick load's word, the picture `word`, grey. The bar lets the story through, so nothing may lie over it: the
    /// word is cut out, the bare rows beside it fill the hole, and the word alone comes back faint.
    fn without_quick_load(&self, frame: Layer, word: &str, alpha: f32) -> Vec<Layer> {
        let Content::Picture(tiles) = &frame.content else {
            return vec![frame];
        };
        let [left, top, right, bottom] = QLOAD_BOX;
        let middle = f32::midpoint(top, bottom);
        let fill = |bare: f32, from: f32| {
            let stretch = (middle - top) / BARE_ROWS;
            let [scale_x, scale_y] = frame.scale;
            let [x, y] = frame.offset;
            Layer {
                scale: [scale_x, scale_y * stretch],
                offset: [x, stretch.mul_add(-bare, from).mul_add(scale_y, y)],
                content: Content::Part {
                    tiles: tiles.clone(),
                    part: [left, bare, right, bare + BARE_ROWS],
                },
                ..frame.clone()
            }
        };
        let above = fill(top - BARE_ROWS / 2.0, top);
        let below = fill(bottom - BARE_ROWS / 2.0, middle);
        let faint = self
            .resident
            .iter()
            .find(|(path, _)| *path == word)
            .map(|(_, picture)| Layer {
                scale: picture
                    .scale
                    .map(|scale| scale * WORD_WIDTH * dialog::SCALE * MENU_SCALE),
                offset: dialog::to_display(WORD_AT.map(|units| units * MENU_SCALE)),
                opacity: Tween::constant(GREY * alpha),
                ..picture.clone()
            });
        let holed = Layer {
            content: Content::Holed {
                tiles: tiles.clone(),
                hole: QLOAD_BOX,
            },
            ..frame.clone()
        };
        [holed, above, below].into_iter().chain(faint).collect()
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
                let shown = layer(
                    placed,
                    placed.rect,
                    Tween::constant(placed.opacity * alpha),
                    picture.clone(),
                );
                if self.quick_load || href != FRAME {
                    return Some(vec![shown]);
                }
                Some(self.without_quick_load(shown, &dialog.picture(QLOAD_WORD), alpha))
            })
            .flatten()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::{Ahead, SVG};
    use crate::Pictures;
    use scene::{Content, Layer};

    /// Gives the menu's SVG and each picture on its second ask, counting the asks.
    #[derive(Default)]
    struct Slow {
        asks: Vec<String>,
        /// The picture no file holds.
        absent: &'static str,
    }

    impl Pictures for Slow {
        fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
            Err(name.to_owned())
        }

        fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, crate::MaskError> {
            Err(crate::MaskError::Failed(name.to_owned()))
        }

        fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
            assert_eq!(path, SVG);
            Ok(Some(
                "<svg width='1024px' height='576px'>
                <image x='0' y='0' width='1024' height='60' xlink:href='./bar.png'/>
                <defs><image id='s_n' x='0' y='0' width='10' height='10' xlink:href='./save_n.png'/>
                <image id='s_f' x='0' y='0' width='10' height='10' xlink:href='./save_f.png'/></defs>
                <g id='s_normal'><use xlink:href='#s_n'/></g>
                <g id='s_focus'><use xlink:href='#s_f'/></g>
                <ui:button id='save_btn' tabstop='true' x='0' y='0' width='10' height='10' off='#s_normal'
                  off_focus='#s_focus'/>
                </svg>"
                    .to_owned(),
            ))
        }

        fn screen_picture(&mut self, path: &str) -> Result<Option<Layer>, String> {
            let before = self.asks.iter().filter(|each| *each == path).count();
            self.asks.push(path.to_owned());
            if path == self.absent {
                return Err(format!("no {path}"));
            }
            let layer = crate::text_layer(Content::fill([0, 0, 0, 255]));
            Ok((before > 0).then_some(layer))
        }
    }

    /// From the first page wait the menu asks for what its open shows, its first tab stop focused, holds each picture
    /// as it comes, and asks no more once all are in: they stay held for `Engine::textures`.
    #[test]
    fn the_menu_asked_ahead_holds_its_pictures_and_stops_asking() {
        let mut pictures = Slow::default();
        let mut ahead = Ahead::default();
        let mut missing = Vec::new();
        ahead.ask(0, &mut pictures, &mut missing);
        assert_eq!(ahead.layers().count(), 0);
        assert_eq!(
            pictures.asks,
            ["screen/menu/bar.dzi", "screen/menu/save_f.dzi"]
        );
        ahead.ask(1, &mut pictures, &mut missing);
        assert_eq!(ahead.layers().count(), 2);
        let asked = pictures.asks.len();
        ahead.ask(2, &mut pictures, &mut missing);
        assert_eq!(pictures.asks.len(), asked);
        assert_eq!(ahead.layers().count(), 2);
        assert!(missing.is_empty(), "{missing:?}");
    }

    /// A picture that failed is reported once while the others still load.
    #[test]
    fn the_menu_asked_ahead_reports_a_missing_picture_once() {
        let mut pictures = Slow {
            absent: "screen/menu/bar.dzi",
            ..Slow::default()
        };
        let mut ahead = Ahead::default();
        let mut missing = Vec::new();
        for frame in 0..3 {
            ahead.ask(frame, &mut pictures, &mut missing);
        }
        assert_eq!(missing.len(), 1, "{missing:?}");
        assert_eq!(ahead.layers().count(), 1);
    }
}
