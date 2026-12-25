//! A system screen read from its SVG: the states, hit boxes and text boxes the PC reads from the file
//! (`research/screens.md`, "The design"). What a screen does with a pick is its own.

use format::screen::{self, Screen};
use scene::screen::{Kept, Placed};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::Pictures;
use scene::Micros;

/// The page's 1024x576 units drawn at 960x540 below a 2 px bar, for every screen (architecture §2.5, an assumption
/// until the reference's title frame is captured).
pub const SCALE: f32 = 960.0 / 1024.0;
pub const TOP: f32 = 2.0;

/// Page point `x`, `y` on the display.
#[must_use]
pub fn to_display([x, y]: [f32; 2]) -> [f32; 2] {
    [x * SCALE, y.mul_add(SCALE, TOP)]
}

/// What a screen's text goes through before it is parsed: our own switches in the PC's files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edit {
    None,
    /// Config's game page with our two switches.
    GameSwitches,
    /// Extra with its scene tab out and the tabs after it moved up.
    NoSceneTab,
}

impl Edit {
    #[must_use]
    pub fn apply(self, text: String) -> String {
        match self {
            Self::None => text,
            Self::GameSwitches => crate::config_screen::with_switches(text),
            Self::NoSceneTab => crate::extra_screen::without_scene_tab(text),
        }
    }
}

/// The screens the title and the menu open, in the order [`crate::Engine::step`] readies them, one at a time, once a
/// run: a first opening finds its screen parsed.
pub(crate) const AHEAD: [(&str, Edit); 15] = [
    (crate::file_screen::SVG, Edit::None),
    (crate::config_screen::SVG, Edit::None),
    ("screen/config/game.svg", Edit::GameSwitches),
    (crate::extra_screen::SVG, Edit::None),
    (crate::extra_screen::GRID_SVG, Edit::None),
    (crate::yes_no::SVG, Edit::None),
    ("screen/config/text.svg", Edit::None),
    ("screen/config/sound.svg", Edit::None),
    ("screen/config/voice.svg", Edit::None),
    (crate::extra_music::SVG, Edit::None),
    (crate::menu::SVG, Edit::None),
    (crate::backlog_screen::SVG, Edit::None),
    (crate::choice_screen::SVG, Edit::None),
    (crate::yes_no::NOTICE_SVG, Edit::None),
    (crate::yes_no::COMMENT_SVG, Edit::None),
];

/// A screen's file as every opening of it needs it: a platform that loads off the frame thread reads it there
/// ([`crate::Pictures::dialog`]).
pub struct Parsed {
    screen: &'static Screen,
    /// The screen with every button at rest: an opening walks only the others.
    kept: Kept<'static>,
    /// Each `ui:button` in document order: its id, its hit box in the root's units and whether it is a tab stop.
    buttons: Vec<(&'static str, [f32; 4], bool)>,
}

impl Parsed {
    /// Reads `text`, [`Edit::apply`]'s, and keeps it for the run.
    ///
    /// # Errors
    /// What in the file at `path` does not parse.
    pub fn read(path: &str, text: &str) -> Result<&'static Self, String> {
        let screen = screen::parse(text).map_err(|error| format!("{path}: {error}"))?;
        let screen: &'static Screen = Box::leak(Box::new(screen));
        let mut kept = Kept::new(screen);
        kept.resolve(|_| ("off", 0.0), |_| None);
        Ok(Box::leak(Box::new(Self {
            screen,
            kept,
            buttons: scene::screen::buttons(screen),
        })))
    }
}

#[derive(Clone)]
pub struct Dialog {
    screen: &'static Screen,
    /// What the last [`Self::resolve`] gave: a frame at rest walks no button again.
    kept: RefCell<Kept<'static>>,
    /// Each `ui:button` in document order: its id, its hit box in the root's units and whether it is a tab stop.
    buttons: &'static [(&'static str, [f32; 4], bool)],
    /// The SVG's directory, where its `./name.png` pictures sit as `name.dzi`.
    dir: String,
}

impl Dialog {
    /// The dialog in `path`, `None` while it is still loading.
    ///
    /// # Errors
    /// The file failed to load or to parse.
    pub fn load(pictures: &mut impl Pictures, path: &str) -> Result<Option<Self>, String> {
        Self::load_edited(pictures, path, Edit::None)
    }

    /// The dialog in the file at `path` as `edit` leaves its text.
    ///
    /// # Errors
    /// As [`Self::load`].
    pub fn load_edited(
        pictures: &mut impl Pictures,
        path: &str,
        edit: Edit,
    ) -> Result<Option<Self>, String> {
        let Some(parsed) = pictures.dialog(path, edit)? else {
            return Ok(None);
        };
        let dir = path.rsplit_once('/').map_or("", |(dir, _)| dir).to_owned();
        Ok(Some(Self {
            screen: parsed.screen,
            kept: RefCell::new(parsed.kept.clone()),
            buttons: &parsed.buttons,
            dir,
        }))
    }

    /// The root's `width` and `height`: a template's place and step on the page.
    #[must_use]
    pub const fn size(&self) -> [f32; 2] {
        self.screen.size
    }

    /// What the dialog shows with each button in `state(button id)`.
    pub fn resolve(&self, state: impl Fn(&str) -> (&'static str, f32)) -> Vec<Placed<'_>> {
        self.kept.borrow_mut().resolve(state, |_| None)
    }

    /// What the dialog shows as [`Self::resolve`] does, each slider's knob at `value(slider id)`.
    pub fn resolve_sliders(
        &self,
        state: impl Fn(&str) -> (&'static str, f32),
        value: impl Fn(&str) -> Option<f32>,
    ) -> Vec<Placed<'_>> {
        self.kept.borrow_mut().resolve(state, value)
    }

    /// The `<image>`, `<rect>` or `ui:custom` `id`'s place in the root's units: left, top, right, bottom.
    #[must_use]
    pub fn rect(&self, id: &str) -> Option<[f32; 4]> {
        scene::screen::rect(self.screen, id)
    }

    /// The picture path a placed `./name.png` href stands for.
    #[must_use]
    pub fn picture(&self, href: &str) -> String {
        let name = href.trim_start_matches("./").trim_end_matches(".png");
        format!("{}/{name}.dzi", self.dir)
    }

    /// The tab stops' button ids in document order: the pad's focus order, the first focused at open.
    pub fn tab_stops(&self) -> impl Iterator<Item = &str> {
        self.buttons
            .iter()
            .filter(|(_, _, tabstop)| *tabstop)
            .map(|(id, _, _)| *id)
    }

    /// Every `ui:button` and slider id in document order.
    pub fn button_ids(&self) -> impl Iterator<Item = &str> {
        self.buttons.iter().map(|(id, _, _)| *id)
    }

    /// The value slider `id` takes one `page` step up (or down) from `value`, held in its range. `None` when `id` is no
    /// slider.
    #[must_use]
    pub fn slider_step(&self, id: &str, value: f32, up: bool) -> Option<f32> {
        let node = screen::find(&self.screen.nodes, id)?;
        let screen::Kind::Scrollbar { min, max, page, .. } = node.kind else {
            return None;
        };
        let step = if up { page } else { -page };
        Some((value + step).clamp(min, max))
    }

    /// The value slider `id` takes one line (1) up (or down) from `value`, held in its range: the PC's Left and Right
    /// on a focused Config slider move its knob 4 px a press, a line and not a `page` (leftovers-14 w4; dialog-23: the
    /// bar's key handler steps a line unless its style has bit 0x8). `None` when `id` is no slider.
    #[must_use]
    pub fn slider_line(&self, id: &str, value: f32, up: bool) -> Option<f32> {
        let node = screen::find(&self.screen.nodes, id)?;
        let screen::Kind::Scrollbar { min, max, .. } = node.kind else {
            return None;
        };
        let step = if up { 1.0 } else { -1.0 };
        Some((value + step).clamp(min, max))
    }

    /// Button `index`'s hit box in document order, the dialog placed at page point `origin`, in display pixels.
    #[must_use]
    pub fn button_box(&self, [x, y]: [f32; 2], index: usize) -> Option<[f32; 4]> {
        let (_, [left, top, right, bottom], _) = self.buttons.get(index)?;
        let [left, top] = to_display([x + left, y + top]);
        let [right, bottom] = to_display([x + right, y + bottom]);
        Some([left, top, right, bottom])
    }

    /// Every button's id and hit box in document order, the dialog placed at page point `origin`, in display pixels.
    pub fn boxes(&self, origin: [f32; 2]) -> impl Iterator<Item = (&str, [f32; 4])> {
        self.buttons
            .iter()
            .enumerate()
            .filter_map(move |(index, (id, _, _))| Some((*id, self.button_box(origin, index)?)))
    }

    /// The value slider `id` takes for a touch at display x `x`, the dialog placed at page point `origin`: the knob's
    /// centre under the touch, snapped to the slider's `page` step and held in its range. `None` when `id` is no slider.
    #[must_use]
    pub fn slider_value(&self, [origin_x, _]: [f32; 2], id: &str, x: f32) -> Option<f32> {
        let node = screen::find(&self.screen.nodes, id)?;
        let screen::Kind::Scrollbar {
            rect: [_, _, width, _],
            min,
            max,
            page,
            bar,
            ..
        } = node.kind
        else {
            return None;
        };
        let (_, [left, _, right, _], _) = self.buttons.iter().find(|(each, _, _)| *each == id)?;
        let scale = (right - left) / width;
        let knob = bar * scale;
        let [start, _] = to_display([origin_x + left + knob / 2.0, 0.0]);
        let [end, _] = to_display([origin_x + right - knob / 2.0, 0.0]);
        let along = ((x - start) / (end - start)).clamp(0.0, 1.0);
        let steps = ((max - min) * along / page).round();
        Some(steps.mul_add(page, min).clamp(min, max))
    }

    /// Slider `id`'s value at display x `x` in a drag that pressed at `from_x` with the value `from_value`: the press's
    /// offset from the knob kept, the value moved by the share of the travel (width less knob) the pointer moved, as
    /// the PC's `ScrollBar3D` (`0x66aa8b`-`0x66ac3d`); whole, held in its range. Rounding: **assumed** to the nearest.
    #[must_use]
    pub fn slider_drag(&self, id: &str, x: f32, from_x: f32, from_value: f32) -> Option<f32> {
        let (min, max, start, end) = self.slider_travel(id)?;
        let moved = (x - from_x) / (end - start) * (max - min);
        Some((from_value + moved).round().clamp(min, max))
    }

    /// Where display x `x` falls against slider `id`'s knob at `value`: `None` on the knob, else whether it is past it.
    #[must_use]
    pub fn slider_side(&self, id: &str, x: f32, value: f32) -> Option<Option<bool>> {
        let (min, max, start, end) = self.slider_travel(id)?;
        let (_, [left, _, right, _], _) = self.buttons.iter().find(|(each, _, _)| *each == id)?;
        let screen::Kind::Scrollbar {
            rect: [_, _, width, _],
            bar,
            ..
        } = screen::find(&self.screen.nodes, id)?.kind
        else {
            return None;
        };
        let [half, _] = to_display([bar * (right - left) / width / 2.0, 0.0]);
        let [zero, _] = to_display([0.0, 0.0]);
        let half = half - zero;
        let centre = ((value - min) / (max - min)).mul_add(end - start, start);
        if (x - centre).abs() < half {
            return Some(None);
        }
        Some(Some(x > centre))
    }

    /// Slider `id`'s range and its knob centre's travel in display x, the dialog placed at page point 0, 0.
    fn slider_travel(&self, id: &str) -> Option<(f32, f32, f32, f32)> {
        let node = screen::find(&self.screen.nodes, id)?;
        let screen::Kind::Scrollbar {
            rect: [_, _, width, _],
            min,
            max,
            bar,
            ..
        } = node.kind
        else {
            return None;
        };
        let (_, [left, _, right, _], _) = self.buttons.iter().find(|(each, _, _)| *each == id)?;
        let knob = bar * (right - left) / width;
        let [start, _] = to_display([left + knob / 2.0, 0.0]);
        let [end, _] = to_display([right - knob / 2.0, 0.0]);
        Some((min, max, start, end))
    }

    /// The ids of the buttons holding display point `x`, `y`, the dialog placed at page point `origin`, in document
    /// order.
    pub fn hits(&self, origin: [f32; 2], x: f32, y: f32) -> impl Iterator<Item = &str> {
        self.buttons
            .iter()
            .enumerate()
            .filter(move |&(index, _)| {
                self.button_box(origin, index)
                    .is_some_and(|[left, top, right, bottom]| {
                        (left..right).contains(&x) && (top..bottom).contains(&y)
                    })
            })
            .map(|(_, (id, _, _))| *id)
    }
}

/// The slider knob under the pointer and since when.
///
/// A `slider-over` state (an additive copy of the knob faded in over 0.2 s) runs from its arrival, which plays
/// `mouseover` (backlog-9 run4 f3115; data4's `sound.svg` and `text.svg`). A track click or a drag that brings the knob
/// under the pointer is an arrival too; a drag keeps the knob over.
#[derive(Default)]
pub struct KnobOver<K>(Option<(K, Micros)>);

impl<K: PartialEq> KnobOver<K> {
    /// The pointer on knob `on` at `time`, `held` while a drag holds a knob: whether the pointer just arrived.
    pub fn update(&mut self, time: Micros, on: Option<K>, held: bool) -> bool {
        match on {
            Some(knob) if self.0.as_ref().is_none_or(|(over, _)| *over != knob) => {
                self.0 = Some((knob, time));
                true
            }
            None if !held => {
                self.0 = None;
                false
            }
            _ => false,
        }
    }

    /// Since when the pointer stands on knob `knob`.
    pub fn since(&self, knob: &K) -> Option<Micros> {
        self.0
            .as_ref()
            .filter(|(over, _)| over == knob)
            .map(|&(_, since)| since)
    }
}

/// A screen's buttons as the pad and the pointer see them.
///
/// It holds the focused button, the one under the pointer, and when each entered its state, in the screen's own clock
/// (microseconds or frames): its animates run from there.
pub struct Buttons<K> {
    focus: Option<K>,
    over: Option<K>,
    /// Each button known so far, its focus and over flags and when it entered them.
    entered: Vec<(K, (bool, bool), u64)>,
}

impl<K: Copy + PartialEq> Buttons<K> {
    /// `keys` at rest since `at`, `focus` focused.
    pub fn new(keys: impl IntoIterator<Item = K>, focus: Option<K>, at: u64) -> Self {
        let entered = keys
            .into_iter()
            .map(|key| (key, (focus == Some(key), false), at))
            .collect();
        Self {
            focus,
            over: None,
            entered,
        }
    }

    #[must_use]
    pub const fn focus(&self) -> Option<K> {
        self.focus
    }

    #[must_use]
    pub const fn over(&self) -> Option<K> {
        self.over
    }

    /// Moves the focus and the pointer's button at `at`; a button whose state changes restarts its animates there.
    pub fn set(&mut self, at: u64, focus: Option<K>, over: Option<K>) {
        for (key, flags, since) in &mut self.entered {
            let now = (focus == Some(*key), over == Some(*key));
            if *flags != now {
                *flags = now;
                *since = at;
            }
        }
        self.focus = focus;
        self.over = over;
    }

    /// Puts the pointer over `over` at `at`; true when it entered a new button, which plays `mouseover`.
    pub fn hover(&mut self, at: u64, over: Option<K>) -> bool {
        let enters = over.is_some() && over != self.over;
        self.set(at, self.focus, over);
        enters
    }

    /// Moves the focus one place along `stops`, wrapping at both ends as the PC's arrows do, at `at`; with no focus,
    /// Forward takes the first stop and Back the last. True when the focus moved, which plays `focus`.
    pub fn step(&mut self, at: u64, stops: &[K], forward: bool) -> bool {
        let Some(last) = stops.len().checked_sub(1) else {
            return false;
        };
        let next = match self
            .focus
            .and_then(|focus| stops.iter().position(|key| *key == focus))
        {
            Some(index) if forward => (index + 1) % stops.len(),
            Some(index) => (index + last) % stops.len(),
            None if forward => 0,
            None => last,
        };
        let moves = self.focus != Some(stops[next]);
        self.set(at, Some(stops[next]), self.over);
        moves
    }

    /// Button `key`'s state name and how long it has been in it at `at`. A screen that is not yet `live` shows every
    /// button at rest.
    #[must_use]
    pub fn state(&self, key: K, at: u64, live: bool) -> (&'static str, u64) {
        let name = match (
            live && self.focus == Some(key),
            live && self.over == Some(key),
        ) {
            (false, false) => "off",
            (true, false) => "off_focus",
            (false, true) => "off_over",
            (true, true) => "off_focusover",
        };
        let since = self
            .entered
            .iter()
            .find(|(each, _, _)| *each == key)
            .map_or(0, |(_, _, since)| at.saturating_sub(*since));
        (name, since)
    }

    /// Keeps only `keys`, adding the new ones at rest since `at`: a screen whose buttons change.
    pub fn resize(&mut self, keys: impl IntoIterator<Item = K>, at: u64) {
        let keys: Vec<K> = keys.into_iter().collect();
        self.entered.retain(|(key, _, _)| keys.contains(key));
        for key in keys {
            if !self.entered.iter().any(|(each, _, _)| *each == key) {
                self.entered.push((key, (false, false), at));
            }
        }
    }
}

/// `text` parsed on the calling thread, once a run: a dialog opened again keeps its parse. The set of system screens
/// is fixed, so what stays is bounded by their files.
///
/// # Errors
/// As [`Parsed::read`].
pub(crate) fn parsed(path: &str, text: String) -> Result<&'static Parsed, String> {
    static PARSED: OnceLock<Mutex<HashMap<String, &'static Parsed>>> = OnceLock::new();
    let mut parsed = PARSED
        .get_or_init(Mutex::default)
        .lock()
        .map_err(|error| error.to_string())?;
    if let Some(known) = parsed.get(&text) {
        return Ok(known);
    }
    let read = Parsed::read(path, &text)?;
    parsed.insert(text, read);
    drop(parsed);
    Ok(read)
}
