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

use crate::dialog::{Buttons, Dialog, SCALE, to_display};
use crate::extra::{self, Gallery};
use crate::extra_grid::{self, Entry, Grid, Pick, Picture, Quad, Slide};
use crate::title_screen::layer;
use crate::{Input, Pictures, SystemSe};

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
/// The cursor's pulse, 0x7f to 0xfe: each half a 1 s sine in-out, the file screen's, assumed.
const PULSE_HALF: Micros = 1_000_000;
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

    /// The tab L (`up` false) or R turns to, wrapping as the tabs sit.
    fn turned(self, up: bool) -> Self {
        let at = Self::ALL
            .iter()
            .position(|(tab, _)| *tab == self)
            .unwrap_or(0);
        let count = Self::ALL.len();
        Self::ALL[if up { at + 1 } else { at + count - 1 } % count].0
    }

    /// The grid this tab shows, by place in [`ExtraScreen`]'s grids, and its header and footer pictures.
    const fn grid(self) -> Option<(usize, &'static str, &'static str)> {
        match self {
            Self::Cg => Some((0, "cg_text01", "cg_text02")),
            Self::Movie => Some((1, "movie_text01", "movie_text02")),
            Self::Scene | Self::Music => None,
        }
    }
}

/// What an input asks of the screen's caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    /// Another tab shows: the caller fades it in over [`TAB_FADE_MS`].
    Switched,
    Close,
}

/// A page turn: its start, the page it left, and whether it went to the next.
#[derive(Clone, Copy)]
struct Turn {
    start: Micros,
    from: usize,
    next: bool,
}

pub struct ExtraScreen {
    pub tab: Tab,
    frame: Option<Dialog>,
    arrows: Option<Dialog>,
    /// `extra.svg`'s buttons, then `cg.svg`'s.
    ids: Vec<String>,
    /// The focus and the pointer, by place in `ids`; no focus while the grid's cursor holds it.
    buttons: Buttons<usize>,
    /// The CG tab's grid, then the movie tab's: each keeps its own page.
    grids: [Grid; 2],
    percents: [u32; 2],
    /// When the cursor's pulse starts, `None` while a button holds the focus.
    cursor: Option<Micros>,
    turn: Option<Turn>,
    /// The layers last drawn, so their pictures stay resident while the screen is open.
    drawn: Vec<Layer>,
    /// The thumbnails of the shown page's neighbours, asked for ahead and kept resident so a slide never waits.
    ahead: Vec<Layer>,
    reported: Vec<String>,
}

impl ExtraScreen {
    /// The CG tab shows first (extra-3), each grid from `gallery` and what `system` marks seen.
    #[must_use]
    pub fn new(gallery: &Gallery, system: &System) -> Self {
        let seen = |name: &String| system.seen.contains(name);
        let cgs = gallery
            .cgs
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
        Self {
            tab: Tab::Cg,
            frame: None,
            arrows: None,
            ids: Vec::new(),
            buttons: Buttons::new([], None, 0),
            percents: [
                extra::percent(system, gallery),
                percent(movies_seen, movies.len()),
            ],
            grids: [Grid::new(cgs), Grid::new(movies)],
            cursor: Some(0),
            turn: None,
            drawn: Vec::new(),
            ahead: Vec::new(),
            reported: Vec::new(),
        }
    }

    fn load(&mut self, pictures: &mut impl Pictures) -> Result<bool, String> {
        if self.frame.is_some() && self.arrows.is_some() {
            return Ok(true);
        }
        let (Some(frame), Some(arrows)) = (
            Dialog::load(pictures, SVG)?,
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
        Tab::ALL
            .iter()
            .map(|(_, id)| *id)
            .chain([CLOSE])
            .filter_map(|id| self.key(id))
            .collect()
    }

    /// Takes one input at `time`: the sound it plays and what it asks of the caller.
    pub fn input(&mut self, time: Micros, input: Input) -> (Option<SystemSe>, Option<Command>) {
        let id = match input {
            Input::Hover { x, y } => {
                if let Some(tile) = self.tile(x, y) {
                    let moved = self.cursor.is_none() || self.grid_cursor() != Some(tile);
                    self.buttons.hover(time, None);
                    self.focus_tile(time, tile);
                    return (moved.then_some(SystemSe::Mouseover), None);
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
                Some(self.tab.turned(input == Input::PageNext).id().to_owned())
            }
            Input::Tap { x, y } => {
                if let Some(tile) = self.tile(x, y) {
                    self.focus_tile(time, tile);
                    return (Some(self.pick()), None);
                }
                self.hit(x, y)
            }
            Input::Confirm if self.cursor.is_some() && self.grid().is_some() => {
                return (Some(self.pick()), None);
            }
            Input::Confirm => self
                .buttons
                .focus()
                .and_then(|key| self.ids.get(key).cloned()),
            Input::Cancel => return (Some(SystemSe::Cancel), Some(Command::Close)),
            Input::Skip | Input::Press { .. } | Input::Menu => None,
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

    /// Puts the focus on tile `at`, its pulse from `time` when it moved there.
    fn focus_tile(&mut self, time: Micros, at: usize) {
        let moved = self.grid_cursor() != Some(at) || self.cursor.is_none();
        if let Some(grid) = self.grid_mut() {
            grid.cursor = at;
        }
        self.buttons.set(time, None, None);
        if moved {
            self.cursor = Some(time);
        }
    }

    /// A pick on the cursor's tile: a locked one plays `error.ogg` and an unlocked one `ok.ogg` (extra-3).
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
                return true;
            }
            let out = match rows {
                -1 => self.tab.id(),
                1 => CLOSE,
                _ => return false,
            };
            self.cursor = None;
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
        if back_to_grid && self.grid().is_some() {
            self.buttons.set(time, None, self.buttons.over());
            self.cursor = Some(time);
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
        self.turn = Some(Turn {
            start: time,
            from,
            next,
        });
        self.buttons.set(time, None, self.buttons.over());
        self.cursor = Some(time + SLIDE);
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
        if tab.grid().is_some() {
            self.buttons.set(time, None, self.buttons.over());
            self.cursor = Some(time);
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
        let cursor = self
            .cursor
            .filter(|&from| slide.is_none() && time >= from)
            .map(|from| pulse(time - from));
        self.grids[at].quads(self.percents[at], cursor, slide)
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
            if let Some(dialog) = &self.arrows {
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
        layers.extend(buttons);
        self.ask_ahead(pictures);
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

    /// Asks for the thumbnails of the pages beside the shown one, so a turn finds them resident.
    fn ask_ahead(&mut self, pictures: &mut impl Pictures) {
        let Some(grid) = self.grid() else {
            self.ahead.clear();
            return;
        };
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

/// Thumbnail `name`'s archive path (`0x3187e8`).
fn thumbnail(name: &str) -> String {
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
        let gallery = Gallery {
            cgs: (0..25)
                .map(|row| vec![format!("c{row}_a"), format!("c{row}_b")])
                .collect(),
            movies: vec!["m1".to_owned(), "m2".to_owned(), "m3".to_owned()],
        };
        let mut system = System::default();
        system.seen.push("c0_b".to_owned());
        system.seen.push("m2".to_owned());
        ExtraScreen::new(&gallery, &system)
    }

    /// Tile `at`'s middle on the display.
    fn tile(at: usize) -> Input {
        let [x, y, w, h] = extra_grid::thumbnail(at);
        let [x, y] = to_display([(x + w / 2.0) * TO_PAGE, (y + h / 2.0) * TO_PAGE]);
        Input::Tap { x, y }
    }

    /// The CG tab opens on page 1: black, frame, header, footer, the tiles, the cursor, the page dots and the percent,
    /// the arrows, then close and the tabs; a locked tile plays `error` and an unlocked one `ok`, and Escape closes.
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
        assert_eq!(screen.input(0, tile(0)), (Some(SystemSe::Ok), None));
        assert_eq!(
            screen.input(0, Input::Cancel),
            (Some(SystemSe::Cancel), Some(Command::Close))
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
        assert_eq!(screen.input(SLIDE, tile(1)), (Some(SystemSe::Ok), None));
        assert_eq!(screen.input(SLIDE, tile(2)), (Some(SystemSe::Error), None));

        assert_eq!(
            screen.press(SLIDE, "tab_cg_opt"),
            (None, Some(Command::Switched))
        );
        assert_eq!(screen.grids[0].page, 1);
    }
}
