//! A screen SVG resolved to what one frame shows.
//!
//! The result lists each picture with its place in the screen's root units, its
//! opacity and blend, bottom first. Each `ui:button` shows the group its current state names (`off` when the state has
//! no group of its own). The groups a button's states name sit in the page, not in `<defs>`, in `title.svg`; they draw
//! only through their button, as a slider's knobs leave the page (`research/system-screens.md`, "Knobs"). Drawing the pictures is the platform's: they are DZIs it loads like any other.

use format::screen::{Animate, Calc, Kind, Node, Screen, find};
use format::tf::Transform;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub struct Placed<'a> {
    pub paint: Paint<'a>,
    /// Left, top, right, bottom in the root's units; a mirrored picture has right before left or bottom above top.
    pub rect: [f32; 4],
    pub opacity: f32,
    /// The `Add` filter: a screen blend over what lies below.
    pub add: bool,
    /// The id of the `<ui:button>` whose state drew it, if any.
    pub button: Option<&'a str>,
}

/// What a placed rectangle shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Paint<'a> {
    /// The picture's href as written, `./name.png` for `name.dzi`.
    Picture(&'a str),
    Fill([u8; 4]),
    /// A `ui:richtext` box for the engine's text: its colour, `None` when the file gives none, and its `fontsize`.
    Text {
        colour: Option<[u8; 4]>,
        size: u32,
        /// A `ui:textedit`: the player's text.
        edit: bool,
    },
}

/// What story picture `screen` shows `seconds` after it showed.
#[must_use]
pub fn play(screen: &Screen, seconds: f32) -> Vec<Placed<'_>> {
    let state = |_: &str| ("off", 0.0);
    let mut walk = Walk {
        find: &|id| find(&screen.nodes, id),
        states: &BTreeSet::new(),
        state: &state,
        value: &|_| None,
        placed: Vec::new(),
        slots: None,
        inside: 0,
    };
    walk.nodes(&screen.nodes, Transform::IDENTITY, 1.0, seconds);
    walk.placed
}

/// What `screen` shows with each button in `state(button id)`.
///
/// The state is an attribute name such as `off_focus`, with the seconds since the button entered it. A state's `<animate>`s run from that entry (**assumed**: the SVG's `begin='0'`
/// read as the moment the state group shows; not traced on the PC).
#[must_use]
pub fn resolve(screen: &Screen, state: impl Fn(&str) -> (&'static str, f32)) -> Vec<Placed<'_>> {
    resolve_sliders(screen, state, |_| None)
}

/// What `screen` shows as [`resolve`] does, each `ui:scrollbar` with a knob at its value.
///
/// The knob is the one `state(slider id)` names (`slider-normal`, `slider-focus` or `slider-over`; another name draws
/// `slider-normal`), centred at the place of `value(slider id)`, held in the slider's range. A slider with no value
/// draws no knob.
#[must_use]
pub fn resolve_sliders(
    screen: &Screen,
    state: impl Fn(&str) -> (&'static str, f32),
    value: impl Fn(&str) -> Option<f32>,
) -> Vec<Placed<'_>> {
    let mut states = BTreeSet::new();
    collect_states(&screen.nodes, &mut states);
    let mut walk = Walk {
        find: &|id| find(&screen.nodes, id),
        states: &states,
        state: &state,
        value: &value,
        placed: Vec::new(),
        slots: None,
        inside: 0,
    };
    walk.nodes(&screen.nodes, Transform::IDENTITY, 1.0, 0.0);
    walk.placed
}

/// A screen's nodes by id, and the ids its buttons' and sliders' states name.
///
/// A big page asks for hundreds of ids in one walk, each a search of the whole tree without this.
struct Index<'a> {
    nodes: BTreeMap<&'a str, &'a Node>,
    states: BTreeSet<&'a str>,
}

impl<'a> Index<'a> {
    fn new(nodes: &'a [Node]) -> Self {
        /// Adds what [`find`] would find: the first node of an id, a group before what it holds.
        fn add<'a>(nodes: &'a [Node], found: &mut BTreeMap<&'a str, &'a Node>) {
            for node in nodes {
                if let Some(id) = &node.id {
                    found.entry(id).or_insert(node);
                }
                if let Kind::Group { children, .. } = &node.kind {
                    add(children, found);
                }
            }
        }
        let mut index = Self {
            nodes: BTreeMap::new(),
            states: BTreeSet::new(),
        };
        add(nodes, &mut index.nodes);
        collect_states(nodes, &mut index.states);
        index
    }
}

/// What [`resolve_sliders`] last gave for a screen, kept with the state each button and slider drew in.
///
/// [`Kept::resolve`] walks again only the buttons and sliders whose state, seconds or value changed: a focus pulse
/// re-places its own button's pictures and nothing else. Seconds past the end of every animate in a button's states
/// draw the same, so a settled button walks no more.
#[derive(Clone)]
pub struct Kept<'a> {
    screen: &'a Screen,
    index: Arc<Index<'a>>,
    slots: Vec<Slot<'a>>,
    placed: Vec<Placed<'a>>,
    /// A button drawn inside another's state: walked whole each time.
    nested: bool,
}

/// A button or slider as the walk met it, with what it drew.
#[derive(Clone)]
struct Slot<'a> {
    node: &'a Node,
    at: Transform,
    opacity: f32,
    clock: f32,
    /// The seconds from which none of its states' animates changes any more; infinite with a repeating one.
    settle: f32,
    key: Key,
    placed: std::ops::Range<usize>,
}

/// What a button or slider draws from: its state's name, its seconds until it settles and a slider's value.
#[derive(Clone, Copy, PartialEq)]
struct Key {
    state: &'static str,
    seconds: Option<f32>,
    value: Option<f32>,
}

impl<'a> Kept<'a> {
    #[must_use]
    pub fn new(screen: &'a Screen) -> Self {
        Self {
            screen,
            index: Arc::new(Index::new(&screen.nodes)),
            slots: Vec::new(),
            placed: Vec::new(),
            nested: true,
        }
    }

    /// What [`resolve_sliders`] gives, walking only what changed since the last call.
    pub fn resolve(
        &mut self,
        state: impl Fn(&str) -> (&'static str, f32),
        value: impl Fn(&str) -> Option<f32>,
    ) -> Vec<Placed<'a>> {
        if self.nested {
            self.walk_whole(&state, &value);
            return self.placed.clone();
        }
        let index = Arc::clone(&self.index);
        let keys: Vec<Key> = self
            .slots
            .iter()
            .map(|slot| key(slot.node, slot.settle, &state, &value))
            .collect();
        if keys
            .iter()
            .zip(&self.slots)
            .all(|(key, slot)| *key == slot.key)
        {
            return self.placed.clone();
        }
        let mut walk = Walk {
            find: &|id| index.nodes.get(id).copied(),
            states: &index.states,
            state: &state,
            value: &value,
            placed: Vec::with_capacity(self.placed.len()),
            slots: None,
            inside: 0,
        };
        let mut copied = 0;
        for (slot, key) in self.slots.iter_mut().zip(keys) {
            walk.placed
                .extend_from_slice(&self.placed[copied..slot.placed.start]);
            let start = walk.placed.len();
            if key == slot.key {
                walk.placed
                    .extend_from_slice(&self.placed[slot.placed.clone()]);
            } else {
                walk.node(slot.node, slot.at, slot.opacity, slot.clock);
                slot.key = key;
            }
            copied = slot.placed.end;
            slot.placed = start..walk.placed.len();
        }
        walk.placed.extend_from_slice(&self.placed[copied..]);
        self.placed = walk.placed;
        self.placed.clone()
    }

    fn walk_whole(
        &mut self,
        state: &impl Fn(&str) -> (&'static str, f32),
        value: &dyn Fn(&str) -> Option<f32>,
    ) {
        let index = Arc::clone(&self.index);
        let mut walk = Walk {
            find: &|id| index.nodes.get(id).copied(),
            states: &index.states,
            state,
            value,
            placed: Vec::new(),
            slots: Some((Vec::new(), false)),
            inside: 0,
        };
        walk.nodes(&self.screen.nodes, Transform::IDENTITY, 1.0, 0.0);
        let (slots, nested) = walk.slots.take().unwrap_or_default();
        self.slots = slots;
        self.nested = nested;
        self.placed = walk.placed;
    }
}

fn key(
    node: &Node,
    settle: f32,
    state: &impl Fn(&str) -> (&'static str, f32),
    value: &dyn Fn(&str) -> Option<f32>,
) -> Key {
    let id = node.id.as_deref().unwrap_or_default();
    let (name, seconds) = state(id);
    let value = matches!(node.kind, Kind::Scrollbar { .. })
        .then(|| value(id))
        .flatten();
    Key {
        state: name,
        seconds: (seconds < settle).then_some(seconds),
        value,
    }
}

/// The seconds after which no animate under `node`, through its `use`s and its button's or slider's states, changes:
/// infinite under a repeating one. A margin keeps a settled clock's progress at or past 1 in `f32`.
fn settle<'a>(find: &dyn Fn(&str) -> Option<&'a Node>, node: &Node, depth: u32) -> f32 {
    const MARGIN: f32 = 0.001;
    let animate = |animate: &Animate| {
        if animate.repeat {
            f32::INFINITY
        } else {
            animate.begin + animate.dur.max(0.0) + MARGIN
        }
    };
    if depth > 16 {
        return f32::INFINITY;
    }
    let below = |href: &str| {
        find(href.trim_start_matches('#')).map_or(0.0, |used| settle(find, used, depth + 1))
    };
    match &node.kind {
        Kind::Scale(each) | Kind::Opacity(each) => animate(each),
        Kind::Translate { x, y, .. } => animate(x).max(animate(y)),
        Kind::Use {
            href, animations, ..
        } => animations
            .iter()
            .map(|child| settle(find, child, depth + 1))
            .fold(below(href), f32::max),
        Kind::Group { children, .. } => children
            .iter()
            .map(|child| settle(find, child, depth + 1))
            .fold(0.0, f32::max),
        Kind::Button { states, .. } => states
            .iter()
            .map(|(_, href)| below(href))
            .fold(0.0, f32::max),
        Kind::Scrollbar { knobs, .. } => knobs
            .iter()
            .map(|(_, href)| below(href))
            .fold(0.0, f32::max),
        _ => 0.0,
    }
}

/// Each `ui:button`, `ui:scrollbar` and `ui:textedit` of `screen` drawn in place, in document order.
///
/// Each comes with its id, its hit box (left, top, right, bottom in the root's units, through its groups' own
/// transforms) and whether it is a tab stop.
#[must_use]
pub fn buttons(screen: &Screen) -> Vec<(&str, [f32; 4], bool)> {
    fn walk<'a>(nodes: &'a [Node], at: Transform, found: &mut Vec<(&'a str, [f32; 4], bool)>) {
        for node in nodes.iter().filter(|node| !node.defined) {
            match &node.kind {
                Kind::Group {
                    transform,
                    children,
                    ..
                } => walk(children, then(at, *transform), found),
                Kind::Button {
                    rect: [x, y, width, height],
                    tabstop,
                    ..
                }
                | Kind::Scrollbar {
                    rect: [x, y, width, height],
                    tabstop,
                    ..
                }
                | Kind::Text {
                    rect: [x, y, width, height],
                    tabstop,
                    edit: true,
                    ..
                } => {
                    let [left, top] = apply(at, [*x, *y]);
                    let [right, bottom] = apply(at, [x + width, y + height]);
                    found.push((
                        node.id.as_deref().unwrap_or_default(),
                        [left, top, right, bottom],
                        *tabstop,
                    ));
                }
                _ => {}
            }
        }
    }
    let mut found = Vec::new();
    walk(&screen.nodes, Transform::IDENTITY, &mut found);
    found
}

/// The `<image>`, `<rect>` or `ui:custom` `id`'s place through its groups' transforms, in `<defs>` or not.
///
/// Left, top, right, bottom in the root's units: a template's place, such as the save slots' `item_*` rects.
#[must_use]
pub fn rect(screen: &Screen, id: &str) -> Option<[f32; 4]> {
    fn walk(nodes: &[Node], at: Transform, id: &str) -> Option<[f32; 4]> {
        nodes.iter().find_map(|node| match &node.kind {
            Kind::Group {
                transform,
                children,
                ..
            } => walk(children, then(at, *transform), id),
            Kind::Image {
                rect: [x, y, width, height],
                ..
            }
            | Kind::Rect {
                rect: [x, y, width, height],
                ..
            }
            | Kind::Custom {
                rect: [x, y, width, height],
            } if node.id.as_deref() == Some(id) => {
                let [left, top] = apply(at, [*x, *y]);
                let [right, bottom] = apply(at, [x + width, y + height]);
                Some([left, top, right, bottom])
            }
            _ => None,
        })
    }
    walk(&screen.nodes, Transform::IDENTITY, id)
}

/// Adds the ids the buttons and sliders under `nodes` show in their states.
fn collect_states<'a>(nodes: &'a [Node], found: &mut BTreeSet<&'a str>) {
    for node in nodes {
        match &node.kind {
            Kind::Button { states, .. } => {
                found.extend(states.iter().filter_map(|(_, href)| href.strip_prefix('#')));
            }
            Kind::Scrollbar { knobs, .. } => {
                found.extend(knobs.iter().map(|(_, href)| href.trim_start_matches('#')));
            }
            Kind::Group { children, .. } => collect_states(children, found),
            _ => {}
        }
    }
}

struct Walk<'s, 'a, F> {
    /// The node of an id.
    find: &'s dyn Fn(&str) -> Option<&'a Node>,
    /// The ids a button state names: drawn only by their button.
    states: &'s BTreeSet<&'a str>,
    state: &'s F,
    /// A slider's value by its id.
    value: &'s dyn Fn(&str) -> Option<f32>,
    placed: Vec<Placed<'a>>,
    /// While a [`Kept`] walks the whole screen: each button and slider met outside another's state, and whether one
    /// was met inside.
    slots: Option<(Vec<Slot<'a>>, bool)>,
    /// How many buttons' or sliders' states the walk is in.
    inside: u32,
}

impl<'a, F: Fn(&str) -> (&'static str, f32)> Walk<'_, 'a, F> {
    /// Walks button or slider `node` as [`Self::node`] does, kept as a slot when a [`Kept`] walks.
    fn slot(&mut self, node: &'a Node, at: Transform, opacity: f32, clock: f32) {
        if self.slots.is_none() {
            self.drawn(node, at, opacity, clock);
            return;
        }
        if self.inside > 0 {
            if let Some((_, nested)) = &mut self.slots {
                *nested = true;
            }
            self.drawn(node, at, opacity, clock);
            return;
        }
        let start = self.placed.len();
        self.inside += 1;
        self.drawn(node, at, opacity, clock);
        self.inside -= 1;
        let settle = settle(self.find, node, 0);
        let key = key(node, settle, self.state, self.value);
        if let Some((slots, _)) = &mut self.slots {
            slots.push(Slot {
                node,
                at,
                opacity,
                clock,
                settle,
                key,
                placed: start..self.placed.len(),
            });
        }
    }

    fn nodes(&mut self, nodes: &'a [Node], at: Transform, opacity: f32, clock: f32) {
        let states = self.states;
        let shown = nodes.iter().filter(|node| {
            !node.defined && !node.id.as_deref().is_some_and(|id| states.contains(id))
        });
        for node in shown {
            self.node(node, at, opacity, clock);
        }
    }

    /// Places a richtext's `paint` over page rect `x`, `y`, `width`, `height` under `at`.
    fn text(
        &mut self,
        at: Transform,
        [x, y, width, height]: [f32; 4],
        paint: Paint<'a>,
        opacity: f32,
    ) {
        let [left, top] = apply(at, [x, y]);
        let [right, bottom] = apply(at, [x + width, y + height]);
        self.placed.push(Placed {
            paint,
            rect: [left, top, right, bottom],
            opacity,
            add: false,
            button: None,
        });
    }

    /// Slider `node`'s knob in its state, centred on 0,0 in the file, centred on its value's place under `at`.
    fn knob(&mut self, node: &'a Node, at: Transform, opacity: f32, clock: f32) {
        let Kind::Scrollbar {
            rect: [x, y, width, height],
            min,
            max,
            bar,
            knobs,
            ..
        } = &node.kind
        else {
            return;
        };
        let Some(value) = node.id.as_deref().and_then(self.value) else {
            return;
        };
        let (state, seconds) = node
            .id
            .as_deref()
            .map_or(("slider-normal", clock), |id| (self.state)(id));
        let Some(used) = knobs
            .iter()
            .find(|(name, _)| *name == state)
            .or_else(|| knobs.iter().find(|(name, _)| *name == "slider-normal"))
            .and_then(|(_, href)| (self.find)(href.trim_start_matches('#')))
        else {
            return;
        };
        let along = if max > min {
            ((value - min) / (max - min)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        // The PC truncates the knob's travel to whole SVG px (dialog-19's run: the text and sound pages' ten knobs).
        let travel = (along * (width - bar)).floor();
        let centre = Transform {
            scale: [1.0; 2],
            offset: [x + bar / 2.0 + travel, y + height / 2.0],
        };
        let first = self.placed.len();
        self.node(used, then(at, centre), opacity, seconds);
        for placed in &mut self.placed[first..] {
            placed.button = node.id.as_deref();
        }
    }

    fn node(&mut self, node: &'a Node, at: Transform, opacity: f32, clock: f32) {
        let find = self.find;
        let target = |href: &str| href.strip_prefix('#').and_then(find);
        match &node.kind {
            Kind::Image {
                href,
                rect: [x, y, width, height],
                opacity: own,
                add,
            } => {
                let [left, top] = apply(at, [*x, *y]);
                let [right, bottom] = apply(at, [x + width, y + height]);
                self.placed.push(Placed {
                    paint: Paint::Picture(href),
                    rect: [left, top, right, bottom],
                    opacity: opacity * own,
                    add: *add,
                    button: None,
                });
            }
            Kind::Rect {
                rect: [x, y, width, height],
                fill,
                opacity: own,
            } => {
                let [left, top] = apply(at, [*x, *y]);
                let [right, bottom] = apply(at, [x + width, y + height]);
                if fill[3] > 0 {
                    self.placed.push(Placed {
                        paint: Paint::Fill(*fill),
                        rect: [left, top, right, bottom],
                        opacity: opacity * own,
                        add: false,
                        button: None,
                    });
                }
            }
            Kind::Use {
                href,
                transform,
                opacity: own,
                animations,
                add,
            } => {
                let (inner, own) = animated(animations, *transform, *own, clock);
                let Some(used) = target(href) else {
                    return;
                };
                let first = self.placed.len();
                self.node(used, then(at, inner), opacity * own, clock);
                if *add {
                    for placed in &mut self.placed[first..] {
                        placed.add = true;
                    }
                }
            }
            Kind::Group {
                transform,
                opacity: own,
                children,
            } => {
                let (inner, own) = animated(children, *transform, *own, clock);
                self.nodes(children, then(at, inner), opacity * own, clock);
            }
            &Kind::Text {
                rect,
                colour,
                size,
                edit,
                ..
            } => {
                self.text(at, rect, Paint::Text { colour, size, edit }, opacity);
            }
            Kind::Scale(_)
            | Kind::Opacity(_)
            | Kind::Translate { .. }
            | Kind::Audio { .. }
            | Kind::Custom { .. } => {}
            Kind::Scrollbar { .. } | Kind::Button { .. } => self.slot(node, at, opacity, clock),
        }
    }

    /// Button or slider `node` in its state.
    fn drawn(&mut self, node: &'a Node, at: Transform, opacity: f32, clock: f32) {
        let find = self.find;
        let target = |href: &str| href.strip_prefix('#').and_then(find);
        match &node.kind {
            Kind::Scrollbar { .. } => self.knob(node, at, opacity, clock),
            Kind::Button { states, .. } => {
                let (wanted, since) = (self.state)(node.id.as_deref().unwrap_or_default());
                let shown = states
                    .iter()
                    .find(|(name, _)| *name == wanted)
                    .or_else(|| states.iter().find(|(name, _)| *name == "off"));
                if let Some(used) = shown.and_then(|(_, href)| target(href)) {
                    let first = self.placed.len();
                    self.node(used, at, opacity, since);
                    for placed in &mut self.placed[first..] {
                        placed.button = node.id.as_deref();
                    }
                }
            }
            _ => {}
        }
    }
}

/// A group's transform and opacity at `clock`, its children's animations applied: a translate after (`sum`) or in
/// place of its own transform, then a scale; its last opacity animate in place of its own opacity.
fn animated(children: &[Node], own: Transform, opacity: f32, clock: f32) -> (Transform, f32) {
    let mut transform = own;
    let mut opacity = opacity;
    for child in children {
        let Kind::Translate { x, y, sum } = &child.kind else {
            continue;
        };
        let (Some(x), Some(y)) = (value(x, clock), value(y, clock)) else {
            continue;
        };
        let moved = Transform {
            scale: [1.0; 2],
            offset: [x, y],
        };
        transform = if *sum { then(own, moved) } else { moved };
    }
    // Of an element's opacity animates the PC runs only its last: a story rect's 72 ms flash before a later fade is
    // never drawn (pictures-5, r_1_1_j, six rects at the PC's frame times).
    let fade = children.iter().rev().find_map(|child| match &child.kind {
        Kind::Opacity(animate) => Some(animate),
        _ => None,
    });
    if let Some(value) = fade.and_then(|fade| value(fade, clock)) {
        opacity = value;
    }
    let grown = children.iter().find_map(|child| match &child.kind {
        Kind::Scale(animate) => value(animate, clock),
        _ => None,
    });
    let scale = grown.map_or(Transform::IDENTITY, |grown| Transform {
        scale: [grown; 2],
        offset: [0.0; 2],
    });
    (then(transform, scale), opacity)
}

/// `animate`'s value `seconds` after its parent showed; `None` before its `begin`.
fn value(animate: &Animate, seconds: f32) -> Option<f32> {
    let seconds = seconds - animate.begin;
    if seconds < 0.0 {
        return None;
    }
    let last = animate.values.last().copied().unwrap_or(1.0);
    if animate.dur <= 0.0 {
        return Some(last);
    }
    let mut progress = seconds / animate.dur;
    if animate.repeat {
        progress = progress.fract();
    } else if progress >= 1.0 {
        return Some(last);
    }
    Some(between(animate, progress))
}

/// Half a unit of the sixth decimal the SVGs write keyTimes to: `0.666667` stands for 2/3, which a frame
/// reaches exactly (main-27: the `noise` SVG's third cell).
const KEY_ROUNDING: f32 = 5e-7;

/// `animate`'s value at `progress`, a fraction of its duration below 1.
fn between(animate: &Animate, progress: f32) -> f32 {
    let last = animate.values.last().copied().unwrap_or(1.0);
    if animate.calc == Calc::Discrete {
        return animate
            .key_times
            .iter()
            .zip(&animate.values)
            .take_while(|&(&key, _)| key <= progress + KEY_ROUNDING)
            .last()
            .map_or(last, |(_, &value)| value);
    }
    let keys = animate.key_times.iter().zip(&animate.values).enumerate();
    let mut before = (0.0, animate.values.first().copied().unwrap_or(1.0));
    for (index, (&key, &to)) in keys {
        if progress <= key {
            let (from_key, from) = before;
            let span = key - from_key;
            let mut along = if span > 0.0 {
                (progress - from_key) / span
            } else {
                1.0
            };
            if let Calc::Spline(splines) = &animate.calc
                && let Some(spline) = index.checked_sub(1).and_then(|at| splines.get(at))
            {
                along = ease(*spline, along);
            }
            return (to - from).mul_add(along, from);
        }
        before = (key, to);
    }
    last
}

/// The cubic Bezier easing `[x1, y1, x2, y2]` (from 0,0 to 1,1) at time fraction `x`, its parameter found by bisection.
fn ease([x1, y1, x2, y2]: [f32; 4], x: f32) -> f32 {
    let curve = |a: f32, b: f32, t: f32| {
        let u = 1.0 - t;
        (3.0 * u * u * t).mul_add(a, (3.0 * u * t * t).mul_add(b, t * t * t))
    };
    let (mut low, mut high) = (0.0_f32, 1.0_f32);
    for _ in 0..24 {
        let middle = f32::midpoint(low, high);
        if curve(x1, x2, middle) < x {
            low = middle;
        } else {
            high = middle;
        }
    }
    curve(y1, y2, f32::midpoint(low, high))
}

/// `outer` applied after `inner`.
const fn then(outer: Transform, inner: Transform) -> Transform {
    Transform {
        scale: [
            outer.scale[0] * inner.scale[0],
            outer.scale[1] * inner.scale[1],
        ],
        offset: apply(outer, inner.offset),
    }
}

const fn apply(transform: Transform, [x, y]: [f32; 2]) -> [f32; 2] {
    [
        transform.scale[0].mul_add(x, transform.offset[0]),
        transform.scale[1].mul_add(y, transform.offset[1]),
    ]
}

#[cfg(test)]
mod tests {
    use super::{Kept, Paint, Placed, play, resolve, resolve_sliders};

    const SCREEN: &str = "<svg width='640px' height='360px'>
        <g transform='scale(0.5)'>
        <image id='frame' x='0' y='0' width='1280' height='720' xlink:href='./frame.png'/>
        <defs>
          <image id='a_n' x='10' y='20' width='30' height='40' xlink:href='./a_n.png'/>
          <image id='a_o' x='10' y='20' width='30' height='40' xlink:href='./a_o.png' filter='url(#Add)'/>
        </defs>
        <g id='a' opacity='0.5'>
          <g id='a_normal'><use xlink:href='#a_n'/></g>
          <g id='a_focus'><use xlink:href='#a_n'/><use xlink:href='#a_o'/></g>
          <ui:button id='a_btn' x='12' y='21' width='26' height='38' off='#a_normal' off_focus='#a_focus'/>
        </g>";

    const ANIMATED: &str = "<svg width='640px' height='360px'>
        <defs>
          <image id='a_n' x='0' y='0' width='8' height='8' xlink:href='./a_n.png'/>
          <image id='a_o' x='0' y='0' width='8' height='8' xlink:href='./a_o.png' filter='url(#Add)'/>
        </defs>
        <g id='a'>
          <defs><g id='a_f'><use xlink:href='#a_o'>
            <animate attributeName='opacity' begin='0' dur='1' keyTimes='0;0.5;1' values='1;0;1' repeatDur='indefinite'/>
          </use></g></defs>
          <g id='a_over'><use xlink:href='#a_n'/><use xlink:href='#a_o'>
            <animate attributeName='opacity' begin='0' dur='0.2' keyTimes='0;1' values='0;1' fill='freeze'/>
          </use></g>
          <g id='a_focus'><use xlink:href='#a_n'/><use xlink:href='#a_f'/></g>
          <ui:button id='a_btn' x='0' y='0' width='8' height='8' off_focus='#a_focus' off_over='#a_over'/>
        </g>
        </svg>";

    /// A slider's knob, loose in the page and centred on 0,0, leaves the page's corner and centres on the value's place:
    /// the knob's centre runs from half a knob inside the left end to half a knob inside the right, in whole SVG px.
    #[test]
    fn a_slider_draws_its_knob_at_its_value_and_never_at_the_corner() {
        let screen = format::screen::parse(
            "<svg width='640px' height='360px'><g transform='scale(0.5)'>
            <defs><image id='knob' x='-10' y='-10' width='20' height='20' xlink:href='./knob.png'/></defs>
            <use id='v_knob_normal' xlink:href='#knob'/>
            <ui:scrollbar id='v_vol' x='100' y='200' width='477' height='40' min='0' max='100' page='10' bar='20'
              slider-normal='v_knob_normal'/>
            </g></svg>",
        )
        .unwrap();
        assert_eq!(resolve(&screen, |_| ("off", 0.0)), []);
        let knob = |value| {
            resolve_sliders(
                &screen,
                |_| ("off", 0.0),
                |id| (id == "v_vol").then_some(value),
            )
            .into_iter()
            .map(|placed| (placed.rect, placed.button))
            .collect::<Vec<_>>()
        };
        assert_eq!(knob(0.0), [([50.0, 105.0, 60.0, 115.0], Some("v_vol"))]);
        assert_eq!(knob(45.0), [([152.5, 105.0, 162.5, 115.0], Some("v_vol"))]);
        assert_eq!(knob(50.0), [([164.0, 105.0, 174.0, 115.0], Some("v_vol"))]);
        assert_eq!(knob(250.0), [([278.5, 105.0, 288.5, 115.0], Some("v_vol"))]);
    }

    #[test]
    fn a_button_shows_its_state_group_through_the_scale_wrapper() {
        let screen = format::screen::parse(SCREEN).unwrap();
        let frame = Placed {
            paint: Paint::Picture("./frame.png"),
            rect: [0.0, 0.0, 640.0, 360.0],
            opacity: 1.0,
            add: false,
            button: None,
        };
        let a = |href, add| Placed {
            paint: Paint::Picture(href),
            rect: [5.0, 10.0, 20.0, 30.0],
            opacity: 0.5,
            add,
            button: Some("a_btn"),
        };
        assert_eq!(
            resolve(&screen, |_| ("off", 0.0)),
            vec![frame.clone(), a("./a_n.png", false)]
        );
        assert_eq!(
            resolve(&screen, |id| if id == "a_btn" {
                ("off_focus", 0.0)
            } else {
                ("off", 0.0)
            }),
            vec![frame, a("./a_n.png", false), a("./a_o.png", true)]
        );
        assert_eq!(resolve(&screen, |_| ("off_over", 0.0)).len(), 2);
    }

    #[test]
    fn an_over_scale_grows_its_group_about_the_translated_centre() {
        let screen = format::screen::parse(
            "<svg width='16px' height='16px'>
            <ui:button id='a_btn' x='0' y='0' width='8' height='8' off='#a_over'/>
            <g id='a_over' transform='translate(4,4)'>
              <animateTransform attributeName='transform' type='scale' begin='0' dur='1' keyTimes='0;1' values='1;2' fill='freeze' additive='sum'/>
              <g transform='translate(-4,-4)'>
                <image x='0' y='0' width='8' height='8' xlink:href='./a.png'/>
              </g>
            </g>
            </svg>",
        )
        .unwrap();
        let rect = |seconds| resolve(&screen, |_| ("off", seconds))[0].rect;
        assert_eq!(rect(0.0), [0.0, 0.0, 8.0, 8.0]);
        assert_eq!(rect(0.5), [-2.0, -2.0, 10.0, 10.0]);
        assert_eq!(rect(3.0), [-4.0, -4.0, 12.0, 12.0]);
    }

    #[test]
    fn a_focus_blink_and_an_over_fade_follow_their_animates() {
        let screen = format::screen::parse(ANIMATED).unwrap();
        let glow = |state, seconds| {
            resolve(&screen, |_| (state, seconds))
                .iter()
                .find(|placed| placed.add)
                .map(|placed| placed.opacity)
        };
        assert_eq!(glow("off_focus", 0.0), Some(1.0));
        assert_eq!(glow("off_focus", 0.25), Some(0.5));
        assert_eq!(glow("off_focus", 0.5), Some(0.0));
        assert_eq!(glow("off_focus", 1.75), Some(0.5));
        assert_eq!(glow("off_over", 0.0), Some(0.0));
        assert_eq!(glow("off_over", 0.1), Some(0.5));
        assert_eq!(glow("off_over", 3.0), Some(1.0));
    }

    /// A kept screen gives what a whole walk gives, frame after frame, as buttons pulse, fade in, settle and change
    /// state and a slider moves.
    #[test]
    fn a_kept_screen_draws_as_a_whole_walk_does() {
        let text = ANIMATED.replace(
            "</svg>",
            "<image id='b_n' x='20' y='0' width='8' height='8' xlink:href='./b_n.png'/>
            <g id='b_normal'><use xlink:href='#b_n'/></g>
            <ui:button id='b_btn' x='20' y='0' width='8' height='8' off='#b_normal'/>
            <defs><image id='knob' x='-4' y='-4' width='8' height='8' xlink:href='./knob.png'/></defs>
            <use id='v_knob' xlink:href='#knob'/>
            <ui:scrollbar id='v_vol' x='0' y='40' width='100' height='8' min='0' max='100' page='10' bar='8'
              slider-normal='v_knob'/>
            </svg>",
        );
        let screen = format::screen::parse(&text).unwrap();
        let mut kept = Kept::new(&screen);
        let steps = [
            ("off", 0.0, 10.0),
            ("off", 0.5, 10.0),
            ("off_focus", 0.0, 10.0),
            ("off_focus", 0.25, 10.0),
            ("off_focus", 0.25, 60.0),
            ("off_over", 0.1, 60.0),
            ("off_over", 3.0, 60.0),
            ("off_over", 4.0, 60.0),
            ("off_focus", 1.75, 60.0),
        ];
        for (name, seconds, value) in steps {
            let state = |id: &str| {
                if id == "a_btn" {
                    (name, seconds)
                } else {
                    ("off", 0.0)
                }
            };
            let value = |id: &str| (id == "v_vol").then_some(value);
            assert_eq!(
                kept.resolve(state, value),
                resolve_sliders(&screen, state, value),
                "{name} at {seconds}"
            );
        }
    }

    const STORY: &str = "<svg width='800' height='600' xmlns:a='' xmlns:m=''>
        <rect x='0' y='0' width='800' height='600' fill='white' opacity='0'>
          <animate attributeName='opacity' begin='0' dur='1s' keyTimes='0;1' values='1;0' fill='freeze'/>
        </rect>
        <rect x='0' y='0' width='400' height='600' fill='{$color}'>
          <animateTransform attributeName='transform' type='translate' begin='0' dur='1' calcMode='spline'
            keyTimes='0;1' keySplines='0 0 1 1' values='-400,0;0 0' fill='freeze' additive='sum'/>
        </rect>
        <defs><image id='n' x='0' y='0' width='10' height='10' xlink:href='./n.svg' transform='scale(-1,1)'/></defs>
        <g m:plugin='cellanimation' m:fps='10'>
          <use xlink:href='#n'><animate attributeName='opacity' dur='0.2' calcMode='discrete' values='1;0'
            repeatCount='indefinite'/></use>
        </g>
        <a:audio xlink:href='./s.wav'/>
        </svg>";

    /// A cell group's `m:fps` steps nothing: the PC reads no `m:plugin` or `m:fps` (format `group`), so a linear
    /// `<animate>` inside runs between its keys.
    #[test]
    fn a_cell_group_runs_its_animates_on_the_screen_clock() {
        let screen = format::screen::parse(
            "<svg width='800' height='600'>
            <defs><rect id='r' x='0' y='0' width='10' height='10' fill='white'/></defs>
            <g m:plugin='cellanimation' m:fps='2' m:frame='#1,1'>
              <use xlink:href='#r' opacity='0'>
                <animate attributeName='opacity' begin='0' dur='1s' keyTimes='0;1' values='0;1' fill='freeze'/>
              </use>
            </g>
            </svg>",
        )
        .unwrap();
        let opacity = play(&screen, 0.25)[0].opacity;
        assert!((opacity - 0.25).abs() < 0.01, "{opacity}");
    }

    #[test]
    fn a_use_keeps_its_own_opacity_until_its_animate_begins() {
        let screen = format::screen::parse(
            "<svg width='800' height='600'>
            <defs><rect id='r' x='0' y='0' width='10' height='10' fill='white'/></defs>
            <use xlink:href='#r' opacity='0'>
              <animate attributeName='opacity' begin='0.5' dur='0.5' keyTimes='0;1' values='0;1' fill='freeze'/>
            </use>
            </svg>",
        )
        .unwrap();
        let opacity = |seconds| play(&screen, seconds)[0].opacity;
        assert_eq!(opacity(0.0), 0.0, "hidden before the animate begins");
        assert!((opacity(0.75) - 0.5).abs() < 0.01, "{}", opacity(0.75));
        assert_eq!(opacity(1.0), 1.0);
    }

    #[test]
    fn of_two_opacity_animates_only_the_last_runs() {
        let screen = format::screen::parse(
            "<svg width='800' height='600'>
            <rect x='0' y='0' width='10' height='10' fill='white' opacity='0'>
              <animate attributeName='opacity' begin='0' dur='0.072' keyTimes='0;1' values='1;0'/>
              <animate attributeName='opacity' begin='0.168' dur='0.628' keyTimes='0;1' values='1;0'/>
            </rect>
            </svg>",
        )
        .unwrap();
        let opacity = |seconds| play(&screen, seconds)[0].opacity;
        assert_eq!(opacity(0.0), 0.0, "the first animate's flash is not drawn");
        assert_eq!(opacity(0.1), 0.0);
        assert_eq!(opacity(0.168), 1.0);
        assert!((opacity(0.482) - 0.5).abs() < 0.01, "{}", opacity(0.482));
        assert_eq!(opacity(1.0), 0.0);
    }

    #[test]
    fn a_story_picture_flashes_slides_and_steps_its_cells() {
        let text = format::screen::bind(STORY, "color=black");
        let screen = format::screen::parse(&text).unwrap();
        let at = |seconds| play(&screen, seconds);
        let start = at(0.0);
        assert_eq!(start[0].paint, Paint::Fill([255; 4]));
        assert_eq!(start[0].opacity, 1.0);
        assert_eq!(start[1].paint, Paint::Fill([0, 0, 0, 255]));
        assert_eq!(start[1].rect, [-400.0, 0.0, 0.0, 600.0]);
        assert_eq!(start[2].rect, [0.0, 0.0, -10.0, 10.0]);
        let half = at(0.5);
        assert_eq!(half[0].opacity, 0.5);
        assert!((half[1].rect[0] + 200.0).abs() < 0.01, "{:?}", half[1].rect);
        assert_eq!(at(3.0)[0].opacity, 0.0);
        assert_eq!(at(3.0)[1].rect[0], 0.0);
        let cell = |seconds| at(seconds)[2].opacity;
        assert_eq!(cell(0.05), 1.0);
        assert_eq!(cell(0.15), 0.0);
        assert_eq!(cell(0.25), 1.0);
    }

    /// The `<ef src='effect2'>` file's shape and numbers: a capture (`$`) shaken by its `<use>`, and drawn again with
    /// the `Add` filter, fading while it grows about the centre.
    const EFFECT: &str = "<svg width='800' height='600' xmlns:m='' m:expand='true'>
        <?
        $a0 = $amp*0.75;
        ?>
        <svg width='800' height='600' xmlns:m='' m:expand='true'>
        <defs><filter id='Add'><feBlend mode='screen' in2='BackgroundImage' in='SourceGraphic'/></filter></defs>
        <defs><image id='cg' x='0' y='0' width='800' height='600' xlink:href='$'/></defs>
        <use xlink:href='#cg'>
          <animateTransform attributeName='transform' type='translate' begin='0' dur='500ms'
            values='0,20;0,-20;0,15;0,-15;0,10;0,-10;0,5;0,-5;0,0' fill='freeze' additive='sum'/>
        </use>
        <g m:expand='true' transform='translate(400,300)'>
          <use xlink:href='#cg' transform='translate(-400,-300)' filter='url(#Add)'/>
          <animate attributeName='opacity' begin='0' dur='1s' keySplines='0 .75 .25 1'keyTimes='0;1' values='1;0' fill='freeze'/>
          <animateTransform attributeName='transform' type='scale' begin='0' dur='1s' keyTimes='0;1'
            keySplines='0 .75 .25 1' values='1.1;3' fill='freeze' additive='sum'/>
        </g>
        </svg>";

    #[test]
    fn an_effect_shakes_the_capture_then_grows_an_added_copy() {
        let screen = format::screen::parse(EFFECT).unwrap();
        let at = |seconds| play(&screen, seconds);
        let shake = |seconds: f32| at(seconds)[0].rect[1];
        assert_eq!(shake(0.0), 20.0);
        assert_eq!(shake(0.0625), -20.0);
        assert_eq!(shake(0.09375), -2.5);
        assert_eq!(shake(0.4375), -5.0);
        assert_eq!(shake(2.0), 0.0);
        let start = at(0.0);
        assert_eq!(start[0].paint, Paint::Picture("$"));
        assert!(!start[0].add);
        let near = |rect: [f32; 4], want: [f32; 4]| {
            rect.iter()
                .zip(want)
                .all(|(got, want)| (got - want).abs() < 0.01)
        };
        assert_eq!(start[1].paint, Paint::Picture("$"));
        assert!(start[1].add);
        assert_eq!(start[1].opacity, 1.0);
        assert!(
            near(start[1].rect, [-40.0, -30.0, 840.0, 630.0]),
            "{:?}",
            start[1].rect
        );
        let half = at(0.5);
        assert_eq!(half[1].opacity, 0.5);
        assert!(
            near(half[1].rect, [-420.0, -315.0, 1220.0, 915.0]),
            "{:?}",
            half[1].rect
        );
        let end = at(1.5);
        assert_eq!(end[1].opacity, 0.0);
        assert!(
            near(end[1].rect, [-800.0, -600.0, 1600.0, 1200.0]),
            "{:?}",
            end[1].rect
        );
    }

    /// main-27: discrete keyTimes written to six decimals (`0.666667`, a hair past 2/3) switch on the frame that lands
    /// on them: each of the `noise` SVG's three cells shows for two frames of a 0.2 s cycle.
    #[test]
    fn a_discrete_key_written_to_six_decimals_switches_on_its_step() {
        let cell = |id: &str, transform: &str| {
            format!(
                "<image x='0' y='0' width='800' height='600' xlink:href='./a.png' id='{id}' transform='{transform}'/>"
            )
        };
        let animate = |key_times: &str, values: &str| {
            format!(
                "<animate attributeName='opacity' begin='0' dur='0.2' repeatCount='indefinite' calcMode='discrete' keyTimes='{key_times}' values='{values}'/>"
            )
        };
        let svg = format!(
            "<svg width='800' height='600' xmlns:a='' xmlns:m=''><defs>{}{}{}</defs>
            <g m:plugin='cellanimation' m:fps='15'>
            <use xlink:href='#1'>{}</use><use xlink:href='#2'>{}</use><use xlink:href='#3'>{}</use>
            </g></svg>",
            cell("1", "translate(0,0)"),
            cell("2", "translate(800,0) scale(-1,1)"),
            cell("3", "translate(0,600) scale(1,-1)"),
            animate("0;0.333333", "1;0"),
            animate("0;0.333333;0.666667", "0;1;0"),
            animate("0;0.666667", "0;1"),
        );
        let screen = format::screen::parse(&svg).unwrap();
        let shown = |seconds: f32| -> Vec<[f32; 4]> {
            play(&screen, seconds)
                .iter()
                .filter(|placed| placed.opacity > 0.0)
                .map(|placed| placed.rect)
                .collect()
        };
        let upright = vec![[0.0, 0.0, 800.0, 600.0]];
        let mirror_x = vec![[800.0, 0.0, 0.0, 600.0]];
        let mirror_y = vec![[0.0, 600.0, 800.0, 0.0]];
        let cycle = [
            &upright, &upright, &mirror_x, &mirror_x, &mirror_y, &mirror_y,
        ];
        for (frame, cell) in (0u8..).zip(cycle) {
            assert_eq!(&shown(f32::from(frame) / 30.0), cell, "at frame {frame}");
        }
    }
}
