//! Extra, `extra/extra.svg`: four tabs and a close button over the title (research/screens.md, "Extra on the PC, read
//! from a run's draw list").
//!
//! On the CG and movie tabs the grid of [`crate::extra_grid`] shows with `extra/cg.svg`'s arrows.
//!
//! The title stays drawn under it, then a black quad, then the frame. A tab's change fades the page over 0.3 s,
//! silent; close, Escape and Circle leave with `cancel`.

use gfx::Blend;
use saves::system::System;
use scene::screen::Paint;
use scene::{Content, Ease, Layer, Micros, Tween};

use crate::dialog::{Buttons, Dialog, Edit, SCALE, to_display};
use crate::extra::{self, Gallery};
use crate::extra_grid::{self, Entry, Grid, Pick, Picture, Quad, Slide};
use crate::extra_music::Music;
use crate::title_screen::layer;
use crate::{Audio, Input, Pictures, SystemSe};

pub const SVG: &str = "screen/extra/extra.svg";
/// The CG and movie tabs' page: the arrows (the movie tab opens it again, extra-2).
pub const GRID_SVG: &str = "screen/extra/cg.svg";
/// The open and the close: `mask_tick time 0.5` (extra-3, 26.03 s and 69.24 s).
pub const MASK_MS: u32 = 500;
/// A tab's change: the exe's `<effect class='overlap' time='0.3'>` (`0x722f58`, pushed at `0x57b149`), which has no mask.
pub const TAB_FADE_MS: u32 = 300;
/// The title's track fades out over this as Extra opens (`ds_stop` 0.3 s after `sound stop`, extra-3).
pub const MUSIC_OUT_S: f32 = 0.3;
/// A page turn's slide: `expo` (curve `0x63f860`) over 300 ms (extra-8).
const SLIDE: Micros = 300_000;
/// The pointer's tile's cursor: `expo` in over 300 ms (extra-3 locked, tween at frame 835), drawn over the focus's.
const HOVER: Micros = 300_000;
/// The cursor's pulse, 0x7f to 0xfe: each half a 1 s sine in-out, sampled a frame late, and running on across a tab's
/// change (extra-2, frames 1150 to 1227: evidence/extra-10/pulse.txt).
const PULSE_HALF: Micros = 1_000_000;
/// A click's move of the focus: its cursor rises `expo` from where it was to 0xfe over 500 ms, then pulses on from
/// that peak (extra-3 locked, frames 840 to 851).
const RISE: Micros = 500_000;
const ORIGIN: [f32; 2] = [0.0, 0.0];
const CLOSE: &str = "close_btn";
const PREV: &str = "pageprev_btn";
const NEXT: &str = "pagenext_btn";
/// The 1280x720 frame the grid is placed in, to the page's 1024x576 units.
const TO_PAGE: f32 = 1024.0 / 1280.0;
const HEADER: [f32; 4] = [0.0, 96.0, 1228.0, 48.0];
const FOOTER: [f32; 4] = [0.0, 656.0, 324.0, 52.0];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Cg,
    Movie,
    Scene,
    Music,
}

impl Tab {
    const ALL: [(Self, &'static str); 4] = [
        (Self::Cg, "tab_cg_opt"),
        (Self::Movie, "tab_movie_opt"),
        (Self::Scene, "tab_scene_opt"),
        (Self::Music, "tab_music_opt"),
    ];

    fn of(id: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .find(|(_, each)| *each == id)
            .map(|(tab, _)| *tab)
    }

    fn id(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|(tab, _)| *tab == self)
            .map_or(CLOSE, |(_, id)| id)
    }

    /// The tabs in their order: with the 18+ scenes off there is no scene tab, as it replays nothing else.
    fn shown(adult_scenes: bool) -> impl Iterator<Item = (Self, &'static str)> {
        Self::ALL
            .into_iter()
            .filter(move |(tab, _)| adult_scenes || *tab != Self::Scene)
    }

    /// The tab L (`up` false) or R turns to, wrapping as the tabs sit.
    fn turned(self, up: bool, adult_scenes: bool) -> Self {
        let tabs: Vec<Self> = Self::shown(adult_scenes).map(|(tab, _)| tab).collect();
        let at = tabs.iter().position(|tab| *tab == self).unwrap_or(0);
        let count = tabs.len();
        tabs[if up { at + 1 } else { at + count - 1 } % count]
    }

    /// The grid this tab shows, by place in [`ExtraScreen`]'s grids, and its header and footer pictures.
    const fn grid(self) -> Option<(usize, &'static str, &'static str)> {
        match self {
            Self::Cg => Some((0, "cg_text01", "cg_text02")),
            Self::Movie => Some((1, "movie_text01", "movie_text02")),
            Self::Scene => Some((2, "scene_text01", "scene_text02")),
            Self::Music => None,
        }
    }
}

/// How far the music tab moves left to stand where the scene tab was.
const TAB_STEP: u32 = 296;

/// `extra.svg` without the scene tab: the music tab takes its place, so the row has no hole.
pub(crate) fn without_scene_tab(mut svg: String) -> String {
    if let Some(start) = svg.find("<ui:button id='tab_scene_opt'")
        && let Some(len) = svg[start..].find("/>")
    {
        svg.replace_range(start..start + len + 2, "");
    }
    for tag in ["<image id='tab_music_", "<ui:button id='tab_music_opt'"] {
        let mut from = 0;
        while let Some(start) = svg[from..].find(tag).map(|at| from + at) {
            from = start + tag.len();
            let Some(value) = svg[from..].find(" x='").map(|at| from + at + 4) else {
                break;
            };
            let Some(len) = svg[value..].find('\'') else {
                break;
            };
            if let Ok(x) = svg[value..value + len].parse::<u32>() {
                let moved = x.saturating_sub(TAB_STEP).to_string();
                svg.replace_range(value..value + len, &moved);
            }
        }
    }
    svg
}

/// What an input asks of the screen's caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    /// Another tab shows: the caller fades it in over [`TAB_FADE_MS`].
    Switched,
    Close,
    /// The CG viewer opens over Extra: the caller sweeps it in through [`VIEWER_MASK`] over [`MASK_MS`].
    View,
    /// The viewer shows its next variant: the caller fades it in over [`MASK_MS`], no mask.
    Stepped,
    /// The viewer closes back to the grid through [`VIEWER_MASK`] over [`MASK_MS`].
    Unview,
    /// A movie opens over Extra: the caller sweeps it in through [`MOVIE_IN_MASK`] over [`MASK_MS`].
    Play,
    /// The movie ends back to the grid through [`MOVIE_OUT_MASK`] over [`MASK_MS`].
    Unplay,
    /// The scene tab's row replays: the caller closes Extra and the title and starts the row's label.
    Replay(usize),
}

/// A movie's open and close masks (extra-3 unlocked-2: `center1` in, `center2` out, 0.5 s each).
pub const MOVIE_IN_MASK: &str = "center1";
pub const MOVIE_OUT_MASK: &str = "center2";

/// A movie of the movie tab playing full screen: its name, when it opened, and when it ends once its layer has told.
struct Playing {
    name: String,
    since: Micros,
    end: Option<Micros>,
}

/// The CG viewer's open and close mask (extra-3 unlocked-1 and unlocked-2: `lrp`, 0.5 s each).
pub const VIEWER_MASK: &str = "lrp";

/// The CG viewer: a row's seen variants, the shown one, and when the last mask or fade began, during which a click
/// is dropped.
struct Viewer {
    variants: Vec<String>,
    shown: usize,
    since: Micros,
    /// How far the picture is moved up, in 1280x720 frame units: [`PAN_REST`] at the open, 0 to [`PAN_MAX`].
    pan: f32,
    /// A press's display x and y and the pan then, while the button is down.
    drag: Option<(f32, f32, f32)>,
}

/// The viewer's 4:3 picture, 1280x960 in the 1280x720 frame, drawn from y -76.8 at the open (extra-3 unlocked-2,
/// draws 10 and 11).
const PAN_REST: f32 = 76.8;
/// The drag's clamp: 0 to the picture's height less the view's (`0x66ff20`).
const PAN_MAX: f32 = 960.0 - 720.0;
/// A pad press's move: a quarter of the range. The PC's handler takes no keys (`0x66f5b0`), so the step is ours.
const PAN_STEP: f32 = PAN_MAX / 4.0;
/// Display pixels to 1280x720 frame units.
const TO_FRAME: f32 = 1280.0 / 960.0;
/// A lift steps when it lands this close to its press, squared, in 1280x720 frame units: `0x66f9c8` posts code 11 while
/// the squared travel is below the float 16.0 at `0x7a325c`; a drag of 4 units or more pans only.
const STEP_TRAVEL_SQUARED: f32 = 16.0;

/// A page turn: its start, the page it left, and whether it went to the next.
#[derive(Clone, Copy)]
struct Turn {
    start: Micros,
    from: usize,
    next: bool,
}

pub struct ExtraScreen {
    pub tab: Tab,
    /// Whether the 18+ scenes are on: their pictures are listed and the scene tab shows.
    adult_scenes: bool,
    frame: Option<Dialog>,
    arrows: Option<Dialog>,
    /// `extra.svg`'s buttons, then `cg.svg`'s.
    ids: Vec<String>,
    /// The focus and the pointer, by place in `ids`; no focus while the grid's cursor holds it.
    buttons: Buttons<usize>,
    /// The CG tab's grid, the movie tab's, then the scene tab's: each keeps its own page.
    grids: [Grid; 3],
    percents: [u32; 3],
    /// When the cursor's pulse starts, `None` while a button holds the focus.
    cursor: Option<Micros>,
    /// A click's rise of the focus's cursor: when it began and the alpha it began from.
    rise: Option<(Micros, f32)>,
    /// The tile the pointer last entered on the shown page and when: its cursor stays as the pointer leaves for a
    /// button (extra-3 locked, 43.8 s; unlocked-2, 39.9 s) and goes with the tab or the page.
    hover: Option<(usize, Micros)>,
    turn: Option<Turn>,
    /// The layers last drawn, so their pictures stay resident while the screen is open.
    drawn: Vec<Layer>,
    /// The thumbnails of the shown page's neighbours, asked for ahead and kept resident so a slide never waits.
    ahead: Vec<Layer>,
    /// The tab and page whose neighbours [`Self::ahead`] holds whole: no draw asks for them again.
    ahead_whole: Option<(Tab, usize)>,
    reported: Vec<String>,
    /// Each CG row's seen variants, the viewer's steps.
    seen_variants: Vec<Vec<String>>,
    viewer: Option<Viewer>,
    /// The movie tab's names, in its tiles' order.
    movies: Vec<String>,
    playing: Option<Playing>,
    music: Music,
}

impl ExtraScreen {
    /// Every place a tap takes: an id and its hit box in display pixels.
    #[must_use]
    pub fn tap_targets(&self) -> Vec<(String, [f32; 4])> {
        if self.viewer.is_some() {
            return vec![("viewer".to_owned(), [0.0, 0.0, 960.0, 544.0])];
        }
        let arrows = self
            .grid()
            .filter(|grid| grid.pages() > 1)
            .and(self.arrows.as_ref());
        let buttons = arrows
            .into_iter()
            .chain(&self.frame)
            .flat_map(|dialog| dialog.boxes(ORIGIN))
            .map(|(id, rect)| (id.to_owned(), rect));
        let tiles = self
            .grid()
            .into_iter()
            .flat_map(|grid| 0..grid.shown().len())
            .map(|at| {
                let [left, top, width, height] = extra_grid::thumbnail(at);
                let [left, top] = to_display([left * TO_PAGE, top * TO_PAGE]);
                let [width, height] = [width, height].map(|size| size * TO_PAGE * SCALE);
                (format!("tile{at}"), [left, top, left + width, top + height])
            });
        let music = (self.tab == Tab::Music)
            .then(|| self.music.tap_targets())
            .into_iter()
            .flatten();
        buttons.chain(tiles).chain(music).collect()
    }

    /// The CG tab shows first (extra-3), each grid from `gallery` and what `system` marks seen.
    #[must_use]
    pub fn new(time: Micros, gallery: &Gallery, system: &System, adult_scenes: bool) -> Self {
        let rows = gallery.cgs_shown(adult_scenes);
        let seen = |name: &String| system.seen.contains(name);
        let cgs = rows
            .iter()
            .map(|variants| Entry {
                thumbnail: variants[0].clone(),
                variants: variants.len(),
                seen: variants.iter().any(seen),
            })
            .collect();
        let movies: Vec<Entry> = gallery
            .movies
            .iter()
            .map(|movie| Entry {
                thumbnail: movie.clone(),
                variants: 0,
                seen: seen(movie),
            })
            .collect();
        let movies_seen = movies.iter().filter(|entry| entry.seen).count();
        let scenes: Vec<Entry> = gallery
            .scenes
            .iter()
            .map(|scene| Entry {
                thumbnail: scene.picture.clone(),
                variants: 0,
                seen: extra::scene_open(system, &scene.label),
            })
            .collect();
        let scenes_seen = scenes.iter().filter(|entry| entry.seen).count();
        let seen_variants = rows
            .iter()
            .map(|variants| variants.iter().filter(|name| seen(name)).cloned().collect())
            .collect();
        Self {
            tab: Tab::Cg,
            adult_scenes,
            frame: None,
            arrows: None,
            ids: Vec::new(),
            buttons: Buttons::new([], None, 0),
            percents: [
                extra::percent(system, rows),
                percent(movies_seen, movies.len()),
                percent(scenes_seen, scenes.len()),
            ],
            grids: [Grid::new(cgs), Grid::new(movies), Grid::new(scenes)],
            // The PC's pulse at the grid's focus is at its peak, falling: its trough comes 0.8 to 1.0 s after
            // `setFocus 0 CGLIST` (extra-2 and extra-3 locked; evidence/extra-10/report.md).
            cursor: Some(time.saturating_sub(PULSE_HALF)),
            rise: None,
            hover: None,
            turn: None,
            drawn: Vec::new(),
            ahead: Vec::new(),
            ahead_whole: None,
            reported: Vec::new(),
            seen_variants,
            viewer: None,
            movies: gallery.movies.clone(),
            playing: None,
            music: Music::new(gallery.music.clone()),
        }
    }

    /// Extra as a replay's end opens it (title.nut's `restoreScene`): the scene tab, the focus on tile `row`. When the 18+
    /// scenes were turned off inside the replay, it opens as [`Self::new`] does.
    #[must_use]
    pub fn restore(
        time: Micros,
        gallery: &Gallery,
        system: &System,
        row: usize,
        adult_scenes: bool,
    ) -> Self {
        let mut screen = Self::new(time, gallery, system, adult_scenes);
        if !adult_scenes {
            return screen;
        }
        screen.tab = Tab::Scene;
        screen.grids[2].page = row / extra_grid::PER_PAGE;
        screen.grids[2].cursor = row % extra_grid::PER_PAGE;
        screen
    }

    fn load(&mut self, pictures: &mut impl Pictures) -> Result<bool, String> {
        if self.tab == Tab::Music && !self.music.load(pictures)? {
            return Ok(false);
        }
        if self.frame.is_some() && self.arrows.is_some() {
            return Ok(true);
        }
        let (Some(frame), Some(arrows)) = (
            if self.adult_scenes {
                Dialog::load(pictures, SVG)?
            } else {
                Dialog::load_edited(pictures, SVG, Edit::NoSceneTab)?
            },
            Dialog::load(pictures, GRID_SVG)?,
        ) else {
            return Ok(false);
        };
        self.ids = frame
            .button_ids()
            .chain(arrows.button_ids())
            .map(str::to_owned)
            .collect();
        self.buttons.resize(0..self.ids.len(), 0);
        self.frame = Some(frame);
        self.arrows = Some(arrows);
        Ok(true)
    }

    fn key(&self, id: &str) -> Option<usize> {
        self.ids.iter().position(|each| each == id)
    }

    /// The shown tab's grid.
    fn grid(&self) -> Option<&Grid> {
        self.tab.grid().map(|(at, ..)| &self.grids[at])
    }

    fn hit(&self, x: f32, y: f32) -> Option<String> {
        let arrows = self
            .grid()
            .filter(|grid| grid.pages() > 1)
            .and(self.arrows.as_ref())
            .and_then(|arrows| arrows.hits(ORIGIN, x, y).next());
        arrows
            .or_else(|| self.frame.as_ref()?.hits(ORIGIN, x, y).next())
            .map(str::to_owned)
    }

    /// The shown page's tile under display point `x`, `y`.
    fn tile(&self, x: f32, y: f32) -> Option<usize> {
        let grid = self.grid()?;
        (0..grid.shown().len()).find(|&at| {
            let [left, top, width, height] = extra_grid::thumbnail(at);
            let [left, top] = to_display([left * TO_PAGE, top * TO_PAGE]);
            let [width, height] = [width, height].map(|size| size * TO_PAGE * SCALE);
            (left..left + width).contains(&x) && (top..top + height).contains(&y)
        })
    }

    /// The pad's stops in file order: the tabs, then close.
    fn stops(&self) -> Vec<usize> {
        Tab::shown(self.adult_scenes)
            .map(|(_, id)| id)
            .chain([CLOSE])
            .filter_map(|id| self.key(id))
            .collect()
    }

    /// Takes one input at `time`: the sound it plays and what it asks of the caller.
    pub fn input(&mut self, time: Micros, input: Input) -> (Option<SystemSe>, Option<Command>) {
        if self.viewer.is_some() {
            return self.view_input(time, input);
        }
        if self.playing.is_some() {
            return (None, self.play_input(input));
        }
        if self.tab == Tab::Music
            && let Some(sound) = self.music.input(time, input)
        {
            if !matches!(input, Input::Hover { .. }) {
                self.buttons.set(time, None, None);
            }
            return (sound, None);
        }
        let id = match input {
            Input::Hover { x, y } => {
                if let Some(tile) = self.tile(x, y) {
                    self.buttons.hover(time, None);
                    self.hover_tile(time, tile);
                    // Silent, the focus left where it is (extra-3 locked, 39.67 s).
                    return (None, None);
                }
                let over = self.hit(x, y).and_then(|id| self.key(&id));
                // `mouseover.ogg` on the hover (extra-3).
                let enters = self.buttons.hover(time, over);
                return (enters.then_some(SystemSe::Mouseover), None);
            }
            Input::Back | Input::Forward | Input::Left | Input::Right => {
                return (self.step(time, input).then_some(SystemSe::Focus), None);
            }
            Input::PagePrev | Input::PageNext if self.grid().is_some() => {
                self.turn_page(time, input == Input::PageNext);
                return (None, None);
            }
            Input::PagePrev | Input::PageNext => {
                let next = input == Input::PageNext;
                Some(self.tab.turned(next, self.adult_scenes).id().to_owned())
            }
            Input::Tap { x, y } => {
                if let Some(tile) = self.tile(x, y) {
                    self.focus_tile(time, tile);
                    return self.open_viewer(time);
                }
                self.hit(x, y)
            }
            Input::Confirm if self.cursor.is_some() && self.grid().is_some() => {
                return self.open_viewer(time);
            }
            Input::Confirm => self
                .buttons
                .focus()
                .and_then(|key| self.ids.get(key).cloned()),
            Input::Cancel => return (Some(SystemSe::Cancel), Some(Command::Close)),
            Input::Skip
            | Input::Hide
            | Input::Auto
            | Input::Voice
            | Input::Press { .. }
            | Input::Shortcut(_)
            | Input::ScrollUp
            | Input::ScrollDown
            | Input::Menu => None,
        };
        let Some(id) = id else {
            return (None, None);
        };
        self.press(time, &id)
    }

    fn grid_cursor(&self) -> Option<usize> {
        self.grid().map(|grid| grid.cursor)
    }

    fn grid_mut(&mut self) -> Option<&mut Grid> {
        self.tab.grid().map(|(at, ..)| &mut self.grids[at])
    }

    /// Puts the pointer's cursor on tile `at` from `time` when it entered there; another tile than the focus's restarts
    /// the focus's pulse (extra-3 locked: the pulse's tweens rebuilt at frame 835, the hover's).
    fn hover_tile(&mut self, time: Micros, at: usize) {
        if self.hover.is_some_and(|(tile, _)| tile == at) {
            return;
        }
        self.hover = Some((at, time));
        if self.cursor.is_some() && self.grid_cursor() != Some(at) {
            self.cursor = Some(time);
            self.rise = None;
        }
    }

    /// Puts the focus on tile `at` from a click at `time`: when it moved there, its cursor rises from its alpha then to
    /// the pulse's peak over [`RISE`] and pulses on from there.
    fn focus_tile(&mut self, time: Micros, at: usize) {
        let moved = self.grid_cursor() != Some(at) || self.cursor.is_none();
        let from = self.cursor_alpha(time).unwrap_or(0.0);
        if let Some(grid) = self.grid_mut() {
            grid.cursor = at;
        }
        self.buttons.set(time, None, None);
        if moved {
            self.rise = Some((time, from));
            self.cursor = Some((time + RISE).saturating_sub(PULSE_HALF));
        }
    }

    /// The focus's cursor's alpha at `time`, `None` while a button holds the focus or before its pulse starts.
    fn cursor_alpha(&self, time: Micros) -> Option<f32> {
        let from = self.cursor?;
        if let Some((start, alpha)) = self.rise
            && time < start + RISE
        {
            let tween = Tween {
                start,
                duration: RISE,
                from: alpha,
                to: 1.0,
                ease: Ease::OutExpo,
            };
            return Some(tween.at(time).min(1.0));
        }
        (time >= from).then(|| pulse(time - from))
    }

    /// A pick on the cursor's tile: a locked one plays `error.ogg` and an unlocked one `ok.ogg` (extra-3).
    /// A pick on the cursor's tile: an unlocked CG row opens the viewer on its first seen variant with `ok`; any
    /// other pick sounds as [`Self::pick`] does.
    fn open_viewer(&mut self, time: Micros) -> (Option<SystemSe>, Option<Command>) {
        let sound = self.pick();
        if let (Tab::Movie, Some(Pick::Unlocked(row))) = (self.tab, self.grid().map(Grid::pick))
            && let Some(name) = self.movies.get(row)
        {
            self.playing = Some(Playing {
                name: name.clone(),
                since: time,
                end: None,
            });
            self.music.hold_for_movie(time);
            return (Some(SystemSe::Ok), Some(Command::Play));
        }
        if let (Tab::Scene, Some(Pick::Unlocked(row))) = (self.tab, self.grid().map(Grid::pick)) {
            return (None, Some(Command::Replay(row)));
        }
        let (Tab::Cg, Some(Pick::Unlocked(row))) = (self.tab, self.grid().map(Grid::pick)) else {
            return (Some(sound), None);
        };
        let variants = self.seen_variants.get(row).cloned().unwrap_or_default();
        if variants.is_empty() {
            return (Some(sound), None);
        }
        self.music.stop_now();
        self.viewer = Some(Viewer {
            variants,
            shown: 0,
            since: time,
            pan: PAN_REST,
            drag: None,
        });
        (Some(SystemSe::Ok), Some(Command::View))
    }

    /// The viewer's input, as the exe's handler `0x66f5b0` takes it: a click or Confirm steps to the next seen variant
    /// with `ok` (code 11, `0x66f4a0`); past the last one it posts code 10, which closes with `cancel` as the right
    /// click's code 2 does (`0x66f5e0`); Circle closes the same. Inside a running mask or fade a click is dropped.
    fn view_input(&mut self, time: Micros, input: Input) -> (Option<SystemSe>, Option<Command>) {
        let Some(viewer) = &mut self.viewer else {
            return (None, None);
        };
        let running = time < viewer.since + Micros::from(MASK_MS) * 1_000;
        let dragged = match input {
            Input::Tap { x, y } => viewer.drag.take().is_some_and(|(from_x, from_y, _)| {
                let across = (x - from_x) * TO_FRAME;
                let down = (y - from_y) * TO_FRAME;
                across.mul_add(across, down * down) >= STEP_TRAVEL_SQUARED
            }),
            _ => false,
        };
        match input {
            Input::Press { x, y } => {
                viewer.drag = Some((x, y, viewer.pan));
                (None, None)
            }
            Input::Hover { y, .. } => {
                if let Some((_, from, pan)) = viewer.drag {
                    viewer.pan = (from - y).mul_add(TO_FRAME, pan).clamp(0.0, PAN_MAX);
                }
                (None, None)
            }
            // A drag's lift is no step (`0x66fec0` keeps the press, `0x66f9c8` measures the lift against it).
            Input::Tap { .. } if dragged => (None, None),
            Input::Back | Input::Forward => {
                let step = if input == Input::Back {
                    -PAN_STEP
                } else {
                    PAN_STEP
                };
                viewer.pan = (viewer.pan + step).clamp(0.0, PAN_MAX);
                (None, None)
            }
            Input::Cancel | Input::Menu if !running => {
                self.viewer = None;
                (Some(SystemSe::Cancel), Some(Command::Unview))
            }
            Input::Tap { .. } | Input::Confirm if !running => {
                if viewer.shown + 1 < viewer.variants.len() {
                    viewer.shown += 1;
                    viewer.since = time;
                    viewer.pan = PAN_REST;
                    return (Some(SystemSe::Ok), Some(Command::Stepped));
                }
                self.viewer = None;
                (Some(SystemSe::Cancel), Some(Command::Unview))
            }
            _ => (None, None),
        }
    }

    /// A movie's input: a click, Confirm or Circle ends it, silent (`App_EndModal 1`, extra-3 unlocked-2); the pointer's
    /// move does not.
    fn play_input(&mut self, input: Input) -> Option<Command> {
        match input {
            Input::Tap { .. } | Input::Confirm | Input::Cancel | Input::Menu => {
                self.playing = None;
                self.music.after_movie();
                Some(Command::Unplay)
            }
            _ => None,
        }
    }

    /// Whether a movie of the movie tab plays.
    pub const fn plays_movie(&self) -> bool {
        self.playing.is_some()
    }

    /// The movie's own end, once `time` passes it: it closes as a click does.
    pub fn tick(&mut self, time: Micros) -> Option<Command> {
        let end = self.playing.as_ref()?.end?;
        if time < end {
            return None;
        }
        self.playing = None;
        self.music.after_movie();
        Some(Command::Unplay)
    }

    fn pick(&self) -> SystemSe {
        match self.grid().map(Grid::pick) {
            Some(Pick::Unlocked(_)) => SystemSe::Ok,
            Some(Pick::Locked) | None => SystemSe::Error,
        }
    }

    /// A pad direction: over the tiles, up out of the top row to the shown tab and down out of the grid to close; from
    /// a tab down, or from close up, back to the grid. Whether the focus moved.
    fn step(&mut self, time: Micros, input: Input) -> bool {
        let (columns, rows) = match input {
            Input::Left => (-1, 0),
            Input::Right => (1, 0),
            Input::Back => (0, -1),
            _ => (0, 1),
        };
        let on_grid = self.cursor.is_some() && self.grid().is_some();
        if on_grid {
            let sliding = self.turn.is_some_and(|turn| time < turn.start + SLIDE);
            if sliding {
                return false;
            }
            if self.grid_mut().is_some_and(|grid| grid.step(columns, rows)) {
                self.cursor = Some(time);
                self.rise = None;
                return true;
            }
            let out = match rows {
                -1 => self.tab.id(),
                1 => CLOSE,
                _ => return false,
            };
            self.cursor = None;
            self.rise = None;
            let key = self.key(out);
            self.buttons.set(time, key, self.buttons.over());
            return key.is_some();
        }
        let focus = self.buttons.focus().and_then(|key| self.ids.get(key));
        let back_to_grid = match focus.map(String::as_str) {
            Some(CLOSE) => rows == -1,
            Some(id) => Tab::of(id).is_some() && rows == 1,
            None => false,
        };
        if back_to_grid && self.tab == Tab::Music && focus.is_some_and(|id| Tab::of(id).is_some()) {
            self.buttons.set(time, None, self.buttons.over());
            self.music.enter();
            return true;
        }
        if back_to_grid && self.grid().is_some() {
            self.buttons.set(time, None, self.buttons.over());
            self.cursor = Some(time);
            self.rise = None;
            return true;
        }
        let stops = self.stops();
        self.buttons.step(time, &stops, input.forward())
    }

    /// Turns the shown grid's page at `time`, silent (extra-2): the cursor hides while the pages slide and starts on
    /// the first tile, its pulse from the slide's end.
    fn turn_page(&mut self, time: Micros, next: bool) {
        let Some(grid) = self.grid_mut() else {
            return;
        };
        let from = grid.page;
        grid.turn(next);
        grid.cursor = 0;
        if grid.page == from {
            return;
        }
        self.hover = None;
        self.turn = Some(Turn {
            start: time,
            from,
            next,
        });
        self.buttons.set(time, None, self.buttons.over());
        self.cursor = Some(time + SLIDE);
        self.rise = None;
    }

    fn press(&mut self, time: Micros, id: &str) -> (Option<SystemSe>, Option<Command>) {
        match id {
            CLOSE => return (Some(SystemSe::Cancel), Some(Command::Close)),
            PREV | NEXT => {
                self.turn_page(time, id == NEXT);
                return (None, None);
            }
            _ => {}
        }
        let Some(tab) = Tab::of(id).filter(|tab| *tab != self.tab) else {
            return (None, None);
        };
        self.tab = tab;
        self.turn = None;
        self.hover = None;
        if tab.grid().is_some() {
            self.buttons.set(time, None, self.buttons.over());
            self.cursor.get_or_insert(time);
        }
        // No sound on a tab's click (extra-3).
        (None, Some(Command::Switched))
    }

    /// Button `id`'s state at `time`: a tab is `on` while its page shows.
    fn state(&self, id: &str, time: Micros) -> (&'static str, f32) {
        let current = Tab::of(id).is_some_and(|tab| tab == self.tab);
        let Some(key) = self.key(id) else {
            return (if current { "on" } else { "off" }, 0.0);
        };
        let (name, since) = self.buttons.state(key, time, true);
        let name = match (current, name) {
            (false, name) => name,
            (true, "off_focus") => "on_focus",
            (true, "off_over") => "on_over",
            (true, "off_focusover") => "on_focusover",
            (true, _) => "on",
        };
        #[expect(
            clippy::cast_precision_loss,
            reason = "an animate's seconds, far below 2^24 us"
        )]
        let seconds = since as f32 / 1_000_000.0;
        (name, seconds)
    }

    /// Takes the mixer's report that the music channel `sounds`: a music tab track's end, see [`Music::tick`].
    pub fn tick_music(&mut self, sounds: bool) -> Option<SystemSe> {
        self.music.tick(sounds)
    }

    /// What the music tab asks of the mixer by `time`.
    pub fn audio(&mut self, time: Micros) -> Vec<Audio> {
        self.music.audio(time)
    }

    /// The layers last drawn and the thumbnails asked ahead: [`crate::Engine::textures`] keeps their pictures resident.
    pub fn drawn(&self) -> impl Iterator<Item = &Layer> {
        self.drawn.iter().chain(&self.ahead)
    }

    /// The grid's quads at `time`: the slide while it runs, the cursor once it is over.
    fn quads(&self, time: Micros) -> Vec<Quad> {
        let Some((at, ..)) = self.tab.grid() else {
            return Vec::new();
        };
        let slide = self
            .turn
            .filter(|turn| time < turn.start + SLIDE)
            .map(|turn| Slide {
                from: turn.from,
                next: turn.next,
                progress: Tween {
                    start: turn.start,
                    duration: SLIDE,
                    from: 0.0,
                    to: 1.0,
                    ease: Ease::OutExpo,
                }
                .at(time),
            });
        let cursor = self.cursor_alpha(time).filter(|_| slide.is_none());
        let hover = self.hover.filter(|_| slide.is_none()).map(|(tile, from)| {
            let alpha = Tween {
                start: from,
                duration: HOVER,
                from: 0.0,
                to: 1.0,
                ease: Ease::OutExpo,
            }
            .at(time)
            .min(1.0);
            (tile, alpha)
        });
        self.grids[at].quads(self.percents[at], cursor, hover, slide)
    }

    /// Loads what `time` shows and returns the black quad and the frame over the title, and on the CG and movie tabs
    /// their header, footer, grid and arrows. A frame whose pictures are still loading is never half shown. Failures
    /// join `missing` once.
    pub fn draw(
        &mut self,
        frame: u64,
        time: Micros,
        pictures: &mut impl Pictures,
        missing: &mut Vec<(u64, String)>,
    ) -> Vec<Layer> {
        if self.playing.is_some() {
            return self.draw_movie(frame, pictures, missing);
        }
        if let Some(viewer) = &self.viewer {
            let shown = viewer.variants[viewer.shown].clone();
            let pan = viewer.pan;
            return self.draw_viewer(frame, shown, pan, pictures, missing);
        }
        let mut failed = Vec::new();
        let mut layers = vec![black()];
        let mut loading = false;
        match self.load(pictures) {
            Ok(true) => {}
            Ok(false) => loading = true,
            Err(error) => failed.push(error),
        }
        let mut found = |result: Result<Option<Layer>, String>| match result {
            Ok(Some(picture)) => Some(picture),
            Ok(None) => {
                loading = true;
                None
            }
            Err(error) => {
                failed.push(error);
                None
            }
        };
        let mut buttons = Vec::new();
        if let Some(dialog) = &self.frame {
            for placed in dialog.resolve(|id| self.state(id, time)) {
                let Paint::Picture(href) = placed.paint else {
                    continue;
                };
                let Some(picture) = found(pictures.screen_picture(&dialog.picture(href))) else {
                    continue;
                };
                let drawn = layer(
                    &placed,
                    placed.rect,
                    Tween::constant(placed.opacity),
                    picture,
                );
                if placed.button.is_some() {
                    buttons.push(drawn);
                } else {
                    layers.push(drawn);
                }
            }
        }
        if let Some((_, header, footer)) = self.tab.grid() {
            let screen = [(header, HEADER), (footer, FOOTER)].map(|(name, rect)| Quad {
                picture: Picture::Screen(name),
                rect,
                alpha: 1.0,
            });
            for quad in screen.into_iter().chain(self.quads(time)) {
                let picture = match &quad.picture {
                    Picture::Screen(name) => {
                        pictures.screen_picture(&format!("screen/extra/{name}.dzi"))
                    }
                    Picture::Thumbnail(name) => pictures.story_picture(&thumbnail(name)),
                };
                if let Some(picture) = found(picture) {
                    layers.push(quad_layer(&quad, picture));
                }
            }
            let paged = self.grid().is_some_and(|grid| grid.pages() > 1);
            if let Some(dialog) = self.arrows.as_ref().filter(|_| paged) {
                for placed in dialog.resolve(|id| self.state(id, time)) {
                    // Only the arrows: the file's other pictures are the exe's templates, placed by its builders.
                    let (Paint::Picture(href), Some(_)) = (placed.paint, placed.button) else {
                        continue;
                    };
                    if let Some(picture) = found(pictures.screen_picture(&dialog.picture(href))) {
                        layers.push(layer(
                            &placed,
                            placed.rect,
                            Tween::constant(placed.opacity),
                            picture,
                        ));
                    }
                }
            }
        }
        if self.tab == Tab::Music {
            let mut picture = |path: &str| found(pictures.screen_picture(path));
            layers.extend(self.music.draw(time, &mut picture));
        }
        layers.extend(buttons);
        self.ask_ahead(loading, pictures);
        for error in failed {
            if !self.reported.contains(&error) {
                missing.push((frame, format!("extra screen: {error}")));
                self.reported.push(error);
            }
        }
        if loading {
            return self.drawn.clone();
        }
        self.drawn.clone_from(&layers);
        layers
    }

    /// Asks for the thumbnails of the pages beside the shown one, so a turn finds them resident: not while the shown
    /// page still `loading`, and not again once they are all in.
    fn ask_ahead(&mut self, loading: bool, pictures: &mut impl Pictures) {
        if loading {
            return;
        }
        let Some(grid) = self.grid() else {
            self.ahead.clear();
            self.ahead_whole = None;
            return;
        };
        let shown = (self.tab, grid.page);
        if self.ahead_whole == Some(shown) {
            return;
        }
        let pages = grid.pages();
        let beside = [(grid.page + 1) % pages, (grid.page + pages - 1) % pages];
        let names: Vec<String> = beside
            .iter()
            .flat_map(|&page| grid.thumbnails(page))
            .map(thumbnail)
            .collect();
        self.ahead = names
            .iter()
            .filter_map(|path| pictures.story_picture(path).ok().flatten())
            .collect();
        self.ahead_whole = (self.ahead.len() == names.len()).then_some(shown);
    }
}

/// `seen` × 100 over `total`, floored, and 1 when at least one is seen and the floor is 0, as the CG tab's
/// [`extra::percent`]: the movie tab's own rule is unread (extra-3's locked run shows `1` for one movie of 58).
fn percent(seen: usize, total: usize) -> u32 {
    if total == 0 {
        return 0;
    }
    let floor = u32::try_from(seen * 100 / total).unwrap_or(100);
    if floor == 0 && seen > 0 { 1 } else { floor }
}

/// The cursor's alpha `since` its pulse started: 0.5 to 1 and back.
fn pulse(since: Micros) -> f32 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "under two seconds of microseconds"
    )]
    let phase = (since % (2 * PULSE_HALF)) as f32 / PULSE_HALF as f32;
    0.25f32.mul_add(-(std::f32::consts::PI * phase).cos(), 0.75)
}

impl ExtraScreen {
    /// The viewer's variant `name` over a black quad, Extra not drawn under it (the title is, as the PC's draws 1 to 9),
    /// 1280 wide from y `-pan` in the 1280x720 frame.
    fn draw_viewer(
        &mut self,
        frame: u64,
        name: String,
        pan: f32,
        pictures: &mut impl Pictures,
        missing: &mut Vec<(u64, String)>,
    ) -> Vec<Layer> {
        // At most the shown variant and the next one resident: the next is asked for ahead, as the story's pictures
        // are.
        let next = self.viewer.as_ref().and_then(|viewer| {
            viewer
                .variants
                .get(viewer.shown + 1)
                .map(|name| variant(name))
        });
        self.ahead_whole = None;
        self.ahead = next
            .and_then(|path| pictures.story_picture(&path).ok().flatten())
            .into_iter()
            .collect();
        match pictures.story_picture(&variant(&name)) {
            Ok(Some(picture)) => {
                let quad = Quad {
                    picture: Picture::Thumbnail(name),
                    rect: [0.0, -pan, 1280.0, 960.0],
                    alpha: 1.0,
                };
                let layers = vec![black(), quad_layer(&quad, picture)];
                self.drawn.clone_from(&layers);
                layers
            }
            Ok(None) => self.drawn.clone(),
            Err(error) => {
                if !self.reported.contains(&error) {
                    self.reported.push(error.clone());
                    missing.push((frame, error));
                }
                vec![black()]
            }
        }
    }
}

impl ExtraScreen {
    /// The playing movie full screen over black, through the story's own movie layer: its clock starts at the open,
    /// it plays once. A movie that fails to open joins `missing` and closes at once (the caller's next tick).
    fn draw_movie(
        &mut self,
        frame: u64,
        pictures: &mut impl Pictures,
        missing: &mut Vec<(u64, String)>,
    ) -> Vec<Layer> {
        let Some(playing) = &mut self.playing else {
            return Vec::new();
        };
        match pictures.picture(&playing.name) {
            Ok(Some(mut layer)) => {
                layer.start_movie(playing.since);
                layer.play_once();
                playing.end = layer.movie_end();
                let layers = vec![black(), layer];
                self.drawn.clone_from(&layers);
                layers
            }
            Ok(None) => self.drawn.clone(),
            Err(error) => {
                playing.end = Some(playing.since);
                if !self.reported.contains(&error) {
                    self.reported.push(error.clone());
                    missing.push((frame, error));
                }
                vec![black()]
            }
        }
    }
}

/// A CG variant's picture, as the PC's viewer opens it (extra-3 unlocked-2's `dl_picture`).
fn variant(name: &str) -> String {
    format!("data/picture/event/{name}.dzi")
}

/// Thumbnail `name`'s archive path (`0x3187e8`).
#[must_use]
pub fn thumbnail(name: &str) -> String {
    format!("data/picture/event/thumbnl/{name}.png")
}

/// Grid quad `quad` drawn from `picture`, its 1280x720 rect through the page's scale to the display. A screen picture
/// keeps its own shape, scaled by width as [`layer`] scales one; a thumbnail fills its rect.
fn quad_layer(quad: &Quad, picture: Layer) -> Layer {
    let [x, y, width, height] = quad.rect.map(|value| value * TO_PAGE);
    let scale = match quad.picture {
        Picture::Screen(_) => picture.scale.map(|scale| width * SCALE * scale),
        Picture::Thumbnail(_) => [
            width * SCALE * picture.scale[0],
            height * SCALE * picture.scale[1],
        ],
    };
    Layer {
        scale,
        turn: 0.0,
        offset: to_display([x, y]),
        opacity: Tween::constant(quad.alpha),
        blend: Blend::Alpha,
        content: picture.content,
        filter: None,
        standard: None,
    }
}

/// The PC's dark quad between the title and the frame (extra-3, draw 10): over the whole display.
const fn black() -> Layer {
    Layer {
        content: Content::Fill {
            colour: [0, 0, 0, 255],
            rect: [0.0, 0.0, 960.0, 544.0],
        },
        scale: [1.0, 1.0],
        turn: 0.0,
        offset: [0.0, 0.0],
        opacity: Tween::constant(1.0),
        blend: Blend::Alpha,
        filter: None,
        standard: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The frame with two tabs and close, each tab's `on` look its own picture, and the grid's page with its arrows.
    struct Svg;

    impl Pictures for Svg {
        fn picture(&mut self, name: &str) -> Result<Option<scene::Layer>, String> {
            Err(format!("no picture {name}"))
        }

        fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, crate::MaskError> {
            Err(crate::MaskError::Failed(format!("no mask {name}")))
        }

        fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
            let text = match path {
                SVG => {
                    "<svg width='640px' height='360px'><g transform='scale(0.5)'>
                    <image x='0' y='0' width='1280' height='720' xlink:href='./frame.png'/>
                    <ui:button id='close_btn' tabstop='true' x='941' y='672' width='290' height='48' off='#n'/>
                    <ui:button id='tab_cg_opt' tabstop='true' x='49' y='0' width='288' height='73' off='#n' on='#c'/>
                    <ui:button id='tab_movie_opt' tabstop='true' x='347' y='0' width='288' height='73' off='#n' on='#c'/>
                    <g id='n'><image x='0' y='0' width='10' height='10' xlink:href='./n.png'/></g>
                    <g id='c'><image x='0' y='0' width='10' height='10' xlink:href='./c.png'/></g>
                    </g></svg>"
                }
                GRID_SVG => {
                    "<svg width='640px' height='360px'><g transform='scale(0.5)'>
                    <ui:button id='pageprev_btn' x='25' y='380' width='42' height='62' off='#a'/>
                    <ui:button id='pagenext_btn' x='1214' y='380' width='42' height='62' off='#a'/>
                    <g id='a'><image x='0' y='0' width='10' height='10' xlink:href='./a.png'/></g>
                    </g></svg>"
                }
                _ => return Err(format!("no screen {path}")),
            };
            Ok(Some(text.to_owned()))
        }

        fn screen_picture(&mut self, path: &str) -> Result<Option<scene::Layer>, String> {
            let shade = match path {
                "screen/extra/frame.dzi" => 1,
                "screen/extra/c.dzi" => 2,
                "screen/extra/a.dzi" => 4,
                "screen/extra/cursor.dzi" => 5,
                _ => 3,
            };
            Ok(Some(fill(shade)))
        }

        fn story_picture(&mut self, path: &str) -> Result<Option<scene::Layer>, String> {
            assert!(path.starts_with("data/picture/event/thumbnl/"), "{path}");
            Ok(Some(fill(6)))
        }
    }

    /// [`Svg`]'s pictures, the story pictures asked for in order.
    struct Asked(Vec<String>);

    impl Pictures for Asked {
        fn picture(&mut self, name: &str) -> Result<Option<scene::Layer>, String> {
            Svg.picture(name)
        }

        fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, crate::MaskError> {
            Svg.mask(name)
        }

        fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
            Svg.screen(path)
        }

        fn screen_picture(&mut self, path: &str) -> Result<Option<scene::Layer>, String> {
            Svg.screen_picture(path)
        }

        fn story_picture(&mut self, path: &str) -> Result<Option<scene::Layer>, String> {
            self.0.push(path.to_owned());
            Ok(Some(fill(7)))
        }
    }

    fn fill(shade: u8) -> Layer {
        let mut layer = black();
        layer.content = Content::Fill {
            colour: [shade, 0, 0, 255],
            rect: [0.0; 4],
        };
        layer
    }

    fn shades(layers: &[Layer]) -> Vec<u8> {
        layers
            .iter()
            .filter_map(|layer| match layer.content {
                Content::Fill { colour, .. } => Some(colour[0]),
                _ => None,
            })
            .collect()
    }

    /// 25 CG rows, two pages: the first row seen by its second variant, the 21st locked; three movies, one seen.
    fn screen() -> ExtraScreen {
        screen_seeing(&[])
    }

    /// [`screen`] with the CG variants `seen` seen too.
    fn screen_seeing(seen: &[&str]) -> ExtraScreen {
        let gallery = Gallery {
            all_ages_cgs: Vec::new(),
            stories: Vec::new(),
            cgs: (0..25)
                .map(|row| vec![format!("c{row}_a"), format!("c{row}_b")])
                .collect(),
            movies: vec!["m1".to_owned(), "m2".to_owned(), "m3".to_owned()],
            music: Vec::new(),
            scenes: (0..14)
                .map(|row| extra::Scene {
                    label: format!("s{row}"),
                    picture: format!("p{row}_a"),
                })
                .collect(),
        };
        let mut system = System::default();
        system.read.push(("s2".to_owned(), 0));
        system.seen.push("c0_b".to_owned());
        system.seen.push("m2".to_owned());
        system
            .seen
            .extend(seen.iter().map(|name| (*name).to_owned()));
        ExtraScreen::new(PULSE_HALF, &gallery, &system, true)
    }

    /// Tile `at`'s middle on the display.
    fn tile(at: usize) -> Input {
        let [x, y, w, h] = extra_grid::thumbnail(at);
        let [x, y] = to_display([(x + w / 2.0) * TO_PAGE, (y + h / 2.0) * TO_PAGE]);
        Input::Tap { x, y }
    }

    /// The beside pages' thumbnails are asked for once they are whole, not again on every draw, and stay counted in
    /// [`ExtraScreen::drawn`] so [`crate::Engine::textures`] keeps them resident; a page turn asks for its own.
    #[test]
    fn the_beside_pages_are_asked_once_and_stay_counted() {
        let mut screen = screen_seeing(&["c22_a"]);
        let mut missing = Vec::new();
        let mut first = Asked(Vec::new());
        screen.draw(0, 0, &mut first, &mut missing);
        assert!(
            first.0.iter().any(|path| path.contains("/c2")),
            "{:?}",
            first.0
        );
        let counted = screen.drawn().count();

        let mut second = Asked(Vec::new());
        screen.draw(1, 33_333, &mut second, &mut missing);
        assert!(
            second.0.iter().all(|path| !path.contains("/c2")),
            "{:?}",
            second.0
        );
        assert_eq!(screen.drawn().count(), counted);

        screen.input(100_000, Input::PageNext);
        let mut turned = Asked(Vec::new());
        screen.draw(2, 2_000_000, &mut turned, &mut missing);
        assert!(
            turned.0.iter().any(|path| path.contains("/c0_")),
            "{:?}",
            turned.0
        );
        assert!(missing.is_empty(), "{missing:?}");
    }

    /// The CG tab opens on page 1: black, frame, header, footer, the tiles, the cursor, the page dots and the percent,
    /// the arrows, then close and the tabs; a locked tile plays `error`, an unlocked one opens the viewer with `ok`,
    /// Escape closes the viewer and then Extra.
    #[test]
    fn the_grid_draws_and_a_pick_sounds_by_its_lock() {
        let mut screen = screen();
        let mut missing = Vec::new();
        let layers = screen.draw(0, 0, &mut Svg, &mut missing);
        assert!(missing.is_empty(), "{missing:?}");
        let shown = shades(&layers);
        // 20 frames, one thumbnail with its 2 dots, the cursor, 2 page dots and `p_on`, the percent `2` (1 of 50).
        assert_eq!(shown.len(), 2 + 2 + 20 + 3 + 1 + 3 + 1 + 2 + 3);
        assert_eq!(shown[..2], [0, 1]);
        assert_eq!(
            shown.iter().position(|&shade| shade == 6),
            shown.iter().rposition(|&shade| shade == 6)
        );
        assert_eq!(shown[shown.len() - 5..], [4, 4, 3, 2, 3]);

        assert_eq!(screen.input(0, tile(1)), (Some(SystemSe::Error), None));
        assert_eq!(
            screen.input(0, tile(0)),
            (Some(SystemSe::Ok), Some(Command::View))
        );
        assert_eq!(
            screen.input(600_000, Input::Cancel),
            (Some(SystemSe::Cancel), Some(Command::Unview))
        );
        assert_eq!(
            screen.input(600_000, Input::Cancel),
            (Some(SystemSe::Cancel), Some(Command::Close))
        );
    }

    /// The scene tab: `scene.csv`'s 14 rows on one page with no page dots and no arrows, a tile open when its label
    /// has a read mark showing its picture, the percent `7` (1 of 14); a locked pick plays `error`, an open one replays.
    #[test]
    fn the_scene_tab_opens_a_tile_by_its_labels_read_mark() {
        let mut screen = screen();
        screen.tab = Tab::Scene;
        let mut missing = Vec::new();
        let layers = screen.draw(0, 0, &mut Svg, &mut missing);
        assert!(missing.is_empty(), "{missing:?}");
        let shown = shades(&layers);
        // black, frame, header, footer, 14 frames, one picture, the cursor, the percent, then close and the tabs.
        assert_eq!(shown.len(), 2 + 2 + 14 + 1 + 1 + 1 + 3);
        assert!(!shown.contains(&4), "no arrows: {shown:?}");
        assert_eq!(
            shown.iter().position(|&shade| shade == 6),
            shown.iter().rposition(|&shade| shade == 6)
        );
        assert!(shown.contains(&6));
        assert_eq!(screen.percents[2], 7);

        assert_eq!(screen.input(0, tile(0)), (Some(SystemSe::Error), None));
        assert_eq!(screen.input(0, Input::PageNext), (None, None));
        assert_eq!(screen.grids[2].page, 0);
        assert_eq!(
            screen.input(0, tile(2)),
            (None, Some(Command::Replay(2))),
            "the caller plays `ok` once the label is found"
        );
    }

    /// R turns the page in silence: both pages slide side by side with no cursor, a second R mid-slide turns again
    /// from where the grid stands, and the cursor comes back on the first tile at the slide's end, its pulse from 0.5.
    #[test]
    fn a_turn_slides_both_pages_and_the_cursor_returns_on_the_first_tile() {
        let mut screen = screen();
        assert!(screen.step(0, Input::Right));
        assert_eq!(screen.input(1_000, Input::PageNext), (None, None));
        assert_eq!(screen.grids[0].page, 1);
        let mid = screen.quads(100_000);
        let frames = |quads: &[Quad]| {
            quads
                .iter()
                .filter(|quad| quad.picture == Picture::Screen("close"))
                .count()
        };
        assert_eq!(frames(&mid), 20 + 5);
        assert!(
            mid.iter()
                .all(|quad| quad.picture != Picture::Screen("cursor"))
        );
        let first = mid
            .iter()
            .find(|quad| quad.picture == Picture::Screen("close"));
        assert!(first.is_some_and(|quad| quad.rect[0] < 961.0 && quad.rect[0] > -1280.0));

        assert_eq!(screen.input(150_000, Input::PageNext), (None, None));
        assert_eq!(screen.grids[0].page, 0);
        let settled = screen.quads(150_000 + SLIDE);
        assert_eq!(frames(&settled), 20);
        let cursor = settled
            .iter()
            .find(|quad| quad.picture == Picture::Screen("cursor"));
        assert!(cursor.is_some_and(
            |quad| quad.rect[..2] == [124.0, 168.0] && (quad.alpha - 0.5).abs() < 1e-3
        ));
    }

    /// The pad walks the tiles, leaves the top row for the shown tab, goes on to the movie tab, whose grid keeps its
    /// own page, and the CG tab keeps its page when it shows again.
    #[test]
    fn the_pad_leaves_the_grid_for_the_tabs_and_each_tab_keeps_its_page() {
        let mut screen = screen();
        let mut missing = Vec::new();
        screen.draw(0, 0, &mut Svg, &mut missing);
        screen.input(0, Input::PageNext);
        assert_eq!(
            screen.input(SLIDE, Input::Forward),
            (Some(SystemSe::Focus), None)
        );
        assert_eq!(
            screen.cursor, None,
            "page 2 holds one row: down leaves for close"
        );
        assert_eq!(
            screen.input(SLIDE, Input::Back),
            (Some(SystemSe::Focus), None)
        );
        assert_eq!(screen.cursor, Some(SLIDE));
        assert_eq!(
            screen.input(SLIDE, Input::Back),
            (Some(SystemSe::Focus), None)
        );
        assert_eq!(screen.cursor, None);
        assert_eq!(
            screen.input(SLIDE, Input::Right),
            (Some(SystemSe::Focus), None)
        );
        assert_eq!(
            screen.input(SLIDE, Input::Confirm),
            (None, Some(Command::Switched))
        );
        assert_eq!((screen.tab, screen.grids[1].page), (Tab::Movie, 0));
        assert!(screen.cursor.is_some());
        assert_eq!(
            screen.input(SLIDE, tile(1)),
            (Some(SystemSe::Ok), Some(Command::Play))
        );
        assert_eq!(screen.input(SLIDE, tile(2)), (None, Some(Command::Unplay)));
        assert_eq!(screen.input(SLIDE, tile(2)), (Some(SystemSe::Error), None));

        assert_eq!(
            screen.press(SLIDE, "tab_cg_opt"),
            (None, Some(Command::Switched))
        );
        assert_eq!(screen.grids[0].page, 1);
    }

    /// A tab's click leaves the cursor's pulse running: extra-2's two clicks at 32.2 s and 34.7 s keep its 2 s period
    /// from 29.0 s.
    #[test]
    fn a_tabs_change_keeps_the_cursors_pulse() {
        let mut screen = screen();
        let cursor = |screen: &ExtraScreen, time| {
            screen
                .quads(time)
                .into_iter()
                .find(|quad| quad.picture == Picture::Screen("cursor"))
                .map(|quad| quad.alpha)
        };
        let before = cursor(&screen, 700_000);
        assert_eq!(
            screen.press(700_000, "tab_movie_opt"),
            (None, Some(Command::Switched))
        );
        assert_eq!(cursor(&screen, 700_000), before);
        screen.press(1_300_000, "tab_cg_opt");
        assert!(
            cursor(&screen, 1_300_000).is_some_and(|alpha| (alpha - pulse(1_300_000)).abs() < 1e-6)
        );
    }

    /// The pointer on tile 1 draws a second cursor there, silent, `expo` in over 300 ms over the focus's, which stays
    /// on tile 0; leaving for close keeps it; a click moves the focus there, its pulse from 0.5 (extra-3 locked,
    /// frames 830 to 860).
    #[test]
    fn the_pointer_on_a_tile_draws_its_own_cursor_and_a_click_moves_the_focus() {
        let mut screen = screen();
        let cursors = |screen: &ExtraScreen, time| -> Vec<([f32; 2], f32)> {
            screen
                .quads(time)
                .into_iter()
                .filter(|quad| quad.picture == Picture::Screen("cursor"))
                .map(|quad| ([quad.rect[0], quad.rect[1]], quad.alpha))
                .collect()
        };
        let Input::Tap { x, y } = tile(1) else {
            unreachable!()
        };
        assert_eq!(screen.input(1_000_000, Input::Hover { x, y }), (None, None));
        let mid = cursors(&screen, 1_100_000);
        assert_eq!(mid.len(), 2);
        assert_eq!((mid[0].0, mid[1].0), ([124.0, 168.0], [333.0, 168.0]));
        assert!(mid[1].1 > 0.5 && mid[1].1 < 1.0, "{mid:?}");
        assert!((mid[0].1 - pulse(100_000)).abs() < 1e-6);

        let [cx, cy] = to_display([1086.0 * TO_PAGE, 696.0 * TO_PAGE]);
        screen.input(1_500_000, Input::Hover { x: cx, y: cy });
        assert_eq!(cursors(&screen, 1_500_000)[1], ([333.0, 168.0], 1.0));

        assert_eq!(
            screen.input(2_000_000, tile(1)),
            (Some(SystemSe::Error), None)
        );
        let clicked = cursors(&screen, 2_000_000);
        assert_eq!(
            clicked[0],
            ([333.0, 168.0], 1.0),
            "the rise starts where the pulse was"
        );

        let mut fresh = self::screen();
        fresh.input(0, Input::Hover { x, y });
        let click = PULSE_HALF * 3 / 2;
        fresh.input(click, tile(1));
        let before = pulse(click);
        let risen = |time| cursors(&fresh, time)[0].1;
        assert!((risen(click) - before).abs() < 1e-6);
        assert!(risen(click + 100_000) > before);
        assert!(
            (risen(click + RISE) - 1.0).abs() < 1e-6,
            "the peak after the rise"
        );
        assert!(
            (risen(click + RISE + 300_000) - pulse(PULSE_HALF + 300_000)).abs() < 1e-6,
            "the pulse falls on from its peak"
        );
    }

    /// The cursor opens at its pulse's peak whatever the engine's clock reads.
    #[test]
    fn the_pulse_opens_at_its_peak() {
        let gallery = Gallery {
            all_ages_cgs: Vec::new(),
            cgs: vec![vec!["c0_a".to_owned()]],
            movies: Vec::new(),
            music: Vec::new(),
            scenes: Vec::new(),
            stories: Vec::new(),
        };
        let screen = ExtraScreen::new(18_700_000, &gallery, &System::default(), true);
        let cursor = screen
            .quads(18_700_000)
            .into_iter()
            .find(|quad| quad.picture == Picture::Screen("cursor"));
        assert!(cursor.is_some_and(|quad| (quad.alpha - 1.0).abs() < 1e-6));
    }

    /// `82_d`, `89_f` and `30_d`, which `cg.csv` omits, join their groups' rows: each shows in its tile's viewer once
    /// seen and is absent before (scoreboard A3).
    #[test]
    fn the_omitted_variants_show_in_their_rows_viewer_once_seen() {
        let gallery = Gallery::new(
            "other,82_a,82_b,82_c,\nother,30_a,30_b,30_c,,,,,,\nother,89_a,89_b,89_c,89_d,89_e,,,,,\n",
            "",
        );
        assert_eq!(
            gallery.cgs,
            [
                ["82_a", "82_b", "82_c", "82_d"].as_slice(),
                &["30_a", "30_b", "30_c", "30_d"],
                &["89_a", "89_b", "89_c", "89_d", "89_e", "89_f"],
            ]
        );
        for (row, (first, omitted)) in [("82_a", "82_d"), ("30_a", "30_d"), ("89_a", "89_f")]
            .into_iter()
            .enumerate()
        {
            for seen in [false, true] {
                let mut system = System::default();
                system.seen.push(first.to_owned());
                if seen {
                    system.seen.push(omitted.to_owned());
                }
                let mut screen = ExtraScreen::new(PULSE_HALF, &gallery, &system, true);
                assert_eq!(
                    screen.input(0, tile(row)),
                    (Some(SystemSe::Ok), Some(Command::View))
                );
                let variants = screen.viewer.as_ref().map(|viewer| viewer.variants.clone());
                assert_eq!(
                    variants.is_some_and(|variants| variants.iter().any(|cg| cg == omitted)),
                    seen,
                    "{omitted}"
                );
            }
        }
    }

    /// An unlocked CG tile opens the viewer on its row's first seen variant with `ok`; a click inside the 0.5 s mask
    /// is dropped; a click after it steps with `ok`; a click after the last seen variant closes with `cancel`, as
    /// Circle and the right click do; the cursor stays on its tile (extra-3 unlocked-1 and unlocked-2).
    #[test]
    fn the_viewer_opens_steps_and_closes() {
        let gallery = Gallery {
            all_ages_cgs: Vec::new(),
            cgs: vec![vec![
                "c0_a".to_owned(),
                "c0_b".to_owned(),
                "c0_c".to_owned(),
            ]],
            movies: Vec::new(),
            music: Vec::new(),
            scenes: Vec::new(),
            stories: Vec::new(),
        };
        let mut system = System::default();
        system.seen.extend(["c0_a".to_owned(), "c0_c".to_owned()]);
        let mut screen = ExtraScreen::new(PULSE_HALF, &gallery, &system, true);
        assert_eq!(
            screen.input(0, tile(0)),
            (Some(SystemSe::Ok), Some(Command::View))
        );
        assert_eq!(screen.input(400_000, tile(0)), (None, None));
        let mut missing = Vec::new();
        let mut asked = Asked(Vec::new());
        screen.draw(0, 300_000, &mut asked, &mut missing);
        assert_eq!(
            asked.0,
            ["data/picture/event/c0_c.dzi", "data/picture/event/c0_a.dzi"]
        );
        assert_eq!(
            screen.drawn().count(),
            3,
            "black, the shown variant and the next"
        );
        assert_eq!(
            screen.input(600_000, Input::Confirm),
            (Some(SystemSe::Ok), Some(Command::Stepped))
        );
        assert!(
            screen
                .viewer
                .as_ref()
                .is_some_and(|viewer| viewer.variants[viewer.shown] == "c0_c")
        );
        assert_eq!(
            screen.input(1_200_000, tile(3)),
            (Some(SystemSe::Cancel), Some(Command::Unview))
        );
        assert_eq!(screen.grid_cursor(), Some(0));

        screen.input(2_000_000, Input::Confirm);
        assert_eq!(
            screen.input(2_600_000, Input::Cancel),
            (Some(SystemSe::Cancel), Some(Command::Unview))
        );
        assert!(screen.viewer.is_none());

        screen.input(3_000_000, Input::Confirm);
        assert_eq!(
            screen.input(3_600_000, Input::Menu),
            (Some(SystemSe::Cancel), Some(Command::Unview)),
            "the right click"
        );
        assert!(screen.viewer.is_none());
    }

    /// A pick on a seen movie plays `ok` and opens it; the pointer's move leaves it playing; a click ends it, silent;
    /// its own end does the same; a movie that fails to open says so and ends at once.
    #[test]
    fn a_seen_movie_plays_and_a_click_or_its_end_closes_it() {
        let mut screen = screen();
        screen.tab = Tab::Movie;
        screen.grids[1].cursor = 0;
        assert_eq!(
            screen.input(0, Input::Confirm),
            (Some(SystemSe::Error), None)
        );
        screen.grids[1].cursor = 1;
        assert_eq!(
            screen.input(0, Input::Confirm),
            (Some(SystemSe::Ok), Some(Command::Play))
        );
        assert_eq!(
            screen.input(100_000, Input::Hover { x: 9.0, y: 9.0 }),
            (None, None)
        );
        assert_eq!(screen.tick(200_000), None);
        assert_eq!(
            screen.input(1_000_000, Input::Tap { x: 9.0, y: 9.0 }),
            (None, Some(Command::Unplay))
        );
        assert!(screen.playing.is_none());

        screen.input(2_000_000, Input::Confirm);
        if let Some(playing) = &mut screen.playing {
            playing.end = Some(5_000_000);
        }
        assert_eq!(screen.tick(4_900_000), None);
        assert_eq!(screen.tick(5_000_000), Some(Command::Unplay));
        assert!(screen.playing.is_none());

        screen.input(6_000_000, Input::Confirm);
        let mut missing = Vec::new();
        screen.draw(9, 6_000_000, &mut Failing, &mut missing);
        assert_eq!(missing.len(), 1, "{missing:?}");
        assert_eq!(screen.tick(6_000_000), Some(Command::Unplay));
    }

    /// The music tab's track fades out and holds while a movie plays; the movie's close, by a click or its end, plays
    /// it on from the fade's start with a 300 ms rise (extra-13, 170.87 and 182.24 s).
    #[test]
    fn a_movies_close_plays_the_music_tabs_track_on_with_a_rise() {
        let mut screen = screen();
        screen.music = Music::new(vec!["01".to_owned(), "02".to_owned()]);
        screen.tab = Tab::Music;
        assert!(
            screen
                .music
                .load(&mut crate::extra_music::tests::Svg)
                .unwrap()
        );
        let (_, [left, top, right, bottom]) = screen.tap_targets()[..]
            .iter()
            .find(|(id, _)| id == "row0")
            .cloned()
            .unwrap();
        let row = Input::Tap {
            x: f32::midpoint(left, right),
            y: f32::midpoint(top, bottom),
        };
        screen.input(0, row);
        assert!(screen.music.sounds());
        screen.audio(0);

        screen.tab = Tab::Movie;
        screen.grids[1].cursor = 1;
        for close in [true, false] {
            assert_eq!(
                screen.input(1_000_000, Input::Confirm),
                (Some(SystemSe::Ok), Some(Command::Play))
            );
            let held = screen.audio(1_000_000);
            assert_eq!(held.first(), Some(&Audio::MusicMark), "{held:?}");
            assert_eq!(screen.audio(2_000_000), [Audio::MusicHold { held: true }]);
            let closed = if close {
                screen.input(3_000_000, Input::Tap { x: 9.0, y: 9.0 }).1
            } else {
                if let Some(playing) = &mut screen.playing {
                    playing.end = Some(3_000_000);
                }
                screen.tick(3_000_000)
            };
            assert_eq!(closed, Some(Command::Unplay));
            assert_eq!(
                screen.audio(3_000_000),
                [
                    Audio::MusicHold { held: false },
                    Audio::Music {
                        src: None,
                        volume: Some(1.0),
                        fade: 0.0,
                        rise_ms: 300,
                        looping: true,
                    },
                ]
            );
        }
    }

    struct Failing;

    impl Pictures for Failing {
        fn picture(&mut self, name: &str) -> Result<Option<scene::Layer>, String> {
            Err(format!("{name} does not open"))
        }

        fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, crate::MaskError> {
            Svg.mask(name)
        }
    }

    /// A drag pans the 4:3 picture from its rest at -76.8, clamped to 0 .. 240, and its lift is no step; a lift with
    /// under 4 frame units of travel steps, as the PC's (`0x7a325c`); Up and Down pan a quarter of the range; a step puts
    /// the next variant at rest.
    #[test]
    fn a_drag_pans_the_viewer_and_its_lift_is_no_step() {
        let gallery = Gallery {
            all_ages_cgs: Vec::new(),
            cgs: vec![vec!["c0_a".to_owned(), "c0_b".to_owned()]],
            movies: Vec::new(),
            music: Vec::new(),
            scenes: Vec::new(),
            stories: Vec::new(),
        };
        let mut system = System::default();
        system.seen.extend(["c0_a".to_owned(), "c0_b".to_owned()]);
        let mut screen = ExtraScreen::new(PULSE_HALF, &gallery, &system, true);
        assert_eq!(screen.input(0, tile(0)).1, Some(Command::View));
        let pan = |screen: &ExtraScreen| screen.viewer.as_ref().map(|viewer| viewer.pan);
        assert_eq!(pan(&screen), Some(PAN_REST));
        let later = 1_000_000;
        screen.input(later, Input::Press { x: 400.0, y: 300.0 });
        screen.input(later, Input::Hover { x: 400.0, y: 270.0 });
        assert!(pan(&screen).is_some_and(|pan| (pan - 116.8).abs() < 1e-3));
        screen.input(later, Input::Hover { x: 400.0, y: 0.0 });
        assert_eq!(pan(&screen), Some(PAN_MAX));
        screen.input(later, Input::Hover { x: 400.0, y: 500.0 });
        assert_eq!(pan(&screen), Some(0.0));
        assert_eq!(
            screen.input(later, Input::Tap { x: 400.0, y: 500.0 }),
            (None, None)
        );
        assert_eq!(screen.viewer.as_ref().map(|viewer| viewer.shown), Some(0));
        screen.input(later, Input::Forward);
        assert_eq!(pan(&screen), Some(PAN_STEP));
        screen.input(later, Input::Back);
        screen.input(later, Input::Back);
        assert_eq!(pan(&screen), Some(0.0));
        screen.input(later, Input::Press { x: 400.0, y: 500.0 });
        screen.input(later, Input::Hover { x: 402.0, y: 501.0 });
        assert_eq!(
            screen.input(later, Input::Tap { x: 402.0, y: 501.0 }),
            (Some(SystemSe::Ok), Some(Command::Stepped)),
            "2.98 frame units of travel still step"
        );
        assert_eq!(pan(&screen), Some(PAN_REST));
    }

    /// With the 18+ scenes off, Extra has three tabs with no hole between them: the music tab stands where the scene tab
    /// was, and L and R pass from one neighbour to the other.
    #[test]
    fn the_scene_tab_goes_with_the_18_plus_scenes_and_leaves_no_hole() {
        let svg = "<image id='tab_music_n' x='940' y='0'/><image id='tab_scene_n' x='644' y='0'/>\
                   <image id='tab_music_o' x='944' y='0'/>\
                   <g id='tab_scene'><ui:button id='tab_scene_opt' tabstop='true' x='645' y='0'/></g>\
                   <ui:button id='tab_music_opt' tabstop='true' x='941' y='0'/>";
        assert_eq!(
            without_scene_tab(svg.to_owned()),
            "<image id='tab_music_n' x='644' y='0'/><image id='tab_scene_n' x='644' y='0'/>\
             <image id='tab_music_o' x='648' y='0'/>\
             <g id='tab_scene'></g>\
             <ui:button id='tab_music_opt' tabstop='true' x='645' y='0'/>"
        );
        assert_eq!(Tab::Movie.turned(true, false), Tab::Music);
        assert_eq!(Tab::Music.turned(false, false), Tab::Movie);
        assert_eq!(Tab::Movie.turned(true, true), Tab::Scene);
        let restored = ExtraScreen::restore(0, &Gallery::default(), &System::default(), 3, false);
        assert_eq!(restored.tab, Tab::Cg);
    }
}
