//! The backlog, `config/backlog.svg`: the segments read, one entry each, in a view the pad, the knob and the track
//! scroll.
//!
//! The facts are research/screens.md's "The backlog, drawn and driven" and "The backlog's scroll". Places are the
//! page's 1024x576 units, the PC's logical px.

use gfx::Blend;
use scene::screen::Paint;
use scene::text::BacklogItem;
use scene::{Content, Layer, Micros, Tween};

use crate::dialog::{Buttons, Dialog, KnobOver, SCALE, TOP, to_display};
use crate::title_screen::layer;
use crate::{Input, Pictures, SystemSe};

pub const SVG: &str = "screen/config/backlog.svg";
/// The SVG's `scale(0.8)`: its px to the page's.
const SVG_SCALE: f32 = 0.8;
/// `config/frame`, the one picture of Config's frame the PC draws under the backlog (screens-15, f2505).
const FRAME: &str = "screen/config/frame.dzi";
const KNOB_PICTURE: &str = "./knob_bl.png";
const CLOSE_ID: &str = "bl_close_btn";
/// The open's and the close's crossfade, in ms: one `EFFECT_overlap`, the screen before captured and blended out
/// linearly over the one after, 0.3 s (screens-15).
pub const CROSSFADE_MS: u32 = 300;
/// The knob's rect about its centre: `knob_bl` is -10,-24 20×48 SVG px.
const KNOB_RECT: [f32; 4] = [-8.0, -19.2, 8.0, 19.2];

/// The `log` view: `y` 98 to 671 SVG px at `scale(0.8)`.
pub const VIEW: [f32; 2] = [78.4, 536.8];
/// The knob's centre at the bar's top and at its bottom (backlog-1's run, frames 3219 and 3189).
const KNOB: [f32; 2] = [88.8, 526.4];
/// The knob's half height: `knob_bl`'s rect is ±24 SVG px.
const KNOB_HALF: f32 = 19.2;
/// The bar's track across: 1156 to 1176 SVG px.
const BAR_X: [f32; 2] = [924.8, 940.8];
/// `bl_close_btn`, 916,40 225×45 SVG px.
const CLOSE: [f32; 4] = [732.8, 32.0, 912.8, 68.0];
/// `knob_bl_over`'s additive copy's `animate`: opacity 0 to 1 over 0.2 s, frozen (run4 f3115 alpha 0xb1, f3116 0xff).
const KNOB_GLOW: Micros = 200_000;
/// The pointer's item: a half-alpha yellow bar behind each of its lines (backlog-14, `0x80ffff00`).
const HOVER_MARK: [u8; 4] = [0xff, 0xff, 0x00, 0x80];
/// The selected item: a half-alpha pink bar, drawn before the yellow one (backlog-14, `0x80ffa5b5`).
const SELECTED_MARK: [u8; 4] = [0xff, 0xa5, 0xb5, 0x80];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Close,
    /// Plays entry `0`'s voice `1` from its start, a voice it already plays too (backlog-14).
    Replay(usize, usize),
}

/// Which open of the process this is: the first keeps the list's end, every later one scrolls the last item into view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opening {
    First,
    Later,
}

/// The backlog while it stands open.
pub enum Open {
    /// Its entries' heights not yet in: the platform lays them out ([`crate::Engine::backlog_wanted`]) and hands them
    /// back ([`crate::Engine::show_backlog`]) before the next step.
    Wanted,
    Shown(Box<BacklogScreen>),
}

pub struct BacklogScreen {
    dialog: Option<Dialog>,
    /// The close button's focus and the pointer over it.
    close: Buttons<()>,
    /// The layers last drawn, empty until every picture is in, so their pictures stay resident while the screen is open.
    drawn: Vec<Layer>,
    /// What failed to load, reported once each.
    reported: Vec<String>,
    /// Each entry's height on the page, oldest first, laid out once when the screen opens.
    heights: Vec<f32>,
    /// Each entry's lines on the page, `[left, top, right, bottom]` from the entry's top.
    lines: Vec<Vec<[f32; 4]>>,
    /// Each entry's items, the PC's ranges (reader-2): the first and last of their lines, and their voices.
    items: Vec<Vec<BacklogItem>>,
    /// The selected item, entry and voice, the last at the open (backlog-14, f284).
    selected: Option<(usize, usize)>,
    /// The item under the pointer.
    hover: Option<(usize, usize)>,
    /// The bar's value, as the PC's (`0x84a254`): how far the list has moved up, in page px, 0 to [`Self::last`].
    scroll: f32,
    /// Since when the pointer stands on the knob: `knob_bl_over`'s second, additive `knob_bl` fades in over 0.2 s.
    knob_over: KnobOver<()>,
    /// A knob drag: the press's page y and the scroll then.
    drag: Option<(f32, f32)>,
    /// How many of the oldest entries are not laid out yet, all above the view.
    pub missing: usize,
    /// The inputs that wait for them.
    pub held: Vec<Input>,
}

/// The entries' heights and lines in page px, from SVG px.
fn on_page(heights: &[f32], lines: &[Vec<[f32; 4]>]) -> (Vec<f32>, Vec<Vec<[f32; 4]>>) {
    let line = |line: &[f32; 4]| line.map(|v| v * SVG_SCALE);
    (
        heights.iter().map(|height| height * SVG_SCALE).collect(),
        lines
            .iter()
            .map(|lines| lines.iter().map(line).collect())
            .collect(),
    )
}

impl BacklogScreen {
    /// Opens on entries `svg_heights` tall in SVG px with their `svg_lines` (`[left, top, right, bottom]` from each
    /// entry's top) and their `items` (each voice's first and last line), as the platform lays them out, at the list's
    /// end with the last item selected, as the PC does (frame 3189: the knob at the bar's bottom; backlog-14 f284).
    /// The PC's End (`0x57d0a0`) keeps the end's scroll for the bar, then selects the last item, which scrolls a fresh
    /// list (scroll 0) by the item's rect, its last line's bottom less the view, and that scroll's notice
    /// (`0x676530` -> `0x57cea2`) writes over the end's: 2 px short of the end at every open but the first
    /// ([`Opening::Later`]), which gets no notice and keeps the end (leftovers-3 run 2: 466 then 464).
    #[must_use]
    pub fn new(
        svg_heights: &[f32],
        svg_lines: &[Vec<[f32; 4]>],
        items: &[Vec<BacklogItem>],
        opening: Opening,
    ) -> Self {
        let (heights, lines) = on_page(svg_heights, svg_lines);
        let mut screen = Self {
            dialog: None,
            close: Buttons::new([()], None, 0),
            drawn: Vec::new(),
            reported: Vec::new(),
            selected: items
                .len()
                .checked_sub(1)
                .map(|entry| (entry, items[entry].len().saturating_sub(1))),
            heights,
            lines,
            items: items.to_vec(),
            hover: None,
            knob_over: KnobOver::default(),
            scroll: 0.0,
            drag: None,
            missing: 0,
            held: Vec::new(),
        };
        match screen.selected.filter(|_| opening == Opening::Later) {
            Some(item) => screen.select(item),
            None => screen.scroll = screen.last(),
        }
        screen
    }

    #[must_use]
    pub const fn with_missing(mut self, missing: usize) -> Self {
        self.missing = missing;
        self
    }

    /// Takes the entries again, all but the first `missing` laid out by now: those in the view stay where they stand.
    pub fn lay_older(
        &mut self,
        svg_heights: &[f32],
        svg_lines: &[Vec<[f32; 4]>],
        items: &[Vec<BacklogItem>],
        missing: usize,
    ) {
        let end = self.last() - self.scroll;
        (self.heights, self.lines) = on_page(svg_heights, svg_lines);
        self.items = items.to_vec();
        self.missing = missing;
        self.set(self.last() - end);
    }

    /// The largest scroll: the list's height less the view's (`0x57d0a0`), 0 when the list fits.
    fn last(&self) -> f32 {
        let total: f32 = self.heights.iter().sum();
        (total - (VIEW[1] - VIEW[0])).max(0.0)
    }

    /// How far the list has moved up, in page px.
    #[must_use]
    pub const fn offset(&self) -> f32 {
        self.scroll
    }

    /// The entries drawn, each with its top's page y: those that start above the view's bottom and end below its top,
    /// each drawn whole (no clip, as the PC's frame 3220).
    #[must_use]
    pub fn in_view(&self) -> Vec<(usize, f32)> {
        let mut y = VIEW[0] - self.offset();
        let mut shown = Vec::new();
        for (index, height) in self.heights.iter().enumerate() {
            if y >= VIEW[1] {
                break;
            }
            // A hundredth of a px against the sum's rounding: an entry ending on the view's top stays out.
            if y + height > VIEW[0] + 0.01 {
                shown.push((index, y));
            }
            y += height;
        }
        shown
    }

    /// The knob's centre y, the scroll's share of the bar's travel in whole SVG px, cut toward the top (leftovers-4: at
    /// 464 of 466 the PC's knob stands 3 px above the end, 547 x 464 / 466 = 544.65 cut to 544); at the top when nothing
    /// scrolls (screens-15: four entries in view, the knob at 88.8).
    #[must_use]
    pub fn knob(&self) -> f32 {
        let last = (self.last() / SVG_SCALE).round();
        if last <= 0.0 {
            return KNOB[0];
        }
        let scroll = (self.scroll / SVG_SCALE).round();
        let travel = ((KNOB[1] - KNOB[0]) / SVG_SCALE).round();
        let moved = (scroll * travel / last).floor();
        moved.mul_add(SVG_SCALE, KNOB[0])
    }

    fn set(&mut self, scroll: f32) {
        self.scroll = scroll.clamp(0.0, self.last());
    }

    /// A track step: the bar's page is the view, or the range plus one when that is less (`0x57cfc3`).
    fn page(&mut self, down: bool) {
        let page = (VIEW[1] - VIEW[0]).min(self.last() + SVG_SCALE);
        self.set(if down {
            self.scroll + page
        } else {
            self.scroll - page
        });
    }

    #[must_use]
    pub const fn selected(&self) -> Option<(usize, usize)> {
        self.selected
    }

    /// Selects an item and scrolls the least that shows its rect, its first line's top to its last line's bottom: to
    /// its top when it starts above the view, else to its bottom less the view when it ends below (`0x674f83` to
    /// `0x674f9b`).
    fn select(&mut self, item: (usize, usize)) {
        self.selected = Some(item);
        let (entry, voice) = item;
        let lines = self.item_lines(entry, voice);
        let (Some(first), Some(last)) = (lines.first(), lines.last()) else {
            return;
        };
        let above: f32 = self.heights[..entry].iter().sum();
        let top = above + first[1];
        let bottom = above + last[3];
        let view = VIEW[1] - VIEW[0];
        if top < self.scroll {
            self.set(top);
        } else if bottom > self.scroll + view {
            self.set(bottom - view);
        }
    }

    /// Up and Down, and on the pad L and R as the PC's Page Up and Page Down keys did (backlog-14, f352 and f358): the entry
    /// before or after the selected one.
    fn step(&mut self, down: bool) {
        let Some((entry, voice)) = self.selected else {
            return;
        };
        let item = if down {
            if voice + 1 < self.items[entry].len() {
                (entry, voice + 1)
            } else if entry + 1 < self.items.len() {
                (entry + 1, 0)
            } else {
                (entry, voice)
            }
        } else if voice > 0 {
            (entry, voice - 1)
        } else if entry > 0 {
            (entry - 1, self.items[entry - 1].len().saturating_sub(1))
        } else {
            (entry, voice)
        };
        self.select(item);
    }

    /// The selected entry's pink bars, then the pointer's yellow ones, one a line, of the entries `shown`.
    fn marks(&self, shown: &[(usize, f32)]) -> Vec<Layer> {
        let mut marks = Vec::new();
        for (item, colour) in [(self.selected, SELECTED_MARK), (self.hover, HOVER_MARK)] {
            let Some((entry, voice)) = item else {
                continue;
            };
            let Some(&(_, top)) = shown.iter().find(|(index, _)| *index == entry) else {
                continue;
            };
            for &[left, a, right, b] in self.item_lines(entry, voice) {
                marks.push(paint(
                    [left, top + a, right, top + b],
                    colour,
                    Tween::constant(1.0),
                ));
            }
        }
        marks
    }

    /// Item `voice` of entry `entry`'s lines.
    fn item_lines(&self, entry: usize, voice: usize) -> &[[f32; 4]] {
        let Some(&BacklogItem {
            lines: [first, last],
            ..
        }) = self.items[entry].get(voice)
        else {
            return &[];
        };
        self.lines[entry].get(first..=last).unwrap_or_default()
    }

    /// The replay of item `item`'s voice, none for an item without one.
    fn replay(&self, (entry, item): (usize, usize)) -> Option<Command> {
        let voice = self.items[entry].get(item)?.voice?;
        Some(Command::Replay(entry, voice))
    }

    /// The item whose lines hold page point `x`, `y`, or the box between two of its lines (`0x673d20`).
    fn hit(&self, x: f32, y: f32) -> Option<(usize, usize)> {
        self.in_view().into_iter().find_map(|(index, top)| {
            (0..self.items[index].len()).find_map(|voice| {
                self.item_hit(index, voice, top, x, y)
                    .then_some((index, voice))
            })
        })
    }

    fn item_hit(&self, index: usize, voice: usize, top: f32, x: f32, y: f32) -> bool {
        let lines = self.item_lines(index, voice);
        let on_a_line = lines
            .iter()
            .any(|&[left, a, right, b]| inside([left, top + a, right, top + b], x, y));
        let between = lines.windows(2).any(|pair| {
            let [left, _, right, upper] = pair[0];
            let [next_left, lower, next_right, _] = pair[1];
            inside(
                [
                    left.max(next_left),
                    top + upper,
                    right.min(next_right),
                    top + lower,
                ],
                x,
                y,
            )
        });
        on_a_line || between
    }

    /// Every place a tap takes, in display px: the close button, the bar's track and each item in view by its first
    /// line, `item<voice>` by its place in its entry.
    #[must_use]
    pub fn tap_targets(&self) -> Vec<(String, [f32; 4])> {
        let display = |[left, top, right, bottom]: [f32; 4]| {
            let [left, top] = to_display([left, top]);
            let [right, bottom] = to_display([right, bottom]);
            [left, top, right, bottom]
        };
        let mut targets = vec![
            (CLOSE_ID.to_owned(), display(CLOSE)),
            (
                "bar".to_owned(),
                display([BAR_X[0], VIEW[0], BAR_X[1], VIEW[1]]),
            ),
        ];
        for (entry, top) in self.in_view() {
            for item in 0..self.items[entry].len() {
                let Some(&[left, a, right, b]) = self.item_lines(entry, item).first() else {
                    continue;
                };
                targets.push((
                    format!("item{item}"),
                    display([left, top + a, right, top + b]),
                ));
            }
        }
        targets
    }

    /// Takes one input in display px: the sound it plays and what it asks of the caller.
    pub fn input(&mut self, time: Micros, input: Input) -> (Option<SystemSe>, Option<Command>) {
        match input {
            Input::Back | Input::PagePrev | Input::ScrollUp => self.step(false),
            Input::Forward | Input::PageNext | Input::ScrollDown => self.step(true),
            Input::Confirm => {
                return (None, self.selected.and_then(|item| self.replay(item)));
            }
            Input::Cancel => return (Some(SystemSe::Cancel), Some(Command::Close)),
            Input::Press { x, y } => {
                let [x, y] = from_display(x, y);
                self.press([x, y]);
                if self.knob_hover(time, x, y) {
                    return (Some(SystemSe::Mouseover), None);
                }
            }
            Input::Hover { x, y } => {
                let [x, y] = from_display(x, y);
                if let Some((from, scroll)) = self.drag {
                    self.drag_to(y, from, scroll);
                }
                self.hover = self.hit(x, y);
                if self.knob_hover(time, x, y) {
                    return (Some(SystemSe::Mouseover), None);
                }
                if self.close.hover(time, inside(CLOSE, x, y).then_some(())) {
                    return (Some(SystemSe::Mouseover), None);
                }
            }
            Input::Tap { x, y } => {
                let held = self.drag.take().is_some();
                let [x, y] = from_display(x, y);
                if !held && inside(CLOSE, x, y) {
                    return (Some(SystemSe::Cancel), Some(Command::Close));
                }
                if let Some(item) = self.hit(x, y).filter(|_| !held) {
                    self.select(item);
                    return (None, self.replay(item));
                }
            }
            _ => {}
        }
        (None, None)
    }

    /// Whether page point `x`, `y` stands on the knob, kept with since when: true on the pointer's arrival, the
    /// `mouseover` the PC plays there (run4 f3115), a track click that brings the knob under it too.
    fn knob_hover(&mut self, time: Micros, x: f32, y: f32) -> bool {
        let on = (BAR_X[0]..=BAR_X[1]).contains(&x) && (y - self.knob()).abs() <= KNOB_HALF;
        self.knob_over
            .update(time, on.then_some(()), self.drag.is_some())
    }

    /// A down on the bar: on the knob a drag starts, on the track the value pages toward the pointer
    /// ("How the PC's slider takes the mouse").
    fn press(&mut self, [x, y]: [f32; 2]) {
        if !(BAR_X[0]..=BAR_X[1]).contains(&x) || !(VIEW[0]..=VIEW[1]).contains(&y) {
            return;
        }
        let knob = self.knob();
        if (y - knob).abs() <= KNOB_HALF {
            self.drag = Some((y, self.scroll));
            return;
        }
        self.page(y > knob);
    }

    /// The scroll under a drag now at page y `y`, from the press at `from` on scroll `scroll`.
    fn drag_to(&mut self, y: f32, from: f32, scroll: f32) {
        let last = self.last();
        if last <= 0.0 {
            return;
        }
        let per_px = last / (KNOB[1] - KNOB[0]);
        self.set((y - from).mul_add(per_px, scroll));
    }
}

impl BacklogScreen {
    /// Whether every picture is in: the screen drew whole once.
    #[must_use]
    pub const fn ready(&self) -> bool {
        !self.drawn.is_empty()
    }

    /// The layers last drawn: [`crate::Engine::textures`] keeps their pictures resident.
    #[must_use]
    pub fn drawn(&self) -> &[Layer] {
        &self.drawn
    }

    /// Readies the screen before it opens, one part a call: its SVG read and parsed into `dialog`, then its frame
    /// asked for. Failures wait for [`BacklogScreen::draw`], which reports them.
    pub fn prepare(dialog: &mut Option<Dialog>, pictures: &mut impl Pictures) {
        if dialog.is_none() {
            *dialog = Dialog::load(pictures, SVG).ok().flatten();
            return;
        }
        let _ = pictures.screen_picture(FRAME);
    }

    /// Opens with the `dialog` [`BacklogScreen::prepare`] read.
    #[must_use]
    pub fn with_dialog(mut self, dialog: Option<Dialog>) -> Self {
        self.dialog = dialog;
        self
    }

    /// The screen at `time`, in the PC's order (screens-15, f2505): black under all, Config's frame, the SVG's black
    /// sheet, panel, track, caption and close, the entries in view, then the knob; whole, as the open's and the close's
    /// crossfades are the engine's sweep. Nothing shows until every picture is in. Failures join `missing` once.
    pub fn draw(
        &mut self,
        frame: u64,
        time: Micros,
        pictures: &mut impl Pictures,
        missing: &mut Vec<(u64, String)>,
    ) -> Vec<Layer> {
        let mut failed = Vec::new();
        if self.dialog.is_none() {
            match Dialog::load(pictures, SVG) {
                Ok(dialog) => self.dialog = dialog,
                Err(error) => failed.push(error),
            }
        }
        let mut layers = Vec::new();
        let mut loading = self.dialog.is_none();
        if let Some(dialog) = &self.dialog {
            let alpha = Tween::constant(1.0);
            layers.push(fill([0.0, -96.0, 1024.0, 672.0], alpha));
            match pictures.screen_picture(FRAME) {
                Ok(Some(picture)) => {
                    layers.push(layer(&plain(), [0.0, 0.0, 1024.0, 576.0], alpha, picture));
                }
                Ok(None) => loading = true,
                Err(error) => failed.push(error),
            }
            let state = |id: &str| {
                let (name, since) = self.close.state((), time, id == CLOSE_ID);
                #[expect(clippy::cast_precision_loss, reason = "seconds of a screen's life")]
                let seconds = since as f32 / 1e6;
                (name, seconds)
            };
            for placed in dialog.resolve(state) {
                let href = match placed.paint {
                    Paint::Fill(_) => {
                        layers.push(fill(placed.rect, Tween::constant(placed.opacity)));
                        continue;
                    }
                    Paint::Picture(href) => href,
                    Paint::Text { .. } => continue,
                };
                // The knob is the scrollbar's, drawn after the entries at the bar's value.
                if href == KNOB_PICTURE {
                    continue;
                }
                match pictures.screen_picture(&dialog.picture(href)) {
                    Ok(Some(picture)) => layers.push(layer(
                        &placed,
                        placed.rect,
                        Tween::constant(placed.opacity),
                        picture,
                    )),
                    Ok(None) => loading = true,
                    Err(error) => failed.push(error),
                }
            }
            let shown = self.in_view();
            layers.extend(self.marks(&shown));
            if let Some(&(first, top)) = shown.first() {
                let entries = first..first + shown.len();
                let shift = to_display([0.0, top])[1];
                layers.push(crate::text_layer(Content::Backlog { entries, shift }));
            }
            match pictures.screen_picture(&dialog.picture(KNOB_PICTURE)) {
                Ok(Some(picture)) => {
                    let centre = [BAR_X[0] + (BAR_X[1] - BAR_X[0]) / 2.0, self.knob()];
                    let [left, top, right, bottom] = KNOB_RECT;
                    let rect = [
                        centre[0] + left,
                        centre[1] + top,
                        centre[0] + right,
                        centre[1] + bottom,
                    ];
                    layers.push(layer(&plain(), rect, alpha, picture.clone()));
                    if let Some(since) = self.knob_over.since(&()) {
                        let glow = Tween {
                            start: since,
                            duration: KNOB_GLOW,
                            from: 0.0,
                            to: 1.0,
                            ease: scene::Ease::Linear,
                        };
                        let add = scene::screen::Placed {
                            add: true,
                            ..plain()
                        };
                        layers.push(layer(&add, rect, glow, picture));
                    }
                }
                Ok(None) => loading = true,
                Err(error) => failed.push(error),
            }
        }
        for error in failed {
            if !self.reported.contains(&error) {
                missing.push((frame, format!("backlog screen: {error}")));
                self.reported.push(error);
            }
        }
        if loading {
            return Vec::new();
        }
        self.drawn.clone_from(&layers);
        layers
    }
}

/// A placed picture at rest with no button: Config's frame and the knob.
const fn plain() -> scene::screen::Placed<'static> {
    scene::screen::Placed {
        paint: Paint::Fill([0; 4]),
        rect: [0.0; 4],
        opacity: 1.0,
        add: false,
        button: None,
    }
}

/// Black over page rect `rect`.
const fn fill(rect: [f32; 4], opacity: Tween) -> Layer {
    paint(rect, [0, 0, 0, 255], opacity)
}

/// `colour` over page rect `rect`.
const fn paint(rect: [f32; 4], colour: [u8; 4], opacity: Tween) -> Layer {
    Layer {
        content: Content::Fill { colour, rect },
        scale: [SCALE, SCALE],
        turn: 0.0,
        offset: [0.0, TOP],
        opacity,
        blend: Blend::Alpha,
        filter: None,
        standard: None,
    }
}

/// Display point `x`, `y` on the page: [`crate::dialog::to_display`] undone.
fn from_display(x: f32, y: f32) -> [f32; 2] {
    [x / SCALE, (y - TOP) / SCALE]
}

fn inside([left, top, right, bottom]: [f32; 4], x: f32, y: f32) -> bool {
    (left..=right).contains(&x) && (top..=bottom).contains(&y)
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn item(lines: [usize; 2], voice: Option<usize>) -> BacklogItem {
        BacklogItem { lines, voice }
    }

    /// A screen on entries `heights` tall in SVG px, each with the lines its height holds, full width.
    fn open(heights: &[f32]) -> BacklogScreen {
        let lines: Vec<Vec<[f32; 4]>> = heights
            .iter()
            .map(|&height| {
                let mut lines = Vec::new();
                let mut top: f32 = 0.0;
                while lines.is_empty() || top + 37.0 + 27.0 <= height {
                    lines.push([275.0, top, 1129.0, top + 25.0]);
                    top += 37.0;
                }
                lines
            })
            .collect();
        let items: Vec<Vec<BacklogItem>> = lines
            .iter()
            .map(|lines: &Vec<[f32; 4]>| vec![item([0, lines.len() - 1], Some(0))])
            .collect();
        BacklogScreen::new(heights, &lines, &items, Opening::First)
    }

    /// Twelve entries of the heights backlog-1's run drew at its top and at its end (`cut.txt`).
    fn twelve() -> BacklogScreen {
        open(&[
            64.0, 64.0, 138.0, 64.0, 64.0, 64.0, 64.0, 101.0, 101.0, 64.0, 175.0, 76.0,
        ])
    }

    fn tap(page: [f32; 2]) -> Input {
        let [x, y] = to_display(page);
        Input::Tap { x, y }
    }

    fn press(page: [f32; 2]) -> Input {
        let [x, y] = to_display(page);
        Input::Press { x, y }
    }

    #[test]
    fn it_opens_at_the_end_with_the_last_entry_on_the_views_bottom() {
        let screen = open(&[125.0; 12]);
        let shown = screen.in_view();
        let (last, top) = shown[shown.len() - 1];
        assert_eq!(last, 11);
        assert!((top + 100.0 - VIEW[1]).abs() < 0.01);
        assert!((screen.knob() - KNOB[1]).abs() < 0.01);
        assert_eq!(shown[0].0, 7);
    }

    #[test]
    fn the_entries_drawn_start_at_the_first_that_ends_inside_the_view() {
        let screen = open(&[64.0; 12]);
        let shown = screen.in_view();
        // 12 entries of 51.2 page px, the last ending on the view's bottom: entry 2 ends 2.4 px above the top.
        assert_eq!(shown.len(), 9);
        assert_eq!(shown[0].0, 3);
        assert!((shown[0].1 - 76.0).abs() < 0.01);
    }

    /// backlog-1's run, `r_1_1_e`'s 12 entries in SVG px, from the entry tops of the PC's frames 3189 and 3219
    /// (research/screens.md, "The backlog's scroll").
    const PC_HEIGHTS: [f32; 12] = [
        64.0, 64.0, 138.0, 64.0, 64.0, 64.0, 64.0, 101.0, 101.0, 64.0, 175.0, 76.0,
    ];

    fn tops(screen: &BacklogScreen) -> Vec<(usize, f32)> {
        screen
            .in_view()
            .into_iter()
            .map(|(index, top)| (index, (top * 10.0).round() / 10.0))
            .collect()
    }

    #[test]
    fn the_entries_drawn_are_the_pcs_at_the_open_and_at_the_top() {
        let mut screen = open(&PC_HEIGHTS);
        // f3190: six entries, the first 6.4 px above the view; the one above it, built by the PC's first insert
        // (`0x673700`), draws nothing.
        assert_eq!(
            tops(&screen),
            [
                (6, 72.0),
                (7, 123.2),
                (8, 204.0),
                (9, 284.8),
                (10, 336.0),
                (11, 476.0)
            ]
        );
        screen.set(0.0);
        // f3220: eight entries, the last running 20 px past the view's bottom, unclipped.
        assert_eq!(
            tops(&screen),
            [
                (0, 78.4),
                (1, 129.6),
                (2, 180.8),
                (3, 291.2),
                (4, 342.4),
                (5, 393.6),
                (6, 444.8),
                (7, 496.0)
            ]
        );
    }

    #[test]
    fn an_entry_ending_on_the_views_top_is_not_drawn() {
        // The PC's `0x673270` keeps an entry above while its bottom is strictly below the view's top.
        let screen = open(&[100.0, 573.0]);
        assert_eq!(tops(&screen), [(1, VIEW[0])]);
    }

    #[test]
    fn the_knob_cuts_its_travel_to_whole_svg_px_as_the_pcs_reopen() {
        let mut screen = twelve();
        screen.set(464.0 * SVG_SCALE);
        // The PC's knob top at 631 against 634 at the end: 547 x 464 / 466 = 544.65 cut to 544.
        assert!((screen.knob() - 544.0f32.mul_add(SVG_SCALE, KNOB[0])).abs() < 0.01);
        screen.set(screen.last());
        assert!((screen.knob() - KNOB[1]).abs() < 0.01);
    }

    #[test]
    fn a_list_shorter_than_the_view_does_not_scroll() {
        let mut screen = open(&[125.0; 3]);
        assert!(screen.offset().abs() < 0.01);
        screen.input(0, Input::PagePrev);
        assert_eq!(screen.in_view()[0], (0, VIEW[0]));
        assert!(
            (screen.knob() - KNOB[0]).abs() < 0.01,
            "the knob at the bar's top"
        );
    }

    #[test]
    fn a_track_click_pages_end_to_end_and_draws_the_last_entry_whole() {
        let mut screen = twelve();
        screen.input(0, press([932.8, 90.0]));
        screen.input(0, tap([932.8, 90.0]));
        assert!(screen.offset().abs() < 0.01);
        assert!((screen.knob() - KNOB[0]).abs() < 0.01);
        assert_eq!(screen.in_view()[0], (0, VIEW[0]));
        screen.input(0, press([932.8, 520.0]));
        screen.input(0, tap([932.8, 520.0]));
        assert!((screen.offset() - screen.last()).abs() < 0.01);
    }

    #[test]
    fn the_pad_selects_an_entry_into_view_and_the_knob_drag_follows_the_pointer() {
        let mut screen = open(&[125.0; 12]);
        let end = screen.offset();
        assert_eq!(
            screen.selected(),
            Some((11, 0)),
            "the last entry selected at the open"
        );
        screen.input(0, Input::Back);
        assert_eq!(
            (screen.selected(), screen.offset()),
            (Some((10, 0)), end),
            "in view: no scroll"
        );
        for _ in 0..4 {
            screen.input(0, Input::PagePrev);
        }
        assert_eq!(screen.selected(), Some((6, 0)));
        assert_eq!(tops(&screen)[0], (6, VIEW[0]), "scrolled up to its top");
        screen.input(0, Input::Forward);
        for _ in 0..6 {
            screen.input(0, Input::PageNext);
        }
        // The last line's bottom, 37 + 25 SVG px into the last entry, less the view.
        let bottom = 11.0f32.mul_add(125.0, 62.0) * SVG_SCALE;
        assert_eq!(
            (screen.selected(), screen.offset()),
            (Some((11, 0)), bottom - (VIEW[1] - VIEW[0])),
            "down to its last line's bottom"
        );
        assert_eq!(
            screen.input(0, Input::Confirm),
            (None, Some(Command::Replay(11, 0)))
        );
        let knob = screen.knob();
        screen.input(0, press([932.8, knob]));
        // Past the bar's top: the knob's whole-px cut leaves it short of the end's place.
        let [x, y] = to_display([932.8, KNOB[0] - 10.0]);
        screen.input(0, Input::Hover { x, y });
        assert!(screen.offset().abs() < 0.01);
        screen.input(0, tap([932.8, KNOB[0] - 10.0]));
        assert!(screen.offset().abs() < 0.01);
    }

    #[test]
    fn escape_and_the_close_button_close_with_the_cancel_sound() {
        let mut screen = twelve();
        let closed = (Some(SystemSe::Cancel), Some(Command::Close));
        assert_eq!(screen.input(0, Input::Cancel), closed);
        assert_eq!(screen.input(0, tap([822.0, 50.0])), closed);
        assert_eq!(screen.input(0, tap([600.0, 50.0])), (None, None));
    }

    /// backlog-14: the pointer over an entry's line, or between two of its lines, marks it; a click selects it and
    /// replays it; beside the text nothing.
    #[test]
    fn the_pointer_marks_an_entry_and_a_click_selects_and_replays_it() {
        let mut screen = twelve();
        let (entry, top) = screen.in_view()[4];
        assert_eq!(entry, 10, "four lines");
        let hover = |screen: &mut BacklogScreen, page| {
            let [x, y] = to_display(page);
            screen.input(0, Input::Hover { x, y })
        };
        assert_eq!(hover(&mut screen, [400.0, top + 10.0]), (None, None));
        assert_eq!(screen.hover, Some((10, 0)));
        hover(&mut screen, [400.0, top + 24.8]);
        assert_eq!(
            screen.hover,
            Some((10, 0)),
            "between two of its lines: 31 SVG px down"
        );
        hover(&mut screen, [100.0, top + 10.0]);
        assert_eq!(screen.hover, None, "beside its text");
        assert_eq!(screen.input(0, tap([100.0, top + 10.0])), (None, None));
        assert_eq!(screen.selected(), Some((11, 0)));
        assert_eq!(
            screen.input(0, tap([400.0, top + 10.0])),
            (None, Some(Command::Replay(10, 0)))
        );
        assert_eq!(screen.selected(), Some((10, 0)));
    }

    /// leftovers-11: the random presses reach every voice through the targets: a tap at each item's centre replays its
    /// voice, the close's closes.
    #[test]
    fn a_tap_at_each_target_reaches_its_voice() {
        let line = |top: f32| [275.0, top, 1129.0, top + 25.0];
        let mut screen = BacklogScreen::new(
            &[64.0, 101.0],
            &[vec![line(12.0)], vec![line(12.0), line(49.0)]],
            &[
                vec![item([0, 0], Some(0))],
                vec![item([0, 0], Some(0)), item([1, 1], Some(1))],
            ],
            Opening::First,
        );
        let targets = screen.tap_targets();
        let ids: Vec<&str> = targets.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids, [CLOSE_ID, "bar", "item0", "item0", "item1"]);
        let commands: Vec<Option<Command>> = targets
            .iter()
            .map(|(_, [left, top, right, bottom])| {
                let [x, y] = [f32::midpoint(*left, *right), f32::midpoint(*top, *bottom)];
                screen.input(0, Input::Tap { x, y }).1
            })
            .collect();
        assert_eq!(
            commands,
            [
                Some(Command::Close),
                None,
                Some(Command::Replay(0, 0)),
                Some(Command::Replay(1, 0)),
                Some(Command::Replay(1, 1)),
            ]
        );
    }

    /// leftovers-3: an entry with two voices (message 6584 on the PC) is two items: each marks, selects and replays
    /// alone, the open selects the last one, and the pad steps through both.
    #[test]
    fn an_entry_with_two_voices_is_an_item_a_voice() {
        let line = |top: f32| [275.0, top, 1129.0, top + 25.0];
        let mut screen = BacklogScreen::new(
            &[64.0, 101.0],
            &[vec![line(12.0)], vec![line(12.0), line(49.0)]],
            &[
                vec![item([0, 0], Some(0))],
                vec![item([0, 0], Some(0)), item([1, 1], Some(1))],
            ],
            Opening::First,
        );
        assert_eq!(
            screen.selected(),
            Some((1, 1)),
            "the last voice at the open"
        );
        let (entry, top) = screen.in_view()[1];
        assert_eq!(entry, 1);
        let [first, second] =
            [&screen.lines[1][0], &screen.lines[1][1]].map(|line| top + line[1] + 5.0);
        let hover = |screen: &mut BacklogScreen, y| {
            let [x, y] = to_display([400.0, y]);
            screen.input(0, Input::Hover { x, y })
        };
        hover(&mut screen, second);
        assert_eq!(screen.hover, Some((1, 1)));
        let marks = screen.marks(&screen.in_view());
        assert_eq!(
            marks.len(),
            2,
            "the selected voice's one line, then the pointer's"
        );
        hover(&mut screen, first);
        assert_eq!(screen.hover, Some((1, 0)));
        assert_eq!(
            screen.input(0, tap([400.0, first])),
            (None, Some(Command::Replay(1, 0)))
        );
        assert_eq!(screen.selected(), Some((1, 0)));
        screen.input(0, Input::Back);
        assert_eq!(screen.selected(), Some((0, 0)));
        screen.input(0, Input::Forward);
        screen.input(0, Input::Forward);
        assert_eq!(
            screen.input(0, Input::Confirm),
            (None, Some(Command::Replay(1, 1)))
        );
    }

    /// reader-2: an item is one of the PC's ranges, and one with no voice sounding at its start selects on a tap and
    /// replays nothing.
    #[test]
    fn an_item_without_a_voice_selects_and_replays_nothing() {
        let line = |top: f32| [275.0, top, 1129.0, top + 25.0];
        let mut screen = BacklogScreen::new(
            &[101.0],
            &[vec![line(12.0), line(49.0)]],
            &[vec![item([0, 0], None), item([1, 1], Some(0))]],
            Opening::First,
        );
        let (_, top) = screen.in_view()[0];
        let first = top + screen.lines[0][0][1] + 5.0;
        assert_eq!(screen.input(0, tap([400.0, first])), (None, None));
        assert_eq!(screen.selected(), Some((0, 0)));
        assert_eq!(screen.input(0, Input::Confirm), (None, None));
        screen.input(0, Input::Forward);
        assert_eq!(
            screen.input(0, Input::Confirm),
            (None, Some(Command::Replay(0, 0)))
        );
    }

    /// run4 f3115: the pointer arriving on the knob plays `mouseover` and starts its glow, which goes when the pointer
    /// leaves; a track click that brings the knob under the pointer does the same.
    #[test]
    fn the_pointer_on_the_knob_sounds_and_glows_until_it_leaves() {
        let mut screen = twelve();
        let hover = |screen: &mut BacklogScreen, time, page| {
            let [x, y] = to_display(page);
            screen.input(time, Input::Hover { x, y })
        };
        let knob = screen.knob();
        let on = (Some(SystemSe::Mouseover), None);
        assert_eq!(hover(&mut screen, 5, [932.8, knob]), on);
        assert_eq!(screen.knob_over.since(&()), Some(5));
        assert_eq!(
            hover(&mut screen, 6, [932.8, knob + 1.0]),
            (None, None),
            "once"
        );
        hover(&mut screen, 7, [600.0, knob]);
        assert_eq!(screen.knob_over.since(&()), None);

        hover(&mut screen, 8, [932.8, 90.0]);
        screen.input(8, press([932.8, 90.0]));
        assert_eq!(screen.knob(), KNOB[0]);
        assert_eq!(
            screen.knob_over.since(&()),
            Some(8),
            "the knob paged under the pointer"
        );
    }
}
