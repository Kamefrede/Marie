use scene::screen::Paint;
use scene::{Content, Ease, Layer, Micros, Tween};

use crate::dialog::{self, Buttons, Dialog};
use crate::title_screen::layer;
use crate::{Input, Pictures, SystemSe};

pub const SVG: &str = "screen/menu/menu.svg";
const CLOSE: Micros = 300_000;
const ORIGIN: [f32; 2] = [0.0, 0.0];
const FRAME: &str = "./frame.png";
const QLOAD_WORD: &str = "./qload_o.png";
/// In [`FRAME`]'s pixels.
const QLOAD_BOX: [f32; 4] = [424.0, 32.0, 528.0, 68.0];
const BARE_ROWS: f32 = 2.0;
/// The PC leaves the word bright with no quick save to load, where it does nothing.
const GREY: f32 = 0.3;
/// In `menu.svg`'s units.
const WORD_AT: [f32; 2] = [428.0, 36.0];
const WORD_WIDTH: f32 = 96.0;
const MENU_SCALE: f32 = 0.8;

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

    /// The PC's Load, Auto, Skip and Backlog are silent.
    const fn sound(self) -> Option<SystemSe> {
        match self {
            Self::Load | Self::Auto | Self::Skip | Self::Backlog => None,
            _ => Some(SystemSe::Ok),
        }
    }
}

pub struct Menu {
    quick_load: bool,
    dialog: Option<Dialog>,
    ready: Option<Dialog>,
    buttons: Buttons<Command>,
    opened: Option<Micros>,
    closed: Option<(Option<Command>, Micros)>,
    resident: Vec<(String, Layer)>,
    reported: Vec<String>,
}

#[derive(Default)]
pub struct Ahead {
    dialog: Option<Dialog>,
    held: Vec<(String, Layer)>,
    failed: Vec<String>,
    done: bool,
}

impl Ahead {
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

    pub fn layers(&self) -> impl Iterator<Item = &Layer> {
        self.held.iter().map(|(_, layer)| layer)
    }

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
    #[must_use]
    pub fn tap_targets(&self) -> Vec<(String, [f32; 4])> {
        self.dialog
            .iter()
            .flat_map(|dialog| dialog.boxes(ORIGIN))
            .map(|(id, rect)| (id.to_owned(), rect))
            .collect()
    }

    /// `Some(None)` is a close with no command.
    #[must_use]
    pub fn done(&self, time: Micros) -> Option<Option<Command>> {
        self.closed
            .filter(|(_, at)| time >= at + CLOSE)
            .map(|(command, _)| command)
    }

    #[must_use]
    pub fn leads_to(&self) -> Option<Command> {
        self.closed.and_then(|(command, _)| command)
    }

    pub fn layers(&self) -> impl Iterator<Item = &Layer> {
        self.resident.iter().map(|(_, layer)| layer)
    }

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

    /// The PC keeps only an Escape pressed before the pictures load.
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
        // The PC's focus pulse runs from the dialog's build, but its first drawn frame shows the focus whole.
        let (name, since) = self.buttons.state(command, time, true);
        let since = if self.opened == Some(time) { 0 } else { since };
        #[expect(
            clippy::cast_precision_loss,
            reason = "an animate's seconds, far below 2^24 us"
        )]
        let seconds = since as f32 / 1_000_000.0;
        (name, seconds)
    }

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

    /// The story shows through the bar, so the word is cut out and drawn again faint instead of covered.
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

    #[derive(Default)]
    struct Slow {
        asks: Vec<String>,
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
