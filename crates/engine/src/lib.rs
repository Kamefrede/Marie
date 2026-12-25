//! The frame step: the VM runs until it waits or spends its budget, its commands change the scene, and the scene gives
//! the draw list.
//!
//! In the comments, "the PC" is the original Windows game, whose behaviour Marie follows.

pub mod backlog;
pub mod backlog_screen;
mod camera;
mod changes;
pub mod choice_screen;
pub mod config;
pub mod config_screen;
pub mod dialog;
pub mod extra;
pub mod extra_grid;
pub mod extra_music;
pub mod extra_screen;
pub mod file_screen;
pub mod marks;
pub mod menu;
pub mod message_window;
pub mod r_hold;
pub mod residency;
pub mod route_screen;
mod save;
mod screens;
mod skip_landing;
mod skip_pass;
pub mod story_screen;
pub mod title_screen;
pub mod translation;
pub mod voice_pauses;
pub mod yes_no;

use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
use std::sync::Arc;
use std::task::Poll;
use std::time::{Duration, Instant};

pub use camera::Camera;
pub use changes::Changes;
use choice_screen::{ChoiceOption, ChoiceScreen};
use file_screen::FileScreen;
use format::exec::Exec;
use format::screen::{self, Screen};
use format::splice::{ALL_AGES, Edition, Editions, ROUTE};
use format::svg;
use format::tf::Framing;
use gfx::{CaptureSlot, DrawList, TextureId};
use menu::Menu;
use message_window::MessageWindow;
use natives::{Command, ImageBlock, LayerSource, Natives, Wait};
use scene::{
    AREA_HEIGHT, AREA_TOP, Content, Crossfade, Ease, Layer, Mask, Micros, Reframe, Scene, Tween,
};
use title_screen::{Logo, Sweep, TitleScreen};
use trace::{Event, Sink};
use vm::{Stop, Vm};
use yes_no::YesNo;

const STEP_BUDGET: u32 = 200_000;
/// The PC turns about 8 pages in 1/30 s under high skip.
const SKIP_HIGH_PAGES: u32 = 8;
/// The PC spends 2 to 3 of its 60 Hz frames on a page under normal skip.
const SKIP_NORMAL_PAGE_US: Micros = 41_600;
const PC_STEP_US: Micros = 16_667;
const POINTER_IDLE: Micros = 2_000_000;
const SKIP_PICTURE_STEPS: Micros = 2 * PC_STEP_US;
const SKIP_WAIT_STEPS: Micros = 4 * PC_STEP_US;
const LOOKAHEAD_BUDGET: u32 = 1_000_000;
const LOOKAHEAD_MESSAGES: u32 = 2;
const LOOKAHEAD_PICTURES: usize = 16;
const TITLE_DIALOG: u32 = 441;
/// The variable-table class of a global flag.
pub const GLOBAL: u32 = 3;
const OVERLAP_SLOT: CaptureSlot = CaptureSlot(0);
/// Far past any frame, so an `<imgblk>` capture shows whole until its `</imgblk>`.
const BLOCK_HELD: Micros = Micros::MAX / 4;
/// Its own slot, as an `<ef>` can still run when a `<cg>` captures the old picture.
const EFFECT_SLOT: CaptureSlot = CaptureSlot(1);
/// Blur steps ping-pong between the overlap's slot and this one.
const SHADE_SLOT: CaptureSlot = CaptureSlot(2);
const CROSSFADE_SLOTS: u8 = 3;
pub const CAPTURE_SLOTS: u8 = CROSSFADE_SLOTS + 2;
/// Picture SVGs lay out in an 800x600 page, fit to the display's width.
const PAGE_SCALE: f32 = 960.0 / 800.0;
const PAGE_OFFSET: [f32; 2] = [
    0.0,
    AREA_TOP - 600.0f32.mul_add(PAGE_SCALE, -AREA_HEIGHT) / 2.0,
];

/// As `(scale, offset)`. The PC aligns a canvas taller than 4:3 to the top.
#[must_use]
pub fn place_picture(width: f32) -> ([f32; 2], [f32; 2]) {
    ([960.0 / width; 2], PAGE_OFFSET)
}

/// The PC ignores a picture SVG's root `width` and `height`: every one lays out in the 800x600 page.
#[must_use]
pub fn place_svg_image(scale: [f32; 2], offset: [f32; 2]) -> ([f32; 2], [f32; 2]) {
    (
        scale.map(|scale| PAGE_SCALE * scale),
        [0, 1].map(|axis| PAGE_SCALE.mul_add(offset[axis], PAGE_OFFSET[axis])),
    )
}

/// The PC stretches the whole picture into the `<image>` box, whatever its own size.
#[must_use]
pub fn image_box_scale(size: Option<[f32; 2]>, texels: [u32; 2]) -> [f32; 2] {
    let Some(size) = size else {
        return [1.0; 2];
    };
    [0, 1].map(|axis| size[axis] / to_f32(u64::from(texels[axis])))
}

#[must_use]
pub fn place_svg_canvas(unit: bool, canvas: [f32; 2]) -> ([f32; 2], [f32; 2]) {
    if unit {
        (canvas.map(|side| 1.0 / side), [0.0; 2])
    } else {
        place_svg_image([1.0; 2], [0.0; 2])
    }
}

/// A story SVG's image that is itself an SVG fills its box with its own texels, not with its canvas, as on the PC.
#[must_use]
pub fn place_svg_picture(
    unit: bool,
    placement: ([f32; 2], [f32; 2]),
    size: Option<[f32; 2]>,
    texels: [u32; 2],
) -> ([f32; 2], [f32; 2]) {
    if unit {
        return (texels.map(|side| 1.0 / to_f32(u64::from(side))), [0.0; 2]);
    }
    let (scale, offset) = place_svg_image(placement.0, placement.1);
    let stretch = image_box_scale(size, texels);
    ([scale[0] * stretch[0], scale[1] * stretch[1]], offset)
}

#[must_use]
pub fn reframe(
    bytes: &[u8],
    framing: &Framing,
    texels: [u32; 2],
    wide: ([f32; 2], [f32; 2]),
) -> Option<Reframe> {
    let svg::Picture::Image {
        scale,
        offset,
        size,
        ..
    } = svg::picture(bytes, framing.standard)?
    else {
        return None;
    };
    Reframe::between(
        wide,
        place_svg_picture(false, (scale, offset), size, texels),
    )
}

#[must_use]
pub fn place_movie(width: f32, height: f32) -> ([f32; 2], [f32; 2]) {
    let scale = 960.0 / width;
    let top = AREA_TOP - height.mul_add(scale, -AREA_HEIGHT) / 2.0;
    ([scale; 2], [0.0, top])
}
const CHARA_CENTRE: f32 = 400.0;
/// Half the PC's screen width, in page x. The PC stands a new character here, not at the page's centre, until a `<char
/// pl>` places it.
const SCREEN_CENTRE: f32 = 512.0;
const SLOT_LEAVE_MS: u32 = 350;
const VOICE_CUT_MS: u32 = 300;
const SKIP_VOICE_MS: u32 = 500;
const BACKLOG_SWEEP: Sweep = Sweep::Due {
    mask: None,
    ms: backlog_screen::CROSSFADE_MS,
    at: None,
};

/// The PC tweens at 60 Hz. Its window elements and the first `<ef>` pass land two passes late, and ours match.
pub const PASS: Micros = 1_000_000 / 60;

#[must_use]
pub const fn passes_before(time: Micros) -> (Micros, Micros) {
    (time.saturating_sub(PASS), time.saturating_sub(2 * PASS))
}

/// Whether what the first frames wait on has loaded. A platform that loads off the frame thread waits for this, so its
/// frames match the desktop's.
pub fn boot_ready(pictures: &mut impl Pictures) -> Result<bool, String> {
    let frame = message_window::svg_path(message_window::DEFAULT_FRAME);
    let frame_ready = pictures.screen(&frame)?.is_some();
    let masks_ready =
        [title::OPEN_MASK, title::CLOSE_MASK].map(|mask| !matches!(pictures.mask(mask), Ok(None)));
    Ok(frame_ready && masks_ready.iter().all(|&ready| ready))
}

#[must_use]
pub const fn frame_time(frame: u64) -> Micros {
    frame * 1_000_000 / 30
}

#[must_use]
pub const fn frame_at(time: Micros) -> u64 {
    // [`frame_time`] rounds down, so count up to `time`'s last microsecond.
    ((time + 1) * 30 - 1) / 1_000_000
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pace {
    Wait(Micros),
    Skip,
    Draw,
}

const HALF_FRAME: Micros = 1_000_000 / 60;

/// The PC tweens by the wall clock, so late frames are stepped, not drawn. Half a frame of slack lets a 59.94 Hz
/// display set the pace.
#[must_use]
pub const fn pace(frame: u64, elapsed: Micros) -> Pace {
    let start = frame_time(frame);
    if elapsed + HALF_FRAME < start {
        Pace::Wait(start - HALF_FRAME - elapsed)
    } else if elapsed >= start + HALF_FRAME {
        Pace::Skip
    } else {
        Pace::Draw
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clock {
    /// The frame at `started`. After a load the frame number is the save's, so it cannot be counted from the clock's
    /// zero.
    first: u64,
    started: Micros,
    next: u64,
    woke: Micros,
}

/// A longer jump of the device clock that the frame's work does not explain is a suspend.
pub const SUSPEND: Micros = 1_000_000;

impl Clock {
    #[must_use]
    pub const fn start(frame: u64, now: Micros) -> Self {
        Self {
            first: frame,
            started: now,
            next: frame,
            woke: now,
        }
    }

    pub const fn pace(&mut self, frame: u64, now: Micros, worked: Micros) -> Pace {
        let unexplained = now.saturating_sub(self.woke).saturating_sub(worked);
        if frame != self.next || unexplained > SUSPEND {
            *self = Self::start(frame, now);
        }
        self.next = frame + 1;
        let elapsed = frame_time(self.first) + now.saturating_sub(self.started);
        let pace = pace(frame, elapsed);
        self.woke = match pace {
            Pace::Wait(us) => now + us,
            Pace::Skip | Pace::Draw => now,
        };
        pace
    }

    pub const fn resumed(&mut self) {
        self.next = u64::MAX;
    }
}

#[must_use]
pub const fn first_frame_at(time: Micros) -> u64 {
    (time * 30).div_ceil(1_000_000)
}

#[must_use]
pub fn timed_wait_end(frame: u64, ms: u32) -> u64 {
    first_frame_at(frame_time(frame) + Micros::from(ms) * 1000).max(frame + 1)
}

pub fn play(vm: &mut Vm<'_>, exec: &Exec, label: &str, f: u32) -> Result<(), String> {
    let address = exec
        .variable("f")
        .ok_or("exec.dat has no variable f")?
        .address;
    vm.set_variable(address, f)
        .map_err(|error| error.to_string())?;
    vm.start_label(label).map_err(|error| error.to_string())
}

const TITLE_POINT_RUNS: u32 = 16;
/// What `System_GetResult` returns once after a scenario's end.
const SCENARIO_END_RESULT: u32 = 1;

/// `MALIE_END` never returns: the script goes on from `main@title`. A fresh `main` finds the place, as a loaded game
/// never passed it.
pub fn return_to_title(vm: &mut Vm<'_>, exec: &Exec) -> Result<u32, String> {
    let mut fresh = Vm::new(exec);
    fresh
        .start_label("main")
        .map_err(|error| error.to_string())?;
    let mut natives = Natives::new(exec, Vec::new());
    for _ in 0..TITLE_POINT_RUNS {
        match fresh.run(&mut natives, &mut Silent, STEP_BUDGET) {
            Ok(Stop::Wait(Wait::TitlePoint)) => {
                vm.resume(&fresh.resume_point());
                return Ok(SCENARIO_END_RESULT);
            }
            Ok(Stop::End) => break,
            Ok(_) => {}
            Err(error) => return Err(format!("main before message 157: {error}")),
        }
    }
    Err("main does not reach message 157".to_owned())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MaskError {
    /// The script names masks that do not exist, and the PC draws a plain crossfade for them.
    Absent,
    Failed(String),
    Passed,
}

pub trait Pictures {
    /// `None` until every tile is resident: a call asks for the load and never waits on it. The other loads here do
    /// the same.
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String>;

    fn mask(&mut self, name: &str) -> Result<Option<Mask>, MaskError>;

    fn chara(
        &mut self,
        name: &str,
        dress: &str,
        expression: &str,
    ) -> Result<Option<Layer>, String> {
        Err(format!(
            "character {name} {dress} {expression}: not drawn on this platform yet"
        ))
    }

    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        Err(format!("screen {path}: not drawn on this platform yet"))
    }

    fn dialog(
        &mut self,
        path: &str,
        edit: dialog::Edit,
    ) -> Result<Option<&'static dialog::Parsed>, String> {
        self.screen(path)?
            .map(|text| dialog::parsed(path, edit.apply(text)))
            .transpose()
    }

    fn dialog_ahead(&mut self, _path: &str, _edit: dialog::Edit) -> bool {
        true
    }

    /// Scaled to one unit wide at the origin.
    fn screen_picture(&mut self, path: &str) -> Result<Option<Layer>, String> {
        Err(format!(
            "screen picture {path}: not drawn on this platform yet"
        ))
    }

    /// At its own size at the origin.
    fn screen_movie(&mut self, path: &str) -> Result<Option<Layer>, String> {
        Err(format!("screen movie {path}: not drawn on this platform"))
    }

    fn story_svg(&mut self, _src: &str) -> Result<Option<Found>, String> {
        Ok(Some(Found::Flat))
    }

    /// Scaled to the unit square at the origin. A `.png` in `path` stands for `.svg`, `.png`, then `.dzi`.
    fn story_picture(&mut self, path: &str) -> Result<Option<Layer>, String> {
        Err(format!(
            "story picture {path}: not drawn on this platform yet"
        ))
    }

    /// The caller frees it. As on the PC, the sides grow to powers of two, the edge repeats and a second mip level is
    /// sampled.
    fn upload(&mut self, _width: u32, _height: u32, _rgba: &[u8]) -> Upload {
        Upload(0)
    }

    fn uploaded(&mut self, _upload: Upload) -> Result<Option<TextureId>, String> {
        Err("an upload: not drawn on this platform yet".to_owned())
    }

    fn free(&mut self, _upload: Upload) {}

    /// Marks the calls that follow as lookahead, for pages the player has not reached. The platform may refuse one
    /// over its byte budget, and pins the rest until the next lookahead.
    fn look_ahead(&mut self, _on: bool) {}

    fn exact_pending(&mut self) -> bool {
        false
    }

    fn bakes_ahead(&self) -> bool {
        false
    }
}

enum Ahead {
    Choice(Vec<u32>),
    Title,
    Other,
}

pub enum Found {
    Flat,
    Svg(Arc<StoryPicture>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Upload(pub u32);

pub struct StoryPicture {
    dir: String,
    screen: Screen,
    /// Framed by the picture's `4:3` line, when it has a `.tf`.
    standard: Option<Screen>,
    hrefs: Vec<String>,
    sounds: Vec<PictureSound>,
}

impl StoryPicture {
    pub fn read(
        src: &str,
        dir: String,
        text: String,
        standard: Option<String>,
    ) -> Result<Self, String> {
        let (name, query) = screen::split_query(src);
        let parse = |text: String| {
            let bound = match query {
                Some(query) => screen::bind(&text, query),
                None => text,
            };
            screen::parse(&bound).map_err(|error| format!("{name}: {error}"))
        };
        let screen = parse(text)?;
        let standard = standard.map(parse).transpose()?;
        let mut hrefs = Vec::new();
        images(&screen.nodes, &mut hrefs);
        let mut sounds = Vec::new();
        audio(&screen.nodes, &dir, &mut sounds);
        Ok(Self {
            dir,
            screen,
            standard,
            hrefs,
            sounds,
        })
    }
}

#[derive(Clone)]
struct StorySvg {
    picture: Arc<StoryPicture>,
    start: Micros,
    /// Set by a load: the PC holds the SVG at the cell it showed when saved.
    stands_at: Option<Micros>,
    pictures: BTreeMap<String, Layer>,
    /// Not yet played. Their clock starts at the layer's first drawn frame.
    sounds: Vec<PictureSound>,
}

/// `begin` is in seconds.
#[derive(Clone)]
struct PictureSound {
    path: String,
    begin: f32,
}

/// `center` and `position` are page points. `rotate` is in degrees clockwise.
#[derive(Clone)]
struct Story {
    base: Option<Layer>,
    svg: Option<StorySvg>,
    center: [Tween; 2],
    position: [Tween; 2],
    scale: Tween,
    rotate: Tween,
    opacity: Tween,
    leave: Option<Tween>,
    change: Option<StoryChange>,
    /// The PC draws its layers in the order it made them.
    born: u64,
    lead: Micros,
}

#[derive(Clone)]
struct StoryChange {
    base: Option<Layer>,
    svg: Option<StorySvg>,
    progress: Tween,
    mask: Option<Mask>,
}

impl Story {
    fn end_changes(&mut self) {
        let end = |tween: &mut Tween| *tween = Tween::constant(tween.to);
        self.leave.iter_mut().for_each(end);
        if let Some(change) = &mut self.change {
            end(&mut change.progress);
        }
    }

    /// Under skip the PC runs its `<layer>` animators ahead of the frame clock.
    const fn hurry(&mut self, extra: Micros) {
        self.lead += extra;
    }

    /// On the frame clock: moved back by the lead, or held at its value when that would start before 0.
    fn opacity_at(&self, time: Micros) -> Tween {
        self.opacity.start.checked_sub(self.lead).map_or_else(
            || Tween::constant(self.opacity.at(time + self.lead)),
            |start| Tween {
                start,
                ..self.opacity
            },
        )
    }

    fn at(centre: [f32; 2], born: u64) -> Self {
        Self {
            base: None,
            svg: None,
            center: centre.map(Tween::constant),
            position: centre.map(Tween::constant),
            scale: Tween::constant(1.0),
            rotate: Tween::constant(0.0),
            opacity: Tween::constant(1.0),
            leave: None,
            change: None,
            born,
            lead: 0,
        }
    }

    fn end(&self) -> Micros {
        let leave = self.leave.map(|leave| leave.start + leave.duration);
        let change = self
            .change
            .as_ref()
            .map(|change| change.progress.start + change.progress.duration);
        let animations = self.svg.as_ref().map(|svg| {
            svg.start
                + micros(Duration::from_secs_f32(screen::animations_end(
                    &svg.picture.screen.nodes,
                )))
        });
        [
            &self.center[0],
            &self.center[1],
            &self.position[0],
            &self.position[1],
            &self.scale,
            &self.rotate,
            &self.opacity,
        ]
        .iter()
        .map(|tween| (tween.start + tween.duration).saturating_sub(self.lead))
        .chain(leave)
        .chain(change)
        .chain(animations)
        .max()
        .unwrap_or(0)
    }

    fn place(&self, point: [f32; 2], time: Micros) -> [f32; 2] {
        let time = time + self.lead;
        let scale = self.scale.at(time);
        let (sin, cos) = self.turn(time).sin_cos();
        let from_center = [0, 1].map(|axis| {
            let center = PAGE_SCALE.mul_add(self.center[axis].at(time), PAGE_OFFSET[axis]);
            scale * (point[axis] - center)
        });
        let [x, y] = from_center;
        let turned = [cos.mul_add(x, -sin * y), sin.mul_add(x, cos * y)];
        [0, 1].map(|axis| {
            let position = PAGE_SCALE.mul_add(self.position[axis].at(time), PAGE_OFFSET[axis]);
            turned[axis] + position
        })
    }

    /// In radians, clockwise on the display.
    fn turn(&self, time: Micros) -> f32 {
        self.rotate.at(time + self.lead).to_radians()
    }

    fn layers(&self, time: Micros) -> Vec<Layer> {
        self.drawn(self.base.as_ref(), self.svg.as_ref(), time)
    }

    fn drawn(&self, base: Option<&Layer>, svg: Option<&StorySvg>, time: Micros) -> Vec<Layer> {
        let Some(svg) = svg else {
            return self.layer(base, time).into_iter().collect();
        };
        let scale = self.scale.at(time + self.lead);
        let turn = self.turn(time);
        let (sin, cos) = turn.sin_cos();
        let on_display = |[x, y]: [f32; 2]| {
            let page = [
                PAGE_SCALE.mul_add(x, PAGE_OFFSET[0]),
                PAGE_SCALE.mul_add(y, PAGE_OFFSET[1]),
            ];
            self.place(page, time)
        };
        let clock = svg.stands_at.map_or(time, |stands| stands.min(time));
        let seconds = story_seconds(clock.saturating_sub(svg.start));
        let shown = self.opacity_at(time);
        let opacity = |own: f32| Tween {
            from: shown.from * own,
            to: shown.to * own,
            ..shown
        };
        let page = PAGE_SCALE * scale;
        let mut layers = Vec::new();
        let standard = svg
            .picture
            .standard
            .as_ref()
            .map_or_else(Vec::new, |screen| scene::screen::play(screen, seconds));
        for (index, placed) in scene::screen::play(&svg.picture.screen, seconds)
            .into_iter()
            .enumerate()
        {
            let [left, top, right, bottom] = placed.rect;
            let standard = standard.get(index).map(|placed| placed.rect);
            let blend = if placed.add {
                gfx::Blend::Screen
            } else {
                gfx::Blend::Alpha
            };
            match placed.paint {
                scene::screen::Paint::Text { .. } => {}
                scene::screen::Paint::Fill(colour) => layers.push(Layer {
                    content: Content::Fill {
                        colour,
                        rect: placed.rect,
                    },
                    scale: [page; 2],
                    turn,
                    offset: on_display([0.0, 0.0]),
                    opacity: opacity(placed.opacity),
                    blend,
                    filter: None,
                    standard: standard.and_then(|to| {
                        let scale = [0, 1].map(|axis| {
                            (to[axis + 2] - to[axis]) / (placed.rect[axis + 2] - placed.rect[axis])
                        });
                        let moved =
                            [0, 1].map(|axis| scale[axis].mul_add(-placed.rect[axis], to[axis]));
                        Reframe::between(([1.0; 2], [0.0; 2]), (scale, moved))
                    }),
                }),
                scene::screen::Paint::Picture(href) => {
                    let Some(unit) = svg.pictures.get(href) else {
                        continue;
                    };
                    let size = [right - left, bottom - top].map(|length| length * page);
                    let [x, y] = on_display([left, top]);
                    let [inset_x, inset_y] = [0, 1].map(|axis| unit.offset[axis] * size[axis]);
                    layers.push(Layer {
                        content: unit.content.clone(),
                        scale: [unit.scale[0] * size[0], unit.scale[1] * size[1]],
                        turn,
                        offset: [
                            cos.mul_add(inset_x, (-sin).mul_add(inset_y, x)),
                            sin.mul_add(inset_x, cos.mul_add(inset_y, y)),
                        ],
                        opacity: opacity(placed.opacity),
                        blend,
                        filter: None,
                        standard: standard.and_then(|to| {
                            Reframe::between(in_box(unit, placed.rect), in_box(unit, to))
                        }),
                    });
                }
            }
        }
        layers
    }

    fn layer(&self, base: Option<&Layer>, time: Micros) -> Option<Layer> {
        let base = base?;
        let scale = self.scale.at(time + self.lead);
        Some(Layer {
            content: base.content.clone(),
            scale: base.scale.map(|base| base * scale),
            turn: self.turn(time),
            offset: self.place(base.offset, time),
            opacity: self.opacity_at(time),
            blend: gfx::Blend::Alpha,
            filter: None,
            standard: base.standard,
        })
    }
}

fn in_box(unit: &Layer, rect: [f32; 4]) -> ([f32; 2], [f32; 2]) {
    let size = [rect[2] - rect[0], rect[3] - rect[1]];
    (
        [0, 1].map(|axis| unit.scale[axis] * size[axis]),
        [0, 1].map(|axis| unit.offset[axis].mul_add(size[axis], rect[axis])),
    )
}

#[derive(Clone, Copy)]
struct StandIn {
    filter: Option<gfx::Filter>,
}

#[derive(Clone)]
enum Back {
    Flat(Layer),
    Svg(Box<Story>),
}

impl Back {
    const fn flat(&self) -> Option<&Layer> {
        match self {
            Self::Flat(layer) => Some(layer),
            Self::Svg(_) => None,
        }
    }

    const fn flat_mut(&mut self) -> Option<&mut Layer> {
        match self {
            Self::Flat(layer) => Some(layer),
            Self::Svg(_) => None,
        }
    }

    fn layers(&self, time: Micros, filter: Option<gfx::Filter>) -> Vec<Layer> {
        let mut layers = match self {
            Self::Flat(layer) => vec![layer.clone()],
            Self::Svg(story) => story.layers(time),
        };
        for layer in &mut layers {
            layer.filter = filter;
        }
        layers
    }

    fn pictures(&self) -> impl Iterator<Item = &Layer> {
        let svg = match self {
            Self::Flat(_) => None,
            Self::Svg(story) => story.svg.as_ref(),
        };
        self.flat()
            .into_iter()
            .chain(svg.into_iter().flat_map(|svg| svg.pictures.values()))
    }
}

#[derive(Default)]
struct BakesAhead {
    queue: VecDeque<(TextureId, gfx::Filter)>,
    offered: HashSet<(TextureId, gfx::Filter)>,
    waits: bool,
    awaited: usize,
}

impl BakesAhead {
    const fn begin_frame(&mut self, waits: bool) {
        self.awaited = 0;
        self.waits = waits;
    }

    fn offer(&mut self, bake: (TextureId, gfx::Filter)) {
        if self.offered.insert(bake) {
            self.queue.push_back(bake);
        }
    }

    fn forget(&mut self, textures: &[TextureId]) {
        self.queue.retain(|(id, _)| !textures.contains(id));
        self.offered.retain(|(id, _)| !textures.contains(id));
    }

    fn handed_out(&mut self, bake: (TextureId, gfx::Filter)) -> bool {
        self.offer(bake);
        let queued = self.queue.iter().position(|each| *each == bake);
        self.awaited = self.awaited.max(queued.map_or(0, |at| at + 1));
        queued.is_none()
    }
}

/// Microseconds of submit per MiB of baked copies on the Vita.
const BAKE_DRAW_US: u64 = 12_000;

/// Microseconds of a frame that may pass before baking stops, so that the last bake still fits.
const BAKING_US: u64 = 12_000;

#[must_use]
pub const fn time_to_bake(elapsed: u64, bytes: usize) -> bool {
    elapsed + ((bytes as u64 * BAKE_DRAW_US) >> 20) < BAKING_US
}

#[derive(Clone)]
struct Chara {
    name: String,
    dress: String,
    /// The page x it stands at once its slide ends.
    x: f32,
    /// An offset from `x` in page x, running to 0.
    slide: Tween,
    /// The PC draws the larger behind.
    depth: Tween,
    shown: Layer,
    stands_in: bool,
    leaving: Option<Layer>,
    centre: f32,
}

impl Chara {
    fn placed(&self, layer: &Layer, time: Micros) -> Layer {
        let mut placed = layer.clone();
        placed.offset[0] = PAGE_SCALE.mul_add(self.slide.at(time), placed.offset[0]);
        placed
    }

    const fn faded(&self, time: Micros) -> bool {
        let fade = self.shown.opacity;
        time >= fade.start + fade.duration
    }
}

struct Exit {
    old: Layer,
    progress: Tween,
    depth: f32,
}

impl Exit {
    const fn end(&self) -> Micros {
        self.progress.start + self.progress.duration
    }
}

fn retarget(from: &Tween, to: f32, time: Micros, ms: u32, ease: Ease) -> Tween {
    Tween {
        start: time,
        duration: Micros::from(ms) * 1000,
        from: from.at(time),
        to,
        ease,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub frame: u64,
    pub end: Micros,
    pub src: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LateStart {
    pub change: usize,
    pub frame: u64,
    pub frames: u64,
}

/// Points are display pixels. A [`Input::Press`] is the down of a touch or a click, and an [`Input::Tap`] its lift.
/// On the PC a full-screen movie ends by [`Input::Skip`] alone, never by a click, Return or Escape.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Input {
    Hover { x: f32, y: f32 },
    Tap { x: f32, y: f32 },
    Press { x: f32, y: f32 },
    Back,
    Forward,
    Left,
    Right,
    Confirm,
    Cancel,
    Menu,
    Skip,
    PagePrev,
    PageNext,
    Hide,
    Auto,
    Voice,
    Shortcut(menu::Command),
    ScrollUp,
    ScrollDown,
}

impl Input {
    /// A line is `<frame> <input>`, or `<frame> <input> <x> <y>` in display pixels.
    #[must_use]
    pub fn parse_line(line: &str) -> Option<(u64, Self)> {
        let words: Vec<&str> = line.split_whitespace().collect();
        let point = |x: &str, y: &str| Some((x.parse().ok()?, y.parse().ok()?));
        let input = match words.get(1..)? {
            ["confirm"] => Self::Confirm,
            ["cancel"] => Self::Cancel,
            ["back"] => Self::Back,
            ["forward"] => Self::Forward,
            ["left"] => Self::Left,
            ["right"] => Self::Right,
            ["skip"] => Self::Skip,
            ["menu"] => Self::Menu,
            ["hide"] => Self::Hide,
            ["auto"] => Self::Auto,
            ["voice"] => Self::Voice,
            ["pageprev"] => Self::PagePrev,
            ["pagenext"] => Self::PageNext,
            ["hover", x, y] => {
                let (x, y) = point(x, y)?;
                Self::Hover { x, y }
            }
            ["tap", x, y] => {
                let (x, y) = point(x, y)?;
                Self::Tap { x, y }
            }
            ["press", x, y] => {
                let (x, y) = point(x, y)?;
                Self::Press { x, y }
            }
            _ => return None,
        };
        Some((words.first()?.parse().ok()?, input))
    }

    #[must_use]
    pub const fn forward(self) -> bool {
        matches!(self, Self::Forward | Self::Right)
    }

    pub fn parse_script(text: &str) -> Result<Vec<(u64, Self)>, String> {
        text.lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| Self::parse_line(line).ok_or_else(|| format!("not an input line: {line}")))
            .collect()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// Key waits resume on the next frame, so headless traces stay comparable.
    #[default]
    Compare,
    Play,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReaderWait {
    None,
    Reveal,
    Advance,
}

#[derive(Debug, PartialEq, Eq)]
pub enum End {
    Script,
    Quit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ask {
    Quit,
    Title,
    Overwrite(saves::slot::Slot),
    Notice,
    QuickLoad(saves::slot::Slot),
    Comment(saves::slot::Slot),
    NextChoice,
}

/// The PC's default for `SaveCommentLength`, and its maximum.
const COMMENT_LIMIT: usize = 20;

const QUICK_SLOT: saves::slot::Slot = saves::slot::Slot {
    kind: saves::slot::Kind::Quick,
    number: 1,
};

/// The PC has none of these notices.
pub const UNWRITTEN: &str =
    "Could not save: the memory card is full or cannot be written. The earlier save is kept.";

pub const UNREAD_SYSTEM: &str = "Your settings and reading progress could not be read and start over. Your saves are not affected.";

pub const UNREAD_SAVE: &str =
    "This save cannot be read: its file is damaged or from another version of the game.";

pub const UNREAD_QUICK: &str = "The newest quick save cannot be read: its file is damaged or from another version of the game.";

enum Prepared {
    File(FileScreen),
    Config(config_screen::ConfigScreen),
    Backlog(Option<dialog::Dialog>),
}

#[derive(Debug)]
enum Quick {
    Save(Micros),
    Ask,
    /// The slot loads once the black that started then is whole.
    Load(saves::slot::Slot, Micros),
    Auto {
        asked: bool,
        /// A pick made before the save was written: the PC's save holds the choice still open.
        picked: Option<Box<saves::Save>>,
    },
}

#[derive(Clone, Copy, Debug)]
enum Unsettled {
    Quick(Micros),
    Picked,
    Unasked,
}

#[derive(Clone, Copy, Debug)]
enum PointerRest {
    Hidden,
    Down,
    Since(Micros),
}

const SCENE_FLAG: &str = "s_scene";
const CONFIG_WRITE_AFTER: Micros = 2_000_000;
const CONFIG_OVER_TITLE_MS: u32 = 300;
const RESTORE_MASK: &str = "center1";
const RESTORE_MS: u32 = 1_000;

/// Hashed keys into `translation.csv`.
const TITLE_PROMPT: u64 = 0x6ae4_28f9_9475_eedc;
const REPLAY_TITLE_PROMPT: u64 = 0x43ed_93b1_3623_cdd7;

const QUIT_FADE: Micros = 500_000;

/// Suffixes of a label's read marks, for the pages played in place of a cut and for the pages both versions show.
const ALL_AGES_MARK: &str = "#all-ages";
const SHARED_MARK: &str = "#shared";

pub struct Engine<'a> {
    exec: &'a Exec,
    editions: Editions,
    vm: Vm<'a>,
    pub natives: Natives<'a>,
    pub scene: Scene,
    pub frame: u64,
    resume_at: Option<u64>,
    wait_skip: WaitSkip,
    pub logo: Option<Logo>,
    pub dialog_sweep: Option<Sweep>,
    pub title: Option<TitleScreen>,
    pub yes_no: Option<YesNo>,
    pub file: Option<(FileScreen, Option<u32>)>,
    file_page: u32,
    pub config: Option<config_screen::ConfigScreen>,
    preview_tail: Option<Micros>,
    prepared: Option<Prepared>,
    menu_ahead: Option<menu::Ahead>,
    marks_art: Option<marks::Art>,
    /// An input held for the one frame that the marks of the page wait, auto and the skip take to leave the display,
    /// so that a thumbnail lacks them.
    unmarking: Option<Input>,
    pub extra: Option<extra_screen::ExtraScreen>,
    pub story_screen: Option<story_screen::StoryScreen>,
    pub route_screen: Option<route_screen::RouteScreen>,
    pub replaying: Option<usize>,
    asking: Ask,
    /// Held until a write succeeds, so that a full card tells once.
    told_unwritten: Option<u64>,
    unsettled: Option<Unsettled>,
    comment: Option<String>,
    quick: Option<Quick>,
    quick_saved: Option<bool>,
    /// The platform captures the display's frame before the next step, then clears this.
    pub wants_thumbnail: bool,
    pub backlog_screen: Option<backlog_screen::Open>,
    backlog_opening: backlog_screen::Opening,
    reader_hidden: bool,
    pub pad: Pad,
    touch_down: Option<Touch>,
    pointer: Option<(f32, f32)>,
    pointer_rest: PointerRest,
    pub menu: Option<Menu>,
    quitting: Option<Micros>,
    reader_wait: ReaderWait,
    pub choice_focus: Option<usize>,
    pub choice_screen: ChoiceScreen,
    back: Option<Back>,
    cg_filter: Option<gfx::Filter>,
    stands_in: Option<StandIn>,
    cg_blur: Option<f32>,
    cg_src: Option<String>,
    chara_filter: Option<gfx::Filter>,
    bakes: BakesAhead,
    stories: BTreeMap<(String, Option<String>), Story>,
    charas: Vec<Chara>,
    exits: Vec<Exit>,
    pub end: Option<End>,
    held: VecDeque<Command>,
    passing: skip_pass::Passing,
    /// Until when `<msgframe visibility=false>` holds later commands: the PC's tag returns when the window's fade
    /// ends.
    hidden_at: Micros,
    traced_fade: (Micros, bool),
    standing: Vec<(Command, Micros)>,
    restoring: usize,
    restore_starts: VecDeque<Micros>,
    stopped: Option<Stop<Wait>>,
    rest: Option<Wait>,
    run_changes: usize,
    pub page: Vec<u32>,
    page_before: Option<(u32, u32)>,
    pub align: scene::text::Align,
    page_records: usize,
    page_ends: Vec<usize>,
    page_pauses: Vec<usize>,
    /// Each `_ms_out` reveals from the last segment's end up to the next click pause.
    reveal_from: usize,
    reveal_to: usize,
    /// Past `reveal_to` while a screen's end cuts the segment.
    segment_to: usize,
    screens: screens::Screens,
    /// Set as the segment showed: passing its page wait does not recolour it.
    shown_as: Segment,
    /// Counted, as two pauses with no glyph between them still end two segments.
    reveal_pauses: usize,
    reveal_start: Micros,
    reveal_cut: Option<Micros>,
    /// An advance that came between segments: the PC shows the next one whole.
    held_input: Option<Input>,
    pub font_size: u32,
    /// In ms per glyph, `None` for the player's speed.
    text_speed: Option<u32>,
    reveal_speed: u32,
    /// The PC keeps it until `_ms_clear` files the backlog entry.
    pub speaker: Option<String>,
    voice_slot: Option<String>,
    bgm_duck: BgmDuck,
    pub pages: Vec<(Vec<u32>, scene::text::Align, scene::text::Boxes)>,
    /// The page on show, then those the lookahead ran past in every branch. A page stands once for each segment.
    pub ahead: Vec<scene::page::Shown>,
    pub audio: Vec<Audio>,
    load_rises: Option<(Micros, Vec<Audio>)>,
    load_black: Option<(Micros, Micros)>,
    voice_uncut: bool,
    pub window: Window,
    pub message_window: MessageWindow,
    pub shake: Option<Shake>,
    pub camera: Camera,
    effect: Option<Effect>,
    parts: Parts,
    back_to_title: Option<BackToTitle>,
    pub auto: Auto,
    pub skip: Skip,
    /// Set by the platform before each [`Engine::step`].
    pub sounding: Sounding,
    pub times: StepTimes,
    pub marks: Vec<scene::Mark>,
    pub run: Run,
}

/// All that outlives a load.
#[derive(Default)]
pub struct Run {
    pub translation: Vec<u8>,
    pub mode: Mode,
    /// The label the story's first start plays instead of `maliescenario`.
    pub jump: Option<String>,
    pub changes: Changes,
    pub missing: Vec<(u64, String)>,
    dialogs_ahead: usize,
    pub store_errors: Vec<String>,
    pub missing_masks: Vec<(u64, String)>,
    pub absent_masks: Vec<(u64, String)>,
    pub late_starts: Vec<LateStart>,
    /// Frame applied, what, frames late.
    pub late_layers: Vec<(u64, String, u64)>,
    /// Empty: every voice sounds.
    pub characters: Vec<String>,
    pub(crate) voice_character: Option<usize>,
    /// The voice before may still fade out under the new one, at its own character's volume.
    pub(crate) fading_voice_character: Option<usize>,
    /// Keeps the sections this build does not know.
    pub(crate) system: saves::system::System,
    pub(crate) system_due: bool,
    config_changed: Option<Micros>,
    /// A gallery mark waits for a page wait outside a skip, so that no moving frame pays for the write.
    seen_due: bool,
    /// The boot could not read the system file, so this run never writes it.
    pub(crate) system_unread: bool,
    /// Empty: nothing is marked seen.
    pub gallery: extra::Gallery,
    pub backlog: backlog::Backlog,
    /// Without them every page is one screen.
    pub fonts: Option<scene::story::Fonts>,
    pub voice_pauses: voice_pauses::VoicePauses,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Sounding {
    /// A voice sent and not yet open counts as sounding.
    pub voice: bool,
    pub voice_clock: Option<VoiceClock>,
    pub music: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoiceClock {
    pub played_ms: u64,
    pub length_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BackToTitle {
    Wiping,
    Opening,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Auto {
    pub on: bool,
    page_wait_at: Micros,
    page_wait_voice: Option<bool>,
}

/// Config's `FadeBGM`: a voice dips the music to half over 300 ms, and its end raises the music over 1000 ms.
#[derive(Clone, Copy, Debug, Default)]
struct BgmDuck {
    phase: DuckPhase,
    start: Micros,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum DuckPhase {
    #[default]
    Off,
    Down,
    Held,
    Up,
}

const DUCK_DOWN: Micros = 300_000;
const DUCK_UP: Micros = 1_000_000;

impl BgmDuck {
    #[expect(
        clippy::cast_precision_loss,
        reason = "the elapsed time is at most a second here"
    )]
    fn level(self, time: Micros) -> f32 {
        let elapsed = time.saturating_sub(self.start);
        match self.phase {
            DuckPhase::Off => 1.0,
            DuckPhase::Down => 1.0 - elapsed.min(DUCK_DOWN) as f32 / DUCK_DOWN as f32,
            DuckPhase::Held => 0.0,
            DuckPhase::Up => elapsed.min(DUCK_UP) as f32 / DUCK_UP as f32,
        }
    }

    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "the level is within 0 to 1, the dip 300 ms"
    )]
    fn voice_started(&mut self, time: Micros) {
        let dipped = 1.0 - self.level(time);
        self.start = time.saturating_sub((dipped * DUCK_DOWN as f32) as Micros);
        self.phase = DuckPhase::Down;
    }

    const fn tick(&mut self, time: Micros, voice: bool) {
        let elapsed = time.saturating_sub(self.start);
        match self.phase {
            DuckPhase::Down if elapsed >= DUCK_DOWN => self.phase = DuckPhase::Held,
            DuckPhase::Held if !voice => {
                self.phase = DuckPhase::Up;
                self.start = time;
            }
            DuckPhase::Up if elapsed >= DUCK_UP => self.phase = DuckPhase::Off,
            _ => {}
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pad {
    #[default]
    Pc,
    Vita,
}

#[derive(Clone, Copy, Debug)]
enum Touch {
    Down(f32, f32, Micros),
    Held,
}

/// In display pixels along the main axis, as on the Android build.
const FLICK: f32 = 15.0;

const TOUCH_HOLD: Micros = 1_000_000;

const SKIP_HOLD: Micros = 500_000;

/// A wait that begins under skip moves the PC's animators to its end. One already running just ends, and the animators
/// go on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WaitSkip {
    Jump,
    End,
}

#[derive(Clone, Copy, Debug, Default)]
struct SkipButtons {
    held: bool,
    unread: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Skip {
    /// Set by the platform before each [`Engine::step`]. The skip stops at unread text while the button is still held,
    /// as on the PC.
    pub held: bool,
    /// The held skip passes unread text, whatever `SkipMode` says.
    pub unread: bool,
    was: SkipButtons,
    press: Press,
    pub on: bool,
    due: Micros,
    owed: Micros,
    /// `SkipMode` `auto` asks to jump only when this turns to read.
    auto_out: Segment,
    reach: Reach,
}

impl Skip {
    const fn held_on(&self) -> bool {
        self.on && self.held
    }

    pub const fn turn_at(&mut self, due: Micros) {
        self.due = due;
    }
}

#[derive(Clone, Copy, Debug, Default)]
enum Press {
    #[default]
    None,
    Started(Micros),
    Stopped(Micros),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Reach {
    #[default]
    Unread,
    /// At the high pace, and still stopping at unread text.
    Choice,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Segment {
    #[default]
    Unread,
    Read,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct StepTimes {
    pub vm_us: u64,
    pub apply_us: u64,
    pub commands: u32,
    pub pictures: u32,
    pub ahead_us: u64,
    pub draw_us: u64,
    pub stage_us: u64,
    pub dialogs_us: u64,
}

impl StepTimes {
    fn count(&mut self, applied: &Command) {
        self.commands += 1;
        self.pictures += u32::from(matches!(
            applied,
            Command::Layer { .. }
                | Command::Cg { .. }
                | Command::Char { .. }
                | Command::Movie { .. }
        ));
    }
}

#[derive(Clone)]
struct PageAhead {
    messages: Vec<u32>,
    window: Window,
    align: scene::text::Align,
    font_size: u32,
    speaker: Option<String>,
}

impl PageAhead {
    fn take(&mut self, command: &Command, pages: &mut Vec<scene::page::Shown>) {
        match command {
            Command::Message(index) => self.messages.push(*index),
            Command::MessageOut => self.show(pages),
            Command::MessageClear => {
                self.messages.clear();
                self.speaker = None;
            }
            Command::MessageAlign { flags } => self.align = scene::text::Align::from_flags(*flags),
            Command::FontSize { size } => {
                self.font_size = size.unwrap_or(scene::text::FONT_SIZE);
            }
            Command::Speaker { name } => self.speaker = Some(name.clone()),
            Command::MessageFrame { src: Some(src), .. } => self.window.frame = Some(src.clone()),
            _ => {}
        }
    }

    fn show(&self, pages: &mut Vec<scene::page::Shown>) {
        if self.messages.is_empty() {
            return;
        }
        let shown = message_window::shown(
            &self.messages,
            &self.window,
            self.font_size,
            self.align,
            self.speaker.as_deref(),
        );
        if !pages.contains(&shown) {
            pages.push(shown);
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Window {
    pub frame: Option<String>,
    pub hidden: bool,
    pub color: Option<String>,
}

struct Effect {
    passes: [Pass; 2],
    start: Micros,
}

struct Pass {
    alpha: Vec<Tween>,
    scale: Vec<Tween>,
    /// In the PC's world units, 600 to the display's height; negative is up.
    y: Vec<Tween>,
    blend: gfx::Blend,
}

const EFFECT_LENGTH: Micros = 1_000_000;

/// The PC draws the first pass for two frames after its tween ends.
const EFFECT_TAIL: u64 = 2;

impl Pass {
    fn new(alpha: f32, scale: f32, y: f32) -> Self {
        Self {
            alpha: vec![Tween::constant(alpha)],
            scale: vec![Tween::constant(scale)],
            y: vec![Tween::constant(y)],
            blend: gfx::Blend::Alpha,
        }
    }

    fn layer(&self, elapsed: Micros) -> Layer {
        let alpha = tweened(&self.alpha, elapsed);
        let scale = tweened(&self.scale, elapsed);
        let area = [to_f32(u64::from(gfx::WIDTH)), AREA_HEIGHT];
        let size = area.map(|length| length * scale);
        let y = tweened(&self.y, elapsed) * AREA_HEIGHT / EFFECT_WORLD_HEIGHT;
        Layer {
            content: Content::Capture(EFFECT_SLOT),
            scale: size,
            turn: 0.0,
            offset: [
                (area[0] - size[0]) / 2.0,
                AREA_TOP + (area[1] - size[1]) / 2.0 + y,
            ],
            opacity: Tween::constant(alpha),
            blend: self.blend,
            filter: None,
            standard: None,
        }
    }
}

const EFFECT_WORLD_HEIGHT: f32 = 600.0;

fn tweened(tweens: &[Tween], elapsed: Micros) -> f32 {
    tweens
        .iter()
        .rev()
        .find(|tween| tween.start <= elapsed)
        .map_or(0.0, |tween| tween.at(elapsed))
}

fn then(tweens: &mut Vec<Tween>, delay: Micros, duration: Micros, to: f32, ease: Ease) {
    let from = tweens.last().map_or(to, |tween| tween.to);
    tweens.push(Tween {
        start: delay,
        duration,
        from,
        to,
        ease,
    });
}

#[must_use]
pub fn effect_built(src: &str) -> bool {
    Effect::build(src, 0).is_some()
}

impl Effect {
    fn build(src: &str, start: Micros) -> Option<Self> {
        const SECOND: Micros = 1_000_000;
        let passes = match src {
            "effect1" => {
                let mut b = Pass::new(1.0, 1.0, 0.0);
                then(&mut b.alpha, 0, SECOND, 0.0, Ease::InOutSine);
                then(&mut b.scale, 0, SECOND, 1.05, Ease::OutExpo);
                [Pass::new(0.0, 1.0, 0.0), b]
            }
            "effect2" => {
                const STEP: Micros = 62_500;
                let mut a = Pass::new(1.0, 1.0, -20.0);
                let mut delay = 0;
                for y in [-20.0, 15.0, -15.0, 10.0, -10.0, 5.0, -5.0, 0.0] {
                    then(&mut a.y, delay, STEP, y, Ease::InOutSine);
                    delay += STEP;
                }
                let mut b = Pass::new(1.0, 1.1, 0.0);
                b.blend = gfx::Blend::Add;
                then(&mut b.alpha, 0, SECOND, 0.0, Ease::OutExpo);
                then(&mut b.scale, 0, SECOND, 3.0, Ease::OutExpo);
                [a, b]
            }
            "effect3" | "effect4" => {
                const RISE: Micros = 333_000;
                const FALL: Micros = 166_500;
                let (low, high, ease) = if src == "effect3" {
                    (10.0, -10.0, Ease::InOutSine)
                } else {
                    (0.0, 20.0, Ease::OutSine)
                };
                let mut a = Pass::new(1.0, 1.0, low);
                then(&mut a.y, 0, RISE, high, ease);
                then(&mut a.y, RISE, FALL, 0.0, Ease::InSine);
                let mut b = Pass::new(1.0, 1.0, 0.0);
                then(&mut b.alpha, 0, SECOND, 0.0, Ease::OutSine);
                then(&mut b.scale, 0, SECOND, 1.1, Ease::OutSine);
                [a, b]
            }
            _ => return None,
        };
        Some(Self { passes, start })
    }

    fn layers(&self, time: Micros, prevprev: Micros) -> Vec<Layer> {
        let elapsed = time.saturating_sub(self.start);
        let [a, b] = &self.passes;
        let end = self.start + EFFECT_LENGTH;
        let a = (prevprev < end).then(|| a.layer(elapsed));
        let b = (time < end).then(|| b.layer(elapsed));
        a.into_iter().chain(b).collect()
    }
}

/// `amplitude` is in PC pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shake {
    pub start: Micros,
    pub duration: Micros,
    pub amplitude: f32,
    pub vertical: bool,
    pub looping: bool,
}

impl Shake {
    /// In PC pixels: 0 to `-amplitude`, to `+amplitude`, then back to 0, as three tweens.
    #[must_use]
    pub fn displacement(&self, elapsed: Micros) -> f32 {
        use std::f32::consts::{FRAC_PI_2, PI};
        let elapsed = if self.looping {
            elapsed % self.duration
        } else {
            elapsed.min(self.duration)
        };
        #[expect(
            clippy::cast_precision_loss,
            reason = "a shake lasts far under 2^24 us"
        )]
        let (t, total) = (elapsed as f32, self.duration as f32);
        let quarter = total / 4.0;
        let amplitude = self.amplitude;
        if t < quarter {
            return -amplitude * (t / quarter * FRAC_PI_2).sin();
        }
        let half = total / 2.0;
        if t < quarter + half {
            let (from, change) = (-amplitude, 2.0 * amplitude);
            let cosine = (PI * (t - quarter) / half).cos();
            return (-change / 2.0).mul_add(cosine - 1.0, from);
        }
        let (from, change) = (amplitude, -amplitude);
        let cosine = ((t - quarter - half) / quarter * FRAC_PI_2).cos();
        (-change).mul_add(cosine, from + change)
    }
}

/// File names are the script's, without directory or extension.
#[derive(Clone, Debug, PartialEq)]
pub enum Audio {
    /// `volume` 1 is the PC's 100. The effect it replaces fades out over `cut_ms`.
    Se {
        src: String,
        volume: f32,
        looping: bool,
        cut_ms: u32,
        rise_ms: u32,
    },
    /// `fade` is in seconds. With `rise_ms`, the track rises from silence over that time instead.
    Music {
        src: Option<String>,
        volume: Option<f32>,
        fade: f32,
        rise_ms: u32,
        looping: bool,
    },
    /// Fades to silence over `fade` seconds first.
    MusicStop { fade: f32 },
    /// The music holds silent where it is, or plays on from there.
    MusicHold { held: bool },
    /// The next hold takes the music back to this place, so that a pause's fade skips nothing.
    MusicMark,
    /// Fades to silence over `ms` first.
    SeStop { ms: u32 },
    /// The sound of Config's sound effect speaker.
    SeTest,
    /// The mixer takes `volumes` in the same step as it moves the voice before aside.
    Voice {
        name: String,
        volumes: Option<audio::Volumes>,
    },
    /// Fades to silence over `ms` first.
    VoiceStop { ms: u32 },
    /// A story SVG's sound, by its archive path.
    Picture { path: String },
    /// Plays over whatever sounds and cuts nothing.
    System(SystemSe),
    /// What already plays takes them at once.
    Volumes(audio::Volumes),
    /// Config's movie preview, by its path below `data/`.
    Preview { path: String },
    /// At once, with no fade.
    PreviewStop,
}

impl Audio {
    #[must_use]
    pub const fn loops(&self) -> bool {
        matches!(
            self,
            Self::Se { looping: true, .. } | Self::Music { looping: true, .. }
        )
    }

    /// The channel it stops, and its fade in output frames.
    #[must_use]
    pub fn stop(&self, rate: u32) -> Option<(audio::Channel, u32)> {
        use audio::Channel;
        match self {
            Self::MusicStop { fade } => Some((Channel::Bgm, audio::fade_frames(*fade, rate))),
            Self::SeStop { ms } => Some((Channel::Se, audio::millis_frames(*ms, rate))),
            Self::VoiceStop { ms } => Some((Channel::Voice, audio::millis_frames(*ms, rate))),
            Self::PreviewStop => Some((Channel::Preview, 0)),
            _ => None,
        }
    }

    #[must_use]
    pub const fn rises(&self) -> bool {
        matches!(
            self,
            Self::Se { rise_ms: 1.., .. } | Self::Music { rise_ms: 1.., .. }
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemSe {
    Ok,
    Cancel,
    Focus,
    Mouseover,
    Check,
    Error,
    Page,
}

impl SystemSe {
    pub const ALL: [Self; 7] = [
        Self::Ok,
        Self::Cancel,
        Self::Focus,
        Self::Mouseover,
        Self::Check,
        Self::Error,
        Self::Page,
    ];

    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Ok => "OK",
            Self::Cancel => "CANCEL",
            Self::Focus => "FOCUS",
            Self::Mouseover => "MOUSEOVER",
            Self::Check => "CHECK",
            Self::Error => "ERROR",
            Self::Page => "PAGE",
        }
    }

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Cancel => "cancel",
            Self::Focus => "focus",
            Self::Mouseover => "mouseover",
            Self::Check => "check",
            Self::Error => "error",
            Self::Page => "page",
        }
    }
}

#[derive(Default)]
struct Parts {
    titled: usize,
    menu: (usize, usize),
    file: (usize, usize),
}

fn started(exec: &Exec) -> Result<Vm<'_>, String> {
    let mut vm = Vm::new(exec);
    vm.start_label("main").map_err(|error| error.to_string())?;
    Ok(vm)
}

impl<'a> Engine<'a> {
    #[allow(clippy::too_many_lines, reason = "one line per field")]
    pub fn new(exec: &'a Exec, picks: Vec<u32>, white: TextureId) -> Result<Self, String> {
        Ok(Self {
            exec,
            editions: Editions::of(exec),
            vm: started(exec)?,
            natives: Natives::new(exec, picks),
            scene: Scene::new(white),
            frame: 0,
            resume_at: None,
            wait_skip: WaitSkip::End,
            logo: None,
            dialog_sweep: None,
            title: None,
            yes_no: None,
            file: None,
            file_page: 0,
            config: None,
            preview_tail: None,
            prepared: None,
            menu_ahead: None,
            marks_art: None,
            unmarking: None,
            extra: None,
            story_screen: None,
            route_screen: None,
            replaying: None,
            asking: Ask::Quit,
            told_unwritten: None,
            unsettled: None,
            comment: None,
            quick: None,
            quick_saved: None,
            wants_thumbnail: false,
            backlog_screen: None,
            backlog_opening: backlog_screen::Opening::First,
            reader_hidden: false,
            pad: Pad::Pc,
            touch_down: None,
            pointer: None,
            pointer_rest: PointerRest::Hidden,
            menu: None,
            quitting: None,
            reader_wait: ReaderWait::None,
            choice_focus: None,
            choice_screen: ChoiceScreen::default(),
            back: None,
            cg_filter: None,
            stands_in: None,
            cg_blur: None,
            cg_src: None,
            chara_filter: None,
            bakes: BakesAhead::default(),
            stories: BTreeMap::new(),
            charas: Vec::new(),
            exits: Vec::new(),
            end: None,
            // The frame's SVG is read before the first page, so a page never lays out in a box it has not read.
            held: VecDeque::from([clear_frame()]),
            passing: skip_pass::Passing::default(),
            hidden_at: 0,
            traced_fade: (0, false),
            standing: Vec::new(),
            restore_starts: VecDeque::new(),
            restoring: 0,
            stopped: None,
            rest: None,
            run_changes: 0,
            page: Vec::new(),
            page_before: None,
            align: scene::text::Align::TOP,
            page_records: 0,
            page_ends: Vec::new(),
            page_pauses: Vec::new(),
            reveal_from: 0,
            reveal_to: 0,
            segment_to: 0,
            screens: screens::Screens::default(),
            shown_as: Segment::Unread,
            reveal_pauses: 0,
            reveal_start: 0,
            reveal_cut: None,
            held_input: None,
            font_size: scene::text::FONT_SIZE,
            text_speed: None,
            reveal_speed: scene::text::MESSAGE_SPEEDS[scene::text::DEFAULT_MESSAGE_SPEED],
            speaker: None,
            voice_slot: None,
            bgm_duck: BgmDuck::default(),
            pages: Vec::new(),
            ahead: Vec::new(),
            audio: Vec::new(),
            load_rises: None,
            load_black: None,
            voice_uncut: false,
            window: Window::default(),
            message_window: MessageWindow::default(),
            shake: None,
            camera: Camera::default(),
            effect: None,
            parts: Parts::default(),
            back_to_title: None,
            auto: Auto::default(),
            skip: Skip::default(),
            sounding: Sounding::default(),
            times: StepTimes::default(),
            run: Run::default(),
            marks: Vec::new(),
        })
    }

    /// As the PC does at startup, fills only global variables, each with at most its own size, and skips `s_scene`.
    pub fn load_global(&mut self, save: &[u8]) -> Result<(), String> {
        for record in format::global::records(save)? {
            let Some(variable) = self.exec.variable(&record.name) else {
                continue;
            };
            if variable.class != GLOBAL || record.name == "s_scene" {
                continue;
            }
            let len = record.value.len().min(variable.size as usize);
            self.vm
                .set_memory(variable.address, &record.value[..len])
                .map_err(|error| format!("global {}: {error}", record.name))?;
        }
        Ok(())
    }

    pub fn mark_gallery_seen(&mut self, name: &str) -> bool {
        extra::mark(&mut self.run.system, &self.run.gallery, name)
    }

    pub fn take_voice_pauses(&mut self, file: &[u8]) -> bool {
        let table = voice_pauses::VoicePauses::from_bytes(file, self.exec);
        let taken = table.is_some();
        self.run.voice_pauses = table.unwrap_or_default();
        taken
    }

    /// Fills the globals by name, so a changed script keeps those it still has. Returns whether the file was missing.
    /// A damaged file gives way to the one before it, and a file the store cannot read is never written over.
    pub fn load_system(&mut self, store: &mut impl saves::slot::Store) -> Result<bool, String> {
        let found = match saves::system::load(store) {
            Ok(found) => found,
            Err(error) => {
                self.store_failed(format!(
                    "system file unreadable, starting as new and not writing it this run: {error}"
                ));
                self.run.system_unread = true;
                return Ok(false);
            }
        };
        let system = match found {
            saves::system::Found::Missing => return Ok(true),
            saves::system::Found::Damaged { error } => {
                self.store_failed(format!("system file: {error}, starting as new"));
                self.yes_no = Some(YesNo::notice(UNREAD_SYSTEM.to_owned()));
                self.asking = Ask::Notice;
                return Ok(false);
            }
            saves::system::Found::Previous { system, error } => {
                self.store_failed(format!("system file: {error}"));
                system
            }
            saves::system::Found::Read(system) => system,
        };
        for (name, bytes) in &system.globals {
            let Some(variable) = self.system_global(name) else {
                continue;
            };
            let len = bytes.len().min(variable.size as usize);
            self.vm
                .set_memory(variable.address, &bytes[..len])
                .map_err(|error| format!("system file global {name}: {error}"))?;
        }
        self.run.system = system;
        self.drop_unnamed_marks();
        self.audio.push(Audio::Volumes(config::volumes(
            &self.run.system,
            self.run.voice_character,
            self.run.fading_voice_character,
        )));
        Ok(false)
    }

    /// Older builds filed every page under `_ms_page`, the function it waits in, so those marks tell nothing.
    fn drop_unnamed_marks(&mut self) {
        let story: BTreeSet<&str> = self
            .exec
            .labels
            .iter()
            .map(|label| label.name.as_str())
            .filter(|name| !name.starts_with('$') && self.exec.function(name).is_none())
            .collect();
        let system = &mut self.run.system;
        system.read.retain(|(name, _)| {
            let label = [ALL_AGES_MARK, SHARED_MARK]
                .iter()
                .find_map(|mark| name.strip_suffix(mark));
            story.contains(label.unwrap_or(name))
        });
        system
            .picked
            .retain(|(name, _, _)| story.contains(name.as_str()));
    }

    /// The system may end the app in the background, so an unwritten Config change goes out at the next
    /// [`Engine::file_io`].
    pub const fn leave_app(&mut self) {
        self.run.system_due |= self.run.config_changed.is_some();
    }

    #[must_use]
    pub fn config(&self, key: &str) -> &str {
        config::get(&self.run.system, key)
    }

    #[must_use]
    pub fn config_flag(&self, key: &str) -> bool {
        config::flag(&self.run.system, key)
    }

    /// Applies at once and is written later: a write at each step of a slider would stall frames on a memory card.
    pub fn set_config(&mut self, key: &str, value: String) {
        config::set(&mut self.run.system, key, value);
        self.run.config_changed = Some(frame_time(self.frame));
        if key.starts_with("Sound/") || key.starts_with("Voice/") {
            self.audio.push(Audio::Volumes(config::volumes(
                &self.run.system,
                self.run.voice_character,
                self.run.fading_voice_character,
            )));
        }
    }

    fn switched_on(&self, switch: config_screen::Switch) -> bool {
        switch.flag_set(self.flag(switch.flag()))
    }

    pub fn turn_switch(&mut self, switch: config_screen::Switch, on: bool) {
        let flag = switch.flag();
        let Some(address) = self.exec.variable(flag).map(|variable| variable.address) else {
            self.run.missing.push((
                self.frame,
                format!("config screen: the script has no {flag}"),
            ));
            return;
        };
        if let Err(error) = self
            .vm
            .set_variable(address, u32::from(switch.flag_set(on)))
        {
            self.run
                .missing
                .push((self.frame, format!("config screen: {flag}: {error}")));
        }
        self.run.system_due = true;
    }

    pub fn store_system(&mut self, store: &mut impl saves::slot::Store) -> Result<(), String> {
        self.run.seen_due = false;
        self.run.config_changed = None;
        if self.run.system_unread {
            return Ok(());
        }
        self.run.system.globals = self
            .exec
            .variables
            .iter()
            .filter(|variable| variable.class == GLOBAL && variable.name != "s_scene")
            .filter_map(|variable| {
                let bytes = self.vm.memory(variable.address, variable.size)?;
                Some((variable.name.clone(), bytes.to_vec()))
            })
            .collect();
        saves::system::store(store, &self.run.system)
    }

    pub fn close_system(&mut self, store: &mut impl saves::slot::Store) {
        if let Err(error) = self.store_system(store) {
            self.store_failed(format!("system file: {error}"));
        }
        store.wait();
        for error in store.take_failed() {
            self.store_failed(error);
        }
    }

    fn store_failed(&mut self, error: String) {
        self.run.store_errors.push(error.clone());
        self.run.missing.push((self.frame, error));
    }

    fn system_global(&self, name: &str) -> Option<&format::exec::Variable> {
        self.exec
            .variable(name)
            .filter(|variable| variable.class == GLOBAL && variable.name != "s_scene")
    }

    #[must_use]
    pub fn variables(&self) -> Vec<(String, u32, Vec<u8>)> {
        self.exec
            .variables
            .iter()
            .filter_map(|variable| {
                let bytes = self.vm.memory(variable.address, variable.size)?;
                Some((variable.name.clone(), variable.class, bytes.to_vec()))
            })
            .collect()
    }

    #[must_use]
    pub fn script_variable(&self, name: &str) -> Option<u32> {
        self.vm.variable(self.exec.variable(name)?.address)
    }

    fn flag(&self, name: &str) -> bool {
        self.script_variable(name).is_some_and(|value| value != 0)
    }

    /// Until the script sets `g_pro`, the PC refuses Title, the jump to the next choice and the Load screen's Save
    /// tab.
    fn in_first_prologue(&self) -> bool {
        self.script_variable("g_pro") == Some(0)
    }

    #[must_use]
    pub fn list_lengths(&self) -> String {
        format!(
            "standing {} held {} stories {} charas {} exits {} system_globals {}",
            self.standing.len(),
            self.held.len(),
            self.stories.len(),
            self.charas.len(),
            self.exits.len(),
            self.run.system.globals.len(),
        )
    }

    #[must_use]
    pub fn choice(&self) -> Option<&[u32]> {
        self.natives.unanswered.as_deref()
    }

    pub fn answer(&mut self, picked: u32, sink: &mut impl Sink) -> Result<(), String> {
        let index = self
            .choice()
            .and_then(|enabled| enabled.iter().position(|&option| option == picked));
        let options = self.choice_options();
        let place = self.choice_place();
        if matches!(self.quick, Some(Quick::Auto { .. })) {
            match self.save() {
                Ok(save) => {
                    if let Some(Quick::Auto { picked: held, .. }) = &mut self.quick {
                        *held = Some(Box::new(save));
                    }
                }
                Err(error) => self.store_failed(format!("auto save: {error}")),
            }
        }
        let value = self.natives.answer(picked, sink)?;
        if let Some(index) = index {
            self.choice_screen.answer(options, index, self.frame);
        }
        if let Some((label, offset)) = place {
            let option = (label, offset, picked);
            let known = &mut self.run.system.picked;
            if !known.contains(&option) {
                known.push(option);
            }
        }
        self.choice_focus = None;
        self.choice_screen.over = None;
        self.vm.set_result(value).map_err(|error| error.to_string())
    }

    /// The label and the bytes past its start. Both still hold when scenes spliced into the script move the label.
    fn choice_place(&self) -> Option<(String, u32)> {
        let label = self.label()?;
        Some((
            label.name.clone(),
            self.story_ip(self.vm.call_ips()) - label.offset,
        ))
    }

    #[must_use]
    pub fn choice_options(&self) -> Vec<ChoiceOption> {
        let place = config::flag(&self.run.system, "EnableReadColor")
            .then(|| self.choice_place())
            .flatten();
        let picked_before = |option: u32| {
            place.as_ref().is_some_and(|(label, offset)| {
                self.run
                    .system
                    .picked
                    .iter()
                    .any(|known| (&known.0, known.1, known.2) == (label, *offset, option))
            })
        };
        self.choice()
            .unwrap_or_default()
            .iter()
            .zip(self.natives.unanswered_texts())
            .map(|(&option, text)| ChoiceOption {
                text: text.to_owned(),
                marked: picked_before(option),
            })
            .collect()
    }

    fn test_speaker(&mut self, speaker: config_screen::Speaker, sink: &mut impl Sink) {
        let stopped = self
            .config
            .as_mut()
            .is_some_and(config_screen::ConfigScreen::stop_preview);
        if stopped {
            self.play(Audio::PreviewStop, sink);
        }
        match speaker {
            config_screen::Speaker::SystemSe => self.play(Audio::System(SystemSe::Ok), sink),
            // As on the PC, each press plays over the one before, and nothing stops it.
            config_screen::Speaker::Se => self.play(Audio::SeTest, sink),
            config_screen::Speaker::Movie => {
                let time = frame_time(self.frame);
                let started = !stopped
                    && self
                        .config
                        .as_mut()
                        .is_some_and(|screen| screen.start_preview(time));
                if started {
                    self.preview_tail = None;
                    let path = config_screen::PREVIEW.to_owned();
                    self.play(Audio::Preview { path }, sink);
                }
            }
        }
    }

    fn end_preview(&mut self, time: Micros, sink: &mut impl Sink) {
        if self.preview_tail.is_some_and(|tail| time >= tail) {
            self.preview_tail = None;
            self.play(Audio::PreviewStop, sink);
        }
        if self
            .config
            .as_mut()
            .is_some_and(|screen| screen.end_preview(time))
        {
            self.play(Audio::PreviewStop, sink);
        }
    }

    fn config_input(&mut self, input: Input, sink: &mut impl Sink) {
        let Some(screen) = &mut self.config else {
            return;
        };
        let previewing = screen.previewing();
        let (sound, command) = screen.input(frame_time(self.frame), input, &self.run.system);
        if previewing && !screen.previewing() {
            self.play(Audio::PreviewStop, sink);
        }
        if let Some(sound) = sound {
            self.play(Audio::System(sound), sink);
        }
        match command {
            Some(config_screen::Command::Set { key, value }) => {
                self.set_config(key, value.to_owned());
            }
            Some(config_screen::Command::Switch(switch, on)) => self.turn_switch(switch, on),
            Some(config_screen::Command::Toggle { key }) => {
                let value = if config::flag(&self.run.system, key) {
                    "FALSE"
                } else {
                    "TRUE"
                };
                self.set_config(key, value.to_owned());
            }
            Some(config_screen::Command::Slide { key, value }) => self.set_config(key, value),
            Some(config_screen::Command::Test(speaker)) => self.test_speaker(speaker, sink),
            Some(config_screen::Command::Close) => {
                let time = frame_time(self.frame);
                if self.config.take().is_some_and(|screen| screen.previewing()) {
                    self.preview_tail = Some(time + config_screen::CLOSE_FADE);
                }
                if let Some(title) = &mut self.title {
                    title.focus_on(time, title::Button::Config);
                }
            }
            None => {}
        }
        self.config_knob(sink);
    }

    fn arrivals(&mut self, time: Micros, sink: &mut impl Sink) {
        let page = self
            .config
            .as_mut()
            .and_then(|screen| screen.page_arrival(time));
        let comment = self
            .yes_no
            .as_mut()
            .zip(self.pointer)
            .and_then(|(yes_no, (x, y))| yes_no.open_arrival(time, x, y));
        for sound in page.into_iter().chain(comment) {
            self.play(Audio::System(sound), sink);
        }
    }

    fn config_knob(&mut self, sink: &mut impl Sink) {
        let time = frame_time(self.frame);
        let arrived = self
            .config
            .as_mut()
            .and_then(|screen| screen.knob(time, &self.run.system));
        if let Some(sound) = arrived {
            self.play(Audio::System(sound), sink);
        }
    }

    #[must_use]
    pub fn tap_targets(&self) -> (&'static str, Vec<(String, [f32; 4])>) {
        if let Some(yes_no) = &self.yes_no {
            return ("yes_no", yes_no.tap_targets());
        }
        if let Some(config) = &self.config {
            return ("config", config.tap_targets());
        }
        if let Some(extra) = &self.extra {
            return ("extra", extra.tap_targets());
        }
        if let Some(story) = &self.story_screen {
            return ("story", story.tap_targets());
        }
        if let Some(route) = &self.route_screen {
            return ("route", route.tap_targets());
        }
        if let Some(open) = &self.backlog_screen {
            let targets = match open {
                backlog_screen::Open::Shown(screen) => screen.tap_targets(),
                backlog_screen::Open::Wanted => Vec::new(),
            };
            return ("backlog", targets);
        }
        if let Some((file, _)) = &self.file {
            return ("file", file.tap_targets());
        }
        if let Some(menu) = &self.menu {
            return ("menu", menu.tap_targets());
        }
        if let Some(title) = &self.title {
            return ("title", title.tap_targets());
        }
        if let Some(options) = self.choice() {
            return ("choice", self.choice_screen.tap_targets(options.len()));
        }
        ("reader", Vec::new())
    }

    /// The PC hides a still cursor and ends every over under it. Moving the pointer off the display does the same
    /// here, but never while it is down, when the move would drag what it holds.
    fn hide_idle_pointer(&mut self, time: Micros, sink: &mut impl Sink) -> Result<(), String> {
        let PointerRest::Since(moved_at) = self.pointer_rest else {
            return Ok(());
        };
        if time - moved_at <= POINTER_IDLE {
            return Ok(());
        }
        self.input(Input::Hover { x: -1.0, y: -1.0 }, sink)?;
        self.pointer_rest = PointerRest::Hidden;
        Ok(())
    }

    pub fn input(&mut self, input: Input, sink: &mut impl Sink) -> Result<(), String> {
        if let Input::Hover { x, y } = input {
            self.pointer = Some((x, y));
        }
        // On the Vita the finger can leave without a lift, as when the app goes to the background.
        let finger_gone =
            self.pad == Pad::Vita && matches!(input, Input::Hover { x, .. } if x < 0.0);
        if finger_gone {
            self.touch_down = None;
        }
        self.pointer_rest = match (input, self.pointer_rest) {
            (Input::Hover { .. }, _) if finger_gone => PointerRest::Since(frame_time(self.frame)),
            (Input::Press { .. }, _) | (Input::Hover { .. }, PointerRest::Down) => {
                PointerRest::Down
            }
            (Input::Hover { .. } | Input::Tap { .. } | Input::Hide, _) => {
                PointerRest::Since(frame_time(self.frame))
            }
            (_, rest) => rest,
        };
        let touch = if matches!(input, Input::Tap { .. } | Input::Hide) {
            self.touch_down.take()
        } else {
            None
        };
        // Off the Vita only a button held through a load leaves a touch: its lift is no click.
        if self.pad != Pad::Vita {
            if matches!(input, Input::Press { .. }) {
                self.touch_down = None;
            }
            if matches!(touch, Some(Touch::Held)) {
                return Ok(());
            }
        }
        // The PC takes no input from a load's start until its fade in has ended.
        let loading = matches!(self.quick, Some(Quick::Load(..)))
            || self.load_black.is_some()
            || self.load_rises.is_some();
        if self.dialog_sweep.is_some() || self.quitting.is_some() || loading {
            return Ok(());
        }
        if let Some(yes_no) = &mut self.yes_no {
            if let Some(sound) = yes_no.input(frame_time(self.frame), input) {
                self.play(Audio::System(sound), sink);
            }
            return Ok(());
        }
        if self.config.is_some() {
            self.config_input(input, sink);
            return Ok(());
        }
        if self.extra.is_some() {
            self.extra_input(input, sink)?;
            return Ok(());
        }
        if self.story_screen.is_some() {
            return self.story_input(input, sink);
        }
        if self.route_screen.is_some() {
            return self.route_input(input, sink);
        }
        if self.backlog_screen.is_some() {
            self.backlog_input(input, sink);
            return Ok(());
        }
        if let Some((file, page)) = &mut self.file {
            let (sound, turned) = file.input(frame_time(self.frame), input);
            *page = turned.or(*page);
            if let Some(sound) = sound {
                self.play(Audio::System(sound), sink);
            }
            return Ok(());
        }
        let over_a_film = self.rest == Some(Wait::Movie);
        if let Some(menu) = &mut self.menu {
            let sound = menu.input(frame_time(self.frame), input);
            let refused = over_a_film && menu.leads_to() == Some(menu::Command::QSave);
            if let Some(sound) = sound.filter(|_| !refused) {
                self.play(Audio::System(sound), sink);
            }
            return Ok(());
        }
        self.reader_input(input, touch, sink)
    }

    fn reader_input(
        &mut self,
        input: Input,
        touch: Option<Touch>,
        sink: &mut impl Sink,
    ) -> Result<(), String> {
        let input = if self.pad == Pad::Vita && !self.in_a_screen() {
            match self.gesture(input, touch) {
                Some(input) => input,
                None => return Ok(()),
            }
        } else {
            input
        };
        if self.reader_hidden {
            self.unhide(input, sink);
            return Ok(());
        }
        if matches!(input, Input::ScrollUp | Input::ScrollDown) {
            if input == Input::ScrollDown && self.at_page_wait() {
                self.advance();
            }
            return Ok(());
        }
        self.hover_close_button(input, sink);
        // On the PC, Cancel ends a running `<wait>` when the skip may pass the text, and else does nothing. A click
        // never ends one.
        if input == Input::Cancel && !self.skip.on && matches!(self.rest, Some(Wait::Time(_))) {
            if self.may_pass_segment() {
                self.resume_at = Some(self.frame);
            }
            return Ok(());
        }
        let cancel_hides =
            self.pad == Pad::Vita && input == Input::Cancel && !self.skip.on && !self.auto.on;
        // As on the PC, a reveal runs on under a hidden window, and a choice can be hidden too.
        if input == Input::Hide || cancel_hides {
            if self.at_key_wait() || self.choice().is_some() {
                self.reader_hidden = true;
                self.message_window.hide_for_player(frame_time(self.frame));
                self.play(Audio::System(SystemSe::Check), sink);
            } else if input == Input::Hide && self.rest == Some(Wait::Movie) {
                self.reader_hidden = true;
                self.play(Audio::System(SystemSe::Check), sink);
            } else if self.between_segments() && self.message_window.shown() {
                self.held_input = Some(Input::Hide);
            }
            return Ok(());
        }
        if self.press_in_skip(input, sink) {
            return Ok(());
        }
        if input == Input::Cancel && self.auto.on {
            self.switch_auto(false);
            self.play(Audio::System(SystemSe::Check), sink);
            return Ok(());
        }
        // The PC has no key for this.
        let opens_backlog =
            input == Input::Back || (input == Input::PagePrev && self.pad == Pad::Vita);
        if opens_backlog && self.at_page_wait() {
            self.backlog_screen = Some(backlog_screen::Open::Wanted);
            return Ok(());
        }
        if self.command_input(input, sink) {
            return Ok(());
        }
        if let Some(enabled) = self.choice() {
            return self.choose(input, enabled.len(), sink);
        }
        if input == Input::Skip {
            self.skip_movie();
            return Ok(());
        }
        if input == Input::Right && self.pad == Pad::Vita && self.title.is_none() {
            if self.rest != Some(Wait::Movie) || self.may_pass_segment() {
                self.switch_skip_on(sink);
            }
            return Ok(());
        }
        if self.click_close_button(input) {
            return Ok(());
        }
        let advances = matches!(input, Input::Confirm | Input::Tap { .. })
            || (input == Input::Forward && self.pad == Pad::Vita);
        if advances && self.title.is_none() {
            if !self.advance() && self.between_segments() {
                self.held_input = Some(input);
            }
            return Ok(());
        }
        self.title_input(input, sink)
    }

    fn command_input(&mut self, input: Input, sink: &mut impl Sink) -> bool {
        if input == Input::Auto {
            self.toggle_auto(sink);
            return true;
        }
        if input == Input::Voice {
            if let Some(name) = self.voice_slot.clone() {
                self.play(
                    Audio::Voice {
                        name,
                        volumes: None,
                    },
                    sink,
                );
            }
            return true;
        }
        let opens_menu = input == Input::Menu
            || (input == Input::Cancel && self.pad == Pad::Pc)
            || (input == Input::Left && self.pad == Pad::Vita);
        let asks_for_frame = opens_menu || matches!(input, Input::Shortcut(_));
        if asks_for_frame && self.at_page_wait() && self.marked() {
            self.unmarking = Some(input);
            return true;
        }
        if opens_menu {
            let at_choice = self.choice().is_some() && input != Input::Left;
            let saves = self.at_page_wait() || at_choice;
            // On the PC a right click opens no menu over a film.
            let right_click = input == Input::Menu && self.pad == Pad::Pc;
            if saves || (self.at_film() && !right_click) {
                self.play(Audio::System(SystemSe::Check), sink);
                let quick_load = self.quick_saved.unwrap_or(true);
                self.menu = Some(menu::Ahead::open(self.menu_ahead.as_ref(), quick_load));
                self.wants_thumbnail = saves;
            }
            return true;
        }
        if let Input::Shortcut(command) = input {
            let saves = self.at_page_wait() || self.choice().is_some();
            if saves || self.at_film() {
                self.wants_thumbnail = saves;
                self.run_command(command, frame_time(self.frame), sink);
            }
            return true;
        }
        false
    }

    fn press_in_skip(&mut self, input: Input, sink: &mut impl Sink) -> bool {
        if !self.skip.on {
            return false;
        }
        if self.choice().is_some() {
            if input != Input::Cancel {
                return false;
            }
            self.skip.on = false;
            self.play(Audio::System(SystemSe::Check), sink);
            return true;
        }
        // As on the PC, no press stops the jump to the next choice.
        if self.skip.reach == Reach::Choice {
            return true;
        }
        // The skip button's own press is an edge of [`Skip::held`]. The Vita's R sends a `PageNext` with it.
        let skip_button =
            input == Input::Skip || (input == Input::PageNext && self.pad == Pad::Vita);
        if skip_button || matches!(input, Input::Hover { .. }) {
            return false;
        }
        self.skip.on = false;
        if matches!(input, Input::Press { .. }) {
            self.touch_down = Some(Touch::Held);
        }
        if input == Input::Cancel {
            self.play(Audio::System(SystemSe::Check), sink);
        }
        true
    }

    fn hover_close_button(&mut self, input: Input, sink: &mut impl Sink) {
        if let Input::Hover { x, y } = input
            && self.title.is_none()
            && self
                .message_window
                .hover(&self.window, frame_time(self.frame), x, y)
        {
            self.play(Audio::System(SystemSe::Mouseover), sink);
        }
    }

    fn click_close_button(&mut self, input: Input) -> bool {
        let Input::Tap { x, y } = input else {
            return false;
        };
        if !self.at_page_wait() || !self.message_window.on_close(&self.window, x, y) {
            return false;
        }
        self.held_input = Some(Input::Hide);
        self.advance();
        true
    }

    /// `touch` is the touch that a lift ends. A flick left, right, up or down is auto, skip, the backlog or the menu.
    fn gesture(&mut self, input: Input, touch: Option<Touch>) -> Option<Input> {
        match input {
            Input::Press { x, y } => {
                self.touch_down = Some(Touch::Down(x, y, frame_time(self.frame)));
                Some(input)
            }
            Input::Tap { x, y } => {
                let (down_x, down_y) = match touch {
                    Some(Touch::Down(down_x, down_y, _)) => (down_x, down_y),
                    Some(Touch::Held) => return None,
                    None => return Some(input),
                };
                let (across, down) = (x - down_x, y - down_y);
                if across.abs().max(down.abs()) < FLICK {
                    return Some(input);
                }
                Some(if across.abs() >= down.abs() {
                    if across < 0.0 {
                        Input::Auto
                    } else {
                        Input::Right
                    }
                } else if down < 0.0 {
                    Input::Back
                } else {
                    Input::Left
                })
            }
            _ => Some(input),
        }
    }

    fn touch_hold(&mut self, time: Micros, sink: &mut impl Sink) {
        if self.in_a_screen() {
            self.touch_down = None;
            return;
        }
        let Some(Touch::Down(_, _, at)) = self.touch_down else {
            return;
        };
        if time.saturating_sub(at) < TOUCH_HOLD {
            return;
        }
        self.touch_down = Some(Touch::Held);
        self.toggle_auto(sink);
    }

    /// As on the PC, the key turns auto off over a film but never on.
    fn toggle_auto(&mut self, sink: &mut impl Sink) {
        if self.auto.on {
            self.switch_auto(false);
            self.play(Audio::System(SystemSe::Check), sink);
            return;
        }
        if self.rest == Some(Wait::Movie) {
            return;
        }
        self.switch_auto(true);
        self.advance();
    }

    fn unhide(&mut self, input: Input, sink: &mut impl Sink) {
        if !matches!(
            input,
            Input::Hide | Input::Confirm | Input::Tap { .. } | Input::Cancel | Input::Menu
        ) {
            return;
        }
        self.reader_hidden = false;
        if self.rest != Some(Wait::Movie) {
            self.message_window
                .show(true, frame_time(self.frame), false);
        }
        self.play(Audio::System(SystemSe::Check), sink);
    }

    fn extra_input(&mut self, input: Input, sink: &mut impl Sink) -> Result<(), String> {
        let Some(screen) = &mut self.extra else {
            return Ok(());
        };
        let time = frame_time(self.frame);
        let (sound, command) = screen.input(time, input);
        let music = screen.audio(time);
        if let Some(sound) = sound {
            self.play(Audio::System(sound), sink);
        }
        for audio in music {
            self.play(audio, sink);
        }
        match command {
            Some(extra_screen::Command::Switched) => {
                self.dialog_sweep = Some(Sweep::Due {
                    mask: None,
                    ms: extra_screen::TAB_FADE_MS,
                    at: None,
                });
            }
            Some(extra_screen::Command::View | extra_screen::Command::Unview) => {
                self.dialog_sweep = Some(Sweep::Due {
                    mask: Some(extra_screen::VIEWER_MASK),
                    ms: extra_screen::MASK_MS,
                    at: None,
                });
            }
            Some(extra_screen::Command::Play) => {
                self.dialog_sweep = Some(Sweep::Due {
                    mask: Some(extra_screen::MOVIE_IN_MASK),
                    ms: extra_screen::MASK_MS,
                    at: None,
                });
            }
            Some(extra_screen::Command::Unplay) => self.end_extra_movie(),
            Some(extra_screen::Command::Stepped) => {
                self.dialog_sweep = Some(Sweep::Due {
                    mask: None,
                    ms: extra_screen::MASK_MS,
                    at: None,
                });
            }
            Some(extra_screen::Command::Close) => {
                self.extra = None;
                self.dialog_sweep = Some(Sweep::Due {
                    mask: Some(file_screen::CLOSE_MASK),
                    ms: extra_screen::MASK_MS,
                    at: None,
                });
                if let Some(title) = &mut self.title {
                    title.focus_on(time, title::Button::Extra);
                }
                self.play_title_music(sink);
            }
            Some(extra_screen::Command::Replay(row)) => self.replay(row, sink)?,
            None => {}
        }
        Ok(())
    }

    fn replay(&mut self, row: usize, sink: &mut impl Sink) -> Result<(), String> {
        let label = self
            .run
            .gallery
            .scenes
            .get(row)
            .map(|scene| scene.label.clone());
        let Some(label) = label.filter(|label| self.has_label(label)) else {
            self.play(Audio::System(SystemSe::Error), sink);
            return Ok(());
        };
        self.replaying = Some(row);
        self.set_variable(SCENE_FLAG, 1)?;
        self.start_from_title(&label, sink)
    }

    fn start_from_title(&mut self, label: &str, sink: &mut impl Sink) -> Result<(), String> {
        self.play(Audio::System(SystemSe::Ok), sink);
        self.play(
            Audio::MusicStop {
                fade: title::MUSIC_OUT_S,
            },
            sink,
        );
        self.extra = None;
        self.story_screen = None;
        self.title = None;
        self.dialog_sweep = Some(Sweep::CLOSE);
        self.reset_game();
        self.vm
            .start_label(label)
            .map_err(|error| error.to_string())
    }

    fn has_label(&self, label: &str) -> bool {
        self.exec.labels.iter().any(|each| each.name == label)
    }

    /// An older install's script has no side stories, and then the title has no Story button.
    fn unlocked(&self) -> title::Unlocked {
        let stories = &self.run.gallery.stories;
        title::Unlocked {
            extra: self.flag("g_ex"),
            story: stories
                .iter()
                .any(|story| self.has_label(&story.label))
                .then(|| stories.iter().any(|story| self.flag(&story.flag))),
            edition: if self.flag("g_ru") {
                title::Edition::Amantes
            } else {
                title::Edition::Fabula
            },
        }
    }

    fn open_stories(&mut self, time: Micros) {
        let stories = self.run.gallery.stories.iter();
        let open = stories.map(|story| self.flag(&story.flag)).collect();
        self.story_screen = Some(story_screen::StoryScreen::new(time, open));
        self.dialog_sweep = Some(Sweep::Due {
            mask: Some(file_screen::OPEN_MASK),
            ms: story_screen::MASK_MS,
            at: None,
        });
    }

    /// A side story is no replay on the PC, so it saves, loads and leaves to the title as the story does.
    fn story_input(&mut self, input: Input, sink: &mut impl Sink) -> Result<(), String> {
        let time = frame_time(self.frame);
        let Some(screen) = &mut self.story_screen else {
            return Ok(());
        };
        let (sound, command) = screen.input(time, input);
        if let Some(sound) = sound {
            self.play(Audio::System(sound), sink);
        }
        match command {
            Some(story_screen::Command::Close) => {
                self.story_screen = None;
                self.dialog_sweep = Some(Sweep::Due {
                    mask: Some(file_screen::CLOSE_MASK),
                    ms: story_screen::MASK_MS,
                    at: None,
                });
                if let Some(title) = &mut self.title {
                    title.focus_on(time, title::Button::Story);
                }
            }
            Some(story_screen::Command::Play(row)) => {
                let label = self.run.gallery.stories[row].label.clone();
                self.start_from_title(&label, sink)?;
            }
            None => {}
        }
        Ok(())
    }

    /// Empty for an older install's script, which has no route tests.
    fn open_routes(&self) -> Vec<title::Route> {
        if self.exec.variable(ROUTE).is_none() {
            return Vec::new();
        }
        let routes = title::Route::ALL.into_iter();
        routes.filter(|route| self.flag(route.lock())).collect()
    }

    fn open_route_dialog(&mut self, time: Micros, open: Vec<title::Route>) {
        self.route_screen = Some(route_screen::RouteScreen::new(time, open));
        self.dialog_sweep = Some(Sweep::Due {
            mask: Some(file_screen::OPEN_MASK),
            ms: route_screen::MASK_MS,
            at: None,
        });
    }

    fn route_input(&mut self, input: Input, sink: &mut impl Sink) -> Result<(), String> {
        let time = frame_time(self.frame);
        let Some(screen) = &mut self.route_screen else {
            return Ok(());
        };
        let (sound, command) = screen.input(time, input);
        if let Some(sound) = sound {
            self.play(Audio::System(sound), sink);
        }
        match command {
            Some(route_screen::Command::Close) => {
                self.route_screen = None;
                self.dialog_sweep = Some(Sweep::Due {
                    mask: Some(file_screen::CLOSE_MASK),
                    ms: route_screen::MASK_MS,
                    at: None,
                });
                if let Some(title) = &mut self.title {
                    title.focus_on(time, title::Button::NewGame);
                }
            }
            Some(route_screen::Command::Start(route)) => {
                self.set_variable(ROUTE, route.map_or(0, title::Route::value))?;
                self.start_scenario(title::SCENARIO, 1, sink)?;
            }
            None => {}
        }
        Ok(())
    }

    fn start_scenario(&mut self, label: &str, f: u32, sink: &mut impl Sink) -> Result<(), String> {
        self.play(Audio::System(SystemSe::Ok), sink);
        self.play(
            Audio::MusicStop {
                fade: title::MUSIC_OUT_S,
            },
            sink,
        );
        self.route_screen = None;
        self.title = None;
        self.dialog_sweep = Some(Sweep::CLOSE);
        self.play_label(label, f)
    }

    fn set_variable(&mut self, name: &str, value: u32) -> Result<(), String> {
        let address = self
            .exec
            .variable(name)
            .ok_or_else(|| format!("exec.dat has no variable {name}"))?
            .address;
        self.vm
            .set_variable(address, value)
            .map_err(|error| error.to_string())
    }

    fn restore_scene(&mut self) -> Result<(), String> {
        let row = self.replaying.take().unwrap_or(0);
        self.set_variable(SCENE_FLAG, 0)?;
        self.back_to_title = None;
        let time = frame_time(self.frame);
        let unlocked = self.unlocked();
        let complete = Micros::from(unlocked.edition.complete_ms()) * 1_000;
        self.title = Some(TitleScreen::new(
            time.saturating_sub(complete),
            unlocked,
            false,
        ));
        if let Some(title) = &mut self.title {
            title.take_first_focus(time);
            title.focus_on(time, title::Button::Extra);
        }
        self.extra = Some(extra_screen::ExtraScreen::restore(
            time,
            &self.run.gallery,
            &self.run.system,
            row,
            self.switched_on(config_screen::Switch::AdultScenes),
        ));
        self.dialog_sweep = Some(Sweep::Due {
            mask: Some(RESTORE_MASK),
            ms: RESTORE_MS,
            at: None,
        });
        Ok(())
    }

    fn play_extra_music(&mut self, time: Micros, sink: &mut impl Sink) {
        let Some(screen) = &mut self.extra else {
            return;
        };
        let ended = screen.tick_music(self.sounding.music);
        let music = screen.audio(time);
        if let Some(sound) = ended {
            self.play(Audio::System(sound), sink);
        }
        for audio in music {
            self.play(audio, sink);
        }
    }

    const fn end_extra_movie(&mut self) {
        self.dialog_sweep = Some(Sweep::Due {
            mask: Some(extra_screen::MOVIE_OUT_MASK),
            ms: extra_screen::MASK_MS,
            at: None,
        });
    }

    fn title_input(&mut self, input: Input, sink: &mut impl Sink) -> Result<(), String> {
        let time = frame_time(self.frame);
        self.first_focus(time, sink);
        let Some(title) = self.title.as_mut().filter(|title| title.ready(time)) else {
            return Ok(());
        };
        let mut sound = None;
        let pressed = match input {
            Input::Hover { x, y } => {
                if title.hover(time, x, y) {
                    sound = Some(SystemSe::Mouseover);
                }
                None
            }
            Input::Tap { x, y } => title.at(x, y),
            Input::Back | Input::Forward | Input::Left | Input::Right => {
                if title.step_focus(time, input.forward()) {
                    sound = Some(SystemSe::Focus);
                }
                None
            }
            Input::Confirm => Some(title.focus()),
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
            | Input::PageNext => None,
        };
        if let Some(sound) = sound {
            self.play(Audio::System(sound), sink);
        }
        let Some(button) = pressed else {
            return Ok(());
        };
        if button == title::Button::NewGame {
            let open = self.open_routes();
            if !open.is_empty() {
                self.open_route_dialog(time, open);
                return Ok(());
            }
        }
        match title::press(button) {
            title::Action::PlayLabel { label, f } => self.start_scenario(label, f, sink)?,
            title::Action::End => {
                self.play(Audio::System(SystemSe::Ok), sink);
                let prompt = self.prompt(translation::END);
                self.yes_no = Some(YesNo::new(prompt));
                self.asking = Ask::Quit;
            }
            title::Action::Load => {
                self.play(Audio::System(SystemSe::Ok), sink);
                self.open_file(file_screen::Mode::Load, time);
                if let Some((file, _)) = &mut self.file {
                    file.can_save = false;
                }
            }
            title::Action::Config => {
                self.config = Some(config_screen::ConfigScreen::new(config_screen::Page::Game));
                self.dialog_sweep = Some(Sweep::Due {
                    mask: None,
                    ms: CONFIG_OVER_TITLE_MS,
                    at: None,
                });
            }
            title::Action::Extra => {
                // Silent on the PC, unlike Load.
                self.play(
                    Audio::MusicStop {
                        fade: extra_screen::MUSIC_OUT_S,
                    },
                    sink,
                );
                self.extra = Some(extra_screen::ExtraScreen::new(
                    frame_time(self.frame),
                    &self.run.gallery,
                    &self.run.system,
                    self.switched_on(config_screen::Switch::AdultScenes),
                ));
                self.dialog_sweep = Some(Sweep::Due {
                    mask: Some(file_screen::OPEN_MASK),
                    ms: extra_screen::MASK_MS,
                    at: None,
                });
            }
            title::Action::Story => self.open_stories(time),
        }
        Ok(())
    }

    /// As on the PC, no option has the focus until the first cursor press, and inputs before the options have faded in
    /// are dropped, not kept.
    fn choose(&mut self, input: Input, count: usize, sink: &mut impl Sink) -> Result<(), String> {
        let fading_in = self.choice_screen.fading_in(self.frame.saturating_sub(1));
        if count == 0 || self.choice_screen.waits() || fading_in {
            return Ok(());
        }
        match input {
            Input::Back | Input::Forward | Input::Left | Input::Right => {
                let focus = if input.forward() {
                    self.choice_focus.map_or(0, |focus| (focus + 1) % count)
                } else {
                    self.choice_focus
                        .map_or(count - 1, |focus| (focus + count - 1) % count)
                };
                if self.choice_focus != Some(focus) {
                    self.play(Audio::System(SystemSe::Focus), sink);
                }
                self.choice_focus = Some(focus);
            }
            Input::Confirm => {
                let picked = self.choice_focus.and_then(|focus| {
                    self.choice()
                        .and_then(|enabled| enabled.get(focus).copied())
                });
                if let Some(picked) = picked {
                    self.play(Audio::System(SystemSe::Ok), sink);
                    self.answer(picked, sink)?;
                }
            }
            Input::Hover { x, y } => {
                let over = self.choice_screen.at(x, y, count);
                if over.is_some() && over != self.choice_screen.over {
                    self.play(Audio::System(SystemSe::Mouseover), sink);
                }
                self.choice_screen.over = over;
            }
            Input::Tap { x, y } => {
                let picked = self.choice_screen.at(x, y, count).and_then(|index| {
                    self.choice()
                        .and_then(|enabled| enabled.get(index).copied())
                });
                if let Some(picked) = picked {
                    self.play(Audio::System(SystemSe::Ok), sink);
                    self.answer(picked, sink)?;
                }
            }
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
            | Input::PageNext => {}
        }
        Ok(())
    }

    fn play_picture_sounds(&mut self, time: Micros, sink: &mut impl Sink) {
        let backs = self.back.iter_mut().filter_map(|back| match back {
            Back::Svg(story) => Some(&mut **story),
            Back::Flat(_) => None,
        });
        let mut due = Vec::new();
        for svg in self
            .stories
            .values_mut()
            .chain(backs)
            .filter_map(|story| story.svg.as_mut())
            // A load stands the SVG at its saved cell, so its clock passes no `begin` again.
            .filter(|svg| svg.stands_at.is_none())
        {
            let seconds = story_seconds(time.saturating_sub(svg.start));
            let (now, later) = std::mem::take(&mut svg.sounds)
                .into_iter()
                .partition(|sound| seconds > sound.begin);
            svg.sounds = later;
            due.extend(now);
        }
        for sound in due {
            self.play(Audio::Picture { path: sound.path }, sink);
        }
    }

    pub fn step(
        &mut self,
        sink: &mut impl Sink,
        pictures: &mut impl Pictures,
    ) -> Result<DrawList, String> {
        let started = Instant::now();
        self.times = StepTimes::default();
        self.bakes.begin_frame(pictures.bakes_ahead());
        let time = frame_time(self.frame);
        self.hide_idle_pointer(time, sink)?;
        self.end_logo(time, sink);
        self.answer_yes_no(time, sink)?;
        self.close_menu(time, sink);
        self.touch_hold(time, sink);
        let mut resumed = self.end_dialog_sweep(time);
        self.backlog_held(sink);
        self.turn_auto(time);
        self.skip_read(time, sink);
        self.play_due_sounds(time, sink);
        self.land(time, pictures);
        self.freeze();
        let mut lap = started;
        let mut look_ahead = false;
        for page in 1..=SKIP_HIGH_PAGES {
            self.passing.start_run(page);
            self.run_script(resumed, sink)?;
            let ran = Instant::now();
            self.times.vm_us += micros(ran - lap);
            // The run that a title sweep's end resumes applies its commands at the PC step it ran on, not at this
            // frame's time.
            self.apply(resumed.unwrap_or(time), sink, pictures);
            self.trace_window(sink);
            let applied = Instant::now();
            self.times.apply_us += micros(applied - ran);
            look_ahead &= self.stopped.is_none();
            let stops = self
                .stopped
                .as_ref()
                .is_some_and(|stop| self.stops_for_passed(stop));
            if self.held.is_empty()
                && time >= self.hidden_at
                && !stops
                && let Some(stop) = self.stopped.take()
            {
                self.settle(&stop)?;
                if let Stop::Wait(wait) = &stop {
                    self.rest = Some(wait.clone());
                }
                // No message wait precedes the scenario's first page, so its pictures load during the logo.
                let waits_for_title = self.logo.as_ref().is_some_and(|logo| !logo.scenario);
                look_ahead = matches!(stop, Stop::Wait(Wait::Key | Wait::Dialog(TITLE_DIALOG)))
                    && !waits_for_title;
            }
            if self.skip_passes_wait(page, time, sink) || self.block_passes_wait(page) {
                resumed = None;
                lap = Instant::now();
                continue;
            }
            self.keep_page();
            if !self.runs_on(page, time, sink) {
                break;
            }
            resumed = None;
            lap = Instant::now();
        }
        self.load_page(look_ahead, time, pictures);
        let drawing = Instant::now();
        self.end_finished(time);
        self.ask_close_mask(pictures);
        self.start_dialog_sweep(time, sink, pictures);
        self.take_aspect(time);
        self.stage_story(time);
        self.times.stage_us = micros(drawing.elapsed());
        self.scene.layers.push(text_layer(Content::Window));
        let (prev, prevprev) = passes_before(time);
        self.draw_window(time, (prev, prevprev), pictures);
        let held = self
            .config
            .as_mut()
            .and_then(|screen| screen.repeat(time, &self.run.system));
        if let Some(config_screen::Command::Slide { key, value }) = held {
            self.set_config(key, value);
            self.config_knob(sink);
        }
        let dialogs = Instant::now();
        self.end_preview(time, sink);
        self.draw_dialogs(time, sink, pictures);
        self.arrivals(time, sink);
        self.prepare(time, pictures);
        self.times.dialogs_us = micros(dialogs.elapsed());
        self.scene.effect = if self.passing.frozen.is_some() {
            None
        } else {
            self.effect_at(time, prevprev)
        };
        let (list, marks) = self.scene.marked_frame(time);
        self.marks = marks;
        self.times.draw_us = micros(drawing.elapsed());
        debug_assert_eq!(
            self.unkept(&list),
            None,
            "a drawn texture the platform may free"
        );
        self.next_frame();
        self.press_unmarked(sink);
        Ok(list)
    }

    fn split_shown(&mut self) {
        let covered = self.drawn_frozen().is_some() || self.jump_covers();
        if !covered || !self.passes_unseen() {
            self.split_late();
        }
    }

    fn load_page(&mut self, look_ahead: bool, time: Micros, pictures: &mut impl Pictures) {
        self.fetch_passed(time, pictures);
        self.thaw(time);
        self.passing.ahead_due |= look_ahead;
        if self.passing.ahead_due && !self.flies() && self.passing.frozen.is_none() {
            self.passing.ahead_due = false;
            let ahead = Instant::now();
            self.look_ahead_now(pictures);
            self.times.ahead_us += micros(ahead.elapsed());
        }
        self.split_shown();
    }

    /// The PC reshapes the stage at once. An `<ef>` ends there, as its capture holds the other shape.
    fn take_aspect(&mut self, time: Micros) {
        let aspect = config::aspect(&self.run.system);
        if aspect != self.scene.aspect {
            self.effect = None;
            self.scene.switch(aspect, time);
        }
    }

    fn stage_story(&mut self, time: Micros) {
        self.scene.layers = if self.story_covered() {
            Vec::new()
        } else if let Some(frozen) = &self.passing.frozen {
            frozen.layers.clone()
        } else {
            self.stage_layers(time)
        };
        self.scene.staged = self.scene.layers.len();
    }

    fn runs_on(&mut self, page: u32, time: Micros, sink: &mut impl Sink) -> bool {
        if page == SKIP_HIGH_PAGES
            || !self.skip.on
            || !self.skips_high()
            || self.passing.page_waits
            || self.rest != Some(Wait::Key)
            || self.reader_wait != ReaderWait::Advance
        {
            return false;
        }
        self.skip_read(time, sink);
        self.skip.on && self.reader_wait == ReaderWait::None
    }

    fn run_script(&mut self, resumed: Option<Micros>, sink: &mut impl Sink) -> Result<(), String> {
        let due = self.resume_at.is_none_or(|at| self.frame >= at);
        let waiting = self.choice().is_some()
            || self.choice_screen.closing(self.frame).is_some()
            || self.logo.is_some()
            || self.dialog_sweep.is_some()
            || self.title.is_some()
            || self.menu.is_some()
            || self.config.is_some()
            || self.backlog_open()
            || self.page_comes()
            || self.reader_wait == ReaderWait::Advance;
        // As on the PC, a hidden film plays to its end, and the script waits for the hide or the menu to end.
        let held = self.rest == Some(Wait::Movie) && (self.reader_hidden || self.in_a_screen());
        let runs = self.end.is_none() && self.stopped.is_none() && self.restoring == 0;
        if runs && !waiting && due && !held {
            self.resume_at = None;
            self.reader_wait = ReaderWait::None;
            if self.rest == Some(Wait::Key) && self.cut_by_screen() {
                self.next_screen(sink);
                return Ok(());
            }
            if self.rest == Some(Wait::Movie) {
                self.natives.end_movie(sink);
            }
            if config::flag(&self.run.system, "VoiceCut")
                && self.rest == Some(Wait::Key)
                && std::mem::take(&mut self.voice_uncut)
            {
                self.play(Audio::VoiceStop { ms: VOICE_CUT_MS }, sink);
            }
            self.natives.standing = self.standing();
            let mut stop = Stop::Wait(Wait::TitlePoint);
            while stop == Stop::Wait(Wait::TitlePoint) {
                let mut sink = StepSink {
                    sink: &mut *sink,
                    start: resumed,
                };
                stop = self
                    .vm
                    .run(&mut self.natives, &mut sink, STEP_BUDGET)
                    .map_err(|error| format!("frame {}: VM error {error}", self.frame))?;
            }
            let issued = std::mem::take(&mut self.natives.commands);
            self.passing.issued(issued.len());
            self.held.extend(issued);
            self.stopped = Some(stop);
            self.rest = None;
            self.run_changes = self.run.changes.count();
        }
        Ok(())
    }

    /// As on the PC, none of the story shows under the Save and Load screen, Config or the backlog.
    fn story_covered(&self) -> bool {
        let backlog = matches!(
            &self.backlog_screen,
            Some(backlog_screen::Open::Shown(screen)) if screen.ready()
        );
        self.file.is_some() || self.config.is_some() || backlog || self.jump_covers()
    }

    /// The PC shows only black during the jump, as the game ships no picture for its cover.
    fn jump_covers(&self) -> bool {
        self.skip.reach == Reach::Choice
    }

    const fn backlog_open(&self) -> bool {
        self.backlog_screen.is_some()
    }

    /// The start text and the most characters it takes. The platform answers with [`Engine::give_text`].
    #[must_use]
    pub fn text_wanted(&self) -> Option<(&str, usize)> {
        self.yes_no.as_ref()?.text_wanted()
    }

    pub fn give_text(&mut self, text: Option<String>) {
        let time = frame_time(self.frame);
        if let Some(yes_no) = &mut self.yes_no {
            yes_no.give_text(time, text);
        }
    }

    #[must_use]
    pub fn backlog_wanted(&self) -> Option<impl ExactSizeIterator<Item = &backlog::Entry> + Clone> {
        let wanted = match &self.backlog_screen {
            Some(backlog_screen::Open::Wanted) => true,
            Some(backlog_screen::Open::Shown(screen)) => screen.missing > 0,
            None => false,
        };
        wanted.then(|| self.run.backlog.entries())
    }

    #[must_use]
    pub fn backlog_moves(&self) -> bool {
        matches!(&self.backlog_screen, Some(backlog_screen::Open::Shown(screen)) if !screen.held.is_empty())
    }

    /// `heights` are in SVG px, `lines` are `[left, top, right, bottom]` from each entry's top, and `items` are each
    /// voice's first and last line. The first `missing` entries come laid out on a later frame.
    pub fn show_backlog(
        &mut self,
        heights: &[f32],
        lines: &[Vec<[f32; 4]>],
        items: &[Vec<scene::text::BacklogItem>],
        missing: usize,
    ) {
        if let Some(backlog_screen::Open::Shown(screen)) = &mut self.backlog_screen {
            screen.lay_older(heights, lines, items, missing);
            return;
        }
        let dialog = match self.prepared.take() {
            Some(Prepared::Backlog(dialog)) => dialog,
            _ => None,
        };
        let screen =
            backlog_screen::BacklogScreen::new(heights, lines, items, self.backlog_opening)
                .with_dialog(dialog)
                .with_missing(missing);
        self.backlog_screen = Some(backlog_screen::Open::Shown(Box::new(screen)));
        self.backlog_opening = backlog_screen::Opening::Later;
    }

    fn backlog_held(&mut self, sink: &mut impl Sink) {
        let Some(backlog_screen::Open::Shown(screen)) = &mut self.backlog_screen else {
            return;
        };
        for input in std::mem::take(&mut screen.held) {
            self.backlog_input(input, sink);
        }
    }

    fn backlog_input(&mut self, input: Input, sink: &mut impl Sink) {
        let time = frame_time(self.frame);
        let Some(backlog_screen::Open::Shown(screen)) = &mut self.backlog_screen else {
            return;
        };
        if !screen.ready() {
            return;
        }
        if screen.missing > 0 {
            screen.held.push(input);
            return;
        }
        let (sound, command) = screen.input(time, input);
        match command {
            Some(backlog_screen::Command::Close) => {
                self.backlog_screen = None;
                self.dialog_sweep = Some(BACKLOG_SWEEP);
            }
            Some(backlog_screen::Command::Replay(index, voice)) => {
                let voice = self
                    .run
                    .backlog
                    .entries()
                    .nth(index)
                    .and_then(|entry| entry.voices.get(voice).cloned());
                if let Some(name) = voice {
                    self.voice_uncut = true;
                    self.play(
                        Audio::Voice {
                            name,
                            volumes: None,
                        },
                        sink,
                    );
                }
            }
            None => {}
        }
        if let Some(sound) = sound {
            self.play(Audio::System(sound), sink);
        }
    }

    fn draw_config(&mut self, time: Micros, pictures: &mut impl Pictures) {
        let switches = config_screen::Switches {
            branch: self.switched_on(config_screen::Switch::Branch),
            adult_scenes: self.switched_on(config_screen::Switch::AdultScenes),
        };
        if let Some(screen) = &mut self.config {
            screen.switches = switches;
            let shown = screen.draw(
                self.frame,
                time,
                &self.run.system,
                pictures,
                &mut self.run.missing,
            );
            self.scene.layers.extend(shown);
        }
    }

    /// The frame its pictures are all in still shows the story, which the next frame's sweep captures.
    fn draw_backlog(&mut self, time: Micros, pictures: &mut impl Pictures) {
        let Some(backlog_screen::Open::Shown(screen)) = &mut self.backlog_screen else {
            return;
        };
        let ready = screen.ready();
        let shown = screen.draw(self.frame, time, pictures, &mut self.run.missing);
        if !ready && screen.ready() {
            self.dialog_sweep = Some(BACKLOG_SWEEP);
            return;
        }
        self.scene.layers.extend(shown);
    }

    fn draw_window(
        &mut self,
        time: Micros,
        (prev, prevprev): (Micros, Micros),
        pictures: &mut impl Pictures,
    ) {
        self.message_window
            .set_opacity(config::int(&self.run.system, "MessageOpacity"));
        self.message_window.animated = config::flag(&self.run.system, "EnableShowAnimation");
        let framed = self.message_window.draw(
            self.frame,
            prev,
            prevprev,
            &self.window,
            self.title.is_none() && self.logo.is_none() && !self.story_covered(),
            pictures,
            &mut self.run.missing,
        );
        let mut window = framed.to_vec();
        if let Some(frozen) = self.drawn_frozen() {
            window.clone_from(&frozen.window);
        }
        self.take_marks(pictures);
        self.mark_window(&mut window, time);
        self.scene.window = window;
    }

    pub fn show_marks(&mut self, pictures: &mut impl Pictures) {
        self.marks_art = Some(marks::Art::ask(pictures));
    }

    fn take_marks(&mut self, pictures: &mut impl Pictures) {
        if let Some(Err(error)) = self.marks_art.as_mut().map(|art| art.take(pictures)) {
            self.run.missing.push((self.frame, error));
        }
    }

    fn press_unmarked(&mut self, sink: &mut impl Sink) {
        if let Some(input) = self.unmarking {
            self.command_input(input, sink);
            self.unmarking = None;
        }
    }

    fn marks_texture(&self) -> Option<TextureId> {
        self.marks_art.as_ref().and_then(marks::Art::texture)
    }

    fn marks_rest(&self) -> bool {
        self.in_a_screen()
            || (self.choice().is_some() && !self.jump_covers())
            || self.rest == Some(Wait::Movie)
            || self.reader_hidden
            || self.unmarking.is_some()
            || matches!(
                self.quick,
                Some(
                    Quick::Save(_)
                        | Quick::Auto {
                            picked: Some(_),
                            ..
                        }
                )
            )
    }

    fn marked(&self) -> bool {
        self.marks_texture().is_some()
            && (self.running().next().is_some() || self.cursor().is_some())
    }

    pub fn running(&self) -> impl Iterator<Item = marks::Running> {
        let shows = !self.marks_rest();
        let auto = (shows && self.auto.on).then_some(marks::Running::Auto);
        let skip = (shows && (self.skip.on || self.jump_covers())).then_some(marks::Running::Skip);
        auto.into_iter().chain(skip)
    }

    #[must_use]
    pub fn cursor(&self) -> Option<[gfx::Quad; 2]> {
        let time = frame_time(self.frame.saturating_sub(1));
        let since = self.reveal_end();
        let waits = self.waits_for_press() && time >= since && !self.auto.on && !self.skip.on;
        if !waits || self.marks_rest() {
            return None;
        }
        Some(marks::wait(self.marks_texture()?, time - since))
    }

    fn mark_window(&self, window: &mut Vec<Layer>, time: Micros) {
        let Some(texture) = self.marks_texture() else {
            return;
        };
        window.retain(|layer| layer.tiles().iter().all(|tile| tile.texture != texture));
        let aspect = self.scene.aspect;
        window.extend(
            self.running()
                .flat_map(|mode| mode.layers(texture, aspect, time)),
        );
    }

    fn end_dialog_sweep(&mut self, time: Micros) -> Option<Micros> {
        let Some(Sweep::Running { end }) = self.dialog_sweep else {
            return None;
        };
        if time < end {
            return None;
        }
        self.dialog_sweep = None;
        if self.back_to_title == Some(BackToTitle::Wiping) {
            self.back_to_title = Some(BackToTitle::Opening);
            self.empty_page();
            self.held.push_back(clear_frame());
            self.resume_at = Some(first_frame_at(end + RETURN_HOLD));
        }
        Some(end)
    }

    /// Asked on every frame, so that a slow load is resident by the close.
    fn ask_close_mask(&self, pictures: &mut impl Pictures) {
        if self.logo.is_some() || self.title.is_some() || self.yes_no.is_some() {
            let _ = pictures.mask(title::CLOSE_MASK);
        }
    }

    fn start_dialog_sweep(
        &mut self,
        time: Micros,
        sink: &mut impl Sink,
        pictures: &mut impl Pictures,
    ) {
        let Some(Sweep::Due { mask: name, ms, at }) = self.dialog_sweep else {
            return;
        };
        let start = at.unwrap_or(time);
        if time < start {
            return;
        }
        let mask = match name.map(|name| (name, pictures.mask(name))) {
            None | Some((_, Err(MaskError::Passed))) => None,
            Some((_, Ok(None))) => return,
            Some((_, Ok(Some(mask)))) => Some(mask),
            Some((name, Err(MaskError::Absent))) => {
                self.run.absent_masks.push((self.frame, name.to_owned()));
                None
            }
            Some((_, Err(MaskError::Failed(error)))) => {
                self.run.missing_masks.push((self.frame, error));
                None
            }
        };
        if mask.is_some() {
            sink.event(&Event::Sweep { start });
        }
        let duration = Micros::from(ms) * 1000;
        self.scene
            .begin_sweep(time, start, duration, OVERLAP_SLOT, mask);
        self.dialog_sweep = Some(Sweep::Running {
            end: title_screen::pc_step(start, title_screen::pc_steps(ms) + 1),
        });
    }

    fn answer_yes_no(&mut self, time: Micros, sink: &mut impl Sink) -> Result<(), String> {
        if let Some(start) = self.quitting {
            if time >= start + QUIT_FADE {
                self.end = Some(End::Quit);
            }
            return Ok(());
        }
        if let Some(yes_no) = &mut self.yes_no {
            yes_no.tick(time);
        }
        let Some(yes_no) = self.yes_no.as_ref().filter(|yes_no| yes_no.closed(time)) else {
            return Ok(());
        };
        let answer = yes_no.answer();
        let comment = yes_no.saved_comment().map(str::to_owned);
        self.yes_no = None;
        if let Some((file, _)) = &mut self.file {
            file.come_back(time);
        }
        if let (Ask::Comment(slot), Some(comment)) = (self.asking, comment) {
            if let Some((file, _)) = &mut self.file {
                file.picked = Some((file_screen::Command::Save(slot), time));
                self.comment = Some(comment);
            }
            return Ok(());
        }
        if answer != Some(yes_no::Answer::Yes) {
            return Ok(());
        }
        match self.asking {
            Ask::Quit => {
                self.quitting = Some(time);
                self.play(
                    Audio::MusicStop {
                        fade: title::MUSIC_OUT_S,
                    },
                    sink,
                );
            }
            Ask::Title => {
                self.reader_wait = ReaderWait::None;
                self.rest = None;
                self.end_scenario()?;
            }
            Ask::Overwrite(slot) => {
                if let Some((file, _)) = &mut self.file {
                    file.picked = Some((file_screen::Command::Save(slot), time));
                }
            }
            Ask::Notice | Ask::Comment(_) => {}
            Ask::QuickLoad(slot) => self.quick = Some(Quick::Load(slot, time)),
            Ask::NextChoice => {
                self.play(Audio::VoiceStop { ms: SKIP_VOICE_MS }, sink);
                self.play(Audio::MusicStop { fade: 0.3 }, sink);
                self.play(Audio::SeStop { ms: 300 }, sink);
                self.skip.on = true;
                self.skip.reach = Reach::Choice;
            }
        }
        Ok(())
    }

    /// As on the PC, auto waits for a sounding voice to end, else 15 ms a letter plus `10 * (3 * (100 - speed) + 100)`
    /// ms. When a page is split over several screens, which the PC never does, each leaves once the voice has read its
    /// letters.
    fn turn_auto(&mut self, time: Micros) {
        if !self.passes_unseen() {
            self.split_late();
        }
        if !self.at_page_wait() {
            return;
        }
        let voiced = *self.auto.page_wait_voice.get_or_insert(self.sounding.voice);
        // The PC turns no page while the window is hidden.
        if !self.auto.on
            || self.reader_hidden
            || self.unmarking.is_some()
            || self.menu.is_some()
            || self.yes_no.is_some()
            || self.config.is_some()
            || self.backlog_open()
        {
            return;
        }
        if voiced && !self.sounding.voice {
            self.advance();
            return;
        }
        if voiced {
            if !self.cut_by_screen() {
                return;
            }
            if let Some((clock, leaves_ms)) = self
                .sounding
                .voice_clock
                .and_then(|clock| Some((clock, self.screen_leaves_ms(clock.length_ms)?)))
            {
                if clock.played_ms >= leaves_ms {
                    self.advance();
                }
                return;
            }
        }
        let letters = Micros::try_from(self.reveal_to - self.reveal_from).unwrap_or(Micros::MAX);
        let speed = Micros::from(config::int(&self.run.system, "AutoSpeed").min(100));
        let wait_ms = (15 * letters).saturating_add(10 * (3 * (100 - speed) + 100));
        if time >= self.auto.page_wait_at.saturating_add(wait_ms * 1000) {
            self.advance();
        }
    }

    /// In ms into the voice. `None` when the screen shows none of the voice's letters.
    fn screen_leaves_ms(&self, length_ms: u64) -> Option<u64> {
        let voice = self.run.backlog.page_voices().len().checked_sub(1)?;
        if let (0, &[message]) = (voice, self.page.as_slice())
            && let Some(ms) = self.run.voice_pauses.leaves_ms(message, self.reveal_to)
        {
            return Some(ms.into());
        }
        let share = self.screens.voice_share(voice, self.reveal_to)?;
        #[expect(
            clippy::cast_precision_loss,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a voice lasts far less than 2^52 ms"
        )]
        let leaves = (length_ms as f64 * f64::from(share)) as u64;
        Some(leaves)
    }

    fn duck_bgm(&mut self, time: Micros) {
        let was = self.bgm_duck.phase;
        self.bgm_duck.tick(time, self.sounding.voice);
        if was == DuckPhase::Off || !config::flag(&self.run.system, "FadeBGM") {
            return;
        }
        let mut volumes = config::volumes(
            &self.run.system,
            self.run.voice_character,
            self.run.fading_voice_character,
        );
        volumes.bgm *= f32::midpoint(1.0, self.bgm_duck.level(time));
        self.audio.push(Audio::Volumes(volumes));
    }

    /// The PC's switch fades the voice at once, whatever `VoiceCut` says. A held Ctrl is no switch there.
    fn switch_skip_on(&mut self, sink: &mut impl Sink) {
        if !self.skip.on && std::mem::take(&mut self.voice_uncut) {
            self.play(Audio::VoiceStop { ms: SKIP_VOICE_MS }, sink);
        }
        self.skip.on = true;
    }

    fn take_skip_button(&mut self, time: Micros, sink: &mut impl Sink) {
        let Skip { held, unread, .. } = self.skip;
        let was = std::mem::replace(&mut self.skip.was, SkipButtons { held, unread });
        let pressed = held && !was.held;
        let released = !held && was.held;
        let widened = unread && !was.unread;
        if pressed && !self.in_a_screen() {
            let ends_movie = self.pad == Pad::Vita && self.rest == Some(Wait::Movie);
            let stops = self.skip.on || ends_movie;
            self.skip.press = if stops {
                Press::Stopped(time)
            } else {
                Press::Started(time)
            };
            if stops {
                self.skip.on = false;
            } else if self.pad == Pad::Vita {
                self.switch_skip_on(sink);
            } else {
                self.skip.on = true;
            }
        }
        if widened && !self.in_a_screen() {
            self.skip.on = true;
        }
        if let Press::Stopped(at) = self.skip.press
            && held
            && time.saturating_sub(at) >= SKIP_HOLD
            && !self.in_a_screen()
        {
            self.skip.press = Press::Started(at);
            self.switch_skip_on(sink);
        }
        if released {
            let press = std::mem::take(&mut self.skip.press);
            if let Press::Started(at) = press
                && time.saturating_sub(at) >= SKIP_HOLD
            {
                self.skip.on = false;
            }
        }
    }

    fn skip_read(&mut self, time: Micros, sink: &mut impl Sink) {
        self.take_skip_button(time, sink);
        if !self.skip.on {
            if self.skip.reach == Reach::Choice {
                if self.passing.standing() || !self.stage_baked(time) {
                    return;
                }
                self.restart_standing_sounds(sink);
            }
            self.skip.reach = Reach::Unread;
            self.skip.owed = 0;
        }
        if !self.skip.on || self.in_a_screen() {
            return;
        }
        if self.load_black.is_some() {
            if self.restoring > 0 {
                return;
            }
            self.load_black = None;
        }
        // Pages turn once the saved sounds have started, so what the script plays comes after them.
        if self.load_rises.is_some() {
            return;
        }
        // As on the PC, the skip waits at a choice and runs on past its answer, but the jump ends there.
        if self.choice().is_some() {
            self.skip.on &= self.skip.reach != Reach::Choice;
            return;
        }
        match self.rest {
            Some(Wait::Time(_) | Wait::Layers | Wait::Layer { .. }) => {
                if std::mem::replace(&mut self.wait_skip, WaitSkip::End) == WaitSkip::Jump {
                    let end = self.resume_at.map_or(self.frame, |end| end.max(self.frame));
                    self.hurry_animators(frame_time(end) - frame_time(self.frame));
                }
                self.resume_at = Some(self.frame);
            }
            Some(Wait::Effect) => {
                self.effect = None;
                self.resume_at = Some(self.frame);
            }
            Some(Wait::Movie) if self.may_pass_segment() || self.skip.reach == Reach::Choice => {
                self.skip_movie();
            }
            _ => {}
        }
        if self.rest != Some(Wait::Key)
            || self.stopped.is_some()
            || self.run.mode != Mode::Play
            || self.passing.page_loads()
        {
            return;
        }
        if !self.may_pass_segment() {
            self.skip.on = false;
            return;
        }
        if time < self.reveal_end() {
            self.reveal_cut = Some(time);
            return;
        }
        if !self.at_page_wait() {
            return;
        }
        if !self.skips_high() {
            if time < self.skip.due {
                return;
            }
            let from = if time >= self.skip.due + SKIP_NORMAL_PAGE_US {
                time
            } else {
                self.skip.due
            };
            self.skip.due = from + SKIP_NORMAL_PAGE_US + std::mem::take(&mut self.skip.owed);
        }
        self.screens.unsplit = false;
        if self.cut_by_screen() {
            self.reveal_cut = Some(self.reveal_end());
            self.reveal_to = self.segment_to;
        }
        self.advance();
    }

    fn skip_passes_wait(&mut self, page: u32, time: Micros, sink: &mut impl Sink) -> bool {
        let passable = matches!(
            self.rest,
            Some(
                Wait::Time(_) | Wait::Layers | Wait::Layer { .. } | Wait::Effect | Wait::Transition
            )
        );
        if !self.skip.on || page >= SKIP_HIGH_PAGES || !passable {
            return false;
        }
        let timed = matches!(self.rest, Some(Wait::Time(_)));
        self.skip_read(time, sink);
        let passes = self.resume_at == Some(self.frame);
        if passes && timed {
            self.skip_owes(SKIP_WAIT_STEPS);
        }
        passes
    }

    fn skip_owes_picture(&mut self, command: &Command) {
        if matches!(command, Command::Char { .. } | Command::Cg { .. }) {
            self.skip_owes(SKIP_PICTURE_STEPS);
        }
    }

    fn skip_owes(&mut self, steps: Micros) {
        if self.skip.on && !self.skips_high() {
            self.skip.owed += steps;
        }
    }

    /// The PC's `<cg>` takes no transition and no wait inside an `<imgblk>`, or under Config's `CGEffectSkip`.
    fn block_passes_wait(&self, page: u32) -> bool {
        page < SKIP_HIGH_PAGES
            && (self.in_block() || config::flag(&self.run.system, "CGEffectSkip"))
            && self.rest == Some(Wait::Transition)
            && self.resume_at == Some(self.frame)
    }

    /// As on the PC, over a film or on a page without a message, the next message is the one that counts.
    fn segment_read(&self) -> bool {
        let without_message = self.rest == Some(Wait::Key) && self.page.is_empty();
        if self.rest == Some(Wait::Movie) || without_message {
            return self.film_read();
        }
        let ends_in = if self.segment_to > 0 {
            self.page_ends
                .iter()
                .position(|&end| end >= self.segment_to)
                .and_then(|at| self.page.get(at))
        } else {
            self.page.last()
        };
        ends_in.is_some_and(|&message| self.message_read(self.label(), message))
    }

    fn film_read(&self) -> bool {
        let label = self.label().map(|label| label.offset);
        let before = self
            .page_before
            .filter(|&(of, _)| Some(of) == label)
            .map(|(_, message)| message);
        let edition = before.map_or(Edition::Shared, |message| self.editions.edition(message));
        self.mark_of(self.label(), edition)
            .is_some_and(|mark| Some(mark) > before)
    }

    fn segment_state(&self) -> Segment {
        if self.segment_read() {
            Segment::Read
        } else {
            Segment::Unread
        }
    }

    fn may_pass_segment(&self) -> bool {
        self.segment_read()
            || self.skip.unread
            || config::get(&self.run.system, "SkipMode") == "all"
    }

    /// The PC's jump to the next choice runs at the high pace whatever `SkipSpeedHigh` says.
    fn skips_high(&self) -> bool {
        config::flag(&self.run.system, "SkipSpeedHigh") || self.skip.reach == Reach::Choice
    }

    fn passing(&self) -> bool {
        if !self.skip.on {
            return false;
        }
        if self.skip.unread || config::get(&self.run.system, "SkipMode") == "all" {
            return true;
        }
        let next = self.held.iter().find_map(|command| match command {
            Command::Message(index) => Some(*index),
            _ => None,
        });
        next.or_else(|| self.page.last().copied())
            .is_some_and(|message| self.message_read(self.label(), message))
    }

    #[must_use]
    pub const fn in_a_screen(&self) -> bool {
        self.logo.is_some()
            || self.title.is_some()
            || self.menu.is_some()
            || self.yes_no.is_some()
            || self.file.is_some()
            || self.config.is_some()
            || self.backlog_open()
    }

    #[must_use]
    pub fn reading(&self) -> bool {
        !self.in_a_screen() && self.choice().is_none()
    }

    /// The device must stay awake while this is true.
    #[must_use]
    pub fn runs_by_itself(&self) -> bool {
        let film = self.rest == Some(Wait::Movie)
            || self
                .extra
                .as_ref()
                .is_some_and(extra_screen::ExtraScreen::plays_movie);
        let turns = (self.auto.on || self.skip.on) && self.reading() && !self.reader_hidden;
        film || turns || self.sounding.voice
    }

    fn at_page_wait(&self) -> bool {
        self.at_key_wait() && frame_time(self.frame) >= self.reveal_end()
    }

    fn at_film(&self) -> bool {
        self.rest == Some(Wait::Movie)
            && self.stopped.is_none()
            && self.restoring == 0
            && !self.natives.menu_disabled
    }

    fn between_segments(&self) -> bool {
        self.reader_wait == ReaderWait::None
            && frame_time(self.frame) >= self.reveal_end()
            && self.choice().is_none()
            && self.title.is_none()
            && self.logo.is_none()
            && self.restoring == 0
    }

    fn at_key_wait(&self) -> bool {
        self.waits_for_press() && !self.natives.menu_disabled
    }

    fn waits_for_press(&self) -> bool {
        self.reader_wait == ReaderWait::Advance
            && self.rest == Some(Wait::Key)
            && self.stopped.is_none()
            && self.choice().is_none()
            && self.title.is_none()
            && self.logo.is_none()
            && self.restoring == 0
            && !self.page_comes()
    }

    fn close_menu(&mut self, time: Micros, sink: &mut impl Sink) {
        let Some(command) = self.menu.as_ref().and_then(|menu| menu.done(time)) else {
            return;
        };
        self.menu = None;
        if let Some(command) = command {
            self.run_command(command, time, sink);
        }
    }

    fn refused_over_a_film(&self, command: menu::Command) -> bool {
        match command {
            menu::Command::Save
            | menu::Command::QSave
            | menu::Command::Auto
            | menu::Command::Backlog => true,
            menu::Command::Skip => !self.may_pass_segment(),
            menu::Command::Load
            | menu::Command::QLoad
            | menu::Command::Config
            | menu::Command::Voice
            | menu::Command::Title => false,
        }
    }

    fn run_command(&mut self, command: menu::Command, time: Micros, sink: &mut impl Sink) {
        // As on the PC, a scene's replay saves and loads nothing.
        let saves_or_loads = matches!(
            command,
            menu::Command::Save | menu::Command::Load | menu::Command::QSave | menu::Command::QLoad
        );
        if saves_or_loads && self.replaying.is_some() {
            return;
        }
        if self.rest == Some(Wait::Movie) && self.refused_over_a_film(command) {
            return;
        }
        if matches!(
            command,
            menu::Command::Save | menu::Command::Load | menu::Command::Config
        ) {
            self.switch_auto(false);
        }
        match command {
            menu::Command::Title if self.in_first_prologue() => {
                self.play(Audio::System(SystemSe::Error), sink);
            }
            menu::Command::Title => {
                let key = if self.replaying.is_some() {
                    self.play(Audio::System(SystemSe::Ok), sink);
                    REPLAY_TITLE_PROMPT
                } else {
                    TITLE_PROMPT
                };
                let prompt = self.prompt(key);
                self.yes_no = Some(YesNo::new(prompt));
                self.asking = Ask::Title;
            }
            menu::Command::Save => self.open_file(file_screen::Mode::Save, time),
            menu::Command::Load => self.open_file(file_screen::Mode::Load, time),
            menu::Command::Config => {
                let prepared = match self.prepared.take() {
                    Some(Prepared::Config(screen)) => Some(screen),
                    _ => None,
                };
                self.config = Some(prepared.unwrap_or_else(|| {
                    config_screen::ConfigScreen::new(config_screen::Page::Game)
                }));
            }
            menu::Command::Backlog => {
                self.backlog_screen = Some(backlog_screen::Open::Wanted);
            }
            menu::Command::QSave => self.quick = Some(Quick::Save(time)),
            menu::Command::QLoad => self.quick = Some(Quick::Ask),
            menu::Command::Skip => self.switch_skip_on(sink),
            menu::Command::Voice => {
                if let Some(name) = self.voice_slot.clone() {
                    self.play(
                        Audio::Voice {
                            name,
                            volumes: None,
                        },
                        sink,
                    );
                }
            }
            menu::Command::Auto => {
                self.switch_auto(true);
                self.advance();
            }
        }
    }

    fn quick_save(&mut self, store: &mut impl saves::slot::Store, pressed: Micros) {
        self.split_late();
        let saved = self
            .save_slot(store, QUICK_SLOT, String::new())
            .map_err(|error| format!("save {}: {error}", QUICK_SLOT.file_name()))
            .and_then(|()| {
                self.store_system(store)
                    .map_err(|error| format!("system file: {error}"))
            });
        if let Err(error) = saved {
            self.tell_unwritten(error);
            return;
        }
        self.quick_saved = Some(true);
        self.unsettled = Some(Unsettled::Quick(pressed));
        self.settle_writes(store);
    }

    fn settle_writes(&mut self, store: &mut impl saves::slot::Store) {
        if store.writing() {
            return;
        }
        let Some(unsettled) = self.unsettled.take() else {
            return;
        };
        let failed = store.take_failed();
        let written = if failed.is_empty() {
            Ok(())
        } else {
            Err(failed.join(", "))
        };
        match (unsettled, written) {
            (Unsettled::Unasked, written) => self.tell_unwritten_once(written),
            (Unsettled::Quick(pressed), Ok(())) => {
                let prompt = self.prompt(translation::QUICK_SAVED);
                self.yes_no = Some(YesNo::timed_notice(prompt, pressed));
                self.asking = Ask::Notice;
            }
            (Unsettled::Quick(_), Err(error)) => self.tell_unwritten(error),
            (Unsettled::Picked, written) => {
                if let Err(error) = written {
                    self.tell_unwritten(error);
                }
                self.read_page_again();
            }
        }
    }

    fn settle_unasked_writes(&mut self, store: &mut impl saves::slot::Store) {
        self.unsettled.get_or_insert(Unsettled::Unasked);
        self.settle_writes(store);
    }

    const fn read_page_again(&mut self) {
        if let Some((file, page)) = &mut self.file {
            file.newest = None;
            file.stale = true;
            *page = Some(file.page);
        }
    }

    fn auto_io(
        &mut self,
        store: &mut impl saves::slot::Store,
        asked: bool,
        picked: Option<Box<saves::Save>>,
    ) {
        if self.choice().is_none() && picked.is_none() {
            return;
        }
        // The display holds the last drawn frame. As on the PC, the thumbnail shows the options faded in whole.
        if !asked {
            let shown = self.choice_screen.faded_in(self.frame.saturating_sub(1));
            let asks = shown || picked.is_some();
            self.wants_thumbnail |= asks;
            self.quick = Some(Quick::Auto {
                asked: asks,
                picked,
            });
            return;
        }
        if self.wants_thumbnail || store.thumbnail_due() {
            self.quick = Some(Quick::Auto { asked, picked });
            return;
        }
        self.auto_save(store, picked.as_deref());
    }

    fn save_picked(&mut self, store: &mut impl saves::slot::Store, slot: saves::slot::Slot) {
        let comment = self.comment.take().unwrap_or_default();
        let saved = self
            .save_slot(store, slot, comment)
            .map_err(|error| format!("save {}: {error}", slot.file_name()))
            .and_then(|()| {
                self.store_system(store)
                    .map_err(|error| format!("system file: {error}"))
            });
        if let Err(error) = saved {
            self.tell_unwritten(error);
            self.read_page_again();
            return;
        }
        self.unsettled = Some(Unsettled::Picked);
        self.settle_writes(store);
    }

    fn ask_comment(&mut self, store: &impl saves::slot::Store, slot: saves::slot::Slot) {
        let start =
            saves::slot::load(store, slot).map_or_else(|_| String::new(), |(head, _)| head.comment);
        let prompt = self.prompt(translation::COMMENT);
        self.yes_no = Some(YesNo::comment(prompt, start, COMMENT_LIMIT));
        self.asking = Ask::Comment(slot);
    }

    fn auto_save(&mut self, store: &mut impl saves::slot::Store, picked: Option<&saves::Save>) {
        let saved = saves::slot::newest(store, saves::slot::Kind::Auto).and_then(|newest| {
            let number = newest.map_or(1, |slot| slot.number % file_screen::PER_PAGE + 1);
            let slot = saves::slot::Slot {
                kind: saves::slot::Kind::Auto,
                number,
            };
            match picked {
                Some(save) => self.store_save(store, slot, String::new(), save)?,
                None => self.save_slot(store, slot, String::new())?,
            }
            self.store_system(store)
        });
        match saved {
            Ok(()) => self.settle_unasked_writes(store),
            Err(error) => self.tell_unwritten_once(Err(format!("auto save: {error}"))),
        }
    }

    /// The PC says nothing on a failed write. A full memory card is common on the Vita, so this does.
    fn tell_unwritten(&mut self, error: String) {
        self.store_failed(error);
        if self.yes_no.is_some() {
            return;
        }
        self.yes_no = Some(YesNo::notice(UNWRITTEN.to_owned()));
        self.asking = Ask::Notice;
    }

    fn tell_unwritten_once(&mut self, written: Result<(), String>) {
        let Err(error) = written else {
            self.told_unwritten = None;
            return;
        };
        if self.told_unwritten.is_some() || self.yes_no.is_some() {
            self.store_failed(error);
            return;
        }
        self.told_unwritten = Some(self.frame);
        self.tell_unwritten(error);
    }

    fn tell_unread(&mut self, notice: &str, error: &str) {
        self.store_failed(format!("save not loaded: {error}"));
        self.yes_no = Some(YesNo::notice(notice.to_owned()));
        self.asking = Ask::Notice;
    }

    fn ask_quick_load(&mut self, store: &mut impl saves::slot::Store) {
        let ready = store.ready(&[])
            && saves::slot::newest(store, saves::slot::Kind::Quick)
                .map_or(true, |newest| store.ready(newest.as_slice()));
        if !ready {
            self.quick = Some(Quick::Ask);
            return;
        }
        let newest = saves::slot::newest(store, saves::slot::Kind::Quick).and_then(|newest| {
            let Some(slot) = newest else {
                return Ok(None);
            };
            let state = saves::slot::page(
                store,
                slot.kind,
                slot.number..slot.number + 1,
                save::script_id(self.exec),
            )?;
            Ok(Some((slot, state)))
        });
        match newest {
            Ok(None) => {}
            Ok(Some((slot, state)))
                if matches!(state.as_slice(), [saves::slot::State::Filled { .. }]) =>
            {
                let prompt = self.prompt(translation::QUICK_LOAD);
                self.yes_no = Some(YesNo::new(prompt));
                self.asking = Ask::QuickLoad(slot);
            }
            Ok(Some((slot, states))) => {
                let error = match states.as_slice() {
                    [saves::slot::State::Unreadable(error)] => error.clone(),
                    _ => format!("{}: not of this version", slot.file_name()),
                };
                self.tell_unread(UNREAD_QUICK, &error);
            }
            Err(error) => self.tell_unread(UNREAD_QUICK, &error),
        }
    }

    fn quick_load(
        &mut self,
        store: &impl saves::slot::Store,
        slot: saves::slot::Slot,
        pictures: &mut impl Pictures,
    ) {
        if let Err(error) = self.load_slot(store, slot, pictures) {
            self.tell_unread(UNREAD_QUICK, &error);
        }
    }

    fn load_picked(
        &mut self,
        store: &impl saves::slot::Store,
        slot: saves::slot::Slot,
        time: Micros,
        pictures: &mut impl Pictures,
    ) {
        let Some((mut file, _)) = self.file.take() else {
            return;
        };
        self.file_page = file.page;
        match self.load_slot(store, slot, pictures) {
            Ok(()) => file.free(pictures),
            Err(error) => {
                file.picked = None;
                file.leave(time);
                let page = file.page;
                self.file = Some((file, Some(page)));
                self.tell_unread(UNREAD_SAVE, &error);
            }
        }
    }

    fn open_file(&mut self, mode: file_screen::Mode, time: Micros) {
        let page = if self.file_page < FileScreen::pages(mode) {
            self.file_page
        } else {
            0
        };
        let prepared = match self.prepared.take() {
            Some(Prepared::File(mut screen)) if screen.mode == mode => {
                screen.open_at(time);
                Some(screen)
            }
            _ => None,
        };
        let mut screen = prepared.unwrap_or_else(|| FileScreen::new(mode, time));
        screen.can_save = !self.in_first_prologue();
        self.file = Some((screen, Some(page)));
        self.dialog_sweep = Some(Sweep::Due {
            mask: Some(file_screen::OPEN_MASK),
            ms: file_screen::MASK_MS,
            at: None,
        });
    }

    fn read_dialog_ahead(&mut self, time: Micros, pictures: &mut impl Pictures) {
        let Some(&(path, edit)) = dialog::AHEAD.get(self.run.dialogs_ahead) else {
            return;
        };
        let at_title = self.title.as_ref().is_some_and(|title| title.ready(time));
        if !at_title && !self.at_page_wait() {
            return;
        }
        let edit =
            if path == extra_screen::SVG && !self.switched_on(config_screen::Switch::AdultScenes) {
                dialog::Edit::NoSceneTab
            } else {
                edit
            };
        if pictures.dialog_ahead(path, edit) {
            self.run.dialogs_ahead += 1;
        }
    }

    fn prepare(&mut self, time: Micros, pictures: &mut impl Pictures) {
        self.read_dialog_ahead(time, pictures);
        if self.at_page_wait() {
            self.choice_screen.ask(pictures);
        }
        if self.menu_ahead.is_none() && (self.at_page_wait() || self.at_film()) {
            self.menu_ahead = Some(menu::Ahead::default());
        }
        if let Some(ahead) = &mut self.menu_ahead {
            ahead.ask(self.frame, pictures, &mut self.run.missing);
        }
        let command = self.menu.as_ref().and_then(Menu::leads_to);
        let mode = match command {
            Some(menu::Command::Save) => file_screen::Mode::Save,
            Some(menu::Command::Load) => file_screen::Mode::Load,
            Some(menu::Command::Config) => {
                let prepared = self.prepared.get_or_insert_with(|| {
                    Prepared::Config(config_screen::ConfigScreen::new(config_screen::Page::Game))
                });
                if let Prepared::Config(screen) = prepared {
                    let _ = screen.load(pictures);
                }
                return;
            }
            Some(menu::Command::Backlog) => {
                let prepared = self.prepared.get_or_insert(Prepared::Backlog(None));
                if let Prepared::Backlog(dialog) = prepared {
                    backlog_screen::BacklogScreen::prepare(dialog, pictures);
                }
                return;
            }
            _ => return,
        };
        if self.replaying.is_some() {
            return;
        }
        let prepared = self
            .prepared
            .get_or_insert_with(|| Prepared::File(FileScreen::new(mode, time)));
        if let Prepared::File(screen) = prepared {
            screen.prepare(time, pictures);
        }
    }

    fn show_page(
        &mut self,
        store: &impl saves::slot::Store,
        page: u32,
        time: Micros,
        pictures: &mut impl Pictures,
    ) {
        let adult_scenes = self.switched_on(config_screen::Switch::AdultScenes);
        let Some((file, _)) = &mut self.file else {
            return;
        };
        let (kind, slots) = FileScreen::page_slots(page);
        // Finding the newest opens every file of the kind, so it runs once a kind, not at each page turn.
        let known = file.newest.filter(|slot| slot.kind == kind);
        let read = saves::slot::page(store, kind, slots.clone(), save::script_id(self.exec))
            .and_then(|states| {
                let newest =
                    known.map_or_else(|| saves::slot::newest(store, kind), |slot| Ok(Some(slot)));
                Ok((states, newest?))
            });
        let mut errors = Vec::new();
        let (states, newest) = read.unwrap_or_else(|error| {
            errors.push(format!("saves not listed: {error}"));
            (slots.map(|_| saves::slot::State::Empty).collect(), None)
        });
        errors.extend(states.iter().filter_map(|state| match state {
            saves::slot::State::Unreadable(error) => Some(format!("save not read: {error}")),
            _ => None,
        }));
        let covered = states
            .iter()
            .map(|state| match state {
                saves::slot::State::Filled { head, .. } => {
                    !adult_scenes && self.editions.adult_label(self.exec, head.label)
                }
                _ => false,
            })
            .collect();
        file.newest = newest;
        file.covered = covered;
        file.show(time, page, states, pictures);
        for error in errors {
            self.store_failed(error);
        }
    }

    fn store_due_system(&mut self, store: &mut impl saves::slot::Store) {
        if self.run.seen_due && self.rest == Some(Wait::Key) && !self.skip.on {
            self.run.system_due = true;
        }
        if let Some(changed) = self.run.config_changed
            && (self.config.is_none() || frame_time(self.frame) >= changed + CONFIG_WRITE_AFTER)
        {
            self.run.system_due = true;
        }
        if std::mem::take(&mut self.run.system_due) {
            match self.store_system(store) {
                Ok(()) => self.settle_unasked_writes(store),
                Err(error) => self.tell_unwritten_once(Err(format!("system file: {error}"))),
            }
        }
    }

    pub fn file_io(&mut self, store: &mut impl saves::slot::Store, pictures: &mut impl Pictures) {
        self.settle_writes(store);
        self.store_due_system(store);
        if self.quick_saved.is_none() && store.ready(&[]) {
            // A folder that does not list keeps the button alive, so that its press tells the player.
            let newest = saves::slot::newest(store, saves::slot::Kind::Quick);
            self.quick_saved = Some(!matches!(newest, Ok(None)));
        }
        // A save waits for the thumbnail still being made rather than store an older one.
        let thumbnail_due = store.thumbnail_due();
        match self.quick.take() {
            save @ Some(Quick::Save(_)) if thumbnail_due => self.quick = save,
            Some(Quick::Save(pressed)) => self.quick_save(store, pressed),
            Some(Quick::Ask) => self.ask_quick_load(store),
            Some(Quick::Load(slot, at))
                if frame_time(self.frame) >= at + file_screen::LOAD_BLACK
                    && store.ready(&[slot]) =>
            {
                self.quick_load(store, slot, pictures);
                return;
            }
            black @ Some(Quick::Load(..)) => self.quick = black,
            Some(Quick::Auto { asked, picked }) => self.auto_io(store, asked, picked),
            None => {}
        }
        let time = frame_time(self.frame);
        let ask_comment = self.comment.is_none() && self.config("InputComment") == "TRUE";
        let Some((file, _)) = &mut self.file else {
            return;
        };
        match file.picked {
            Some((file_screen::Command::Save(slot), _)) if !store.ready(&[slot]) => {}
            // The PC starts the comment box's tween on the frame the slots get the focus back.
            Some((file_screen::Command::Save(slot), picked)) if ask_comment => {
                file.picked = None;
                file.leave(picked);
                self.ask_comment(store, slot);
            }
            Some((file_screen::Command::Save(_), _)) if thumbnail_due => {}
            Some((file_screen::Command::Save(slot), _)) => {
                file.picked = None;
                self.save_picked(store, slot);
            }
            Some((file_screen::Command::AskOverwrite(slot), _)) => {
                file.picked = None;
                file.leave(time);
                let prompt = self
                    .prompt(translation::OVERWRITE)
                    .replace(translation::SLOT_NUMBER, &slot.number.to_string());
                self.yes_no = Some(YesNo::new(prompt));
                self.asking = Ask::Overwrite(slot);
            }
            Some((file_screen::Command::TellUnreadable(slot), _)) => {
                file.picked = None;
                file.leave(time);
                self.tell_unread(UNREAD_SAVE, &slot.file_name());
            }
            _ => {}
        }
        let Some((_, page)) = &mut self.file else {
            return;
        };
        if let Some(page) = page.take_if(|page| {
            let (kind, numbers) = FileScreen::page_slots(*page);
            let slots: Vec<_> = numbers
                .map(|number| saves::slot::Slot { kind, number })
                .collect();
            store.ready(&slots)
        }) {
            self.show_page(store, page, time, pictures);
        }
        let Some((file, _)) = &mut self.file else {
            return;
        };
        if !file.done(time) {
            return;
        }
        let picked = file.picked.map(|(command, _)| command);
        if let Some(file_screen::Command::Load(slot)) = picked {
            if !store.ready(&[slot]) {
                return;
            }
            self.load_picked(store, slot, time, pictures);
            return;
        }
        file.free(pictures);
        self.file_page = file.page;
        self.file = None;
        if picked == Some(file_screen::Command::Back) {
            self.dialog_sweep = Some(Sweep::Due {
                mask: Some(file_screen::CLOSE_MASK),
                ms: file_screen::MASK_MS,
                at: None,
            });
        }
        if let Some(title) = &mut self.title {
            title.focus_on(time, title::Button::Load);
        }
    }

    fn draw_title(&mut self, time: Micros, pictures: &mut impl Pictures) {
        if let Some(title) = &mut self.title {
            let shown = title.draw(self.frame, time, pictures, &mut self.run.missing);
            self.scene.layers.extend_from_slice(shown);
        }
        if let Some(screen) = &mut self.route_screen {
            let shown = screen.draw(self.frame, time, pictures, &mut self.run.missing);
            self.scene.layers.extend_from_slice(shown);
        }
        if let Some(screen) = &mut self.story_screen {
            let shown = screen.draw(self.frame, time, pictures, &mut self.run.missing);
            self.scene.layers.extend_from_slice(shown);
        }
        let Some(screen) = &mut self.extra else {
            return;
        };
        let ended = screen.tick(time) == Some(extra_screen::Command::Unplay);
        let shown = screen.draw(self.frame, time, pictures, &mut self.run.missing);
        self.scene.layers.extend(shown);
        if ended {
            self.end_extra_movie();
        }
    }

    fn choice_stands(&self) -> bool {
        self.held.is_empty()
            && !self.passing.standing()
            && self.passing.frozen.is_none()
            && !self.jump_covers()
    }

    fn draw_dialogs(&mut self, time: Micros, sink: &mut impl Sink, pictures: &mut impl Pictures) {
        if let Some(logo) = &mut self.logo {
            if logo.opens() {
                sink.event(&Event::DialogCall {
                    name: "setFocus",
                    start: None,
                });
            }
            if let Some(start) = logo.calls_show_logo(time) {
                sink.event(&Event::DialogCall {
                    name: "showLogo",
                    start: Some(start),
                });
            }
            let shown = logo.draw(self.frame, time, pictures, &mut self.run.missing);
            self.scene.layers.extend_from_slice(shown);
        }
        self.parts.titled = self.scene.layers.len() - self.scene.staged;
        self.draw_title(time, pictures);
        self.play_extra_music(time, sink);
        if self.choice().is_some() && self.reader_hidden {
            self.choice_screen.texts.clear();
        } else if self.choice().is_some() && !self.choice_stands() {
            self.choice_screen.wait();
        } else if self.choice().is_some() {
            self.choice_screen.skip_fade_in(self.skip.held_on());
            let options = self.choice_options();
            let shown = self.choice_screen.draw(
                self.frame,
                &options,
                self.choice_focus,
                pictures,
                &mut self.run.missing,
            );
            self.scene.layers.extend_from_slice(shown);
        } else if let Some((options, picked)) = self.choice_screen.closing(self.frame) {
            let shown = self.choice_screen.draw(
                self.frame,
                &options,
                Some(picked),
                pictures,
                &mut self.run.missing,
            );
            self.scene.layers.extend_from_slice(shown);
        } else {
            self.choice_screen.close();
        }
        if !self.choice_screen.texts.is_empty() {
            let options = Content::Options(self.choice_screen.texts.clone());
            self.scene.layers.push(text_layer(options));
        }
        if let Some(menu) = &mut self.menu {
            let (shown, opens) = menu.draw(self.frame, time, pictures, &mut self.run.missing);
            self.parts.menu = (self.scene.layers.len(), shown.len());
            self.scene.layers.extend(shown);
            if opens {
                self.play(Audio::System(SystemSe::Focus), sink);
            }
        }
        if let Some((file, _)) = &mut self.file {
            let shown = file.draw(self.frame, time, pictures, &mut self.run.missing);
            self.parts.file = (self.scene.layers.len(), shown.len());
            self.scene.layers.extend(shown);
        }
        self.draw_config(time, pictures);
        self.draw_backlog(time, pictures);
        if let Some(yes_no) = &mut self.yes_no {
            let shown = yes_no.draw(self.frame, time, pictures, &mut self.run.missing);
            self.scene.layers.extend(shown);
            let prompt = Content::Labels(yes_no.labels.clone());
            self.scene.layers.push(text_layer(prompt));
        }
        if let Some((start, duration, from)) = self.black(time, pictures) {
            self.scene.layers.push(Layer {
                content: Content::fill([0, 0, 0, 255]),
                scale: [1.0; 2],
                turn: 0.0,
                offset: [0.0, 0.0],
                opacity: Tween {
                    start,
                    duration,
                    from,
                    to: 1.0 - from,
                    ease: Ease::Linear,
                },
                blend: gfx::Blend::Alpha,
                filter: None,
                standard: None,
            });
        }
    }

    #[must_use]
    pub fn load_covers(&self, time: Micros) -> bool {
        self.load_black.is_some_and(|(start, _)| time <= start)
    }

    fn black(
        &mut self,
        time: Micros,
        pictures: &mut impl Pictures,
    ) -> Option<(Micros, Micros, f32)> {
        // The fade in starts on a whole scene, so a slow card keeps the black. A frame lasts 33,333 or 33,334 us,
        // hence the one microsecond.
        let previous = time.saturating_sub(frame_time(1) + 1);
        let may_hold = self
            .load_black
            .is_some_and(|(start, until)| previous <= start && time < until);
        let exact = may_hold && self.restoring == 0 && pictures.exact_pending();
        let earliest = if self.restoring > 0 || exact { time } else { 0 };
        self.load_black = self
            .load_black
            .map(|(start, until)| (start.max(earliest), until))
            .filter(|&(start, _)| time < start + save::LOAD_FADE_IN);
        match (self.quitting, &self.quick, self.load_black) {
            (Some(start), ..) => Some((start, QUIT_FADE, 0.0)),
            (None, Some(Quick::Load(_, start)), _) => Some((*start, file_screen::LOAD_BLACK, 0.0)),
            (None, _, Some((start, _))) => Some((start, save::LOAD_FADE_IN, 1.0)),
            _ => None,
        }
    }

    fn wait_for_reader(&mut self) {
        // The PC's `_ms_out` blocks until a frame shows the segment whole, and the reader's advance comes after it.
        if self.run.mode == Mode::Play {
            self.reader_wait = ReaderWait::Advance;
            self.auto.page_wait_at = frame_time(self.frame);
            self.auto.page_wait_voice = None;
        } else {
            self.reader_wait = ReaderWait::Reveal;
            self.resume_at = Some(first_frame_at(self.reveal_end()).max(self.frame) + 1);
        }
    }

    fn settle(&mut self, stop: &Stop<Wait>) -> Result<(), String> {
        let timed = matches!(
            stop,
            Stop::Wait(Wait::Time(_) | Wait::Layers | Wait::Layer { .. })
        );
        self.wait_skip = if self.skip.on && timed {
            WaitSkip::Jump
        } else {
            WaitSkip::End
        };
        if matches!(stop, Stop::Wait(Wait::Dialog(TITLE_DIALOG)))
            && self.exec.variable(ROUTE).is_some()
        {
            self.set_variable(ROUTE, 0)?;
        }
        match *stop {
            Stop::Wait(Wait::Layer { ref parent, ref id }) => {
                let end = self
                    .stories
                    .get(&(id.clone(), parent.clone()))
                    .map(Story::end);
                self.resume_at = Some(end.map_or(self.frame + 1, |end| {
                    first_frame_at(end).max(self.frame + 1)
                }));
            }
            Stop::Wait(Wait::Transition) => {
                let end = self
                    .run
                    .changes
                    .since(self.run_changes)
                    .last()
                    .map(|change| change.end);
                self.resume_at = Some(end.map_or(self.frame + 1, first_frame_at));
            }
            Stop::Wait(Wait::Layers) => {
                let end = self.layers_end().max(self.camera.end());
                self.resume_at = Some(first_frame_at(end).max(self.frame + 1));
            }
            Stop::Wait(Wait::Effect) => {
                let end = self
                    .effect
                    .as_ref()
                    .map(|effect| effect.start + EFFECT_LENGTH);
                self.resume_at =
                    Some(end.map_or(self.frame + 1, |end| first_frame_at(end) + EFFECT_TAIL));
            }
            Stop::Wait(Wait::Movie) => {
                let film = self.back.as_ref().filter(|_| !self.film_passed());
                let end = film.and_then(Back::flat).and_then(Layer::movie_end);
                self.resume_at = Some(end.map_or(self.frame + 1, first_frame_at));
            }
            Stop::Wait(Wait::Key) => self.wait_for_reader(),
            Stop::Wait(Wait::Time(ms)) => self.resume_at = Some(timed_wait_end(self.frame, ms)),
            // The label starts now and waits out the logo, so the lookahead can run the scenario during it.
            Stop::Wait(Wait::Dialog(TITLE_DIALOG)) if self.replaying.is_some() => {
                self.restore_scene()?;
            }
            Stop::Wait(Wait::Dialog(TITLE_DIALOG)) => {
                let scenario = match title::open(self.flag("g_pro")) {
                    Some(title::Action::PlayLabel { label, f }) => {
                        self.play_label(label, f)?;
                        true
                    }
                    Some(
                        title::Action::End
                        | title::Action::Load
                        | title::Action::Config
                        | title::Action::Extra
                        | title::Action::Story,
                    )
                    | None => false,
                };
                let logo = self.back_to_title.take().is_none();
                self.logo = Some(Logo::new(
                    frame_time(self.frame),
                    scenario,
                    logo,
                    self.unlocked().edition,
                ));
                self.dialog_sweep = Some(Sweep::OPEN);
            }
            Stop::Wait(Wait::ScenarioEnd) => self.end_scenario()?,
            Stop::End if self.replaying.is_some() => self.end_scenario()?,
            Stop::End => self.end = Some(End::Script),
            // The PC auto-saves as a choice shows, its options drawn. A choice restored by a load takes no second auto
            // save.
            Stop::Wait(Wait::Unanswered)
                if self.run.mode == Mode::Play
                    && self.config("AutoSave") == "TRUE"
                    && self.replaying.is_none() =>
            {
                self.quick = Some(Quick::Auto {
                    asked: false,
                    picked: None,
                });
            }
            Stop::Wait(Wait::Dialog(_) | Wait::Unanswered | Wait::TitlePoint) | Stop::Budget => {}
        }
        Ok(())
    }

    fn end_scenario(&mut self) -> Result<(), String> {
        self.run.system_due = true;
        self.auto.on = false;
        self.skip.on = false;
        self.skip.reach = Reach::Unread;
        self.natives.result = return_to_title(&mut self.vm, self.exec)?;
        self.natives.restore(natives::State {
            track: 0,
            effect_loop: false,
            records: Vec::new(),
            unanswered: None,
            ..self.natives.state()
        });
        // The PC fades the music and the sound effect, a looping one too, over 500 ms before the title.
        self.held.push_back(Command::MusicStop { fade: 0.5 });
        self.held.push_back(Command::SeStop { ms: 500 });
        self.held.extend(clear());
        self.dialog_sweep = Some(Sweep::Due {
            mask: Some(title::CLOSE_MASK),
            ms: title::CLOSE_MS,
            at: Some(frame_time(self.frame + 1)),
        });
        self.back_to_title = Some(BackToTitle::Wiping);
        Ok(())
    }

    fn play_label(&mut self, label: &str, f: u32) -> Result<(), String> {
        self.reset_game();
        let jump = if label == title::SCENARIO {
            self.run.jump.take()
        } else {
            None
        };
        play(&mut self.vm, self.exec, jump.as_deref().unwrap_or(label), f)
    }

    fn reset_game(&mut self) {
        self.run.backlog.clear();
        self.cg_filter = None;
        self.stands_in = None;
        self.cg_blur = None;
        self.chara_filter = None;
        self.text_speed = None;
        self.camera = Camera::default();
        self.shake = None;
        self.passing = skip_pass::Passing::default();
    }

    fn skip_movie(&mut self) {
        if self.rest != Some(Wait::Movie) {
            return;
        }
        if !self.film_passed()
            && let Some(back) = self.back.as_mut().and_then(Back::flat_mut)
        {
            back.end_movie(frame_time(self.frame));
        }
        self.resume_at = Some(self.frame);
    }

    fn reveal_end(&self) -> Micros {
        if self.reveal_to == self.reveal_from {
            return self.reveal_start;
        }
        let ms = scene::text::reveal_ms(self.reveal_to - self.reveal_from, self.reveal_speed);
        let natural = self.reveal_start + ms * 1000;
        // As on the PC, a click during the window's fade shows the segment whole on the fade's last frame, and the key
        // wait still holds.
        self.reveal_cut
            .map_or(natural, |cut| cut.clamp(self.reveal_start, natural))
    }

    fn advance(&mut self) -> bool {
        if self.restoring > 0 || self.page_comes() {
            return true;
        }
        self.split_late();
        let time = frame_time(self.frame);
        if time < self.reveal_end() {
            self.reveal_cut = Some(time);
            if self.reader_wait == ReaderWait::Reveal {
                self.resume_at = Some(first_frame_at(self.reveal_end()).max(self.frame) + 1);
            }
            return true;
        }
        if self.reader_wait != ReaderWait::Advance {
            return false;
        }
        self.reader_wait = ReaderWait::None;
        self.mark_read();
        true
    }

    fn label(&self) -> Option<&format::exec::Label> {
        self.label_at(self.story_ip(self.vm.call_ips()))
    }

    /// `ips` are innermost first. A page waits inside a function the story calls, whose name must not stand for the
    /// story's label.
    fn story_ip(&self, ips: impl Iterator<Item = u32>) -> u32 {
        let mut innermost = None;
        for ip in ips {
            innermost.get_or_insert(ip);
            let named = self.label_at(ip);
            if named.is_some_and(|label| self.exec.function(&label.name).is_none()) {
                return ip;
            }
        }
        innermost.unwrap_or(0)
    }

    /// Skips the compiler's own labels (`$L...`), which stand inside a story label.
    fn label_at(&self, ip: u32) -> Option<&format::exec::Label> {
        self.exec
            .labels
            .iter()
            .filter(|label| label.offset <= ip && !label.name.starts_with('$'))
            .max_by_key(|label| label.offset)
    }

    fn last_whole_message(&self) -> Option<u32> {
        let whole = self
            .page_ends
            .iter()
            .rposition(|&end| end <= self.reveal_to)?;
        self.page.get(whole).copied()
    }

    fn mark_read(&mut self) {
        let Some(message) = self.last_whole_message() else {
            return;
        };
        let Some(label) = self.label() else {
            return;
        };
        let label = self.mark_name(&label.name, self.editions.edition(message));
        let marks = &mut self.run.system.read;
        match marks.iter_mut().find(|(name, _)| *name == label) {
            Some((_, mark)) => *mark = (*mark).max(message),
            None => marks.push((label, message)),
        }
    }

    /// In a label that holds a cut, the plain name marks the 18+ pages alone. The others have their own marks, as page
    /// indices do not follow the order shown.
    fn mark_name(&self, label: &str, edition: Edition) -> String {
        match edition {
            Edition::AllAges => format!("{label}{ALL_AGES_MARK}"),
            Edition::Shared if self.editions.splits(label) => format!("{label}{SHARED_MARK}"),
            Edition::Shared | Edition::Adult => label.to_owned(),
        }
    }

    #[must_use]
    pub fn read_mark(&self) -> Option<u32> {
        let shown = self.page.last();
        let edition = shown.map_or(Edition::Shared, |&message| self.editions.edition(message));
        self.mark_of(self.label(), edition)
    }

    /// The plain mark counts for a shared page too, as older system files have no other.
    fn mark_of(&self, label: Option<&format::exec::Label>, edition: Edition) -> Option<u32> {
        let label = label?;
        let own = self.mark_named(&self.mark_name(&label.name, edition));
        if edition == Edition::Shared {
            own.max(self.mark_named(&label.name))
        } else {
            own
        }
    }

    fn mark_named(&self, name: &str) -> Option<u32> {
        self.run
            .system
            .read
            .iter()
            .find(|(label, _)| label == name)
            .map(|&(_, mark)| mark)
    }

    fn message_read(&self, label: Option<&format::exec::Label>, message: u32) -> bool {
        self.mark_of(label, self.editions.edition(message))
            .is_some_and(|mark| message <= mark)
    }

    /// `None` in a label that holds a cut when only the shared pages or only this version's own pages were read.
    fn label_state(&self, name: &str) -> Option<Segment> {
        let marked = |edition| self.mark_named(&self.mark_name(name, edition)).is_some();
        let own = if self.flag(ALL_AGES) {
            Edition::AllAges
        } else {
            Edition::Adult
        };
        match (marked(Edition::Shared), marked(own)) {
            (true, true) => Some(Segment::Read),
            (false, false) => Some(Segment::Unread),
            _ if self.editions.splits(name) => None,
            _ => Some(Segment::Read),
        }
    }

    #[must_use]
    pub fn reveal(&self) -> scene::text::Reveal {
        self.reveal_at(frame_time(self.frame.saturating_sub(1)))
    }

    /// A `<msgframe visibility=false>` holds a page back until the window has hidden, and until then
    /// [`Engine::reveal`] is the page before's.
    #[must_use]
    pub fn page_shows_whole(&self) -> bool {
        self.stopped.is_none() && self.reveal().progress >= 1.0
    }

    #[must_use]
    pub fn reveal_at(&self, time: Micros) -> scene::text::Reveal {
        if let Some(frozen) = self.drawn_frozen() {
            return frozen.reveal;
        }
        if self.window.hidden && self.text_alpha() <= 0.0 {
            return scene::text::Reveal {
                from: 0,
                to: 0,
                progress: 1.0,
            };
        }
        if time < self.reveal_start {
            return scene::text::Reveal {
                from: self.reveal_from,
                to: self.reveal_to,
                progress: 0.0,
            };
        }
        let span = self.reveal_end() - self.reveal_start;
        let elapsed = (time - self.reveal_start).min(span);
        #[allow(
            clippy::cast_precision_loss,
            reason = "a reveal lasts far less than 2^24 us"
        )]
        let progress = if span == 0 {
            1.0
        } else {
            elapsed as f32 / span as f32
        };
        scene::text::Reveal {
            from: self.reveal_from,
            to: self.reveal_to,
            progress,
        }
    }

    fn add_records(&mut self, index: u32) {
        let units = self.exec.message_utf16(index).unwrap_or_default();
        for item in scene::text::items(&units).0 {
            match item {
                scene::text::Item::Char(_)
                | scene::text::Item::Reading(_)
                | scene::text::Item::Picture(_) => {
                    self.page_records += 1;
                }
                scene::text::Item::Pause => self.page_pauses.push(self.page_records),
                scene::text::Item::Newline
                | scene::text::Item::Italic(_)
                | scene::text::Item::Ruby
                | scene::text::Item::Code => {}
            }
        }
        self.page_ends.push(self.page_records);
    }

    fn clear_page(&mut self) {
        self.run.backlog.file(
            &self.page,
            self.page_records,
            self.speaker.as_deref(),
            self.align.flags(),
        );
        let page = self.empty_page();
        if !page.is_empty() {
            let boxes = self.text_boxes();
            self.pages.push((page, self.align, boxes));
        }
    }

    fn empty_page(&mut self) -> Vec<u32> {
        if let Some(&message) = self.page.last() {
            self.page_before = self.label().map(|label| (label.offset, message));
        }
        self.speaker = None;
        self.voice_slot = None;
        self.page_records = 0;
        self.page_pauses.clear();
        self.page_ends.clear();
        self.reveal_from = 0;
        self.reveal_to = 0;
        self.segment_to = 0;
        self.screens = screens::Screens::default();
        self.reveal_pauses = 0;
        self.reveal_cut = None;
        std::mem::take(&mut self.page)
    }

    fn name_command(&mut self, command: &Command, sink: &mut impl Sink) {
        match command {
            Command::Speaker { name } => self.speaker = Some(name.clone()),
            Command::Label { name } => self.enter_label(name, sink),
            _ => {}
        }
    }

    fn enter_label(&mut self, name: &str, sink: &mut impl Sink) {
        if self.restoring > 0 {
            return;
        }
        if let Some(segment) = self.label_state(name) {
            self.auto_gate(segment, sink);
        }
    }

    fn auto_gate(&mut self, segment: Segment, sink: &mut impl Sink) {
        if config::get(&self.run.system, "SkipMode") != "auto" {
            return;
        }
        if segment == Segment::Read
            && self.skip.auto_out == Segment::Unread
            && !self.skip.on
            && self.yes_no.is_none()
            && !self.in_first_prologue()
        {
            self.play(Audio::System(SystemSe::Ok), sink);
            let prompt = self.prompt(translation::NEXT_CHOICE);
            self.yes_no = Some(YesNo::new(prompt));
            self.asking = Ask::NextChoice;
        }
        self.skip.auto_out = segment;
    }

    #[must_use]
    pub fn text_colour(&self) -> [f32; 3] {
        if let Some(frozen) = self.drawn_frozen() {
            return frozen.colour;
        }
        if self.shown_as == Segment::Read && config::flag(&self.run.system, "EnableReadColor") {
            config::READ_COLOUR
        } else {
            message_window::text_colour(self.window.color.as_deref())
        }
    }

    #[must_use]
    pub fn open_face(&self) -> bool {
        config::flag(&self.run.system, "OpenFace")
    }

    /// With Config's `autovoice` off, the PC's auto leaves a voiced page's window down.
    fn voice_only(&self) -> bool {
        self.auto.on
            && !config::flag(&self.run.system, "IsAutoMSG")
            && self.voice_slot.as_ref().is_some_and(|name| {
                !config::muted(
                    &self.run.system,
                    config::character(&self.run.characters, name),
                )
            })
    }

    fn switch_auto(&mut self, on: bool) {
        self.auto.on = on;
        if !self.window.hidden && !self.reader_hidden {
            self.message_window
                .show(!self.voice_only(), frame_time(self.frame), self.skip.on);
        }
    }

    fn next_segment(&mut self, time: Micros, sink: &mut impl Sink) {
        let from = self.reveal_to;
        let next = self.page_pauses[self.reveal_pauses.min(self.page_pauses.len())..]
            .iter()
            .position(|&pause| pause >= from)
            .map(|at| self.reveal_pauses + at);
        let to = next.map_or(self.page_records, |at| self.page_pauses[at]);
        self.reveal_pauses = next.map_or(self.page_pauses.len(), |at| at + 1);
        // The PC's `_ms_out` blocks until the window's show fade ends, and the reveal starts then.
        self.window.hidden = false;
        let shown = self
            .message_window
            .show(!self.voice_only(), time, self.skip.on);
        self.segment_to = to;
        if self.passes_unseen() {
            self.screens = screens::Screens::unsplit();
        } else {
            self.split_page();
        }
        let segment = self.segment_state();
        self.shown_as = segment;
        self.auto_gate(segment, sink);
        self.start_reveal(from, shown, sink);
    }

    const fn cut_by_screen(&self) -> bool {
        self.reveal_to < self.segment_to
    }

    fn next_screen(&mut self, sink: &mut impl Sink) {
        self.start_reveal(self.reveal_to, frame_time(self.frame), sink);
        self.wait_for_reader();
    }

    fn passes_unseen(&self) -> bool {
        self.skip.on
            && self.skips_high()
            && self.run.mode == Mode::Play
            && self.restoring == 0
            && !self.in_a_screen()
            && self.choice().is_none()
            && self.may_pass_segment()
    }

    fn split_late(&mut self) {
        if std::mem::take(&mut self.screens.unsplit) {
            self.split_page();
            self.reveal_to = self.screens.end_in(&(self.reveal_from..self.segment_to));
        }
    }

    fn split_page(&mut self) {
        let Some(fonts) = &mut self.run.fonts else {
            return;
        };
        let made_for = (
            self.page.len(),
            message_window::column(&self.window),
            scene::story::Style::new(Some(self.font_size)),
        );
        if self.screens.is_for(made_for) {
            return;
        }
        let (_, column, style) = made_for;
        self.screens = screens::Screens::split(fonts, self.exec, &self.page, column, style);
    }

    #[must_use]
    pub fn shown(&self) -> scene::page::Shown {
        if let Some(frozen) = self.drawn_frozen() {
            return frozen.page.clone();
        }
        message_window::shown(
            &self.page,
            &self.window,
            self.font_size,
            self.align,
            self.speaker.as_deref(),
        )
    }

    #[must_use]
    pub fn screen(&self) -> Option<std::ops::Range<usize>> {
        if let Some(frozen) = self.drawn_frozen() {
            return frozen.screen.clone();
        }
        self.screens.at(self.reveal_to)
    }

    fn start_reveal(&mut self, from: usize, shown: Micros, sink: &mut impl Sink) {
        // A page costs the skip one step, as on the PC, however many screens it takes here.
        let skipped = self.skip.on && self.may_pass_segment();
        self.reveal_from = from;
        self.reveal_to = self.screens.end_in(&(from..self.segment_to));
        self.reveal_start = shown;
        let held = self.held_input.take();
        if held == Some(Input::Hide) {
            self.reader_hidden = true;
            self.message_window.hide_for_player(frame_time(self.frame));
            self.play(Audio::System(SystemSe::Check), sink);
        }
        let clicked = held.is_some_and(|input| input != Input::Hide);
        self.reveal_cut = (skipped || clicked).then_some(shown);
        let configured =
            usize::try_from(config::int(&self.run.system, "MessageSpeed")).unwrap_or(0);
        let configured = scene::text::MESSAGE_SPEEDS[configured.clamp(1, 9)];
        self.reveal_speed = self.text_speed.unwrap_or(configured);
    }

    fn show_restored(&mut self, time: Micros) {
        // As on the PC, a window hidden at the save stays hidden. No choice of the game shows with its window.
        let shown = if self.window.hidden || self.choice().is_some() {
            time
        } else {
            let shown = self.message_window.show(true, time, false);
            self.traced_fade = (self.message_window.fade_start(), true);
            shown
        };
        self.reveal_start = shown;
        self.reveal_cut = Some(shown);
        self.split_page();
        if self.run.mode == Mode::Compare && self.rest == Some(Wait::Key) {
            self.reader_wait = ReaderWait::Reveal;
            self.resume_at = Some(first_frame_at(shown) + 1);
        }
    }

    fn prompt(&mut self, key: u64) -> String {
        if let Some(english) = translation::english(&self.run.translation, key) {
            return english.to_owned();
        }
        self.run.missing.push((
            self.frame,
            format!("{}: no prompt row {key:#018x}", translation::PATH),
        ));
        String::new()
    }

    #[must_use]
    pub fn name(&self) -> Option<&str> {
        if let Some(frozen) = self.drawn_frozen() {
            return frozen.name.as_deref();
        }
        let framed = self.text_boxes().name.is_some();
        self.speaker.as_deref().filter(|_| framed)
    }

    #[must_use]
    pub fn text_boxes(&self) -> scene::text::Boxes {
        if let Some(frozen) = self.drawn_frozen() {
            return frozen.boxes;
        }
        self.message_window.boxes(&self.window)
    }

    #[must_use]
    pub fn text_alpha(&self) -> f32 {
        let (prev, prevprev) = passes_before(frame_time(self.frame.saturating_sub(1)));
        self.text_alpha_at(prev, prevprev)
    }

    /// While a screen wipes in or out, the story still shows in part, so its text does too.
    #[must_use]
    pub fn text_alpha_at(&self, prev: Micros, prevprev: Micros) -> f32 {
        if self.story_covered() && !matches!(self.dialog_sweep, Some(Sweep::Running { .. })) {
            return 0.0;
        }
        if let Some(frozen) = self.drawn_frozen() {
            return frozen.alpha;
        }
        self.message_window.text_alpha(prev, prevprev)
    }

    fn look_ahead(
        &self,
        pictures: &mut impl Pictures,
    ) -> (Vec<scene::page::Shown>, Vec<(TextureId, gfx::Filter)>) {
        let (runs, title) = self.ahead_commands();
        let commands = self.shown_ahead(&runs);
        let mut dresses = self.held_dresses();
        let (mut shown, mut blur) = self.held_cg();
        let mut requested = 0;
        pictures.look_ahead(true);
        if title {
            let _ = [title::CLOSE_MASK, title::OPEN_MASK].map(|mask| pictures.mask(mask).ok());
        }
        for (at, command) in commands.iter().enumerate() {
            if requested == LOOKAHEAD_PICTURES {
                break;
            }
            requested += 1;
            let _ = match command {
                Command::Cg { src, mask, .. } => {
                    if let Some(mask) = mask {
                        let _ = pictures.mask(mask);
                    }
                    shown = Some(src.clone());
                    back_source(&cg_name(src, blur), 0, pictures).map(|_| None)
                }
                Command::Movie { src } => {
                    shown = None;
                    if self.passes_film_ahead(&commands, at) {
                        requested -= 1;
                        continue;
                    }
                    pictures.picture(src)
                }
                Command::Filter {
                    character: false,
                    text,
                } => {
                    let was = blur;
                    blur = cg_blur(text, blur);
                    let Some(src) = shown.as_deref().filter(|_| blur != was) else {
                        requested -= 1;
                        continue;
                    };
                    back_source(&cg_name(src, blur), 0, pictures).map(|_| None)
                }
                Command::Layer { src: Some(src), .. } => {
                    layer_source(src, None, 0, pictures).map(|_| None)
                }
                Command::Char {
                    name,
                    dress,
                    expression,
                    ..
                } => {
                    if let Some(dress) = dress {
                        dresses.insert(name, dress);
                    }
                    match dresses.get(name.as_str()) {
                        Some(dress) => pictures.chara(name, dress, expression),
                        None => continue,
                    }
                }
                Command::MessageFrame { src: Some(src), .. } => {
                    let _ = pictures.screen(&message_window::svg_path(src));
                    continue;
                }
                Command::Effect { .. }
                | Command::Layer { src: None, .. }
                | Command::LayerClear { .. }
                | Command::CharClear { .. }
                | Command::SlotLeave { .. }
                | Command::Message(_)
                | Command::MessageClear
                | Command::MessageOut
                | Command::MessageAlign { .. }
                | Command::TextSpeed { .. }
                | Command::FontSize { .. }
                | Command::Filter { .. }
                | Command::SeStop { .. }
                | Command::MessageFrame { .. }
                | Command::MessageColor { .. }
                | Command::Shake { .. }
                | Command::ShakeStop
                | Command::Camera { .. }
                | Command::Se { .. }
                | Command::Sound { .. }
                | Command::MusicStop { .. }
                | Command::Voice { .. }
                | Command::Scene { .. }
                | Command::ImageBlock(_)
                | Command::Speaker { .. }
                | Command::Label { .. } => {
                    requested -= 1;
                    continue;
                }
            };
        }
        let bakes = self.filters_ahead(&commands, pictures);
        pictures.look_ahead(false);
        (self.pages_ahead(&runs), bakes)
    }

    fn pages_ahead(&self, runs: &[Vec<Command>]) -> Vec<scene::page::Shown> {
        let mut standing = PageAhead {
            messages: self.page.clone(),
            window: self.window.clone(),
            align: self.align,
            font_size: self.font_size,
            speaker: self.speaker.clone(),
        };
        let mut pages = Vec::new();
        for command in &self.held {
            standing.take(command, &mut pages);
        }
        standing.show(&mut pages);
        for run in runs {
            let mut standing = standing.clone();
            for command in run {
                standing.take(command, &mut pages);
            }
            standing.show(&mut pages);
        }
        pages
    }

    fn filters_ahead(
        &self,
        commands: &[Command],
        pictures: &mut impl Pictures,
    ) -> Vec<(TextureId, gfx::Filter)> {
        let tiles = |layer: &Layer| match &layer.content {
            Content::Picture(tiles) => tiles.iter().map(|tile| tile.texture).collect(),
            _ => Vec::new(),
        };
        let mut dresses = self.held_dresses();
        let mut chara_filter = self.chara_filter;
        let mut bakes = Vec::new();
        for command in commands {
            match command {
                Command::Filter { character, text } => {
                    let scene::filter::Setting::Set(filter) = scene::filter::parse(text) else {
                        if *character {
                            chara_filter = None;
                        }
                        continue;
                    };
                    let shown: Vec<TextureId> = if *character {
                        chara_filter = Some(filter);
                        self.charas
                            .iter()
                            .flat_map(|chara| tiles(&chara.shown))
                            .collect()
                    } else {
                        self.back
                            .iter()
                            .flat_map(Back::pictures)
                            .flat_map(tiles)
                            .collect()
                    };
                    bakes.extend(shown.into_iter().map(|texture| (texture, filter)));
                }
                Command::Char {
                    name,
                    dress,
                    expression,
                    ..
                } => {
                    if let Some(dress) = dress {
                        dresses.insert(name, dress);
                    }
                    let (Some(filter), Some(dress)) = (chara_filter, dresses.get(name.as_str()))
                    else {
                        continue;
                    };
                    if let Ok(Some(layer)) = pictures.chara(name, dress, expression) {
                        bakes.extend(tiles(&layer).into_iter().map(|texture| (texture, filter)));
                    }
                }
                _ => {}
            }
        }
        bakes
    }

    fn look_ahead_now(&mut self, pictures: &mut impl Pictures) {
        let bakes;
        (self.ahead, bakes) = self.look_ahead(pictures);
        for bake in bakes {
            self.bakes.offer(bake);
        }
    }

    pub fn copies_baked(&mut self, layers: &[Layer]) -> bool {
        if !self.bakes.waits {
            return true;
        }
        let mut baked = true;
        for layer in layers {
            if let Content::Crossfade(crossfade) = &layer.content {
                baked &= self.copies_baked(&crossfade.old);
                baked &= self.copies_baked(&crossfade.new);
            }
            let Some(filter) = layer.filter else {
                continue;
            };
            for tile in layer.tiles() {
                baked &= self.bakes.handed_out((tile.texture, filter));
            }
        }
        baked
    }

    fn baked_through(&mut self, mut layers: Vec<Layer>, filter: Option<gfx::Filter>) -> bool {
        if filter.is_none() {
            return true;
        }
        for layer in &mut layers {
            layer.filter = filter;
        }
        self.copies_baked(&layers)
    }

    fn stage_baked(&mut self, time: Micros) -> bool {
        let layers = self.stage_layers(time);
        self.copies_baked(&layers)
    }

    pub fn bake_ahead(&mut self) -> Option<(TextureId, gfx::Filter)> {
        self.bakes.awaited = self.bakes.awaited.saturating_sub(1);
        self.bakes.queue.pop_front()
    }

    pub fn forget_bakes(&mut self, textures: &[TextureId]) {
        if !textures.is_empty() {
            self.bakes.forget(textures);
        }
    }

    pub const fn page_awaits_bakes(&self) -> bool {
        self.bakes.awaited > 0
    }

    fn ahead_commands(&self) -> (Vec<Vec<Command>>, bool) {
        let mut commands = Vec::new();
        let first = self.choice().map_or_else(
            || self.run_ahead(Vec::new(), &mut commands),
            |open| Ahead::Choice(open.to_vec()),
        );
        let mut runs = vec![commands];
        let mut title = matches!(first, Ahead::Title);
        if let Ahead::Choice(options) = first {
            for pick in options {
                let mut commands = Vec::new();
                title |= matches!(self.run_ahead(vec![pick], &mut commands), Ahead::Title);
                runs.push(commands);
            }
        }
        (runs, title)
    }

    fn held_dresses(&self) -> BTreeMap<&str, &str> {
        let mut dresses: BTreeMap<&str, &str> = self
            .charas
            .iter()
            // A character without a dress has no picture to load.
            .filter(|chara| !chara.dress.is_empty())
            .map(|chara| (chara.name.as_str(), chara.dress.as_str()))
            .collect();
        for command in &self.held {
            if let Command::Char {
                name,
                dress: Some(dress),
                ..
            } = command
            {
                dresses.insert(name, dress);
            }
        }
        dresses
    }

    fn held_cg(&self) -> (Option<String>, Option<f32>) {
        let mut shown = self.cg_src.clone();
        let mut blur = self.cg_blur;
        for command in &self.held {
            match command {
                Command::Cg { src, .. } => shown = Some(src.clone()),
                Command::Movie { .. } => shown = None,
                Command::Filter {
                    character: false,
                    text,
                } => blur = cg_blur(text, blur),
                _ => {}
            }
        }
        (shown, blur)
    }

    /// A texture that `list` samples but [`Self::textures`] lacks. The platform may free such a texture while it still
    /// shows.
    fn unkept(&self, list: &DrawList) -> Option<TextureId> {
        let kept: HashSet<TextureId> = self.textures().chain([self.scene.white]).collect();
        list.textures().find(|texture| !kept.contains(texture))
    }

    pub fn textures(&self) -> impl Iterator<Item = TextureId> + '_ {
        let stories = self.stories.values().flat_map(|story| {
            let old = story.change.iter().flat_map(|change| {
                let pictures = change.svg.iter().flat_map(|svg| svg.pictures.values());
                change.base.iter().chain(pictures)
            });
            let pictures = story.svg.iter().flat_map(|svg| svg.pictures.values());
            story.base.iter().chain(pictures).chain(old)
        });
        let charas = self
            .charas
            .iter()
            .flat_map(|chara| chara.leaving.iter().chain([&chara.shown]))
            .chain(self.exits.iter().map(|exit| &exit.old));
        let mut old = Vec::new();
        if let Some(overlap) = &self.scene.overlap {
            nested_textures(&overlap.old, &mut old);
            nested_textures(overlap.window.iter().flatten(), &mut old);
        }
        if let Some(frozen) = &self.passing.frozen {
            nested_textures(frozen.layers.iter().chain(&frozen.window), &mut old);
        }
        if let Some(landing) = &self.passing.landing {
            landing.textures(&mut old);
        }
        let page = self
            .message_window
            .layers
            .iter()
            .chain(self.choice_screen.plates());
        let title = self
            .title
            .iter()
            .flat_map(|title| &title.layers)
            .chain(self.yes_no.iter().flat_map(YesNo::layers))
            .chain(self.menu.iter().flat_map(Menu::layers))
            .chain(self.menu_ahead.iter().flat_map(menu::Ahead::layers))
            .chain(
                self.file
                    .iter()
                    .flat_map(|(file, _)| file.drawn().iter().chain(file.held())),
            )
            .chain(
                self.prepared
                    .iter()
                    .filter_map(|prepared| match prepared {
                        Prepared::File(file) => Some(file.held()),
                        Prepared::Config(_) | Prepared::Backlog(_) => None,
                    })
                    .flatten(),
            )
            .chain(
                self.config
                    .iter()
                    .flat_map(|screen| screen.drawn().iter().chain(screen.preview())),
            )
            .chain(self.extra.iter().flat_map(extra_screen::ExtraScreen::drawn))
            .chain(
                self.story_screen
                    .iter()
                    .flat_map(story_screen::StoryScreen::drawn),
            )
            .chain(
                self.route_screen
                    .iter()
                    .flat_map(route_screen::RouteScreen::drawn),
            )
            .chain(self.backlog_screen.iter().flat_map(|open| match open {
                backlog_screen::Open::Shown(screen) => screen.drawn(),
                backlog_screen::Open::Wanted => &[],
            }));
        let logo = self.logo.iter().flat_map(|logo| &logo.layers);
        let rules = self
            .stories
            .values()
            .filter_map(|story| story.change.as_ref()?.mask);
        let mask = self
            .scene
            .overlap
            .iter()
            .filter_map(|overlap| overlap.mask)
            .chain(rules)
            .map(|mask| mask.texture);
        let tiles = self
            .back
            .iter()
            .flat_map(Back::pictures)
            .chain(stories)
            .chain(charas)
            .chain(page)
            .chain(title)
            .chain(logo)
            .flat_map(Layer::tiles)
            .map(|tile| tile.texture);
        tiles.chain(mask).chain(old).chain(self.marks_texture())
    }

    fn run_ahead(&self, mut picks: Vec<u32>, commands: &mut Vec<Command>) -> Ahead {
        let mut vm = self.vm.clone();
        let open = self.choice().and_then(|_| picks.pop());
        let mut natives = self.natives.speculative(picks);
        if let Some(pick) = open {
            natives.unanswered.clone_from(&self.natives.unanswered);
            let answered = natives.answer(pick, &mut Silent);
            if answered.is_ok_and(|value| vm.set_result(value).is_err()) {
                return Ahead::Other;
            }
        }
        natives.standing = self.standing();
        let mut messages = 0;
        loop {
            let Ok(stop) = vm.run(&mut natives, &mut Silent, LOOKAHEAD_BUDGET) else {
                return Ahead::Other;
            };
            for command in &natives.commands {
                natives.standing.take(command);
            }
            commands.append(&mut natives.commands);
            match stop {
                Stop::Wait(
                    Wait::Transition
                    | Wait::Layers
                    | Wait::Layer { .. }
                    | Wait::Movie
                    | Wait::Effect
                    | Wait::Time(_),
                ) => {}
                Stop::Wait(Wait::Key) if messages + 1 < LOOKAHEAD_MESSAGES => messages += 1,
                Stop::Wait(Wait::Unanswered) => {
                    return natives
                        .unanswered
                        .take()
                        .map_or(Ahead::Other, Ahead::Choice);
                }
                Stop::Wait(Wait::Dialog(TITLE_DIALOG) | Wait::ScenarioEnd) => return Ahead::Title,
                Stop::Wait(Wait::Key | Wait::Dialog(_) | Wait::TitlePoint)
                | Stop::Budget
                | Stop::End => return Ahead::Other,
            }
        }
    }

    fn standing(&self) -> natives::Standing {
        let shown = self
            .charas
            .iter()
            .map(|chara| (chara.name.clone(), chara.x));
        let mut standing = natives::Standing::new(shown.collect());
        for command in &self.held {
            standing.take(command);
        }
        standing
    }

    fn layers_end(&self) -> Micros {
        let stories = self.stories.values().map(Story::end);
        let charas = self
            .charas
            .iter()
            .flat_map(|chara| [chara.shown.opacity, chara.slide])
            .map(|tween| tween.start + tween.duration);
        let exits = self.exits.iter().map(Exit::end);
        stories.chain(charas).chain(exits).max().unwrap_or(0)
    }

    /// The PC runs its animators' clock at twice the speed under skip, and at four times under `SkipSpeedHigh`.
    fn next_frame(&mut self) {
        let passed = frame_time(self.frame + 1) - frame_time(self.frame);
        self.frame += 1;
        if !self.skip.on {
            return;
        }
        let rate = if config::flag(&self.run.system, "SkipSpeedHigh") {
            4
        } else {
            2
        };
        self.hurry_animators((rate - 1) * passed);
    }

    /// The starts of the standing `<layer>` tags move with them, so a save keeps those starts on the frame clock.
    fn hurry_animators(&mut self, extra: Micros) {
        self.camera.hurry(extra);
        self.stories
            .values_mut()
            .for_each(|story| story.hurry(extra));
        for (command, start) in &mut self.standing {
            if matches!(command, Command::Layer { .. }) {
                *start = start.saturating_sub(extra);
            }
        }
    }

    fn end_finished(&mut self, time: Micros) {
        // As on the PC, a character's change shows its end on the frame it starts under skip.
        if self.skip.on {
            for chara in &mut self.charas {
                chara.shown.opacity = Tween::constant(1.0);
                chara.slide = Tween::constant(chara.slide.to);
                chara.depth = Tween::constant(chara.depth.to);
            }
            self.exits.clear();
            self.stories.values_mut().for_each(Story::end_changes);
            // The PC's skip ends a shake. A looping one stays, at rest.
            self.shake.take_if(|shake| !shake.looping);
        }
        for chara in &mut self.charas {
            if chara.faded(time) {
                chara.leaving = None;
            }
        }
        self.exits.retain(|exit| time < exit.end());
        self.stories.retain(|_, story| {
            story
                .leave
                .is_none_or(|leave| time < leave.start + leave.duration)
        });
        for story in self.stories.values_mut() {
            story
                .change
                .take_if(|change| time >= change.progress.start + change.progress.duration);
        }
        self.shake
            .take_if(|shake| !shake.looping && time.saturating_sub(shake.start) >= shake.duration);
        let tail_start = frame_time(self.frame.saturating_sub(EFFECT_TAIL));
        self.effect
            .take_if(|effect| tail_start >= effect.start + EFFECT_LENGTH);
    }

    fn next_layer_born(&self) -> u64 {
        let last = self.stories.values().map(|story| story.born).max();
        last.map_or(0, |last| last + 1)
    }

    fn stage_layers(&self, time: Micros) -> Vec<Layer> {
        let mut slots = CROSSFADE_SLOTS..;
        let ruled = |slot: u8, progress: Tween, old: Vec<Layer>, new: Vec<Layer>, rule| Layer {
            content: Content::Crossfade(Crossfade {
                slot: CaptureSlot(slot),
                progress,
                old,
                new,
                rule,
            }),
            scale: [1.0; 2],
            turn: 0.0,
            offset: [0.0; 2],
            opacity: Tween::constant(1.0),
            blend: gfx::Blend::Over,
            filter: None,
            standard: None,
        };
        let crossfade = |slot: u8, progress: Tween, old: Vec<Layer>, new: Vec<Layer>| {
            ruled(slot, progress, old, new, None)
        };
        // The PC draws story layers in the order it made them, and those without a `parent` over the characters.
        let mut by_birth: Vec<_> = self.stories.iter().collect();
        by_birth.sort_by_key(|(_, story)| story.born);
        let mut stories = Vec::new();
        let mut over = Vec::new();
        for ((_, parent), story) in by_birth {
            let stories = if parent.is_none() {
                &mut over
            } else {
                &mut stories
            };
            let shown = story.layers(time);
            if let Some(change) = &story.change
                && let Some(slot) = slots.next()
            {
                let old = story.drawn(change.base.as_ref(), change.svg.as_ref(), time);
                let rule = change
                    .mask
                    .zip(slots.next())
                    .map(|(mask, slot)| scene::Rule {
                        mask,
                        slot: CaptureSlot(slot),
                    });
                stories.push(ruled(slot, change.progress, old, shown, rule));
                continue;
            }
            let (Some(progress), Some(slot)) =
                (story.leave, story.leave.and_then(|_| slots.next()))
            else {
                stories.extend(shown);
                continue;
            };
            stories.push(crossfade(slot, progress, shown, Vec::new()));
        }
        let mut charas = Vec::new();
        for chara in &self.charas {
            let depth = chara.depth.at(time);
            let shown = chara.placed(&chara.shown, time);
            let leaving = chara.leaving.as_ref().filter(|_| !chara.faded(time));
            let (Some(old), Some(slot)) = (leaving, leaving.and_then(|_| slots.next())) else {
                charas.push((depth, shown));
                continue;
            };
            let new = Layer {
                opacity: Tween::constant(1.0),
                ..shown
            };
            charas.push((
                depth,
                crossfade(
                    slot,
                    chara.shown.opacity,
                    vec![chara.placed(old, time)],
                    vec![new],
                ),
            ));
        }
        let mut drawn = Vec::new();
        for exit in &self.exits {
            if let Some(slot) = slots.next() {
                drawn.push((
                    exit.depth,
                    crossfade(slot, exit.progress, vec![exit.old.clone()], Vec::new()),
                ));
            }
        }
        // As on the PC, the deepest first. At one depth a leaving character draws under the one that takes its slot.
        drawn.append(&mut charas);
        drawn.sort_by(|(a, _), (b, _)| b.total_cmp(a));
        let charas = drawn.into_iter().map(|(_, layer)| layer);
        let mut layers: Vec<Layer> = self
            .back
            .iter()
            .flat_map(|back| back.layers(time, self.back_filter()))
            .chain(stories)
            .chain(charas)
            .chain(over)
            .collect();
        self.camera.apply(&mut layers, time, self.shake_moved(time));
        layers
    }

    /// `prev` and `prevprev` are the two tween passes before `time`, as the PC draws the window's fade that late.
    #[must_use]
    pub fn scene_at(&self, time: Micros, prev: Micros, prevprev: Micros) -> Scene {
        let mut scene = self.scene.clone();
        scene.window = self.message_window.faded_at(prev, prevprev).collect();
        if let Some(title) = &self.title {
            let from = self.scene.staged + self.parts.titled;
            scene
                .layers
                .splice(from..from + title.layers.len(), title.layers_at(time));
        }
        if let Some(menu) = &self.menu {
            let (from, count) = self.parts.menu;
            scene
                .layers
                .splice(from..from + count, menu.layers_at(time));
        }
        if let Some((file, _)) = &self.file {
            let (from, count) = self.parts.file;
            scene
                .layers
                .splice(from..from + count, file.layers_at(time));
        }
        if !self.story_covered() && self.passing.frozen.is_none() {
            let stage = self.stage_layers(time);
            scene.staged = stage.len();
            scene.layers.splice(..self.scene.staged, stage);
        }
        scene.effect = self.effect_at(time, prevprev);
        if let Some(frozen) = self.drawn_frozen() {
            scene.window.clone_from(&frozen.window);
            scene.effect = None;
        }
        self.mark_window(&mut scene.window, time);
        scene
    }

    fn rule_mask(
        &mut self,
        name: Option<&str>,
        pictures: &mut impl Pictures,
    ) -> Poll<Option<Mask>> {
        let Some(name) = name else {
            return Poll::Ready(None);
        };
        match pictures.mask(name) {
            Ok(None) => Poll::Pending,
            Ok(Some(mask)) => Poll::Ready(Some(mask)),
            Err(MaskError::Passed) => Poll::Ready(None),
            Err(MaskError::Absent) => {
                self.run.absent_masks.push((self.frame, name.to_owned()));
                Poll::Ready(None)
            }
            Err(MaskError::Failed(error)) => {
                self.run.missing_masks.push((self.frame, error));
                Poll::Ready(None)
            }
        }
    }

    fn layer(&mut self, command: &Command, time: Micros, pictures: &mut impl Pictures) -> bool {
        let Command::Layer {
            parent,
            id,
            src,
            position,
            center,
            scale,
            rotate,
            opacity,
            ms,
            accel,
            mask,
        } = command
        else {
            return true;
        };
        // The PC's `accel` of -1 is easeOutSine and 1 is easeInSine.
        let ease = match accel {
            -1 => Ease::OutSine,
            1 => Ease::InSine,
            _ => Ease::Linear,
        };
        if parent.as_deref() == Some("chara")
            && src.is_none()
            && let Some(at) = self.charas.iter().position(|chara| chara.name == *id)
        {
            self.slide_chara(at, position.map(|[x, _]| x), *ms, ease, time);
            return true;
        }
        let source = src
            .as_ref()
            .map(|src| layer_source(src, self.chara_filter, time, pictures));
        let mask = mask.as_deref().filter(|_| src.is_some() && *ms > 0);
        let Poll::Ready(mask) = self.rule_mask(mask, pictures) else {
            return false;
        };
        let shown = match source {
            Some(Ok(Some(shown))) => Some(shown),
            Some(Ok(None)) => return false,
            Some(Err(error)) => {
                self.run
                    .missing
                    .push((self.frame, format!("layer {id}: {error}")));
                return true;
            }
            None => None,
        };
        let key = (id.clone(), parent.clone());
        let born = self.next_layer_born();
        let made = || Story::at(center.unwrap_or([0.0, 0.0]), born);
        let story = self.stories.entry(key).or_insert_with(made);
        if let Some(shown) = shown {
            let (base, svg) = match shown {
                Shown::Flat(layer) => (Some(layer), None),
                Shown::Svg(svg) => (None, Some(svg)),
            };
            // As on the PC, a change ends the running one first, its new picture becoming the old at full alpha.
            let old_base = std::mem::replace(&mut story.base, base);
            let old_svg = std::mem::replace(&mut story.svg, svg);
            story.change = (*ms > 0).then(|| StoryChange {
                base: old_base,
                svg: old_svg,
                mask,
                progress: Tween {
                    start: time,
                    duration: Micros::from(*ms) * 1000,
                    from: 0.0,
                    to: 1.0,
                    ease: Ease::Linear,
                },
            });
        }
        let moved = time + story.lead;
        if let Some([x, y]) = *center {
            story.center = [
                retarget(&story.center[0], x, moved, *ms, ease),
                retarget(&story.center[1], y, moved, *ms, ease),
            ];
        }
        if let Some([x, y]) = *position {
            story.position = [
                retarget(&story.position[0], x, moved, *ms, ease),
                retarget(&story.position[1], y, moved, *ms, ease),
            ];
        }
        if let Some(scale) = *scale {
            story.scale = retarget(&story.scale, scale, moved, *ms, ease);
        }
        if let Some(rotate) = *rotate {
            story.rotate = retarget(&story.rotate, rotate, moved, *ms, ease);
        }
        if let Some(opacity) = *opacity {
            story.opacity = retarget(&story.opacity, opacity, moved, *ms, ease);
        }
        true
    }

    /// As on the PC, the character keeps its height and scale: the tag's y is ignored.
    fn slide_chara(&mut self, at: usize, x: Option<f32>, ms: u32, ease: Ease, time: Micros) {
        let Some(x) = x else {
            return;
        };
        let chara = &mut self.charas[at];
        let from = chara.x + chara.slide.at(time);
        chara.slide = Tween {
            start: time,
            duration: Micros::from(ms) * 1000,
            from: from - x,
            to: 0.0,
            ease,
        };
        chara.depth = retarget(
            &chara.depth,
            natives::slot_depth(x).unwrap_or_default(),
            time,
            ms,
            ease,
        );
        let moved = PAGE_SCALE * (x - chara.x);
        chara.shown.offset[0] += moved;
        if let Some(leaving) = &mut chara.leaving {
            leaving.offset[0] += moved;
        }
        chara.x = x;
    }

    fn leave_slot(&mut self, name: &str, x: f32, time: Micros) -> bool {
        let standing = self
            .charas
            .iter()
            .find(|chara| chara.name != name && (chara.x - x).abs() < 0.5)
            .map(|chara| chara.name.clone());
        if let Some(other) = standing {
            self.clear_charas(Some(&other), SLOT_LEAVE_MS, time);
        }
        true
    }

    fn filter(&mut self, character: bool, text: &str) {
        let filter = match scene::filter::parse(text) {
            scene::filter::Setting::Clear => None,
            scene::filter::Setting::Set(filter) => Some(filter),
            // The `<cg>` picture's blur is a picture of its own, switched in by `cg_blur`.
            scene::filter::Setting::Blur(_) if !character => None,
            scene::filter::Setting::Blur(_) | scene::filter::Setting::Unknown => {
                self.run
                    .missing
                    .push((self.frame, format!("filter '{text}'")));
                return;
            }
        };
        if character {
            self.chara_filter = filter;
            for chara in self.charas.iter_mut().filter(|chara| !chara.stands_in) {
                chara.shown.filter = filter;
            }
        } else {
            self.cg_filter = filter;
        }
    }

    fn back_filter(&self) -> Option<gfx::Filter> {
        self.stands_in
            .map_or(self.cg_filter, |stands_in| stands_in.filter)
    }

    fn show_back(&mut self, back: Option<Back>) {
        self.back = back;
        self.stands_in = None;
    }

    /// False while the copy is not resident. The PC cuts to it in one frame.
    fn cg_blur(&mut self, text: &str, time: Micros, pictures: &mut impl Pictures) -> bool {
        let blur = cg_blur(text, self.cg_blur);
        if blur == self.cg_blur {
            return true;
        }
        if let Some(src) = self.cg_src.as_deref().filter(|&src| src != "black") {
            let src = src.to_owned();
            match self.cg_source(&src, blur, time, pictures) {
                Ok(None) => return false,
                Ok(Some(mut back)) => {
                    // The same picture again, blurred: its sounds played when it first showed.
                    if let Back::Svg(story) = &mut back
                        && let Some(svg) = story.svg.as_mut()
                    {
                        svg.sounds.clear();
                    }
                    self.show_back(Some(back));
                }
                Err(error) => self.run.missing.push((self.frame, error)),
            }
        }
        self.cg_blur = blur;
        true
    }

    /// An older Vita install lacks the blurred copies. The sharp picture then shows in their place, reported once.
    fn cg_source(
        &mut self,
        src: &str,
        blur: Option<f32>,
        time: Micros,
        pictures: &mut impl Pictures,
    ) -> Result<Option<Back>, String> {
        let name = cg_name(src, blur);
        match back_source(&name, time, pictures) {
            Err(error) if name != src => {
                if !self
                    .run
                    .missing
                    .iter()
                    .any(|(_, reported)| *reported == error)
                {
                    self.run.missing.push((self.frame, error));
                }
                back_source(src, time, pictures)
            }
            found => found,
        }
    }

    fn chara(&mut self, command: &Command, time: Micros, pictures: &mut impl Pictures) -> bool {
        let Command::Char {
            name,
            dress,
            expression,
            place,
            ms,
        } = command
        else {
            return true;
        };
        let at = self.charas.iter().position(|chara| chara.name == *name);
        let found = dress.as_ref().map_or_else(
            || Err(format!("character {name}: no dress yet")),
            |dress| pictures.chara(name, dress, expression),
        );
        let mut shown = match found {
            Ok(Some(layer)) => layer,
            Ok(None) => return false,
            Err(error) => {
                self.run.missing.push((self.frame, error));
                // The PC finds no file, so the character vanishes at once and keeps its place until its next `<char>`.
                if let Some(at) = at {
                    let chara = &mut self.charas[at];
                    chara.shown.content = Content::Picture(Vec::new());
                    chara.leaving = None;
                } else {
                    self.charas.push(Chara {
                        name: name.clone(),
                        dress: dress.clone().unwrap_or_default(),
                        x: place.unwrap_or(SCREEN_CENTRE),
                        slide: Tween::constant(0.0),
                        depth: Tween::constant(
                            natives::slot_depth(place.unwrap_or(SCREEN_CENTRE)).unwrap_or_default(),
                        ),
                        shown: Layer {
                            content: Content::Picture(Vec::new()),
                            scale: [1.0; 2],
                            turn: 0.0,
                            offset: [0.0; 2],
                            opacity: Tween::constant(1.0),
                            blend: gfx::Blend::Alpha,
                            filter: None,
                            standard: None,
                        },
                        leaving: None,
                        stands_in: false,
                        centre: SCREEN_CENTRE,
                    });
                }
                return true;
            }
        };
        let Some(dress) = dress.clone() else {
            return true;
        };
        shown.opacity = Tween {
            start: time,
            duration: Micros::from(*ms) * 1000,
            from: 0.0,
            to: 1.0,
            ease: Ease::Linear,
        };
        shown.filter = self.chara_filter;
        let x = place
            .or_else(|| at.map(|at| self.charas[at].x))
            .unwrap_or(SCREEN_CENTRE);
        // A `<char pl>` sets the position at once. Without a place the character stands where its slide has it.
        let (slide, depth) = at.filter(|_| place.is_none()).map_or_else(
            || {
                let depth = natives::slot_depth(x).unwrap_or_default();
                (Tween::constant(0.0), Tween::constant(depth))
            },
            |at| (self.charas[at].slide, self.charas[at].depth),
        );
        let centre = at.map_or(CHARA_CENTRE, |at| self.charas[at].centre);
        shown.offset[0] = PAGE_SCALE.mul_add(x - centre, shown.offset[0]);
        let leaving = at.map(|at| {
            let old = self.charas.remove(at);
            // As on the PC, a change ends the running one first, its new pictures becoming the old at full alpha.
            let mut last = old.shown;
            last.opacity = Tween::constant(1.0);
            last.offset[0] = PAGE_SCALE.mul_add(x - old.x, last.offset[0]);
            last
        });
        self.charas.push(Chara {
            name: name.clone(),
            dress,
            x,
            slide,
            depth,
            shown,
            leaving,
            stands_in: false,
            centre,
        });
        true
    }

    fn clear_layers(
        &mut self,
        parent: Option<&str>,
        id: Option<&str>,
        ms: u32,
        time: Micros,
        sink: &mut impl Sink,
    ) {
        let parent = parent.map(str::to_owned);
        let cleared = |(kept_id, kept_parent): &(String, Option<String>)| {
            *kept_parent == parent && id.is_none_or(|id| id == kept_id)
        };
        if id.is_some() && !self.stories.keys().any(cleared) {
            sink.event(&Event::Unknown {
                kind: "tag",
                name: "layerclear of a layer not shown",
            });
        }
        if ms == 0 {
            self.stories.retain(|key, _| !cleared(key));
            return;
        }
        let leave = Tween {
            start: time,
            duration: Micros::from(ms) * 1000,
            from: 0.0,
            to: 1.0,
            ease: Ease::Linear,
        };
        for (_, story) in self.stories.iter_mut().filter(|(key, _)| cleared(key)) {
            story.change = None;
            story.leave.get_or_insert(leave);
        }
    }

    fn clear_charas(&mut self, name: Option<&str>, ms: u32, time: Micros) {
        let (cleared, kept) = std::mem::take(&mut self.charas)
            .into_iter()
            .partition(|chara| name.is_none_or(|name| name == chara.name));
        self.charas = kept;
        if ms == 0 {
            if name.is_none() {
                self.exits.clear();
            }
            return;
        }
        let progress = Tween {
            start: time,
            duration: Micros::from(ms) * 1000,
            from: 0.0,
            to: 1.0,
            ease: Ease::Linear,
        };
        // As on the PC, a leave ends a running change first, its new picture at full alpha.
        self.exits
            .extend(cleared.into_iter().map(|chara: Chara| Exit {
                old: Layer {
                    opacity: Tween::constant(1.0),
                    ..chara.placed(&chara.shown, time)
                },
                progress,
                depth: chara.depth.at(time),
            }));
    }

    /// False while its picture or mask is not resident. As on the PC, a `hide` runs first and the transition starts on
    /// the PC step after its fade, off our frame grid. A movie's clock starts at `time`, before the hide.
    fn cg(&mut self, command: &Command, time: Micros, pictures: &mut impl Pictures) -> bool {
        let (src, mask, ms, hide, shade) = match command {
            Command::Cg {
                src,
                mask,
                ms,
                hide,
                shade,
            } => (src, mask.as_deref().filter(|_| !shade), *ms, *hide, *shade),
            Command::Movie { src } => (src, None, 0, false, false),
            _ => return true,
        };
        let hide = hide && self.restoring == 0;
        let blur = self
            .cg_blur
            .filter(|_| matches!(command, Command::Cg { .. }));
        let mut back = match self.cg_source(src, blur, time, pictures) {
            Ok(Some(found)) => found,
            Ok(None) => return false,
            Err(error) => {
                self.run.missing.push((self.frame, error));
                if hide {
                    self.message_window.show(false, time, self.skip.on);
                }
                return true;
            }
        };
        let Poll::Ready(mask) = self.rule_mask(mask, pictures) else {
            return false;
        };
        let hidden = if hide {
            self.message_window.show(false, time, self.skip.on)
        } else {
            time
        };
        // The PC starts a shade's fade on the step after its capture, the step that blurs first.
        let start = if hidden > time {
            title_screen::pc_step(hidden, 1)
        } else if shade {
            title_screen::pc_step(time, 1)
        } else {
            time
        };
        // As on the PC, the change is instant under skip or `CGEffectSkip`, and inside an `<imgblk>` it shows at the
        // block's end.
        let block = self.in_block();
        let effect_skip =
            matches!(command, Command::Cg { .. }) && config::flag(&self.run.system, "CGEffectSkip");
        let (start, duration) = if self.skip.on || block || effect_skip {
            (time, 0)
        } else {
            (start, Micros::from(ms) * 1000)
        };
        let captured = frame_time(self.frame);
        match (block, shade) {
            (true, _) => {}
            (false, true) => {
                self.scene
                    .begin_shade(captured, start, duration, OVERLAP_SLOT, SHADE_SLOT);
            }
            (false, false) => {
                self.scene
                    .begin_overlap(captured, start, duration, OVERLAP_SLOT, mask);
            }
        }
        if let Some(layer) = back.flat_mut() {
            layer.start_movie(time);
        }
        self.show_back(Some(back));
        self.cg_src = matches!(command, Command::Cg { .. }).then(|| src.clone());
        self.charas.clear();
        self.exits.clear();
        if self.restoring > 0 {
            return true;
        }
        self.run.changes.push(Change {
            frame: self.frame,
            end: start + duration,
            src: src.to_owned(),
        });
        true
    }

    fn open_block(&mut self, time: Micros) -> bool {
        let charas = self
            .charas
            .iter()
            .flat_map(|chara| [chara.shown.opacity, chara.slide])
            .map(|tween| tween.start + tween.duration);
        let exits = self.exits.iter().map(Exit::end);
        if charas.chain(exits).any(|end| end > time) {
            return false;
        }
        self.scene
            .begin_overlap(frame_time(self.frame), BLOCK_HELD, 0, OVERLAP_SLOT, None);
        true
    }

    fn in_block(&self) -> bool {
        self.scene
            .overlap
            .as_ref()
            .is_some_and(|overlap| overlap.progress.start == BLOCK_HELD)
    }

    fn close_block(&mut self, ms: u32, time: Micros, sink: &mut impl Sink) -> bool {
        if !self.in_block() {
            return true;
        }
        let duration = if self.skip.on || config::flag(&self.run.system, "CGEffectSkip") {
            0
        } else {
            Micros::from(ms) * 1000
        };
        if let Some(overlap) = &mut self.scene.overlap {
            overlap.progress.start = time;
            overlap.progress.duration = duration;
        }
        self.run.changes.push(Change {
            frame: self.frame,
            end: time + duration,
            src: self.cg_src.clone().unwrap_or_default(),
        });
        self.trace_sweep(self.run.changes.count() - 1, sink);
        true
    }

    /// In page units. The PC moves the stage's view, so a zoom scales the shake, and the message window stays still.
    fn shake_moved(&self, time: Micros) -> [f32; 2] {
        let Some(shake) = self.shake else {
            return [0.0; 2];
        };
        if self.skip.on {
            return [0.0; 2];
        }
        let elapsed = time.saturating_sub(shake.start);
        if !shake.looping && elapsed >= shake.duration {
            return [0.0; 2];
        }
        let mut moved = [0.0; 2];
        moved[usize::from(shake.vertical)] = shake.displacement(elapsed);
        moved
    }

    /// As on the PC, a page that a skip passes starts neither its voice nor its `<se>`. The backlog keeps the voice.
    fn sound(&mut self, command: &Command, sink: &mut impl Sink) -> bool {
        if let Command::Voice { name } = command {
            self.run.backlog.voice(name);
            self.voice_slot = Some(name.clone());
        }
        let ends_with_its_page = matches!(
            command,
            Command::Se { looping: false, .. } | Command::Voice { .. }
        );
        // The PC starts nothing during the jump to the next choice, and what stands at its end starts then.
        let silenced = matches!(command, Command::Sound { .. } | Command::Se { .. });
        if silenced && self.skip.reach == Reach::Choice {
            return true;
        }
        if ends_with_its_page && self.passing() {
            // As on the PC, a passed `<se>` still stops the effect playing.
            if let Command::Se { cut_ms, .. } = command {
                self.play(Audio::SeStop { ms: *cut_ms }, sink);
            }
            return true;
        }
        let audio = match command.clone() {
            Command::Se {
                src,
                volume,
                looping,
                cut_ms,
                rise_ms,
            } => Audio::Se {
                src,
                volume,
                looping,
                cut_ms,
                rise_ms,
            },
            Command::SeStop { ms } => Audio::SeStop { ms },
            Command::Sound { src, volume, fade } => Audio::Music {
                src,
                volume,
                fade,
                rise_ms: 0,
                looping: true,
            },
            Command::MusicStop { fade } => Audio::MusicStop {
                fade: if self.passing() { 0.0 } else { fade },
            },
            Command::Voice { name } => Audio::Voice {
                name,
                volumes: None,
            },
            _ => return true,
        };
        self.play(audio, sink);
        true
    }

    fn effect_at(&self, time: Micros, prevprev: Micros) -> Option<scene::Effect> {
        let running = self.effect.as_ref()?;
        let layers = running.layers(time, prevprev);
        (!layers.is_empty()).then_some(scene::Effect {
            slot: EFFECT_SLOT,
            start: running.start,
            layers,
        })
    }

    fn effect(&mut self, src: &str, time: Micros) -> bool {
        self.effect = Effect::build(src, time);
        if self.effect.is_none() {
            self.run
                .missing
                .push((self.frame, format!("effect {src}: no builder")));
        }
        true
    }

    fn stage(&mut self, command: &Command, time: Micros) -> bool {
        match command.clone() {
            Command::MessageFrame { src, visible } => {
                if src.is_some() {
                    self.window.frame = src;
                }
                if let Some(visible) = visible {
                    self.window.hidden = !visible;
                    if !visible {
                        // Without this, a hide held for a page the script closes would open the next one hidden.
                        self.held_input.take_if(|held| *held == Input::Hide);
                        let hidden = self.message_window.show(false, time, self.skip.on);
                        if self.restoring == 0 {
                            self.hidden_at = hidden;
                        }
                    }
                }
            }
            Command::MessageColor { color } => self.window.color = Some(color),
            Command::Filter { character, text } => self.filter(character, &text),
            Command::Camera {
                position,
                zoom,
                rotate,
                ms,
                curve,
            } => self.camera.set(position, zoom, rotate, ms, curve, time),
            Command::Shake {
                amplitude,
                ms,
                vertical,
                looping,
            } => {
                self.shake = Some(Shake {
                    start: time,
                    duration: Micros::from(ms) * 1000,
                    amplitude,
                    vertical,
                    looping,
                });
            }
            Command::ShakeStop => self.shake = None,
            _ => {}
        }
        true
    }

    fn play_due_sounds(&mut self, time: Micros, sink: &mut impl Sink) {
        self.duck_bgm(time);
        if self
            .load_rises
            .as_ref()
            .is_some_and(|(due, _)| time >= *due)
        {
            // No input and no skip turns the saved page before this, so nothing the script plays comes first.
            for audio in self
                .load_rises
                .take()
                .into_iter()
                .flat_map(|(_, rises)| rises)
            {
                self.play(audio, sink);
            }
        }
        self.play_picture_sounds(time, sink);
    }

    fn play(&mut self, mut audio: Audio, sink: &mut impl Sink) {
        if audio.rises()
            && let Some((_, rises)) = &mut self.load_rises
        {
            rises.push(audio);
            return;
        }
        // As on the PC, a muted character's voice opens no file.
        if let Audio::Voice { name, .. } = &audio
            && config::muted(
                &self.run.system,
                config::character(&self.run.characters, name),
            )
        {
            return;
        }
        let (channel, src, volume, fade) = match &audio {
            Audio::Se { src, volume, .. } => ("se", Some(src.as_str()), Some(*volume), None),
            Audio::SeTest => ("se test", None, None, None),
            Audio::Music {
                src, volume, fade, ..
            } => ("music", src.as_deref(), *volume, Some(*fade)),
            Audio::MusicStop { fade } => ("music", None, Some(0.0), Some(*fade)),
            Audio::MusicHold { held: true } => ("music hold", None, None, None),
            Audio::MusicHold { held: false } => ("music on", None, None, None),
            Audio::MusicMark => ("music mark", None, None, None),
            #[expect(
                clippy::cast_precision_loss,
                reason = "a script fade is far below 2^24 ms"
            )]
            Audio::SeStop { ms } => ("se", None, Some(0.0), Some(*ms as f32 / 1000.0)),
            Audio::Voice { name, .. } => ("voice", Some(name.as_str()), None, None),
            #[expect(
                clippy::cast_precision_loss,
                reason = "a voice cut is far below 2^24 ms"
            )]
            Audio::VoiceStop { ms } => ("voice", None, Some(0.0), Some(*ms as f32 / 1000.0)),
            Audio::Picture { path } => ("se", Some(path.as_str()), None, None),
            Audio::System(sound) => ("system", Some(sound.name()), None, None),
            Audio::Volumes(_) => ("volumes", None, None, None),
            Audio::Preview { path } => ("preview", Some(path.as_str()), None, None),
            Audio::PreviewStop => ("preview", None, Some(0.0), None),
        };
        sink.event(&Event::Audio {
            channel,
            src,
            volume,
            fade,
        });
        if let Audio::Voice { name, volumes } = &mut audio {
            self.voice_uncut = true;
            self.bgm_duck.voice_started(frame_time(self.frame));
            let character = config::character(&self.run.characters, name);
            let fading = self.run.voice_character;
            *volumes = Some(config::volumes(&self.run.system, character, fading));
            self.run.fading_voice_character = fading;
            self.run.voice_character = character;
        }
        self.audio.push(audio);
    }

    fn end_logo(&mut self, time: Micros, sink: &mut impl Sink) {
        if let Some(logo) = self.logo.take_if(|logo| time >= logo.end) {
            if logo.scenario {
                self.dialog_sweep = Some(Sweep::close_at(logo.close()));
            } else {
                self.run.system_due = true;
                // An input held as the story ended is not New Game's.
                self.held_input = None;
                extra::mark(&mut self.run.system, &self.run.gallery, extra::TITLE_MOVIE);
                if self.flag("g_pro") {
                    extra::mark(
                        &mut self.run.system,
                        &self.run.gallery,
                        extra::PROLOGUE_MOVIE,
                    );
                }
                self.title = Some(TitleScreen::new(
                    logo.end,
                    self.unlocked(),
                    logo.shows_logo(),
                ));
                self.play_title_music(sink);
            }
        }
        self.first_focus(time, sink);
    }

    fn play_title_music(&mut self, sink: &mut impl Sink) {
        self.play(
            Audio::Music {
                src: Some(title::MUSIC.to_owned()),
                volume: Some(1.0),
                fade: 0.0,
                rise_ms: 0,
                looping: true,
            },
            sink,
        );
    }

    fn first_focus(&mut self, time: Micros, sink: &mut impl Sink) {
        if self
            .title
            .as_mut()
            .is_some_and(|title| title.take_first_focus(time))
        {
            self.play(Audio::System(SystemSe::Focus), sink);
        }
    }

    fn trace_missing(&self, (missing, masks, absent): (usize, usize, usize), sink: &mut impl Sink) {
        for (_, error) in &self.run.missing[missing..] {
            sink.event(&Event::Missing {
                kind: "picture",
                error,
            });
        }
        for (_, error) in &self.run.missing_masks[masks..] {
            sink.event(&Event::Missing {
                kind: "mask",
                error,
            });
        }
        for (_, name) in &self.run.absent_masks[absent..] {
            sink.event(&Event::Fallback { kind: "mask", name });
        }
    }
    /// `None` runs them on again, to compare a loaded run with one that was never saved.
    pub fn stand_story_svgs(&mut self, at: Option<Micros>) {
        let back = match &mut self.back {
            Some(Back::Svg(story)) => Some(story.as_mut()),
            _ => None,
        };
        for svg in self
            .stories
            .values_mut()
            .chain(back)
            .filter_map(|story| story.svg.as_mut())
        {
            svg.stands_at = at;
        }
    }

    fn apply(&mut self, time: Micros, sink: &mut impl Sink, pictures: &mut impl Pictures) {
        while self.restoring > 0 {
            // As on the PC, a `<layer>` or a `<layercamera>` running at the save goes on after the load from where it
            // was, and a story SVG stands at the cell it showed.
            let start = match self.held.front() {
                Some(Command::Layer { .. } | Command::Cg { .. } | Command::Camera { .. }) => self
                    .restore_starts
                    .front()
                    .map_or(time, |&start| start.min(time)),
                _ => time,
            };
            if !self.held_copies_baked(start, pictures)
                || !self.apply_one(start, &mut Silent, pictures)
            {
                return;
            }
            self.restore_starts.pop_front();
            self.restoring -= 1;
            if self.restoring == 0 {
                self.stand_story_svgs(Some(time));
                self.show_restored(time);
            }
        }
        // The PC asks to jump through a modal box: the script stands until the answer.
        while !(self.yes_no.is_some() && self.asking == Ask::NextChoice)
            && (self.pass_picture(time, sink)
                || !self.waits_for_passed()
                    && self.held_copies_baked(time, pictures)
                    && self.apply_one(time, sink, pictures))
        {}
    }

    fn held_copies_baked(&mut self, time: Micros, pictures: &mut impl Pictures) -> bool {
        let filters = self.chara_filter.is_some()
            || self.cg_filter.is_some()
            || self
                .held
                .iter()
                .any(|command| matches!(command, Command::Filter { .. }));
        let jumps = self.skip.on && self.skip.reach == Reach::Choice;
        if !filters
            || !pictures.bakes_ahead()
            || self.flies()
            || jumps
            || self.passing.frozen.is_some()
        {
            return true;
        }
        let (layers, whole) = self.held_scene(time, pictures);
        // A filter set before the next picture has loaded would show on the old picture.
        let early = !whole && matches!(self.held.front(), Some(Command::Filter { .. }));
        self.copies_baked(&layers) && !early
    }

    /// Also returns whether none still loads. An SVG gives every picture it may show later.
    fn held_scene(&self, time: Micros, pictures: &mut impl Pictures) -> (Vec<Layer>, bool) {
        let every = |back: &Back| back.pictures().cloned().collect::<Vec<_>>();
        let mut whole = true;
        let mut back = self.back.as_ref().map_or_else(Vec::new, every);
        let mut dresses = self.held_dresses();
        let mut charas: BTreeMap<&str, Layer> = self
            .charas
            .iter()
            .map(|chara| (chara.name.as_str(), chara.shown.clone()))
            .collect();
        let (mut back_filter, mut chara_filter) = (self.cg_filter, self.chara_filter);
        for command in &self.held {
            match command {
                Command::Cg { src, .. } => {
                    charas.clear();
                    let found = back_source(&cg_name(src, self.cg_blur), time, pictures);
                    whole &= !matches!(found, Ok(None));
                    back = found.ok().flatten().as_ref().map_or_else(Vec::new, every);
                }
                Command::Movie { .. } => {
                    charas.clear();
                    back.clear();
                }
                Command::Char {
                    name,
                    dress,
                    expression,
                    ..
                } => {
                    if let Some(dress) = dress {
                        dresses.insert(name, dress);
                    }
                    let Some(dress) = dresses.get(name.as_str()) else {
                        continue;
                    };
                    let found = pictures.chara(name, dress, expression);
                    whole &= !matches!(found, Ok(None));
                    if let Ok(Some(layer)) = found {
                        charas.insert(name, layer);
                    }
                }
                Command::CharClear {
                    name: Some(name), ..
                } => {
                    charas.remove(name.as_str());
                }
                Command::CharClear { name: None, .. } => charas.clear(),
                Command::Filter { character, text } => {
                    let filter = match scene::filter::parse(text) {
                        scene::filter::Setting::Set(filter) => Some(filter),
                        _ => None,
                    };
                    *(if *character {
                        &mut chara_filter
                    } else {
                        &mut back_filter
                    }) = filter;
                }
                _ => {}
            }
        }
        for layer in &mut back {
            layer.filter = back_filter;
        }
        for layer in charas.values_mut() {
            layer.filter = chara_filter;
        }
        back.extend(charas.into_values());
        (back, whole)
    }

    fn movie(&mut self, command: &Command, time: Micros, pictures: &mut impl Pictures) -> bool {
        let missing = self.run.missing.len();
        let applied = self.cg(command, time, pictures);
        if applied
            && self.run.missing.len() == missing
            && let Some(back) = self.back.as_mut().and_then(Back::flat_mut)
        {
            back.play_once();
        }
        applied
    }

    fn text_style(&mut self, command: &Command) {
        match command {
            Command::MessageAlign { flags } => self.align = scene::text::Align::from_flags(*flags),
            Command::TextSpeed { ms } => self.text_speed = *ms,
            Command::FontSize { size } => {
                self.font_size = size.unwrap_or(scene::text::FONT_SIZE);
            }
            _ => {}
        }
    }

    fn next_held(&self) -> Option<Command> {
        let mut command = self.held.front()?.clone();
        // The PC reads no `time` from these tags under skip, inside an `<imgblk>`, or with Config's effects skipped.
        // `<layercamera>` reads its own.
        let effect_skip = match command {
            Command::Char { .. } | Command::CharClear { .. } => {
                config::flag(&self.run.system, "CharaEffectSkip")
            }
            Command::Layer { .. } | Command::LayerClear { .. } => {
                config::flag(&self.run.system, "CGEffectSkip")
            }
            _ => false,
        };
        if self.in_block() || self.skip.on && self.restoring == 0 || effect_skip {
            command.end_at_once();
        }
        Some(command)
    }

    fn pop_applied(&mut self, command: &Command) {
        self.times.count(command);
        self.held.pop_front();
    }

    fn apply_one(
        &mut self,
        time: Micros,
        sink: &mut impl Sink,
        pictures: &mut impl Pictures,
    ) -> bool {
        if time < self.hidden_at {
            return false;
        }
        let Some(command) = self.next_held() else {
            return false;
        };
        let counts = (
            self.run.missing.len(),
            self.run.missing_masks.len(),
            self.run.absent_masks.len(),
        );
        let applied = match &command {
            Command::LayerClear { parent, id, ms } => {
                self.clear_layers(parent.as_deref(), id.as_deref(), *ms, time, sink);
                true
            }
            Command::CharClear { name, ms } => {
                self.clear_charas(name.as_deref(), *ms, time);
                true
            }
            Command::SlotLeave { name, x } => self.leave_slot(name, *x, time),
            Command::Message(index) => {
                self.add_records(*index);
                self.page.push(*index);
                true
            }
            Command::MessageOut => {
                self.next_segment(time, sink);
                true
            }
            Command::MessageAlign { .. } | Command::TextSpeed { .. } | Command::FontSize { .. } => {
                self.text_style(&command);
                true
            }
            Command::Speaker { .. } | Command::Label { .. } => {
                self.name_command(&command, sink);
                true
            }
            Command::Scene { .. } => true,
            Command::ImageBlock(ImageBlock::Open) => self.open_block(time),
            Command::ImageBlock(ImageBlock::End { ms }) => self.close_block(*ms, time, sink),
            Command::MessageClear => {
                self.clear_page();
                true
            }
            Command::Layer { .. } => self.layer(&command, time, pictures),
            Command::Effect { src } => self.effect(src, frame_time(self.frame)),
            Command::Char { .. } => self.chara(&command, time, pictures),
            Command::Cg { .. } => {
                let changes = self.run.changes.count();
                let applied = self.cg(&command, time, pictures);
                if applied {
                    self.camera = Camera::default();
                }
                self.trace_sweep(changes, sink);
                applied
            }
            Command::Movie { .. } => self.movie(&command, time, pictures),
            Command::Se { .. }
            | Command::SeStop { .. }
            | Command::Sound { .. }
            | Command::MusicStop { .. }
            | Command::Voice { .. } => self.sound(&command, sink),
            // A new frame waits for its SVG, whose boxes place the text.
            Command::MessageFrame { src: Some(src), .. }
                if !self
                    .message_window
                    .load(src, self.frame, pictures, &mut self.run.missing) =>
            {
                false
            }
            Command::Filter {
                character: false,
                text,
            } if !self.cg_blur(text, time, pictures) => false,
            Command::MessageFrame { .. }
            | Command::MessageColor { .. }
            | Command::Shake { .. }
            | Command::ShakeStop
            | Command::Camera { .. }
            | Command::Filter { .. } => self.stage(&command, time),
        };
        if !applied {
            self.passing.held_since.get_or_insert(self.frame);
            return false;
        }
        if self.restoring == 0 {
            self.mark_seen(&command);
        }
        self.skip_owes_picture(&command);
        self.keep_standing(&command, time);
        self.trace_missing(counts, sink);
        self.pop_applied(&command);
        let Some(since) = self.passing.held_since.take() else {
            return true;
        };
        if self.restoring > 0 || self.run.missing.len() > counts.0 {
            return true;
        }
        self.record_late(&command, self.frame - since, sink);
        true
    }

    fn trace_window(&mut self, sink: &mut impl Sink) {
        let fade = (
            self.message_window.fade_start(),
            self.message_window.shown(),
        );
        if self.traced_fade == fade {
            return;
        }
        self.traced_fade = fade;
        let (start, shown) = fade;
        sink.event(&Event::Window { start, shown });
    }

    fn trace_sweep(&self, changes: usize, sink: &mut impl Sink) {
        if self.run.changes.count() > changes
            && let Some(overlap) = &self.scene.overlap
        {
            sink.event(&Event::Sweep {
                start: overlap.progress.start,
            });
        }
    }

    /// As on the PC, a skipped page marks too. A scene replayed from Extra marks none of its pictures.
    fn mark_seen(&mut self, command: &Command) {
        let new = match command {
            Command::Cg { src, .. }
            | Command::Movie { src }
            | Command::Layer {
                src: Some(natives::LayerSource::Picture(src)),
                ..
            } if self.replaying.is_none() => {
                extra::mark(&mut self.run.system, &self.run.gallery, src)
            }
            Command::Scene { caption } => extra::mark_scene(&mut self.run.system, caption),
            _ => false,
        };
        self.run.seen_due |= new;
    }

    fn record_late(&mut self, command: &Command, frames: u64, sink: &mut impl Sink) {
        match command {
            Command::Cg { .. } | Command::Movie { .. } => {
                let change = self.run.changes.count() - 1;
                sink.event(&Event::LateStart {
                    change: u32::try_from(change).unwrap_or(u32::MAX),
                    frames: u32::try_from(frames).unwrap_or(u32::MAX),
                });
                self.run.late_starts.push(LateStart {
                    change,
                    frame: self.frame,
                    frames,
                });
            }
            Command::Layer { id, .. } => {
                self.run
                    .late_layers
                    .push((self.frame, format!("layer {id}"), frames));
            }
            Command::Char { name, .. } => {
                self.run
                    .late_layers
                    .push((self.frame, format!("character {name}"), frames));
            }
            Command::LayerClear { .. }
            | Command::CharClear { .. }
            | Command::SlotLeave { .. }
            | Command::Message(_)
            | Command::MessageClear
            | Command::MessageOut
            | Command::MessageAlign { .. }
            | Command::TextSpeed { .. }
            | Command::FontSize { .. }
            | Command::Filter { .. }
            | Command::SeStop { .. }
            | Command::MessageFrame { .. }
            | Command::MessageColor { .. }
            | Command::Shake { .. }
            | Command::ShakeStop
            | Command::Camera { .. }
            | Command::Effect { .. }
            | Command::Se { .. }
            | Command::Sound { .. }
            | Command::MusicStop { .. }
            | Command::Voice { .. }
            | Command::Scene { .. }
            | Command::ImageBlock(_)
            | Command::Speaker { .. }
            | Command::Label { .. } => {}
        }
    }
}

enum Shown {
    Flat(Layer),
    Svg(StorySvg),
}

fn layer_source(
    src: &LayerSource,
    filter: Option<gfx::Filter>,
    time: Micros,
    pictures: &mut impl Pictures,
) -> Result<Option<Shown>, String> {
    match src {
        LayerSource::Picture(src) => story_source(src, time, pictures),
        LayerSource::Chara {
            name, dress: None, ..
        } => Err(format!("character {name}: no dress yet")),
        LayerSource::Chara {
            name,
            expression,
            dress: Some(dress),
        } => Ok(pictures
            .chara(name, dress, expression)?
            .map(|layer| Shown::Flat(Layer { filter, ..layer }))),
    }
}

fn story_source(
    src: &str,
    time: Micros,
    pictures: &mut impl Pictures,
) -> Result<Option<Shown>, String> {
    let picture = match pictures.story_svg(src)? {
        None => return Ok(None),
        Some(Found::Flat) => return Ok(pictures.picture(src)?.map(Shown::Flat)),
        Some(Found::Svg(picture)) => picture,
    };
    let mut resident = BTreeMap::new();
    let mut loading = false;
    for href in &picture.hrefs {
        let path = format!("{}/{}", picture.dir, href.trim_start_matches("./"));
        match pictures.story_picture(&path)? {
            Some(layer) => {
                resident.insert(href.clone(), layer);
            }
            None => loading = true,
        }
    }
    if loading {
        return Ok(None);
    }
    Ok(Some(Shown::Svg(StorySvg {
        sounds: picture.sounds.clone(),
        picture,
        start: time,
        stands_at: None,
        pictures: resident,
    })))
}

fn cg_blur(text: &str, blur: Option<f32>) -> Option<f32> {
    match scene::filter::parse(text) {
        scene::filter::Setting::Blur(amount) => Some(amount),
        scene::filter::Setting::Clear | scene::filter::Setting::Set(_) => None,
        scene::filter::Setting::Unknown => blur,
    }
}

fn cg_name(src: &str, blur: Option<f32>) -> String {
    match blur {
        Some(amount) if src != "black" => scene::filter::blurred(src, amount),
        _ => src.to_owned(),
    }
}

fn back_source(
    src: &str,
    time: Micros,
    pictures: &mut impl Pictures,
) -> Result<Option<Back>, String> {
    // The PC's black is the 800x600 page, so a zoomed camera near the page's top shows no edge of it.
    if src == "black" {
        let top = PAGE_OFFSET[1];
        let black = Layer {
            content: Content::Fill {
                colour: [0, 0, 0, 255],
                rect: [0.0, top, 960.0, PAGE_SCALE.mul_add(600.0, top)],
            },
            scale: [1.0; 2],
            turn: 0.0,
            offset: [0.0, 0.0],
            opacity: Tween::constant(1.0),
            blend: gfx::Blend::Alpha,
            filter: None,
            standard: None,
        };
        return Ok(Some(Back::Flat(black)));
    }
    let found = story_source(src, time, pictures)?.map(|shown| match shown {
        Shown::Flat(layer) => Back::Flat(layer),
        Shown::Svg(svg) => {
            let story = Story {
                svg: Some(svg),
                ..Story::at([0.0, 0.0], 0)
            };
            Back::Svg(Box::new(story))
        }
    });
    Ok(found)
}

/// A `.wav` href stands for the `.ogg` beside it, the only one the archive holds.
fn audio(nodes: &[screen::Node], dir: &str, sounds: &mut Vec<PictureSound>) {
    for node in nodes {
        match &node.kind {
            screen::Kind::Audio { href, begin } => {
                let href = href.trim_start_matches("./");
                let stem = href.strip_suffix(".wav").unwrap_or(href);
                let ogg = if stem.len() == href.len() {
                    href.to_owned()
                } else {
                    format!("{stem}.ogg")
                };
                sounds.push(PictureSound {
                    path: format!("{dir}/{ogg}"),
                    begin: *begin,
                });
            }
            screen::Kind::Group { children, .. } => audio(children, dir, sounds),
            _ => {}
        }
    }
}

fn images(nodes: &[screen::Node], hrefs: &mut Vec<String>) {
    for node in nodes {
        match &node.kind {
            screen::Kind::Image { href, .. } if !hrefs.contains(href) => hrefs.push(href.clone()),
            screen::Kind::Group { children, .. } => images(children, hrefs),
            _ => {}
        }
    }
}

/// Stamps a script run's calls with the PC step it resumes on, when that is not its frame's time.
struct StepSink<'s, S> {
    sink: &'s mut S,
    start: Option<Micros>,
}

impl<S: Sink> Sink for StepSink<'_, S> {
    fn event(&mut self, event: &Event<'_>) {
        match *event {
            Event::Call { name, start: None } => self.sink.event(&Event::Call {
                name,
                start: self.start,
            }),
            _ => self.sink.event(event),
        }
    }
}

/// Drops the trace events of a lookahead run: the script has not reached them yet.
struct Silent;

impl Sink for Silent {
    fn event(&mut self, _: &Event<'_>) {}
}

/// The last tag of the PC's `clear`, which runs at engine start, after each load and on the return to the title.
fn clear_frame() -> Command {
    Command::MessageFrame {
        src: Some(message_window::DEFAULT_FRAME.to_owned()),
        visible: Some(false),
    }
}

pub(crate) const fn text_layer(content: Content) -> Layer {
    Layer {
        content,
        scale: [1.0; 2],
        turn: 0.0,
        offset: [0.0, 0.0],
        opacity: Tween::constant(1.0),
        blend: gfx::Blend::Alpha,
        filter: None,
        standard: None,
    }
}

/// From a return's wipe end to the title's open, as on the PC.
const RETURN_HOLD: Micros = 1_800_000;

/// The PC's `clear`, without its `<soundstop>`, which would cut the music's fade, and its `<msgframe>`, which runs
/// once the wipe ends. It keeps the `<cg>` picture.
fn clear() -> [Command; 3] {
    let layers = |parent: Option<&str>| Command::LayerClear {
        parent: parent.map(str::to_owned),
        id: None,
        ms: 0,
    };
    [
        Command::CharClear { name: None, ms: 0 },
        layers(None),
        layers(Some("cutin")),
    ]
}

/// In seconds. [`frame_time`] rounds down, so this counts up to the span's last microsecond, else a 15 fps cell steps
/// a frame late.
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    reason = "a story clock's seconds fit an f32 as the SVG's own times do"
)]
fn story_seconds(elapsed: Micros) -> f32 {
    let counted = elapsed + u64::from(elapsed > 0);
    (counted as f64 / 1_000_000.0) as f32
}

#[allow(
    clippy::cast_precision_loss,
    reason = "story clocks in ms stay below 2^24, 4.6 hours"
)]
const fn to_f32(value: u64) -> f32 {
    value as f32
}

fn nested_textures<'a>(layers: impl IntoIterator<Item = &'a Layer>, textures: &mut Vec<TextureId>) {
    for layer in layers {
        let Content::Crossfade(crossfade) = &layer.content else {
            textures.extend(layer.tiles().iter().map(|tile| tile.texture));
            continue;
        };
        nested_textures(&crossfade.old, textures);
        nested_textures(&crossfade.new, textures);
        textures.extend(crossfade.rule.iter().map(|rule| rule.mask.texture));
    }
}

fn micros(duration: Duration) -> u64 {
    u64::try_from(duration.as_micros()).unwrap_or(u64::MAX)
}
