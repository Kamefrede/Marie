//! The frame step: the VM runs until it waits or spends its budget, the natives' commands change the scene, and the
//! scene gives the frame's draw list. Frames run at 30 per second of logical time. Waits resume by the clock
//! (scripted durations) or by input: the reader's advance in play mode, the next frame in compare mode (the default,
//! so headless traces stay comparable).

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

/// Instructions per frame before the VM yields to the frame step.
const STEP_BUDGET: u32 = 200_000;
/// The pages a frame turns at most under high skip: the PC's 239 pages in 1.4 s at 60 Hz (dialog-26 `align-after.txt`)
/// is about 8 a frame at 30 fps.
const SKIP_HIGH_PAGES: u32 = 8;
/// What a page wait costs normal skip on the PC's clock: 2 to 3 of its 60 Hz frames, 9.90 s over 238 pages (dialog-26
/// `align-after.txt`, `pc-normal-frames.txt`). Ours turns a page when this much has passed since the last was due, so
/// its pages alternate one frame and two at 30 fps.
const SKIP_NORMAL_PAGE_US: Micros = 41_600;
/// One script step of the PC's normal skip: its frame loop runs one step (`0x53eaa0`) a 60 Hz frame (dialog-24).
const PC_STEP_US: Micros = 16_667;
/// How long the pointer stands still before the PC hides its cursor and ends the over under it (`0x53d414`).
const POINTER_IDLE: Micros = 2_000_000;
/// The steps a `<char>` or `<cg>` adds to the page it falls in under normal skip, and a `MALIE_WAIT`'s. Fitted on
/// dialog-26's prologue (pages 2.5 steps, `<char>` 2.1, `<cg>` 2.3, `MALIE_WAIT` 4: 726 frames) and checked on
/// main-1's `ma_11_11_d` run (476 pages, 73 `<char>`, 68 `<cg>`, 45 waits: 1,652 against the PC's 1,676 frames).
const SKIP_PICTURE_STEPS: Micros = 2 * PC_STEP_US;
const SKIP_WAIT_STEPS: Micros = 4 * PC_STEP_US;
/// How far the lookahead runs the script ahead of a message wait, in instructions per branch.
const LOOKAHEAD_BUDGET: u32 = 1_000_000;
/// Messages the lookahead runs past (architecture §3.4: decode-ahead covers the next message or two).
const LOOKAHEAD_MESSAGES: u32 = 2;
/// Pictures one lookahead requests at most, nearest first.
const LOOKAHEAD_PICTURES: usize = 16;
/// The dialog `main` opens for the title screen. The reference's title starts the game by running label
/// `maliescenario` afresh (step 4's report: its trace shows none of `main@adv`'s natives after the dialog).
const TITLE_DIALOG: u32 = 441;
/// The variable-table class of a global flag, the variables `global.dat` carries.
pub const GLOBAL: u32 = 3;
const OVERLAP_SLOT: CaptureSlot = CaptureSlot(0);
/// An `<imgblk>` capture's start until its `</imgblk>` runs it: far past any frame, so the capture shows whole.
const BLOCK_HELD: Micros = Micros::MAX / 4;
/// Its own slot, as an `<ef>` can still run when a `<cg>` captures the old picture.
const EFFECT_SLOT: CaptureSlot = CaptureSlot(1);
/// A `shade`'s second slot: its blur steps ping-pong between the overlap's slot and this one.
const SHADE_SLOT: CaptureSlot = CaptureSlot(2);
/// The first of the characters' crossfade slots, one per character changing at once.
const CROSSFADE_SLOTS: u8 = 3;
/// The capture slots a platform makes at start: the overlap's, the effect's, the shade's and one masked change's two.
///
/// Chapter 1's first 15,146 frames hold no crossfade slot (script-fixes-33); a frame needing more makes it on use.
pub const CAPTURE_SLOTS: u8 = CROSSFADE_SLOTS + 2;
/// The 800x600 page every picture SVG lays out in: fit to the display's width and centred in the picture area.
const PAGE_SCALE: f32 = 960.0 / 800.0;
const PAGE_OFFSET: [f32; 2] = [
    0.0,
    AREA_TOP - 600.0f32.mul_add(PAGE_SCALE, -AREA_HEIGHT) / 2.0,
];

/// Where a picture canvas `width` wide goes on the display, as `(scale, offset)`.
///
/// Fit to the display's width with its top-left at the page's: the PC places a canvas taller than 4:3 top-first
/// (frame-cut-2: `01_a`'s 600-unit pan ends with the page covered).
#[must_use]
pub fn place_picture(width: f32) -> ([f32; 2], [f32; 2]) {
    ([960.0 / width; 2], PAGE_OFFSET)
}

/// Where a picture SVG's image goes on the display, as `(scale, offset)`, from the image's own `scale` and `offset`
/// in the SVG's user units.
///
/// No picture SVG has a `viewBox`, so its root `width` and `height` scale nothing: the PC lays every one out in the
/// 800x600 page. A `<cg>` whose SVG declares a 400x300 root and draws a 1600x906 image at `scale(0.5)` fills the
/// page's width (pages-13, PC run of `ma_11_12_m`: 1280 x 724.8 px on its 1280 x 720 screen).
#[must_use]
pub fn place_svg_image(scale: [f32; 2], offset: [f32; 2]) -> ([f32; 2], [f32; 2]) {
    (
        scale.map(|scale| PAGE_SCALE * scale),
        [0, 1].map(|axis| PAGE_SCALE.mul_add(offset[axis], PAGE_OFFSET[axis])),
    )
}

/// How much a picture SVG's `<image>` box of `size` stretches a picture `texels` wide and tall, per axis.
///
/// The PC draws the whole picture into the box, whatever its own size: data4's 1600x1200 DZI under a 1600x906 box
/// fills the box's 906 rows, its texture coordinates 0 to 1 (pages-14, PC run of `ma_11_12_m`). Without a box the
/// picture keeps its own size.
#[must_use]
pub fn image_box_scale(size: Option<[f32; 2]>, texels: [u32; 2]) -> [f32; 2] {
    let Some(size) = size else {
        return [1.0; 2];
    };
    [0, 1].map(|axis| size[axis] / to_f32(u64::from(texels[axis])))
}

/// Where a picture SVG's user units go, as `(scale, offset)`: on the page, or its `canvas` over the unit square.
///
/// The unit square (`unit`) is a story SVG's image, which its `<image>` box scales.
#[must_use]
pub fn place_svg_canvas(unit: bool, canvas: [f32; 2]) -> ([f32; 2], [f32; 2]) {
    if unit {
        (canvas.map(|side| 1.0 / side), [0.0; 2])
    } else {
        place_svg_image([1.0; 2], [0.0; 2])
    }
}

/// Where a picture SVG's `<image>`, a picture `texels` wide and tall, goes, as `(scale, offset)`.
///
/// On the page the SVG's own `placement` and the image's box of `size` place it; as a story SVG's image it fills the
/// unit square (`unit`).
///
/// A story SVG's image that is itself an SVG fills its box with its own texels, not with its canvas:
/// `dead/02_1.svg`'s 753x63 picture at scale 0.5 on a 376x31 canvas fills the 377x34 box on the PC (leftovers-26,
/// `r_2_2_l` 3316).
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

/// What `framing`'s `4:3` line changes of the page place `wide` its `16:9` line gives picture SVG `bytes`, whose image is
/// `texels` wide and tall.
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

/// Where a movie `width` by `height` goes on the display, as `(scale, offset)`.
///
/// Fit to the display's width and centred in the picture area (movies-gate-2 measured a 1024x600 movie centred).
#[must_use]
pub fn place_movie(width: f32, height: f32) -> ([f32; 2], [f32; 2]) {
    let scale = 960.0 / width;
    let top = AREA_TOP - height.mul_add(scale, -AREA_HEIGHT) / 2.0;
    ([scale; 2], [0.0, top])
}
/// The page x a character's picture SVG centres it on.
const CHARA_CENTRE: f32 = 400.0;
/// Half the PC's screen width, in page x. A new character's record stands there until a `<char pl>` places it
/// (`0x65bbde`: x = screen width x 0.5; pages-12, PC run of `r_1_1_i`: a first `<char>` without `pl` makes its layer at
/// position 512). A character layer made by a `<char>` whose picture the PC finds no file for is centred there too:
/// the PC centres a new layer on half its picture's size, or on half the screen's (`0x65daf1` -> `0x517320`) when
/// `0x65c500` finds none, 512 against an SVG's 400, and the layer keeps it for every later picture (pages-11, PC run of
/// `ma_11_11_g`).
const SCREEN_CENTRE: f32 = 512.0;
/// Message 162 moves the slot's other character out with `<layer time='0.35'>` (`0x65ddcb`).
const SLOT_LEAVE_MS: u32 = 350;
/// The PC fades the sounding voice's play volume 100 to 0 over 300 ms as a click ends a key wait, then stops it
/// (script-fixes-34 run 1, `voice-1.txt`: 4 fades, each on a click, none without one).
const VOICE_CUT_MS: u32 = 300;
/// The voice's fade when the skip is switched on (`0x64e5c0`).
const SKIP_VOICE_MS: u32 = 500;
/// The backlog's open and close: a plain crossfade from the screen before, no mask.
const BACKLOG_SWEEP: Sweep = Sweep::Due {
    mask: None,
    ms: backlog_screen::CROSSFADE_MS,
    at: None,
};

/// The PC's tween pass, one of its 60 Hz frames.
///
/// The window's elements and an `<ef>`'s pass A land two passes late (mask-fix-6, ef-12), so ours lags as many ms at
/// any frame rate of its own (pages-8: two of our 30 fps frames drew the window 33.3 ms later than the PC).
pub const PASS: Micros = 1_000_000 / 60;

/// The times of the two tween passes before one at `time`: `(prev, prevprev)`.
#[must_use]
pub const fn passes_before(time: Micros) -> (Micros, Micros) {
    (time.saturating_sub(PASS), time.saturating_sub(2 * PASS))
}

/// Whether what the first frames wait on has loaded.
///
/// That is the default window frame, which the clear's first `<msgframe>` holds for, and the title dialog's two
/// masks, whose sweeps wait for them. A platform that loads off the frame thread
/// waits for this before its first frame, so its frames match the desktop's, which reads them on frame 0 (main-24:
/// the Vita's `setFocus` a frame late and its opening sweep on frame 10, both waiting on these loads). A mask that is
/// absent or fails counts as done: the sweep reports it.
///
/// # Errors
/// When the window frame's SVG fails to read.
pub fn boot_ready(pictures: &mut impl Pictures) -> Result<bool, String> {
    let frame = message_window::svg_path(message_window::DEFAULT_FRAME);
    let frame_ready = pictures.screen(&frame)?.is_some();
    let masks_ready =
        [title::OPEN_MASK, title::CLOSE_MASK].map(|mask| !matches!(pictures.mask(mask), Ok(None)));
    Ok(frame_ready && masks_ready.iter().all(|&ready| ready))
}

/// The time of frame `frame`.
#[must_use]
pub const fn frame_time(frame: u64) -> Micros {
    frame * 1_000_000 / 30
}

/// The last frame whose time is `time` or earlier: the frame whose state the display shows at `time`.
#[must_use]
pub const fn frame_at(time: Micros) -> u64 {
    // [`frame_time`] rounds down, so frame 226 starts at 7,533,333 us, not 7,533,333.3: count up to `time`'s last us.
    ((time + 1) * 30 - 1) / 1_000_000
}

/// What a device's frame loop does with `frame` when `elapsed` has passed on its clock since frame 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pace {
    /// The frame is more than half a frame early: wait this long, then step and draw it.
    Wait(Micros),
    /// The clock is more than half a frame past the frame's time: step it without drawing, to catch up.
    Skip,
    /// The clock is within half a frame of the frame's time: step and draw it.
    Draw,
}

/// Half a frame, the most a drawn frame's time is off the clock.
const HALF_FRAME: Micros = 1_000_000 / 60;

/// What to do with `frame` after `elapsed`: the frame drawn is within half a frame of the clock.
///
/// The PC's engine evaluates every tween at the wall clock (`timeGetTime`), with no cap after a stall, so frames the
/// clock has passed are stepped, not drawn. The half frame's slack lets a display that flips every second vblank at
/// 59.94 Hz set the pace: it falls a frame behind the clock every 33 s, and only then does a frame go undrawn.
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

/// A device's frame clock: each frame comes due 1/30 s after the one before, from the frame it started at, on a device
/// clock in microseconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clock {
    /// The frame the clock started at and the device time it started. The device clock counts from the app's launch, so
    /// a save's frame 0 lies before its zero.
    first: u64,
    started: Micros,
    next: u64,
    /// The device time the last frame's wait ended: its work starts there.
    woke: Micros,
}

/// The most device time a frame's unmeasured work (text, submit, the display's wait, logs) takes.
///
/// A longer jump of the clock between two frames that the frame's measured work does not explain is a suspend the clock
/// counted.
pub const SUSPEND: Micros = 1_000_000;

impl Clock {
    /// A clock at `frame`'s time at device time `now`: a save's frame starts it there.
    #[must_use]
    pub const fn start(frame: u64, now: Micros) -> Self {
        Self {
            first: frame,
            started: now,
            next: frame,
            woke: now,
        }
    }

    /// What to do with `frame` at device time `now` ([`pace`]), after the last frame's measured work (its step and loads)
    /// took `worked` us. A frame the engine jumped to restarts the clock at it, and so does a suspend: a jump of the clock
    /// that `worked` leaves more than [`SUSPEND`] unexplained, whether or not the resume was heard yet.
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

    /// The device came back from a suspend: the next frame restarts the clock, so the story goes on from the frame it
    /// slept on, its sound with it, whether or not the device clock counted the sleep.
    pub const fn resumed(&mut self) {
        self.next = u64::MAX;
    }
}

/// The first frame whose time is `time` or later.
#[must_use]
pub const fn first_frame_at(time: Micros) -> u64 {
    (time * 30).div_ceil(1_000_000)
}

/// The frame a `ms` timed wait issued on `frame` resumes on: the first frame at or after the wait's end in engine time,
/// so no wait gains the rounding of a whole 33 ms frame.
#[must_use]
pub fn timed_wait_end(frame: u64, ms: u32) -> u64 {
    first_frame_at(frame_time(frame) + Micros::from(ms) * 1000).max(frame + 1)
}

/// Carries out a title button's `MalieSystem.setFlag("f", f)` then `MalieSystem.playLabel(label)`: `r_0` runs the
/// prologue when `f` is 0 and the story otherwise.
///
/// # Errors
/// When the script has no variable `f` or no label `label`.
pub fn play(vm: &mut Vm<'_>, exec: &Exec, label: &str, f: u32) -> Result<(), String> {
    let address = exec
        .variable("f")
        .ok_or("exec.dat has no variable f")?
        .address;
    vm.set_variable(address, f)
        .map_err(|error| error.to_string())?;
    vm.start_label(label).map_err(|error| error.to_string())
}

/// Runs at most this many budgets of `main` to find its title point.
const TITLE_POINT_RUNS: u32 = 16;
/// What `System_GetResult` returns right after a scenario's end (reference trace seq 70137).
const SCENARIO_END_RESULT: u32 = 1;

/// Takes a scenario's end as the PC does: `MALIE_END` never returns, and the script goes back to `main@title`.
///
/// The script continues at `main@title`'s `System_GetResult` after message 157, which returns
/// [`SCENARIO_END_RESULT`] once. `main` then sends 157 again and opens the title (research/title-flow.md). The point is found by running a fresh `main` to its message 157, so a
/// loaded game, which never passed it, returns the same way. Variable memory stays, so `g_pro` set by the prologue
/// survives. Returns the value the next `System_GetResult` hands the script.
///
/// # Errors
/// When `main` does not reach message 157.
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

/// Where the platform's resources come in: pictures by script name, made drawable.
///
/// Each call is request-then-poll: the first call queues the load, and every call returns `Ok(None)` until the
/// result is resident, so the frame step never waits on a load (architecture §3.2).
/// Why a mask cannot be had.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MaskError {
    /// No archive holds it: the script names a mask that does not exist (a typo such as `masuk7`), and the PC draws a
    /// plain crossfade.
    Absent,
    /// It exists but could not be read or decoded, and why.
    Failed(String),
    /// A skip passes the picture it reveals, so the mask was never asked for.
    Passed,
}

pub trait Pictures {
    /// The full-screen layer for picture `name` once every tile is resident.
    ///
    /// # Errors
    /// When the picture cannot be found, read or decoded.
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String>;

    /// The transition mask `name` once resident.
    ///
    /// # Errors
    /// [`MaskError::Absent`] when no archive holds the mask, else [`MaskError::Failed`] when it cannot be read or
    /// decoded.
    fn mask(&mut self, name: &str) -> Result<Option<Mask>, MaskError>;

    /// Character `name` in `dress` showing `expression` once every tile is resident, placed as its picture SVG
    /// places it on the page.
    ///
    /// # Errors
    /// When the picture cannot be found, read or decoded, or the platform does not draw characters yet (the
    /// default; `vita-app` has no character packs yet).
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

    /// The text of screen SVG `path` (an archive path below `data/`, such as `screen/title/title.svg`) once read.
    ///
    /// # Errors
    /// When the file cannot be found or read, or the platform does not draw screens yet (the default).
    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        Err(format!("screen {path}: not drawn on this platform yet"))
    }

    /// Screen SVG `path` as `edit` leaves it, once read and parsed: the default parses [`Pictures::screen`]'s text on
    /// the calling thread; a platform that loads off the frame thread parses there.
    ///
    /// # Errors
    /// As [`Pictures::screen`], or when the text does not parse.
    fn dialog(
        &mut self,
        path: &str,
        edit: dialog::Edit,
    ) -> Result<Option<&'static dialog::Parsed>, String> {
        self.screen(path)?
            .map(|text| dialog::parsed(path, edit.apply(text)))
            .transpose()
    }

    /// Asks for [`Pictures::dialog`]'s screen before one opens on it: whether it needs no more asking. A platform that
    /// reads it on the calling thread, the default, has nothing to gain and reads nothing.
    fn dialog_ahead(&mut self, _path: &str, _edit: dialog::Edit) -> bool {
        true
    }

    /// A screen's picture `path` (a DZI below `data/`) scaled to one unit wide at the origin, once every tile is
    /// resident.
    ///
    /// # Errors
    /// When the picture cannot be found, read or decoded, or the platform does not draw screens yet (the default).
    fn screen_picture(&mut self, path: &str) -> Result<Option<Layer>, String> {
        Err(format!(
            "screen picture {path}: not drawn on this platform yet"
        ))
    }

    /// A screen's movie `path` (a `WebM` below `data/`) at its own size at the origin, playing once, once resident.
    ///
    /// # Errors
    /// When the movie cannot be found, read or decoded, or the platform does not draw screen movies (the default).
    fn screen_movie(&mut self, path: &str) -> Result<Option<Layer>, String> {
        Err(format!("screen movie {path}: not drawn on this platform"))
    }

    /// How story picture `src`, its query included, is drawn: [`Found::Svg`] when it is an SVG the flat
    /// [`Pictures::picture`] path does not read (animated, several elements, or a template), once read and parsed
    /// (`None` until then). A page waiting for its pictures asks on every frame, so the platform keeps the parse. The
    /// default leaves every picture to [`Pictures::picture`].
    ///
    /// # Errors
    /// When the picture's file cannot be read.
    fn story_svg(&mut self, _src: &str) -> Result<Option<Found>, String> {
        Ok(Some(Found::Flat))
    }

    /// A story SVG's image `path` (an archive path as its href names it, `.png` standing for the picture search
    /// order's `.svg`, `.png` then `.dzi`) scaled to the unit square at the origin, once every tile is resident.
    ///
    /// # Errors
    /// When the picture cannot be found, read or decoded, or the platform does not draw story SVGs yet (the default).
    fn story_picture(&mut self, path: &str) -> Result<Option<Layer>, String> {
        Err(format!(
            "story picture {path}: not drawn on this platform yet"
        ))
    }

    /// Has a texture made of a `width` x `height` RGBA picture the caller owns, such as a save slot's thumbnail, which
    /// [`Pictures::uploaded`] gives once it is made and the caller [`Pictures::free`]s. Making one costs the Vita 78 ms,
    /// so its decode worker does. The texture is the PC's for a picture it uploads whole (`codec::tiles::whole`): sides
    /// the next powers of two, the texels past the picture repeating its edge, and a second level, the 2x2 box,
    /// sampled trilinearly.
    fn upload(&mut self, _width: u32, _height: u32, _rgba: &[u8]) -> Upload {
        Upload(0)
    }

    /// The texture of `upload`, `None` while it is made.
    ///
    /// # Errors
    /// When the platform cannot hold it, or does not draw screens yet (the default).
    fn uploaded(&mut self, _upload: Upload) -> Result<Option<TextureId>, String> {
        Err("an upload: not drawn on this platform yet".to_owned())
    }

    /// Frees the texture of `upload`, or drops the upload before it is made.
    fn free(&mut self, _upload: Upload) {}

    /// Marks the calls that follow, until the next call with `false`, as lookahead requests: the platform may
    /// refuse a new one that would exceed its byte budget, and pins the ones it takes until the next lookahead.
    fn look_ahead(&mut self, _on: bool) {}

    /// Whether a picture on screen still waits for the exact copy that replaces its first one, so a load's black may
    /// hold for it ([`save::LOAD_EXACT_MS`]). The default draws every picture exact from the start: none waits.
    fn exact_pending(&mut self) -> bool {
        false
    }

    /// Whether the platform bakes what [`Engine::bake_ahead`] hands out, so a page may wait for its filtered copies. The
    /// default bakes none: a page waits for none.
    fn bakes_ahead(&self) -> bool {
        false
    }
}

/// Where a lookahead run stopped.
enum Ahead {
    /// At an unanswered choice, with its enabled options.
    Choice(Vec<u32>),
    /// Where the title dialog opens: at it, or at the scenario's end, which returns to it.
    Title,
    Other,
}

/// How a story picture is drawn.
pub enum Found {
    /// Through [`Pictures::picture`].
    Flat,
    /// Resolved per frame from its SVG.
    Svg(Arc<StoryPicture>),
}

/// A picture handed to [`Pictures::upload`], by the number the platform gave it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Upload(pub u32);

/// A story SVG, parsed. Parsing costs the Vita about 2 ms a picture, so its decode worker makes it.
pub struct StoryPicture {
    /// The archive directory its hrefs are relative to.
    dir: String,
    screen: Screen,
    /// The same elements framed by the picture's `4:3` line, when it has a `.tf`.
    standard: Option<Screen>,
    hrefs: Vec<String>,
    sounds: Vec<PictureSound>,
}

impl StoryPicture {
    /// The story picture `src` names, its query filling the template `text`; `standard` is the text framed by the
    /// picture's `4:3` line, when it has a `.tf`.
    ///
    /// # Errors
    /// When the SVG does not parse.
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

/// A story picture read as an SVG: what it shows is resolved each frame from the time it showed.
#[derive(Clone)]
struct StorySvg {
    picture: Arc<StoryPicture>,
    start: Micros,
    /// Set by a load: the SVG stands at the cell it showed then (saves-6: after a PC boot from a save, `r_1_1_d`'s
    /// `noise` held one of its three flips for 25 s, the flip it showed at the save, while the unbroken run cycled).
    stands_at: Option<Micros>,
    /// Each image href with its picture in the unit square.
    pictures: BTreeMap<String, Layer>,
    /// The `<a:audio>`s not yet played: each plays on the first frame whose clock, from `start`, passes its `begin`,
    /// as the PC plays one on the tick whose clock steps past it (`0x633121`). That clock counts wall time from the
    /// layer's first drawn frame (`0x62f3f0`; moving-5 s001: each new SVG's first update reads 0 s).
    sounds: Vec<PictureSound>,
}

/// A story SVG's `<a:audio>`: its archive path and its `begin` in seconds.
#[derive(Clone)]
struct PictureSound {
    path: String,
    begin: f32,
}

/// A story layer: its picture as placed on the page, moved so page point `center` lies at `position`, scaled by
/// `scale` and turned `rotate` degrees clockwise about it (the PC's layer world `0x6565c0`).
#[derive(Clone)]
struct Story {
    base: Option<Layer>,
    svg: Option<StorySvg>,
    center: [Tween; 2],
    position: [Tween; 2],
    scale: Tween,
    rotate: Tween,
    opacity: Tween,
    /// A `<layerclear>` with a time: the layer leaves as a character does, through a slot, p running 0 to 1.
    leave: Option<Tween>,
    /// A `<layer src>` with a time on a layer that showed a picture: the old picture, crossfaded into the new by the
    /// change's own progress, as a character's change (`0x51e2xx` to `0x51ed88`; script-fixes-24).
    change: Option<StoryChange>,
    /// Above that of every layer standing when it was made: the PC draws its layers in the order it made them.
    born: u64,
    /// How far its animators' clock runs ahead of the frame clock ([`Story::hurry`]): `center`, `position`, `scale`,
    /// `rotate` and `opacity` start and read on that clock.
    lead: Micros,
}

/// A story layer's picture change: the picture it showed and the change's progress, p running 0 to 1 from the frame
/// the new picture loaded. The layer's own tweens place both pictures.
#[derive(Clone)]
struct StoryChange {
    base: Option<Layer>,
    svg: Option<StorySvg>,
    progress: Tween,
    /// The `mask-src` rule picture the change runs through; none for an even crossfade.
    mask: Option<Mask>,
}

impl Story {
    /// Puts the layer's leave and its picture change at their ends, as the PC's skip shows them.
    fn end_changes(&mut self) {
        let end = |tween: &mut Tween| *tween = Tween::constant(tween.to);
        self.leave.iter_mut().for_each(end);
        if let Some(change) = &mut self.change {
            end(&mut change.progress);
        }
    }

    /// Runs the layer's animators `extra` further, as [`Camera::hurry`] runs the camera's: the PC's `<layer>` place,
    /// scale and turn are animators on the clock `0x7e56fc` too. main-33: `ka_13_13_m` 31436's 100 s pan crept on
    /// over the PC's page records under skip where ours stood at its end (16 pages); on this clock, 0.
    const fn hurry(&mut self, extra: Micros) {
        self.lead += extra;
    }

    /// The opacity tween as the frame clock reads it at `time`: moved back by the lead, or its value at `time` where
    /// it started less than the lead after the frame clock's 0.
    fn opacity_at(&self, time: Micros) -> Tween {
        self.opacity.start.checked_sub(self.lead).map_or_else(
            || Tween::constant(self.opacity.at(time + self.lead)),
            |start| Tween {
                start,
                ..self.opacity
            },
        )
    }

    /// A layer drawn as placed on the page, its centre and position both at page point `centre`.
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
        // A `<layerwait>` waits for the change as for the layer's tweens: on a PC run (script-fixes-28, r_6_6_z) it slept
        // the change's 1,000 ms from the frame the new picture loaded, up to the change's last blend frame.
        let change = self
            .change
            .as_ref()
            .map(|change| change.progress.start + change.progress.duration);
        // A `<layerwait>` waits for a story SVG's animations too: on a PC run (pictures-6, r_1_1_j) it held 838 ms,
        // until the last layer's fades ended.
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

    /// The display point `point` (the page fitted to the display) where the layer's transform at `time` shows it:
    /// moved so `center` lies at `position`, scaled by `scale` and turned by `turn` about it.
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

    /// The layer's turn at `time` in radians, clockwise on the display.
    fn turn(&self, time: Micros) -> f32 {
        self.rotate.at(time + self.lead).to_radians()
    }

    fn layers(&self, time: Micros) -> Vec<Layer> {
        self.drawn(self.base.as_ref(), self.svg.as_ref(), time)
    }

    /// What picture `base` or `svg` draws at `time`, placed by the layer's tweens.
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

/// Where a story SVG's picture, `unit` in the unit square, goes in page box `rect`, as `(scale, offset)`.
fn in_box(unit: &Layer, rect: [f32; 4]) -> ([f32; 2], [f32; 2]) {
    let size = [rect[2] - rect[0], rect[3] - rect[1]];
    (
        [0, 1].map(|axis| unit.scale[axis] * size[axis]),
        [0, 1].map(|axis| unit.offset[axis].mul_add(size[axis], rect[axis])),
    )
}

/// An old background shown in the place of one a skip passed: the filters set since are the new one's.
#[derive(Clone, Copy)]
struct StandIn {
    filter: Option<gfx::Filter>,
}

/// The `<cg>` picture under every other layer. The PC draws a picture by one rule for `<cg>` and `<layer>`, so a story
/// SVG draws each frame from the time it showed, as a story layer's does.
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

    /// What it draws at `time`, through `filter`.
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

    /// Every picture it may draw.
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

/// Picture tiles the lookahead saw coming under a filter, which [`Engine::bake_ahead`] hands out one a frame so the
/// switch waits for none; `offered` holds every pair queued, so none comes twice.
#[derive(Default)]
struct BakesAhead {
    queue: VecDeque<(TextureId, gfx::Filter)>,
    offered: HashSet<(TextureId, gfx::Filter)>,
    /// Whether the platform bakes them ([`Pictures::bakes_ahead`]), so a page may wait for its copies.
    waits: bool,
    /// How many of the queue's first bakes a page is kept off the screen for.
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

    /// Lets the pairs of `textures` be offered again.
    fn forget(&mut self, textures: &[TextureId]) {
        self.queue.retain(|(id, _)| !textures.contains(id));
        self.offered.retain(|(id, _)| !textures.contains(id));
    }

    /// Whether `bake` was handed out; one still queued counts as awaited.
    fn handed_out(&mut self, bake: (TextureId, gfx::Filter)) -> bool {
        self.offer(bake);
        let queued = self.queue.iter().position(|each| *each == bake);
        self.awaited = self.awaited.max(queued.map_or(0, |at| at + 1));
        queued.is_none()
    }
}

/// What baking a MiB of copies takes the frame's submit, in us, beside what making them takes: on the Vita 7 to 12 ms
/// (`submit_draw_us` against the bytes, run 07-skip-normal), and all of it where their blocks are kept ones.
const BAKE_DRAW_US: u64 = 12_000;

/// How much of a frame may be gone before the next bake for a page that waits, what the bakes will take the submit
/// included: the last one still ends well within the frame.
const BAKING_US: u64 = 12_000;

/// Whether a frame `elapsed` us old, with `bytes` of copies already to bake in its submit, has time for one more.
#[must_use]
pub const fn time_to_bake(elapsed: u64, bytes: usize) -> bool {
    elapsed + ((bytes as u64 * BAKE_DRAW_US) >> 20) < BAKING_US
}

/// A character on screen; `leaving` holds its previous picture, crossfaded into `shown` by `shown`'s opacity tween.
/// Without one, `shown` fades in by it.
#[derive(Clone)]
struct Chara {
    name: String,
    dress: String,
    /// The page x it stands at once its slide ends; `shown` and `leaving` are placed there.
    x: f32,
    /// Where it stands from `x`, in page x: a message 162 slide running to 0.
    slide: Tween,
    /// Its slot's draw depth, running with the slide: the PC draws the larger behind.
    depth: Tween,
    shown: Layer,
    /// Whether `shown` is the old picture of a `<char>` a skip passed: it keeps its filter until the new one shows.
    stands_in: bool,
    leaving: Option<Layer>,
    /// The page x its layer centres its pictures on, set when the layer is made.
    centre: f32,
}

impl Chara {
    /// `layer`, one of its pictures, where the slide stands at `time`.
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

/// A character's picture leaving the screen: an `OL3D` change with no new picture, so the screen shows the old at
/// 1 - p, p running 0 to 1 by `progress`.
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

/// A tween from the value `from` holds at `time` to `to` over `ms`.
fn retarget(from: &Tween, to: f32, time: Micros, ms: u32, ease: Ease) -> Tween {
    Tween {
        start: time,
        duration: Micros::from(ms) * 1000,
        from: from.at(time),
        to,
        ease,
    }
}

/// A picture change the frame step made: when its transition starts and ends, and its picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub frame: u64,
    pub end: Micros,
    pub src: String,
}

/// A picture change whose pictures were not resident when the script asked for it, so its transition started late.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LateStart {
    /// The change's number in [`Run::changes`].
    pub change: usize,
    /// The frame it started at.
    pub frame: u64,
    pub frames: u64,
}

/// What the player does, from a pad, keys, a touch screen or a mouse. Points are display pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Input {
    /// The pointer moves over the display.
    Hover { x: f32, y: f32 },
    /// A touch or a left click, on its lift.
    Tap { x: f32, y: f32 },
    /// A touch's or a left button's down, before its [`Input::Tap`]; the pointer's [`Input::Hover`]s between are its
    /// drag. Only Config's sliders take it.
    Press { x: f32, y: f32 },
    /// Up: focus back.
    Back,
    /// Down, Tab: focus forward.
    Forward,
    /// Left: a focused slider's step down, else focus back.
    Left,
    /// Right: a focused slider's step up, else focus forward.
    Right,
    /// Return, Space, Z; Cross on a Western Vita.
    Confirm,
    /// Escape; Circle on a Western Vita.
    Cancel,
    /// Opens or closes the menu: the right click; Triangle on the Vita.
    Menu,
    /// Skips a full-screen movie: Shift+Ctrl on the PC, as its skip keys; never a click, Return or Escape
    /// (research/pc-reference-hooks.md "What ends the movie wait").
    Skip,
    /// L on the Vita, `PageUp` on the desktop: a paged screen's previous page.
    PagePrev,
    /// R on the Vita, `PageDown` on the desktop: a paged screen's next page.
    PageNext,
    /// Hides the window at a page wait, or brings it back: Space and `H` on the PC (`0x3ec`), Square on the Vita.
    Hide,
    /// Turns auto on, and the page with it, or off: `A` on the PC (`0x41b`), Start on the Vita.
    Auto,
    /// Replays the page's voice, as the menu's Voice button: `V` on the PC (`0x41a`), Select on the Vita.
    Voice,
    /// A menu button's command with no menu opened, at a page wait or a choice: the PC's `S`, `L`, `C`, `T`, `B`, `F8`,
    /// `F9` and `F10` (research/controls.md).
    Shortcut(menu::Command),
    /// One wheel notch away from the player: the backlog's step back.
    ScrollUp,
    /// One wheel notch toward the player: turns a shown page, and nothing while the window is hidden (main-15); the
    /// backlog's step forward.
    ScrollDown,
}

impl Input {
    /// A scripted input line, `<frame> <input>`: `confirm`, `cancel`, `back`, `forward`, `left`, `right`, `skip`, `menu`,
    /// `pageprev`, `pagenext`, `hide`, `auto`, `voice`, `hover <x> <y>`, `press <x> <y>` or `tap <x> <y>` in display pixels.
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

    /// Whether a focus step goes forward: Forward and Right; Back and Left go back. Left and Right step the focus
    /// everywhere but on Config's sliders.
    #[must_use]
    pub const fn forward(self) -> bool {
        matches!(self, Self::Forward | Self::Right)
    }

    /// Every [`Input::parse_line`] line of `text`, blank lines skipped.
    ///
    /// # Errors
    /// When a line is not an input line.
    pub fn parse_script(text: &str) -> Result<Vec<(u64, Self)>, String> {
        text.lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| Self::parse_line(line).ok_or_else(|| format!("not an input line: {line}")))
            .collect()
    }
}

/// How key waits resume.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// On the next frame, so headless traces stay comparable.
    #[default]
    Compare,
    /// When the reader advances ([`Input::Confirm`] or [`Input::Tap`]).
    Play,
}

/// What a key wait waits for before the script resumes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReaderWait {
    None,
    /// The segment being revealed to show whole: compare mode resumes a frame later.
    Reveal,
    /// The reader's advance: play mode resumes on it.
    Advance,
}

/// Why a run stopped.
#[derive(Debug, PartialEq, Eq)]
pub enum End {
    Script,
    /// The title's End answered yes, once the screen has faded to black: the player leaves the game.
    Quit,
}

/// What a yes/no box's Yes does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ask {
    /// The title's End: the player leaves the game.
    Quit,
    /// The menu's Title: the story returns to the title as a scenario's end does.
    Title,
    /// The Save screen's pick of a filled slot: Yes saves over it.
    Overwrite(saves::slot::Slot),
    /// A notice with one button: its answer does nothing.
    Notice,
    /// The menu's quick load: Yes loads the slot.
    QuickLoad(saves::slot::Slot),
    /// The Save screen's comment box: either answer saves, with the comment the box gives.
    Comment(saves::slot::Slot),
    /// `SkipMode` `auto` on reaching read text (`0x64f4e0`): Yes jumps to the next choice.
    NextChoice,
}

/// The most characters a save comment holds: `SaveCommentLength`, which data4's `malie.ini` leaves unset, so the
/// PC's `0x4ef9a0` takes its default, 20, and holds any value to at most 20.
const COMMENT_LIMIT: usize = 20;

/// The menu's quick slot: the PC writes `Quick Save 1` (screens-8 run 1).
const QUICK_SLOT: saves::slot::Slot = saves::slot::Slot {
    kind: saves::slot::Kind::Quick,
    number: 1,
};

/// The notice a failed save or system file write opens: our own line, as the PC's table has none (gaps-1).
pub const UNWRITTEN: &str =
    "Could not save: the memory card is full or cannot be written. The earlier save is kept.";

/// The notice a boot opens when neither the system file nor the one before it reads: ours, as the PC says nothing.
pub const UNREAD_SYSTEM: &str = "Your settings and reading progress could not be read and start over. Your saves are not affected.";

/// The notice a load opens when the picked save's file does not read: ours, as the PC says nothing.
pub const UNREAD_SAVE: &str =
    "This save cannot be read: its file is damaged or from another version of the game.";

/// The notice Quick Load opens when the newest quick save does not read: no older one loads in its place.
pub const UNREAD_QUICK: &str = "The newest quick save cannot be read: its file is damaged or from another version of the game.";

/// A screen readied before it opens.
enum Prepared {
    File(FileScreen),
    Config(config_screen::ConfigScreen),
    Backlog(Option<dialog::Dialog>),
}

/// What the menu's quick buttons and a shown choice leave for the next [`Engine::file_io`].
#[derive(Debug)]
enum Quick {
    /// The menu's button, and when it was pressed: the notice's timer runs from it.
    Save(Micros),
    /// The menu's button: ask before loading.
    Ask,
    /// The question's Yes, and when its black started: the slot loads once the black is whole, as the Load screen's
    /// pick does (files-8: `begin fade out 500` on the frame after the box's close, linear, then `loadgame`).
    Load(saves::slot::Slot, Micros),
    /// A shown choice's auto save: once its options' fade in has ended, or a pick came first, the first
    /// [`Engine::file_io`] asks for the frame, and the next one, once the platform captured it, saves.
    Auto {
        asked: bool,
        /// The choice still open, as a pick made before the save was written left it: the PC's save holds it so
        /// (leftovers-7 run g2: Return 264 ms after message 117, the file about 330 ms on, its boot shows the options
        /// again).
        picked: Option<Box<saves::Save>>,
    },
}

/// Who hears how the store's writes on their way ended ([`Engine::settle_writes`]).
#[derive(Clone, Copy, Debug)]
enum Unsettled {
    /// The menu's quick save, pressed then: a notice, saved or not.
    Quick(Micros),
    /// The Save screen's pick: its page is read again, with a notice when it failed.
    Picked,
    /// The player asked for none: a notice when one fails, once.
    Unasked,
}

/// How the pointer or a touch rests, for the over it ends once still for [`POINTER_IDLE`].
#[derive(Clone, Copy, Debug)]
enum PointerRest {
    /// None yet, or hidden since it stood still.
    Hidden,
    /// Held down, from its [`Input::Press`] to its lift: what it holds is not let go.
    Down,
    /// Up, its last move or lift at this time.
    Since(Micros),
}

/// The script variable a replay sets to 1 while it plays (`0x6486c0`).
const SCENE_FLAG: &str = "s_scene";
/// How long after the last change Config's items are written while its screen stays open.
const CONFIG_WRITE_AFTER: Micros = 2_000_000;
/// Config's crossfade in over the title, in ms (leftovers-13 run w1, `mask_tick` time 0.3).
const CONFIG_OVER_TITLE_MS: u32 = 300;
/// A replay's way back to Extra: `<effect class='overlap' mask='center1' time='1.0'>` (`0x571f91`).
const RESTORE_MASK: &str = "center1";
const RESTORE_MS: u32 = 1_000;

/// The menu's Title prompt: `translation.csv` row 12 (screens-11, matched by length).
const TITLE_PROMPT: u64 = 0x6ae4_28f9_9475_eedc;
/// The menu's Title prompt inside a scene's replay: row 13, the second message of `0x7bd2d8` (the first is row 12),
/// which the confirm `0x61f4bd` picks while `0x6486f0` says a scene replays (vita-checks-5: both keys hashed from the
/// exe's literals).
const REPLAY_TITLE_PROMPT: u64 = 0x43ed_93b1_3623_cdd7;

/// The screen's fade to black after End's yes (screens-6 run 1: `begin fade out 500` 519 ms after `App_EndModal 6`, the
/// box's 500 ms close and a frame, then `App_EndModal 0` 495 ms on).
const QUIT_FADE: Micros = 500_000;

/// What follows a label's name in the names of its marks for the pages of the version played instead of a cut and, in a
/// label that holds 18+ pages too, for the pages both ways show.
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
    /// What the skip does to the timed or layer wait now running.
    wait_skip: WaitSkip,
    /// The title dialog's `showLogo` while it runs.
    pub logo: Option<Logo>,
    /// The title dialog's opening or closing sweep: the script and input wait for it.
    pub dialog_sweep: Option<Sweep>,
    /// The title dialog while it waits for a press.
    pub title: Option<TitleScreen>,
    /// End's yes/no box over the title: the title draws on under it and takes no input.
    pub yes_no: Option<YesNo>,
    /// The Save and Load screen, and the page it waits for [`Engine::file_io`] to read.
    pub file: Option<(FileScreen, Option<u32>)>,
    /// The page the Save and Load screen last showed: it opens there again, as the PC's does (files-18 run 4, 74249
    /// ms). It lives with the run, not in a save: the first open of a process shows page 1.
    file_page: u32,
    /// The Config screen, over the story.
    pub config: Option<config_screen::ConfigScreen>,
    /// When the preview's sound stops after Config closed under it: at the end of the close ([`config_screen::CLOSE_FADE`]).
    preview_tail: Option<Micros>,
    /// The screen the closing menu leads to, readied over its close fade so that its open frame only draws.
    prepared: Option<Prepared>,
    /// The menu's pictures, asked for from the first page wait on.
    menu_ahead: Option<menu::Ahead>,
    /// The art of the window's marks; `None` where the platform wants none, as a run compared with the PC.
    marks_art: Option<marks::Art>,
    /// A press that saves the display's frame as a thumbnail, held for the one frame the marks take to leave it.
    unmarking: Option<Input>,
    /// The Extra screen, over the title.
    pub extra: Option<extra_screen::ExtraScreen>,
    /// The Story screen over the title.
    pub story_screen: Option<story_screen::StoryScreen>,
    /// The route dialog, over the title.
    pub route_screen: Option<route_screen::RouteScreen>,
    /// The scene tab's row a replay plays, while it plays: the PC's flag `0x88f3f4`, read by `0x6486f0`.
    pub replaying: Option<usize>,
    /// What the open yes/no box asks.
    asking: Ask,
    /// The frame a write the player did not ask for (the auto save, the system file) failed and said so; held until
    /// one succeeds, so a full card tells once rather than at every choice.
    told_unwritten: Option<u64>,
    /// The store's writes on their way, and who hears how they ended.
    unsettled: Option<Unsettled>,
    /// The comment the comment box gave, for the Save screen's next save.
    comment: Option<String>,
    /// A quick save or load the menu asked for, done by the next [`Engine::file_io`].
    quick: Option<Quick>,
    /// Whether the store holds a quick save, once [`Engine::file_io`] has looked: the menu's Q.LOAD is grey without one.
    quick_saved: Option<bool>,
    /// Set by the input that opens the menu, while the display still holds the story's frame: the platform captures
    /// that frame for a save's thumbnail before the next step, then clears it.
    pub wants_thumbnail: bool,
    /// The open backlog.
    pub backlog_screen: Option<backlog_screen::Open>,
    /// Which open of the process the backlog's next is.
    backlog_opening: backlog_screen::Opening,
    /// The reader hid the window at a key wait ([`Input::Hide`]): the next hide, click or confirm brings it back.
    reader_hidden: bool,
    /// Which pad map the reader follows, set by the platform.
    pub pad: Pad,
    /// The touch down at the reader under [`Pad::Vita`], for its gestures; on any pad, a button held through a load.
    touch_down: Option<Touch>,
    /// Where the pointer's last move left it; a touch never moves it.
    pointer: Option<(f32, f32)>,
    pointer_rest: PointerRest,
    /// The menu over a page wait: the script waits under it, and the story's tweens, sounds and movie run on.
    pub menu: Option<Menu>,
    /// When the screen's fade to black after End's yes started.
    quitting: Option<Micros>,
    /// What the key wait the script holds at waits for.
    reader_wait: ReaderWait,
    /// The focused option of the open choice, an index into [`Engine::choice`]: none until the first cursor press.
    pub choice_focus: Option<usize>,
    /// The open choice as drawn, with the option under the pointer.
    pub choice_screen: ChoiceScreen,
    back: Option<Back>,
    /// The filters `MALIE_CGFILTER` and `MALIE_CHARFILTER` last set: on the `<cg>` picture and on each character.
    cg_filter: Option<gfx::Filter>,
    /// Set while the background is the old picture of a `<cg>` a skip passed ([`Engine::pass_picture`]).
    stands_in: Option<StandIn>,
    /// `MALIE_CGFILTER`'s `blur` amount: the `<cg>` picture is shown as its [`scene::filter::blurred`] copy.
    cg_blur: Option<f32>,
    /// The shown `<cg>` picture's script name, which a blur set or clear swaps for its copy.
    cg_src: Option<String>,
    chara_filter: Option<gfx::Filter>,
    bakes: BakesAhead,
    /// Keyed by `id`, then `parent`, as the PC keys its layers by both (`0x64dfb6`, `0x64dfcb`).
    stories: BTreeMap<(String, Option<String>), Story>,
    /// Drawn in arrival order.
    charas: Vec<Chara>,
    /// Characters a `<charclear>` took off, fading out over the characters.
    exits: Vec<Exit>,
    /// Set when the script stops; later frames draw the scene as it was left.
    pub end: Option<End>,
    /// The scene commands not applied yet: the first waits for its pictures, and the rest wait behind it in order.
    held: VecDeque<Command>,
    /// The pictures the skip passes.
    passing: skip_pass::Passing,
    /// Until when `<msgframe visibility=false>` holds the commands after it and the script's stop: the PC's tag
    /// returns when the window's fade ends (`0x661df0` blocks in `0x662650`; recorder-wine-11 to 16, 6 hides, the
    /// native returns 0 ms after the fade).
    hidden_at: Micros,
    /// The start and direction of the last window show or hide traced: none at first, the window starting hidden.
    traced_fade: (Micros, bool),
    /// The commands that rebuild the screen and the music, for a save, each with the time it started.
    standing: Vec<(Command, Micros)>,
    /// How many of the first held commands come from a loaded save: applied without trace events or lateness.
    restoring: usize,
    /// The times the restoring commands started at before the save, in order.
    restore_starts: VecDeque<Micros>,
    /// How the VM last stopped, acted on once every command it issued is applied.
    stopped: Option<Stop<Wait>>,
    /// The wait the script rests at once every command it issued is applied; none from the VM's next run.
    rest: Option<Wait>,
    /// [`Engine::changes`]' length when the VM last ran.
    run_changes: usize,
    /// The message indices on the window's page, in arrival order.
    pub page: Vec<u32>,
    /// The last message of the page last emptied, with its label's offset.
    page_before: Option<(u32, u32)>,
    /// How the window places the page's text block: the last message 173's, kept across pages as the PC keeps it
    /// (`0x8912ac`).
    pub align: scene::text::Align,
    /// The page's record count and the record index of each of its click pauses (`07 06`).
    page_records: usize,
    /// The record count at the end of each of the page's messages, in [`Engine::page`]'s order.
    page_ends: Vec<usize>,
    page_pauses: Vec<usize>,
    /// The page's records before the segment being revealed, its end, and the engine time its reveal started. Each
    /// `_ms_out` reveals from the last segment's end up to the next click pause, as the PC's `0x522884` does.
    reveal_from: usize,
    reveal_to: usize,
    /// The segment's end: past `reveal_to` while a screen's end cuts it, and then the page waits for one more advance.
    segment_to: usize,
    /// The screens the page takes: none while [`Run::fonts`] are not set.
    screens: screens::Screens,
    /// Whether the shown segment was read when it showed: passing its page wait does not recolour it.
    shown_as: Segment,
    /// How many of `page_pauses` the page's `_ms_out`s have reached. Two pauses with no glyph between end two segments,
    /// the second empty (pages-12, PC run of `ma_11_11_h` 26143: an `_ms_out` with no `text_range`).
    reveal_pauses: usize,
    reveal_start: Micros,
    /// When a click completed the segment before its reveal ran out, as the PC's click does.
    reveal_cut: Option<Micros>,
    /// The advance that came between segments, held for the next one: the PC shows that segment whole as its reveal starts
    /// (reader-4 `hide4`: clicks 50, 150 and 300 ms after a page turn, each next segment's first reveal record its
    /// last).
    held_input: Option<Input>,
    /// The PC's `FontSize` the window's text lays out at: the last message 105's, or the configured one.
    pub font_size: u32,
    /// The last message 104's ms per glyph, `None` for the player's speed.
    text_speed: Option<u32>,
    /// The ms per glyph the segment being revealed took as it started (`0x650150`).
    reveal_speed: u32,
    /// Who speaks on the page, for its backlog entry: the PC keeps the last message 172 until `_ms_clear` files the
    /// entry (`0x652530`).
    pub speaker: Option<String>,
    /// The page's voice, the PC's backlog voice slot (`0x890a68`): the last voice started, kept until `_ms_clear`
    /// files the entry. The menu's Voice button replays it.
    voice_slot: Option<String>,
    /// Config's `FadeBGM` dip under a voice.
    bgm_duck: BgmDuck,
    /// Pages cleared since the platform last took them, each with the alignment and the boxes it showed with.
    pub pages: Vec<(Vec<u32>, scene::text::Align, scene::text::Boxes)>,
    /// The page on show as the last lookahead found it, then the pages it ran past, every branch's in order, so the platform
    /// can prepare their text. A page stands once for each segment that adds messages to it.
    pub ahead: Vec<scene::page::Shown>,
    /// Audio commands since the platform last took them, in script order.
    pub audio: Vec<Audio>,
    /// A load's rising starts and when they play: see [`save::LOAD_START_MS`].
    load_rises: Option<(Micros, Vec<Audio>)>,
    /// When a load's fade in from black starts ([`save::LOAD_FADE_IN`]), and the latest its black holds for exact
    /// copies ([`save::LOAD_EXACT_MS`]).
    load_black: Option<(Micros, Micros)>,
    /// A voice started since the last voice cut: a key wait's end has one to cut.
    voice_uncut: bool,
    /// The message window's look as `<msgframe>` and `<message>` last set it.
    pub window: Window,
    /// The window's frame art as drawn.
    pub message_window: MessageWindow,
    /// The running `<shake>`, if any.
    pub shake: Option<Shake>,
    /// The `<layercamera>` over the stage.
    pub camera: Camera,
    /// The running `<ef>`, if any.
    effect: Option<Effect>,
    /// Where the last frame's parts sit among the scene's layers.
    parts: Parts,
    /// The title's open after a scenario's end: the wipe to black, then the title without `showLogo`.
    back_to_title: Option<BackToTitle>,
    /// Auto mode, from the menu's Auto, and the page wait it times.
    pub auto: Auto,
    /// Skip over read text, from the menu's Skip or the skip button held.
    pub skip: Skip,
    /// What the mixer reports, set by the platform before each [`Engine::step`].
    pub sounding: Sounding,
    /// Where the last [`Engine::step`] spent its time.
    pub times: StepTimes,
    /// Where the last stepped frame's text goes in its draw list.
    pub marks: Vec<scene::Mark>,
    /// All that outlives a load: [`Engine::load`] moves it whole.
    pub run: Run,
}

/// The engine's state that outlives a load: the run's settings, its system file and its logs.
#[derive(Default)]
pub struct Run {
    /// [`translation::PATH`]'s bytes, the boxes' prompts: set by the platform before the first step.
    pub translation: Vec<u8>,
    /// Chosen by the platform before the first step.
    pub mode: Mode,
    /// The label the story's first start plays instead of `maliescenario`, as the PC recorder's
    /// `MARIE_RECORDER_LABEL` swaps `playLabel`'s name, so both sides enter a label with the same fresh state. Set
    /// before the first step.
    pub jump: Option<String>,
    /// The scene's picture changes, for the trace.
    pub changes: Changes,
    /// Picture changes the platform could not supply, with the reason.
    pub missing: Vec<(u64, String)>,
    /// How many of [`dialog::AHEAD`]'s screens are read or failed.
    dialogs_ahead: usize,
    /// Reads and writes of the saves and the system file that failed, each naming its file: the platform takes them for
    /// the log a player sends.
    pub store_errors: Vec<String>,
    /// Masks the platform could not supply; the change fades evenly instead, as the PC carries on without them.
    pub missing_masks: Vec<(u64, String)>,
    /// Masks no archive holds, by name; the change fades evenly, as the PC does.
    pub absent_masks: Vec<(u64, String)>,
    /// Changes whose transition started late, each a defect (architecture §3.4, target zero).
    pub late_starts: Vec<LateStart>,
    /// Layer and character commands applied late: frame applied, what, frames late.
    pub late_layers: Vec<(u64, String, u64)>,
    /// `malie.ini [CONFIG] CHARA<nn>`'s codes ([`config::characters`]), the voice boxes' characters: set by the
    /// platform before the first step. Empty: every voice sounds.
    pub characters: Vec<String>,
    /// The character of the voice last started, whose box sets the voice lane's volume.
    pub(crate) voice_character: Option<usize>,
    /// The character of the voice before it, which may still fade out under it: its own box sets its volume.
    pub(crate) fading_voice_character: Option<usize>,
    /// The system file as last read or written, its sections this build does not know kept.
    pub(crate) system: saves::system::System,
    /// A save, a scenario's end or the title's opening asks the next [`Engine::file_io`] to write the system file.
    pub(crate) system_due: bool,
    /// When Config last changed an item the system file does not hold yet.
    config_changed: Option<Micros>,
    /// A gallery mark not yet written: the first page wait outside a skip writes it, so no moving frame pays the write.
    seen_due: bool,
    /// The boot could not read the system file: it is not written this run.
    pub(crate) system_unread: bool,
    /// The Extra gallery's lists, `cg.csv` and `movie.csv`: set by the platform before the first step. Empty: nothing
    /// is marked seen.
    pub gallery: extra::Gallery,
    /// The segments read, for the backlog. A load gives back the save's log, as the PC's save holds its entries
    /// (backlog-11: the voice names of all the log's entries in backlog-9's quick save).
    pub backlog: backlog::Backlog,
    /// The story text's fonts, set by a platform that draws the page with them: a page too long for its frame's box
    /// then shows a screen at a time. Without them every page is one screen.
    pub fonts: Option<scene::story::Fonts>,
    /// Where auto leaves a screen under its voice, from the install: empty without it.
    pub voice_pauses: voice_pauses::VoicePauses,
}

/// What the mixer reports of its channels, for the next step.
#[derive(Clone, Copy, Debug, Default)]
pub struct Sounding {
    /// Whether the voice channel sounds, as the PC asks its slot 9 (`0x626bb0`). A voice sent and not yet open counts
    /// as sounding.
    pub voice: bool,
    /// How far that voice has played, once the mixer knows its length.
    pub voice_clock: Option<VoiceClock>,
    /// Whether the music channel sounds. A track sent and not yet open counts as sounding.
    pub music: bool,
}

/// A voice's ms played and its whole length.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoiceClock {
    pub played_ms: u64,
    pub length_ms: u64,
}

/// The two stages of the title's open after a scenario's end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BackToTitle {
    /// The wipe to black runs: its end hides the window and holds the black.
    Wiping,
    /// The title dialog opens next, skipping `showLogo`.
    Opening,
}

/// Auto mode and the clock of the page wait it turns.
#[derive(Clone, Copy, Debug, Default)]
pub struct Auto {
    /// Each page wait turns by itself (research/screens.md, "Auto's wait").
    pub on: bool,
    /// When play mode's last page wait started.
    page_wait_at: Micros,
    /// Whether the voice sounded at the first step of the last page wait; `None` until that step.
    page_wait_voice: Option<bool>,
}

/// Config's `FadeBGM`: the music dips to half while a voice plays. Each voice's start (`0x626e80` calls `0x64dbf0`)
/// takes the dip's level from where it stands down to 0 over 300 ms; it holds while the voice channel plays, then
/// rises back over 1000 ms (`0x64d5e0`, `0x64dc60`). The mixer's music lane (`0x626ac0`, kind 0) is times
/// `0.5 (1 + level)` (`0x64dcc0`) with the item on, and untouched with it off.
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

/// The reader's pad map.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pad {
    /// The PC's keys: Escape opens the menu, and the arrows do nothing at a page wait.
    #[default]
    Pc,
    /// The Vita's (research/controls.md's table): Cancel stops skip or auto, else hides the window; L opens the
    /// backlog, Left the menu; Right toggles skip and Down turns the page.
    Vita,
}

/// A touch down at the reader.
#[derive(Clone, Copy, Debug)]
enum Touch {
    /// Where and when it went down.
    Down(f32, f32, Micros),
    /// A hold used it: its lift does nothing.
    Held,
}

/// A flick's least travel along its main axis: 20 backbuffer pixels on the Android build, 15 of the Vita's display
/// (research/controls.md, `0x7586c`).
const FLICK: f32 = 15.0;

/// A touch held this long at the reader toggles auto (research/controls.md: timer id 100, about 1 s).
const TOUCH_HOLD: Micros = 1_000_000;

/// Ours: a skip button held this long skips only while held; a shorter press leaves the skip on.
const SKIP_HOLD: Micros = 500_000;

/// What the skip does to a timed or layer wait: the PC's wait call (`0x50ef80`) sets the animators' clock to the
/// wait's end (`0x50eee0`) when the skip check holds as the wait begins; a wait already running when the skip starts
/// just ends (`0x50edb0`), the clock untouched (main-37).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WaitSkip {
    Jump,
    End,
}

/// [`Skip::held`] and [`Skip::unread`] as a step saw them.
#[derive(Clone, Copy, Debug, Default)]
struct SkipButtons {
    held: bool,
    unread: bool,
}

/// Skip over read text: each read segment shows whole at once and turns, until the first unread one, a choice or a
/// press (research/screens.md, "Skip over read pages").
#[derive(Clone, Copy, Debug, Default)]
pub struct Skip {
    /// Whether the skip button is down (R on the Vita, Ctrl on the desktop), set by the platform before each
    /// [`Engine::step`]. A press turns the skip on or off (research/controls.md: R toggles skip). Held [`SKIP_HOLD`] or
    /// longer it skips until its release, a press that stopped the skip too. A press in a screen is the screen's. The PC's skip stops at the first unread segment although Ctrl
    /// is still held, and so does this one until the button is pressed again.
    pub held: bool,
    /// Whether the held skip passes unread text too, whatever Config's `SkipMode`: Shift with Ctrl on the PC. Set with
    /// [`Skip::held`].
    pub unread: bool,
    /// The buttons at the last step.
    was: SkipButtons,
    /// The skip button's press now held.
    press: Press,
    /// Whether the skip runs.
    pub on: bool,
    /// When normal skip's next page turn is due.
    due: Micros,
    /// The steps the page's pictures and waits cost normal skip, added to its turn.
    owed: Micros,
    /// What the last label or `_ms_out` under `SkipMode` `auto` showed: `auto` asks to jump on its rise to read
    /// (`0x620130`, which keeps the last value at `[0x875830]` only while the mode is `auto`).
    auto_out: Segment,
    /// How far the skip runs.
    reach: Reach,
}

impl Skip {
    /// Whether the skip runs with its button held down.
    const fn held_on(&self) -> bool {
        self.on && self.held
    }

    /// Puts normal skip's next page turn off until `due`: `marie --page-times` holds a page as long as the PC did.
    pub const fn turn_at(&mut self, due: Micros) {
        self.due = due;
    }
}

/// The skip button's press at the reader, and when it began.
#[derive(Clone, Copy, Debug, Default)]
enum Press {
    /// None is held, or a screen took it.
    #[default]
    None,
    /// It started the skip, or was held until the skip ran again: a long one ends it at its release.
    Started(Micros),
    /// It stopped the skip: held on, it starts it again.
    Stopped(Micros),
}

/// How far a skip runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Reach {
    /// To the first text it may not pass.
    #[default]
    Unread,
    /// To the next choice at the high pace, stopping at unread text: the jump `SkipMode` `auto` asks for.
    Choice,
}

/// Whether a segment's text was read before.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Segment {
    #[default]
    Unread,
    Read,
}

/// The phases of one [`Engine::step`], in microseconds of wall time.
#[derive(Clone, Copy, Debug, Default)]
pub struct StepTimes {
    /// The script's own run.
    pub vm_us: u64,
    /// Applying held commands to the scene.
    pub apply_us: u64,
    /// The commands applied.
    pub commands: u32,
    /// Of `commands`: those that put up a picture or a movie.
    pub pictures: u32,
    /// The lookahead: copies of the script run ahead, and their picture requests.
    pub ahead_us: u64,
    /// Composing the layers and the draw list.
    pub draw_us: u64,
    /// Of `draw_us`: the dialogs' sweeps and the stage's layers.
    pub stage_us: u64,
    /// Of `draw_us`: the open screens and dialogs.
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

/// The page and what it is laid out by, as the lookahead's commands change them.
#[derive(Clone)]
struct PageAhead {
    messages: Vec<u32>,
    window: Window,
    align: scene::text::Align,
    font_size: u32,
    speaker: Option<String>,
}

impl PageAhead {
    /// Applies `command`, adding the page to `pages` where a segment of it shows.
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

/// The message window's frame, whether it shows, and its text colour by the script's name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Window {
    pub frame: Option<String>,
    pub hidden: bool,
    pub color: Option<String>,
}

/// An `<ef>` effect: the PC's hard-coded builder for its `src` (0x542e90 picks one of four, ef-12), two passes over the
/// display captured at `start`, until the builder's 1 s timer ends.
struct Effect {
    passes: [Pass; 2],
    start: Micros,
}

/// One copy of the capture: each property set at the effect's start, then tweened by each later tween in turn.
struct Pass {
    alpha: Vec<Tween>,
    scale: Vec<Tween>,
    /// In the PC's world units, 600 to the display's height; negative is up.
    y: Vec<Tween>,
    blend: gfx::Blend,
}

/// Every builder ends with a 1 s tween on its first pass (0x542190), which the effect's done flag waits for.
const EFFECT_LENGTH: Micros = 1_000_000;

/// The engine frames the PC draws pass A on after the last frame before the 1 s tween's end, the script resuming on the
/// frame after them (ef-16, ef-12 run 1 frames 1407-1494: pass A at elapsed 1005 and 1014 ms, the next call at 1495).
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

    /// The pass's layer at `elapsed` from the effect's start, scaled about the picture area's centre.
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

/// The PC's effect quad spans 600 world units of the picture area's height (ef-12 run 1, `EFFECT_ef` vertices).
const EFFECT_WORLD_HEIGHT: f32 = 600.0;

/// The value of a property `tweens` drive at `elapsed`: the latest tween begun by then.
fn tweened(tweens: &[Tween], elapsed: Micros) -> f32 {
    tweens
        .iter()
        .rev()
        .find(|tween| tween.start <= elapsed)
        .map_or(0.0, |tween| tween.at(elapsed))
}

/// Appends a tween from the property's last value to `to`, `delay` after the effect's start.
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

/// Whether `<ef src>` names a builder marie plays; the PC ignores any other name.
#[must_use]
pub fn effect_built(src: &str) -> bool {
    Effect::build(src, 0).is_some()
}

impl Effect {
    /// The passes builder `src` sets up (ef-12 report, finding 1), or none for a name the PC ignores.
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

    /// The effect's layers on a frame at `time` whose tween pass two before ran at `prevprev`, bottom first: pass B
    /// until its 1 s tween ends, pass A until [`EFFECT_TAIL`] frames after that.
    fn layers(&self, time: Micros, prevprev: Micros) -> Vec<Layer> {
        let elapsed = time.saturating_sub(self.start);
        let [a, b] = &self.passes;
        let end = self.start + EFFECT_LENGTH;
        let a = (prevprev < end).then(|| a.layer(elapsed));
        let b = (time < end).then(|| b.layer(elapsed));
        a.into_iter().chain(b).collect()
    }
}

/// A screen shake of `amplitude` PC pixels from engine time `start` for `duration`, on y when `vertical`, else on x.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shake {
    pub start: Micros,
    pub duration: Micros,
    pub amplitude: f32,
    pub vertical: bool,
    /// Runs period after period until stopped: the PC builds the same three tweens again on the first update past each
    /// period's end (pictures-4, `r_6_6_i`: 0, 502 ms).
    pub looping: bool,
}

impl Shake {
    /// The displacement `elapsed` into the shake, in PC pixels: the three tweens `0x5605c0` builds over `T` =
    /// `duration`. 0 to `-amplitude` over `T/4` (easeOutSine), then to `+amplitude` over `T/2` (easeInOutSine), then
    /// to 0 over the last `T/4` (easeInSine), each in Penner's form (`0x640080`, `0x63f190`, `0x63f280`).
    /// Each tween starts from where the last one left the value: `r_1_1_b`'s first `shake?amp=20&time=0.2` draws as the
    /// PC's over 97 frames (pictures-1).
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

/// What the platform's mixer is asked to do. File names are the script's, without directory or extension.
#[derive(Clone, Debug, PartialEq)]
pub enum Audio {
    /// Sound effect `src` (`se/`) plays at play volume `volume` (1 is the PC's 100), looping with no gap when
    /// `looping`. The effect it replaces fades out over `cut_ms` (0: stops at once); this one rises from silence over
    /// `rise_ms` (see [`Command::Se`]).
    Se {
        src: String,
        volume: f32,
        looping: bool,
        cut_ms: u32,
        rise_ms: u32,
    },
    /// The music track starts `src` (`bgm/`) if given, and its play volume moves to `volume` over `fade` seconds
    /// (see [`Command::Sound`]). With `rise_ms` set, it rises from silence to `volume` over that many ms instead.
    Music {
        src: Option<String>,
        volume: Option<f32>,
        fade: f32,
        rise_ms: u32,
        /// Whether a new track starts over at its end; one that does not ends its channel there.
        looping: bool,
    },
    /// The music track fades to silence over `fade` seconds, then stops.
    MusicStop { fade: f32 },
    /// The music track holds silent where it is, `held`, or plays on from there: Extra's music tab's pause.
    MusicHold { held: bool },
    /// The music track's place now: its next hold takes it back there, so it plays on from where a pause's fade
    /// started (extra-13, 170.87 s `pasue_time`, 182.24 s `a3`).
    MusicMark,
    /// The sound effect fades to silence over `ms`, then stops.
    SeStop { ms: u32 },
    /// `malie.ini`'s `SeTest` plays once over whatever plays, itself too: Config's SE speaker.
    SeTest,
    /// Voice line `name` (`voice/`) plays at play volume 1. The engine sets `volumes`, the kind volumes with this
    /// voice's character, as it plays the line: the mixer takes them as the voice before goes aside, in one step.
    Voice {
        name: String,
        volumes: Option<audio::Volumes>,
    },
    /// The voice fades to silence over `ms`, then stops.
    VoiceStop { ms: u32 },
    /// A story SVG's `<a:audio>` at archive path `path` plays once its picture's clock passes its `begin`, on the effect channel
    /// (**assumed**: the PC's channel for it is not read).
    Picture { path: String },
    /// A screen sound plays once over whatever plays, cutting nothing (research/system-screens.md, System sounds).
    System(SystemSe),
    /// The kind volumes Config's sound sliders set: what plays takes them at once, what starts later too.
    Volumes(audio::Volumes),
    /// Config's movie preview `path` (below `data/`) sounds once from its start, its sound beside its picture, at the
    /// movies' volume.
    Preview { path: String },
    /// The preview's sound stops at once, with no fade.
    PreviewStop,
}

impl Audio {
    /// Whether it starts a sound that starts over at its end.
    #[must_use]
    pub const fn loops(&self) -> bool {
        matches!(
            self,
            Self::Se { looping: true, .. } | Self::Music { looping: true, .. }
        )
    }

    /// The channel it stops, and over how many output frames at `rate` it fades out first.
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

    /// Whether it rises from silence rather than fading from where its channel stands.
    #[must_use]
    pub const fn rises(&self) -> bool {
        matches!(
            self,
            Self::Se { rise_ms: 1.., .. } | Self::Music { rise_ms: 1.., .. }
        )
    }
}

/// The screen sounds marie's screens play, in clip order: `malie.ini`'s `[SYSTEMSE]` key names each one's file.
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

    /// The `[SYSTEMSE]` key, upper case as in the ini.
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

    /// The name the trace carries, the `<systemse src>` spelling.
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

/// Where a frame's parts sit among the scene's layers.
#[derive(Default)]
struct Parts {
    /// How many layers after the staged ones the title's start: the logo's come first.
    titled: usize,
    /// Where the menu's layers start, and how many the last step drew.
    menu: (usize, usize),
    /// Where the file screen's layers start and how many: [`Engine::scene_at`] moves them to a time.
    file: (usize, usize),
}

/// The script's VM at `main`.
fn started(exec: &Exec) -> Result<Vm<'_>, String> {
    let mut vm = Vm::new(exec);
    vm.start_label("main").map_err(|error| error.to_string())?;
    Ok(vm)
}

impl<'a> Engine<'a> {
    /// Starts at label `main` with every script global at 0, as a fresh install does, choices answered from
    /// `picks`.
    ///
    /// # Errors
    /// When the label does not exist.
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

    /// Loads a PC global save (`global.dat`) into the script's global variables, as the PC does once at startup, after
    /// the scenario loads and before `main` runs (`malie_fabula.exe` `0x63b0e1` -> `0x627fd0` -> `0x6829b0` with 1).
    /// Each record that names a global (class 3) variable fills it with at most the variable's size; other records and
    /// `s_scene` are skipped, as the PC skips them.
    ///
    /// # Errors
    /// When the save ends inside a record.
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

    /// Marks gallery name `name` seen, as drawing it would; whether it was new.
    pub fn mark_gallery_seen(&mut self, name: &str) -> bool {
        extra::mark(&mut self.run.system, &self.run.gallery, name)
    }

    /// Takes the install's table of voice pauses, the file [`voice_pauses::FILE`]: none when it is of another script.
    /// Returns whether it took it.
    pub fn take_voice_pauses(&mut self, file: &[u8]) -> bool {
        let table = voice_pauses::VoicePauses::from_bytes(file, self.exec);
        let taken = table.is_some();
        self.run.voice_pauses = table.unwrap_or_default();
        taken
    }

    /// Reads the system file from `store` and fills the script's globals from it by name, so a changed script keeps the
    /// globals it still has. Returns whether the file was missing, when the PC's `global.dat` may load in its place. A
    /// damaged file is set aside and the one before it loads. With both damaged the game starts as new, and a notice says
    /// so. A file the store cannot read (a card error, a locked
    /// folder) starts the game as new too, and is not written over for the rest of the run, so a file unreadable only
    /// for a moment is never lost.
    ///
    /// # Errors
    /// When the script cannot take a global the file holds.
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

    /// Drops the read marks and the picks that go under no story label. Builds before 2026-12-24 filed every page under
    /// `_ms_page`, the function it waits in, so such a mark tells nothing of what was read.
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

    /// The player leaves the app for the home screen or puts the device in standby: a Config change not written yet is
    /// written at the next [`Engine::file_io`], as the system may end the app there.
    pub const fn leave_app(&mut self) {
        self.run.system_due |= self.run.config_changed.is_some();
    }

    /// Config item `key`'s value: the player's, else the PC's default.
    #[must_use]
    pub fn config(&self, key: &str) -> &str {
        config::get(&self.run.system, key)
    }

    /// Whether Config's on/off item `key` is on.
    #[must_use]
    pub fn config_flag(&self, key: &str) -> bool {
        config::flag(&self.run.system, key)
    }

    /// Sets Config item `key` to `value` as the Config screen's click does. It applies at once. The system file is
    /// written once Config is closed, or [`CONFIG_WRITE_AFTER`] after the last change: a slider changes at each step,
    /// and a write a step would stall the frames on a memory card.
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

    /// Whether Config's `switch` is on, as the script's flag has it.
    fn switched_on(&self, switch: config_screen::Switch) -> bool {
        switch.flag_set(self.flag(switch.flag()))
    }

    /// Turns `switch` on or off by its flag in the script: a global, so the system file carries it from the next write
    /// and a slot's load leaves it.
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

    /// Writes the script's globals to `store`'s system file, as the PC writes its own at a save, a scenario's end, the
    /// title's opening and the end of the run. Writes nothing when the boot could not read the file.
    ///
    /// # Errors
    /// When the store cannot write it; the old file then stands.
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

    /// The run's last write of the system file: a failure is logged in [`Run::missing`], and the run still ends
    /// cleanly.
    pub fn close_system(&mut self, store: &mut impl saves::slot::Store) {
        if let Err(error) = self.store_system(store) {
            self.store_failed(format!("system file: {error}"));
        }
        store.wait();
        for error in store.take_failed() {
            self.store_failed(error);
        }
    }

    /// Lists a read or write of the store that failed, for the run's defects and the player's log.
    fn store_failed(&mut self, error: String) {
        self.run.store_errors.push(error.clone());
        self.run.missing.push((self.frame, error));
    }

    /// The script's global `name`, as `global.dat` and the system file carry them: class 3 but `s_scene`.
    fn system_global(&self, name: &str) -> Option<&format::exec::Variable> {
        self.exec
            .variable(name)
            .filter(|variable| variable.class == GLOBAL && variable.name != "s_scene")
    }

    /// Every script variable: its name, class and bytes.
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

    /// The script variable `name`'s value.
    #[must_use]
    pub fn script_variable(&self, name: &str) -> Option<u32> {
        self.vm.variable(self.exec.variable(name)?.address)
    }

    /// Whether the script's global flag `name` is set.
    fn flag(&self, name: &str) -> bool {
        self.script_variable(name).is_some_and(|value| value != 0)
    }

    /// Whether a first boot's prologue has yet to reach its end, where the script sets `g_pro`: until then the PC refuses
    /// Title, the jump to the next choice and the Load screen's Save tab (`0x61eb70`, read at each use, so neither a load
    /// nor a new start changes it). A script without the flag refuses nothing.
    fn in_first_prologue(&self) -> bool {
        self.script_variable("g_pro") == Some(0)
    }

    /// The lengths of the engine's own lists that live across pages, as `name n` pairs, for a long run's leak check.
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

    /// The enabled options of the choice the script waits on, until [`Engine::answer`] picks one.
    #[must_use]
    pub fn choice(&self) -> Option<&[u32]> {
        self.natives.unanswered.as_deref()
    }

    /// Answers the open choice with option `picked`, as the player's pick does: the options fade out with `picked`
    /// focused, and the script resumes once the fade ends, 0.5 s on.
    ///
    /// # Errors
    /// When no choice is open or `picked` is not one of its enabled options.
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

    /// The open choice's place in the script: its label and its bytes past the label's start, which stand when a splice
    /// moves the label.
    fn choice_place(&self) -> Option<(String, u32)> {
        let label = self.label()?;
        Some((
            label.name.clone(),
            self.story_ip(self.vm.call_ips()) - label.offset,
        ))
    }

    /// The open choice's enabled options as the screen draws them, those picked before marked under Config's
    /// `EnableReadColor`.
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

    /// A speaker button's press (`0x580040`): it first stops the preview playing (`0x581410`), and a press on the movie
    /// speaker ends there; else the speaker plays its test.
    fn test_speaker(&mut self, speaker: config_screen::Speaker, sink: &mut impl Sink) {
        let stopped = self
            .config
            .as_mut()
            .is_some_and(config_screen::ConfigScreen::stop_preview);
        if stopped {
            self.play(Audio::PreviewStop, sink);
        }
        match speaker {
            // Sound 0 by `0x6262a0` leaves no handle, so the button never shows on (`0x5801f0`).
            config_screen::Speaker::SystemSe => self.play(Audio::System(SystemSe::Ok), sink),
            // reader-10, reader-11 (`snd`, `spk` runs): each press plays the effect once on a buffer of its own at the
            // effects' volume, over a press before it, which sounds on to its end: nothing holds it, so nothing
            // stops it and the button never shows on.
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

    /// Config's preview stops at its own end, its sound with it; the sound of one Config closed under stops at the
    /// close's end.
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

    /// Config's share of an input: its sound, its command, and the knob under the pointer after it.
    fn config_input(&mut self, input: Input, sink: &mut impl Sink) {
        let Some(screen) = &mut self.config else {
            return;
        };
        let previewing = screen.previewing();
        let (sound, command) = screen.input(frame_time(self.frame), input, &self.run.system);
        // A tab's change stops the preview at once.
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

    /// `mouseover` for a button that comes under a pointer standing still: a Config tab switch's new page, the
    /// comment box's open.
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

    /// Config's knob under the pointer, the input's and the held track's values in: `mouseover` on its arrival.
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

    /// The screen a tap goes to and every place on it a tap takes, in the order [`Self::input`] asks the screens: an id
    /// and its hit box in display pixels.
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

    /// The PC hides its own cursor once the pointer has stood still in the window over 2,000 ms (`0x53d414`, then
    /// `0x61fe60` hides widget `0x1c4`), and every over under it ends at once (main-8 run `touch`: OUT 2,054 ms after the
    /// last move, cut in one frame); the next move shows it again (`0x61fe10`, `WM_SETCURSOR`). Ours moves the pointer
    /// off the display then, one place for every screen, a touch's as a mouse's; never while it is down, when the move
    /// would drag what it holds.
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

    /// Takes one input before the next step: the title's buttons, the open choice's focus and pick, or the reader's
    /// advance at a key wait in play mode. Elsewhere input is ignored.
    ///
    /// # Errors
    /// When a pressed button's label does not exist.
    pub fn input(&mut self, input: Input, sink: &mut impl Sink) -> Result<(), String> {
        if let Input::Hover { x, y } = input {
            self.pointer = Some((x, y));
        }
        // The Vita's finger is gone without a lift, as after a stay in the background: it holds and taps nothing.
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
        // A lift ends the touch's gestures wherever it goes: a screen's tap or a three-finger hide.
        let touch = if matches!(input, Input::Tap { .. } | Input::Hide) {
            self.touch_down.take()
        } else {
            None
        };
        // Off the Vita only a button held through a load leaves a touch: its lift is no click, and a new press ends it.
        if self.pad != Pad::Vita {
            if matches!(input, Input::Press { .. }) {
                self.touch_down = None;
            }
            if matches!(touch, Some(Touch::Held)) {
                return Ok(());
            }
        }
        // The PC takes no input from a load's start until its fade in has ended (`0x50a990` with 0, then with 1).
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
            // The PC's quick save plays its `ok` as it saves: refused over a film, it is silent (film-menu `o3`).
            let refused = over_a_film && menu.leads_to() == Some(menu::Command::QSave);
            if let Some(sound) = sound.filter(|_| !refused) {
                self.play(Audio::System(sound), sink);
            }
            return Ok(());
        }
        self.reader_input(input, touch, sink)
    }

    /// The reader's input, at a page wait, a choice, a movie or the title.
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
        // The PC's cancel (`0x3f2`, Escape; the Vita's Circle) ends a running `<wait>` silently through the gate its skip
        // passes text by, and when the gate holds it does nothing at all (`0x53c5f0`). A click reaches no `<wait>`: only
        // this, the held skip key and a load end one early (the three callers of `0x50ed80`, and `0x50edb0`).
        if input == Input::Cancel && !self.skip.on && matches!(self.rest, Some(Wait::Time(_))) {
            if self.may_pass_segment() {
                self.resume_at = Some(self.frame);
            }
            return Ok(());
        }
        let cancel_hides =
            self.pad == Pad::Vita && input == Input::Cancel && !self.skip.on && !self.auto.on;
        // reader-4 `hide4`: a hide during a reveal hides the window as at the page wait, and the reveal runs on.
        // reader-5 `hide7`: H at a choice hid the window with `check` (`PSP_HIDE`), and a click brought it back
        // without picking.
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
        // Ours: the PC has no key for it; the Vita's pad opens it with Up at a page wait, silent as the menu's button.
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
            // As the menu's Skip: none starts over an unread film.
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

    /// The reader's commands: auto, the voice again, the menu and a shortcut to one of its buttons. Returns whether `input`
    /// was one.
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
            // PC main-14 `cescape`: Escape at an open choice played `check` and opened the menu, as at a page wait.
            let at_choice = self.choice().is_some() && input != Input::Left;
            let saves = self.at_page_wait() || at_choice;
            // A right click opens none over a film (film-menu `o1`); the Vita has Triangle alone for it.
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
            // Over a film the PC's `T` and `E` play `error` and `L` opens Load (film-last `film-a`, `film-l`).
            if saves || self.at_film() {
                self.wants_thumbnail = saves;
                self.run_command(command, frame_time(self.frame), sink);
            }
            return true;
        }
        false
    }

    /// What a press does while the skip runs: it stops it and does nothing more. True when the press was the skip's.
    fn press_in_skip(&mut self, input: Input, sink: &mut impl Sink) -> bool {
        if !self.skip.on {
            return false;
        }
        // PC main-15 `buttons`: the menu's skip at an open choice, then Escape: `check` and no menu.
        if self.choice().is_some() {
            if input != Input::Cancel {
                return false;
            }
            self.skip.on = false;
            self.play(Audio::System(SystemSe::Check), sink);
            return true;
        }
        // No press stops the jump to the next choice: only its own end does (`0x64f820`'s callers; reader-12 `press`: a
        // click on page 85 of the 95 it ran left it running).
        if self.skip.reach == Reach::Choice {
            return true;
        }
        // The skip button's own press is [`Skip::held`]'s edge, which turns the skip off in the step. The Vita's R
        // sends a screen's `PageNext` with it, no press of its own at the reader.
        let skip_button =
            input == Input::Skip || (input == Input::PageNext && self.pad == Pad::Vita);
        if skip_button || matches!(input, Input::Hover { .. }) {
            return false;
        }
        self.skip.on = false;
        // The touch or click that stopped it does nothing more as it lifts.
        if matches!(input, Input::Press { .. }) {
            self.touch_down = Some(Touch::Held);
        }
        // Escape leaves skip with sound 6, as it leaves auto (`0x53c5f0`); another press is assumed silent.
        if input == Input::Cancel {
            self.play(Audio::System(SystemSe::Check), sink);
        }
        true
    }

    /// A move onto the frame's `close_btn` plays `mouseover`.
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

    /// A click on the frame's `close_btn` at the page wait turns the page and holds a hide for the next segment: the PC's
    /// window hid with `check` at the next `_ms_out` (reader-4 `hide4`). True when `input` was that click.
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

    /// Extra's input: a tab's change fades the new page in, and its close sweeps back to the title, Extra focused,
    /// with the title's track again.
    /// The Vita's front-panel gestures at the reader (research/controls.md): a touch that ends a flick away is auto,
    /// skip, the backlog or the menu for left, right, up or down, by its main axis; a touch a hold used is eaten.
    /// Every other input passes as it is. `touch` is the touch a lift ends.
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

    /// A touch held [`TOUCH_HOLD`] at the reader toggles auto, and its lift does nothing more.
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

    /// The reader's auto key. Under auto the PC's `A` leaves it with `check`, at a page and over a story film, whose next
    /// page then waits (film-keys `auto`, `auto-page`). With auto off, `A` over a film leaves it off: the page after it
    /// stood 128 s (early-free `a1`).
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

    /// The window the reader hid comes back on a hide, a click, a confirm or a cancel, with `check` over the window's
    /// 300 ms easeOutSine, and that input does nothing more (reader-1 `hide1`: the page turned only on the next click;
    /// reader-2 `hide2`: Escape brings it back with `check`, A and Right do nothing while hidden; reader-3 `hide3`: a
    /// right click brings it back with `check` and opens no menu, Up does nothing).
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

    /// Replays the scene tab's row `row` as the PC's pick does (`0x4f62b0` -> `0x648610`): Extra and the title close,
    /// `s_scene` is set to 1 and the row's label starts as New Game starts its own. A label the script lacks plays
    /// `error` and leaves Extra open. The PC then opens an `mb_yes` box too; no pick reaches it, as the script has all 14
    /// labels of `scene.csv`.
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

    /// Starts `label` as New Game starts its own: `ok`, the title's track out, the title and the screen over it closed.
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

    /// What the title goes by. A script without the side stories (`data4`'s own, as an older
    /// install's `game.dat` holds) has no Story button.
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

    /// Opens the Story screen: silent as Extra (its `onClick` is the same bare `openDialog`), but the title's track plays
    /// on: the dialog asks for it (`0x4f250b`), and `0x626250` does nothing for the track already playing.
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

    /// The Story screen's input. A side story is no replay: the PC sets no flag for it (`0x6481e0` against a scene's
    /// `0x648610`), so it saves, loads and leaves to the title as the story does.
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

    /// The routes the script's locks leave open. None for a script without the route tests, as an older install's
    /// `game.dat` holds.
    fn open_routes(&self) -> Vec<title::Route> {
        if self.exec.variable(ROUTE).is_none() {
            return Vec::new();
        }
        let routes = title::Route::ALL.into_iter();
        routes.filter(|route| self.flag(route.lock())).collect()
    }

    /// Opens the route dialog as the Story screen opens, silent and with the title's track playing on (`0x4f0bd6`).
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

    /// A start button's `playLabel`: `ok`, the title's track out, the title and a dialog over it closed.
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

    /// Sets the script's variable `name` to `value`.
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

    /// A replay's end as the title dialog opens (`0x571f91`): the flag and `s_scene` end, and title.nut's
    /// `restoreScene` stands the title at once with no logo and opens Extra on the scene tab, the picked tile focused,
    /// under `center1` over 1.0 s.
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

    /// What Extra's music tab asks of the mixer by `time`, a fade's end and a track's end among it.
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

    /// Extra's movie ends back to its grid, silent.
    const fn end_extra_movie(&mut self) {
        self.dialog_sweep = Some(Sweep::Due {
            mask: Some(extra_screen::MOVIE_OUT_MASK),
            ms: extra_screen::MASK_MS,
            at: None,
        });
    }

    /// The title screen's own input, once it is ready: hover, taps, the focus's moves and its buttons.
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
                // The title's Load sound is unread: `ok`, as its other buttons, is assumed.
                self.play(Audio::System(SystemSe::Ok), sink);
                self.open_file(file_screen::Mode::Load, time);
                if let Some((file, _)) = &mut self.file {
                    file.can_save = false;
                }
            }
            // Silent, and a plain 300 ms crossfade once the screen has loaded (leftovers-13 run w1: no sound from
            // the press to the open, one `EFFECT$` of 0.3 s).
            title::Action::Config => {
                self.config = Some(config_screen::ConfigScreen::new(config_screen::Page::Game));
                self.dialog_sweep = Some(Sweep::Due {
                    mask: None,
                    ms: CONFIG_OVER_TITLE_MS,
                    at: None,
                });
            }
            title::Action::Extra => {
                // Silent, unlike Load and Config: extra-3's three runs play nothing at the press.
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

    /// A choice takes Back and Forward as its cursor over the enabled options, wrapping, and Confirm as the pick of
    /// the focused one. As on the PC (`0x652090`), no option is focused until the first cursor press: Forward then
    /// focuses the first option and Back the last. Hidden options are not in the cursor's path, as the PC does not show them (research/playthrough.md).
    /// The pointer over an option shows it over, as the PC's mouse hover does, without moving the focus, and a tap
    /// on one picks it. While its options wait on their loading every input is dropped, not kept: the PC's keys and
    /// clicks act from the first frame that draws them, whenever its loading lets it come (leftovers-8 run k: 16 keys
    /// 4-236 ms after message 117, before that frame at 252 ms, did nothing, a Down after it focused; run c2: 8 clicks
    /// on option 0 before that frame at 349 ms did nothing, one after it picked). Inputs during the options' fade in are
    /// dropped too (leftovers-10 run e2: a Down and a Return 194 and 240 ms into it left the choice open; run e3: a Down
    /// 147 ms into it focused nothing, so a Return after the fade picked nothing).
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

    /// Plays each story SVG's sound whose `begin` its picture's clock passed since the last frame.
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
            // A load stands the SVG at its saved cell, so its clock steps past no `begin` again.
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

    /// Runs one frame and returns its draw list.
    ///
    /// # Errors
    /// A VM error.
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
            // The run a title sweep's end resumes applies its commands on the PC step it ran on, not on this frame.
            self.apply(resumed.unwrap_or(time), sink, pictures);
            self.trace_window(sink);
            let applied = Instant::now();
            self.times.apply_us += micros(applied - ran);
            // A page's next screen runs no script, so the page's own lookahead stays due.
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
                // The title dialog restarts the script at the scenario, whose first page no message wait precedes. The
                // lookahead runs as the logo starts, so the scenario's first pictures load during it.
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

    /// Splits the page the script stands on when it shows, or when the skip no longer passes it.
    fn split_shown(&mut self) {
        let covered = self.drawn_frozen().is_some() || self.jump_covers();
        if !covered || !self.passes_unseen() {
            self.split_late();
        }
    }

    /// Loads the pictures of the page the script stands on, then those of the pages ahead when `look_ahead`, and splits a
    /// page that shows after all.
    fn load_page(&mut self, look_ahead: bool, time: Micros, pictures: &mut impl Pictures) {
        self.fetch_passed(time, pictures);
        self.thaw(time);
        // A high skip runs past the pages ahead before their pictures load, so only the page it stops on looks ahead.
        self.passing.ahead_due |= look_ahead;
        if self.passing.ahead_due && !self.flies() && self.passing.frozen.is_none() {
            self.passing.ahead_due = false;
            let ahead = Instant::now();
            self.look_ahead_now(pictures);
            self.times.ahead_us += micros(ahead.elapsed());
        }
        self.split_shown();
    }

    /// Draws the stage in the shape Config has now, from this frame on: the PC reshapes at once, whatever is on screen.
    /// An `<ef>` ends there, as its capture holds the other shape.
    fn take_aspect(&mut self, time: Micros) {
        let aspect = config::aspect(&self.run.system);
        if aspect != self.scene.aspect {
            self.effect = None;
            self.scene.switch(aspect, time);
        }
    }

    /// Stages the story, the last whole scene in its place while a high skip's page loads.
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

    /// Whether a high skip runs on past the page it just reached, nothing of it drawn, up to the frame's budget.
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

    /// Runs the script on from its wait when the wait is over and nothing holds it, up to its next stop.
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
        // last-points `hfilm4`: a film hidden by H plays to its end, and the script goes on only once the hide ends.
        // The menu and what it opens hold it the same way (film-menu `s1`).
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
            // The title point only marks where a scenario's end resumes; the PC runs on past it in the same frame.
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

    /// Whether a screen covers the story whole, so none of it is drawn: the PC draws none under the Save and Load
    /// screen (screens-9, frame 2133 on) nor under Config (dialog-19, all four pages).
    /// The backlog covers it once its pictures are in: its crossfades are the sweep's, from the screen before.
    /// The jump to the next choice covers it too, from its start to its end.
    fn story_covered(&self) -> bool {
        let backlog = matches!(
            &self.backlog_screen,
            Some(backlog_screen::Open::Shown(screen)) if screen.ready()
        );
        self.file.is_some() || self.config.is_some() || backlog || self.jump_covers()
    }

    /// Whether the jump to the next choice covers the screen with black. Its start (`0x64f620` -> `0x64ee60`) sets
    /// layer 300's alpha to 0 at once and fades in `messageframe/nowloading.svg`, which this game ships none of; its
    /// end (`0x64f570` -> `0x64ee00`) sets the alpha back to 1 at once, in the call that restarts the standing sound
    /// (leftovers-23: from Yes's box fade to the jump's end the PC drew only its black clear, then the choice page's
    /// pictures whole on the next frame). A title that ships the cover picture would show it here; ours draws none.
    fn jump_covers(&self) -> bool {
        self.skip.reach == Reach::Choice
    }

    const fn backlog_open(&self) -> bool {
        self.backlog_screen.is_some()
    }

    /// The text the open comment box asks the platform for: its start text and the most characters it takes. The
    /// platform answers with [`Engine::give_text`].
    #[must_use]
    pub fn text_wanted(&self) -> Option<(&str, usize)> {
        self.yes_no.as_ref()?.text_wanted()
    }

    /// The platform's answer to [`Engine::text_wanted`]: the player's text, or none when they closed the keyboard.
    pub fn give_text(&mut self, text: Option<String>) {
        let time = frame_time(self.frame);
        if let Some(yes_no) = &mut self.yes_no {
            yes_no.give_text(time, text);
        }
    }

    /// The backlog's entries, oldest first, while it stands open without all their heights.
    #[must_use]
    pub fn backlog_wanted(&self) -> Option<impl ExactSizeIterator<Item = &backlog::Entry> + Clone> {
        let wanted = match &self.backlog_screen {
            Some(backlog_screen::Open::Wanted) => true,
            Some(backlog_screen::Open::Shown(screen)) => screen.missing > 0,
            None => false,
        };
        wanted.then(|| self.run.backlog.entries())
    }

    /// Whether the open backlog has an input that waits for every entry's height.
    #[must_use]
    pub fn backlog_moves(&self) -> bool {
        matches!(&self.backlog_screen, Some(backlog_screen::Open::Shown(screen)) if !screen.held.is_empty())
    }

    /// Shows the open backlog on its entries' `heights` in SVG px and their `lines` (`[left, top, right, bottom]` from
    /// each entry's top) with their `items` (each voice's first and last line), laid out by the platform. The first
    /// `missing`, above the view, are not laid out yet: the platform hands all in again on the next frames.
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

    /// The inputs the backlog held for its entries' heights, once those are in.
    fn backlog_held(&mut self, sink: &mut impl Sink) {
        let Some(backlog_screen::Open::Shown(screen)) = &mut self.backlog_screen else {
            return;
        };
        for input in std::mem::take(&mut screen.held) {
            self.backlog_input(input, sink);
        }
    }

    /// The open backlog's input: none until its heights are in, then the screen's own.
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
            // The story's own path for a voice: its kind, its character's volume, the voice slot's channel; a voice
            // playing, the same one too, starts over (backlog-14), and the close leaves it playing (leftovers-2). An item is
            // one of the PC's ranges, replaying the voice sounding at its start (reader-2).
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

    /// Lays the open backlog over the scene's layers. The frame its pictures are all in still shows the story, which
    /// the next frame's sweep captures and blends out over the backlog.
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

    /// Sets the message window's frame art, as the two passes before ran at `prev` and `prevprev`.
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

    /// Has the platform make the art of the reader's marks ([`marks`]), which show from then on.
    pub fn show_marks(&mut self, pictures: &mut impl Pictures) {
        self.marks_art = Some(marks::Art::ask(pictures));
    }

    fn take_marks(&mut self, pictures: &mut impl Pictures) {
        if let Some(Err(error)) = self.marks_art.as_mut().map(|art| art.take(pictures)) {
            self.run.missing.push((self.frame, error));
        }
    }

    /// Acts on the press [`Engine::unmarking`] holds, now that the display has a frame without marks.
    fn press_unmarked(&mut self, sink: &mut impl Sink) {
        if let Some(input) = self.unmarking {
            self.command_input(input, sink);
            self.unmarking = None;
        }
    }

    fn marks_texture(&self) -> Option<TextureId> {
        self.marks_art.as_ref().and_then(marks::Art::texture)
    }

    /// Whether the marks leave the display clear: under a screen, at a choice, over a film, in the player's hide, and on
    /// a frame a save's thumbnail is made from. The black of a jump to a choice holds past the choice's start.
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

    /// Whether the display holds a mark.
    fn marked(&self) -> bool {
        self.marks_texture().is_some()
            && (self.running().next().is_some() || self.cursor().is_some())
    }

    /// The modes whose word shows, with the window or without it.
    pub fn running(&self) -> impl Iterator<Item = marks::Running> {
        let shows = !self.marks_rest();
        let auto = (shows && self.auto.on).then_some(marks::Running::Auto);
        let skip = (shows && (self.skip.on || self.jump_covers())).then_some(marks::Running::Skip);
        auto.into_iter().chain(skip)
    }

    /// The page wait's cursor on the frame [`Engine::step`] last drew, for [`scene::page::Story::cursor`]: none before the
    /// segment shows whole, and none while auto or the skip turns the pages.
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

    /// Puts the words of the modes that run over `window`, the frame art drawn at `time`. The art a high skip keeps may
    /// hold those of the frame it was kept on.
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

    /// Ends a dialog's mask sweep that has run by `time`; returns when it ended. A return to the title then hides the
    /// window and holds the black.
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

    /// Asks for the close's mask on every frame the logo, the title or a yes/no box shows, so a slow load is resident
    /// by the close or the return's wipe.
    fn ask_close_mask(&self, pictures: &mut impl Pictures) {
        if self.logo.is_some() || self.title.is_some() || self.yes_no.is_some() {
            // A failed load is reported when the sweep starts.
            let _ = pictures.mask(title::CLOSE_MASK);
        }
    }

    /// Starts a due dialog sweep once its mask has loaded, from the screen the last frame showed, as the PC captures
    /// it.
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

    /// Acts on End's yes/no box once its close fade has ended: No gives the title back with End still focused; Yes
    /// fades the screen and the title's music out, then ends the run.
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
            // Yes sets the scene skip (`0x64f600`, `[0x88f9a8]`) and starts the jump (`0x64f620`) toward the next
            // choice; it stops at the first unread page as a skip does (reader-11 `yes`).
            // Its start (`0x64f620` -> `0x626f50`) fades the voice over 500 ms (`0x64e5c0`) and the music and the
            // effect over 300 ms (`0x627850`).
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

    /// Turns the page as a click does once auto's wait from the page wait has run (screens-12): with a voice sounding
    /// as the wait starts, until it is silent; with none, `15 ms` a letter of the segment plus
    /// `10 * (3 * (100 - speed) + 100)` ms. Ours: a screen cut inside its segment leaves under a voice once the voice has
    /// played its share ([`Engine::screen_leaves_ms`]), and by its letters when the voice's length is not known.
    fn turn_auto(&mut self, time: Micros) {
        if !self.passes_unseen() {
            self.split_late();
        }
        if !self.at_page_wait() {
            return;
        }
        let voiced = *self.auto.page_wait_voice.get_or_insert(self.sounding.voice);
        // reader-4 `hide4`: hidden for 7.2 s with auto on, the PC turned no page.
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

    /// The ms into the page's voice, `length_ms` long, at which the voice has read the shown screen out: the pause the
    /// install found there on a page of one voice, else the screen's share of the voice's letters. None when the screen
    /// shows none of them.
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

    /// Steps [`BgmDuck`] and, with `FadeBGM` on and the dip moving, hands the mixer the music's dipped volume.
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

    /// Switches the skip on, as the menu's button, the PC's skip key and the Vita's R and Right do: the PC's switch
    /// (`0x61ffc0`) fades the voice out over 500 ms at once, `VoiceCut` or not (leftovers-21 r3: 490 ms, from before the
    /// page's turn). The PC's held Ctrl is no switch: the voice fades at the first wait it skips.
    fn switch_skip_on(&mut self, sink: &mut impl Sink) {
        if !self.skip.on && std::mem::take(&mut self.voice_uncut) {
            self.play(Audio::VoiceStop { ms: SKIP_VOICE_MS }, sink);
        }
        self.skip.on = true;
    }

    /// The skip button's press, hold and release since the last step.
    fn take_skip_button(&mut self, time: Micros, sink: &mut impl Sink) {
        let Skip { held, unread, .. } = self.skip;
        let was = std::mem::replace(&mut self.skip.was, SkipButtons { held, unread });
        let pressed = held && !was.held;
        let released = !held && was.held;
        let widened = unread && !was.unread;
        // A screen's R turns its page, no skip behind it.
        if pressed && !self.in_a_screen() {
            // R's press that ends a movie is spent on it.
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
        // Shift joining a Ctrl whose skip stopped at unread text starts it again.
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

    /// Skip's step: a read segment shows whole at once and its page wait turns, one turn a frame. Page waits come only
    /// once every command the script issued is applied, so a skipped page never shows half-loaded. A timed wait ends at
    /// once at both speeds: the PC's three `MALIE_WAIT`s from New Game to the first choice take 20 ms at normal and
    /// 10 ms at high (dialog-26 `align.txt`). A movie ends at once at both speeds: the PC's movie wait `0x65b830` holds
    /// only while the skip check `0x5096f0` fails (research/pc-reference-hooks.md), which an unread page after it does.
    fn skip_read(&mut self, time: Micros, sink: &mut impl Sink) {
        self.take_skip_button(time, sink);
        if !self.skip.on {
            if self.skip.reach == Reach::Choice {
                // The jump's black holds until the page it ends on is whole.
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
        // A skip held over a load ends its black once the scene is whole: the PC's fade in ended 2 ms after it began,
        // and its first page turned 464 ms after `loadgame` (leftovers-35 r1 run a, Ctrl held across the load).
        if self.load_black.is_some() {
            if self.restoring > 0 {
                return;
            }
            self.load_black = None;
        }
        // Its pages turn once the saved sounds have started, as the PC's: what the script plays then comes after them.
        if self.load_rises.is_some() {
            return;
        }
        // The PC's skip waits at a choice and runs on past its answer (saves-8 run d2: F8 once, the choice's options
        // fade in, Down and Return answer it, 600 more pages pass to the next choice with nothing pressed). The jump to
        // the next choice ends there (`0x64f820`).
        if self.choice().is_some() {
            self.skip.on &= self.skip.reach != Reach::Choice;
            return;
        }
        match self.rest {
            // The PC's skip passes `<layerwait>` at once too (leftovers-3: 25 in 0.72 s of its frames).
            // A wait begun under the skip sets the animators' clock to its end ([`WaitSkip`]): `ka_13_13_l`'s
            // 300 ms zoom ends when a skipped wait after it moves that clock 508 ms in one frame (moving-4). A
            // `<layerwait>` waits through the same call (`0x65a3d1` -> `0x50ed50`), so its skip jumps the clock to
            // the camera's end too (moving-6, `r_2_2_i` 2883).
            Some(Wait::Time(_) | Wait::Layers | Wait::Layer { .. }) => {
                if std::mem::replace(&mut self.wait_skip, WaitSkip::End) == WaitSkip::Jump {
                    let end = self.resume_at.map_or(self.frame, |end| end.max(self.frame));
                    self.hurry_animators(frame_time(end) - frame_time(self.frame));
                }
                self.resume_at = Some(self.frame);
            }
            // The effect's update (`0x5420d0`) ends it once its done flag is set or the skip check `0x5096f0` holds.
            Some(Wait::Effect) => {
                self.effect = None;
                self.resume_at = Some(self.frame);
            }
            // A film's wait ends once the skip check `0x5096f0` holds, and the check holds as long as the jump to the next
            // choice runs (`0x64f560`, called at `0x509749`), whatever the page after the film.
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
            // A turn held back by a load or the skip's start counts its cost from now.
            let from = if time >= self.skip.due + SKIP_NORMAL_PAGE_US {
                time
            } else {
                self.skip.due
            };
            self.skip.due = from + SKIP_NORMAL_PAGE_US + std::mem::take(&mut self.skip.owed);
        }
        // The skip passes the page's later screens with it, split or not.
        self.screens.unsplit = false;
        if self.cut_by_screen() {
            self.reveal_cut = Some(self.reveal_end());
            self.reveal_to = self.segment_to;
        }
        self.advance();
    }

    /// Whether skip ends the wait the script just stopped on within this frame, so the script runs on: as the PC
    /// passes 44 `MALIE_WAIT`s in 0.33 s of its 60 Hz frames (leftovers-5, `ma_11_11_d`), where ours had paid a
    /// 30 fps frame for each. `page` counts the runs this frame, bounded as high skip's pages are.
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

    /// Adds a `<char>`'s or `<cg>`'s steps to the page normal skip runs through.
    fn skip_owes_picture(&mut self, command: &Command) {
        if matches!(command, Command::Char { .. } | Command::Cg { .. }) {
            self.skip_owes(SKIP_PICTURE_STEPS);
        }
    }

    /// Adds `steps` to the page normal skip runs through, so the page turns as late as the PC's would.
    fn skip_owes(&mut self, steps: Micros) {
        if self.skip.on && !self.skips_high() {
            self.skip.owed += steps;
        }
    }

    /// Whether a `<cg>` inside an `<imgblk>` lets the script run on within this frame: under the block flag
    /// (`0x61e9d0`) the PC's `<cg>` handler skips both its transition (`0x64e650`) and its wait (`0x64e970`, the
    /// `0x51b890` a `<cg>` waits through), at `0x64c4c4`. Config's `CGEffectSkip` takes the same branch (`0x64c4cd`),
    /// and gives `</imgblk>`'s effect no time (`0x5469d0`): its wait then ends at once too.
    fn block_passes_wait(&self, page: u32) -> bool {
        page < SKIP_HIGH_PAGES
            && (self.in_block() || config::flag(&self.run.system, "CGEffectSkip"))
            && self.rest == Some(Wait::Transition)
            && self.resume_at == Some(self.frame)
    }

    /// Whether the label's read mark covers the message the shown segment ends in. Over a story film it is the message
    /// after the film that counts: with the page before it read and that one not, the PC's running skip and its F8 let
    /// the film play to its end (film-keys `on-41`, `f8-41`), and with that one read they end it (`on-read`, `f8-read`).
    /// So it is at a wait on a page without a message, as `ka_10_10_z` opens on: the PC tests a page's index in its label.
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

    /// Whether the message after the last page's is read: the one after a film, or after a page without a message.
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

    /// The PC's gate `0x61ebf0`: whether the reader may pass the shown segment's text unseen, as it is read or Config's
    /// `SkipMode` is `all` (`[0x88bfec]` 1, tested by `0x629720`). The jump to the next choice passes no unread text
    /// either (reader-11 `yes`: on a tree read to page 95 of 167 it ran pages 1 to 95 in 0.7 s and stopped there).
    fn may_pass_segment(&self) -> bool {
        self.segment_read()
            || self.skip.unread
            || config::get(&self.run.system, "SkipMode") == "all"
    }

    /// Whether the skip runs several pages a frame: under Config's `SkipSpeedHigh`, and on the jump to the next choice
    /// whatever it says, as the PC's frame loop steps the script on every pass while `0x64f560` holds (reader-8 run 3:
    /// 167 pages in 0.85 s with `SkipSpeedHigh` off).
    fn skips_high(&self) -> bool {
        config::flag(&self.run.system, "SkipSpeedHigh") || self.skip.reach == Reach::Choice
    }

    /// Whether the skip passes the page the held commands lead to: its first message, still held, is read, or `SkipMode`
    /// is `all`. A page with no message held is the one shown. **Assumed**, as the PC's stop in dialog-26 was a choice:
    /// the unread page a skip stops on starts its voice.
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

    /// Whether a screen of its own takes the inputs: the logo, the title or one over the story.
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

    /// Whether the reader's own commands take the pad: no screen is open over the story and no choice waits. A held
    /// button's repeat starts none of them.
    #[must_use]
    pub fn reading(&self) -> bool {
        !self.in_a_screen() && self.choice().is_none()
    }

    /// Whether the story moves with the reader's hands off the pad: a film plays, auto or skip runs, or a voice sounds.
    /// The device stays awake for it. Neither auto nor skip moves
    /// the story while the reader has a screen open, a choice or a hidden window.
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

    /// Whether the menu may open: at a page wait whose segment shows whole, with no screen over it and the script's
    /// menu lock off (research/screens.md, "What moves under the menu"). A timed wait, a typing page, a movie and a
    /// choice refuse it.
    fn at_page_wait(&self) -> bool {
        self.at_key_wait() && frame_time(self.frame) >= self.reveal_end()
    }

    /// Whether a story film (`<movie>`) holds the script: the menu opens over it, and it plays on under the menu.
    fn at_film(&self) -> bool {
        self.rest == Some(Wait::Movie)
            && self.stopped.is_none()
            && self.restoring == 0
            && !self.natives.menu_disabled
    }

    /// Whether the reader's last segment is done and the script runs on toward its next `_ms_out`: an advance or a hide
    /// then is held for that segment (reader-4 `hide4`).
    fn between_segments(&self) -> bool {
        self.reader_wait == ReaderWait::None
            && frame_time(self.frame) >= self.reveal_end()
            && self.choice().is_none()
            && self.title.is_none()
            && self.logo.is_none()
            && self.restoring == 0
    }

    /// Whether the script waits for the reader's advance, its segment revealed or not, and the menu may open.
    fn at_key_wait(&self) -> bool {
        self.waits_for_press() && !self.natives.menu_disabled
    }

    /// Whether the script waits for the reader's advance, its segment revealed or not.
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

    /// Acts on the menu's command once its close fade has ended: Title asks yes or no first.
    fn close_menu(&mut self, time: Micros, sink: &mut impl Sink) {
        let Some(command) = self.menu.as_ref().and_then(|menu| menu.done(time)) else {
            return;
        };
        self.menu = None;
        if let Some(command) = command {
            self.run_command(command, time, sink);
        }
    }

    /// Whether the PC does nothing for the menu's `command` over a story film (film-menu `o3`): its save gate
    /// (`0x64ec00`) needs `0x7bd31c`, set only at a page wait or a choice, auto stays off, skip passes no film after an
    /// unread page, and the backlog stays shut with entries in it too (`s4`). Title asks (prologue-gates `f-title`).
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

    /// Does what the menu's button `command` does.
    fn run_command(&mut self, command: menu::Command, time: Micros, sink: &mut impl Sink) {
        // A scene's replay saves and loads nothing: `0x6486f0`, the replay's flag, fails Save's gate `0x64ec00` (at
        // `0x61ebb9`), the quick save's `0x620280` (at `0x6202a6`) and Load's and the quick load's `0x64f370` (at
        // `0x64f379`), and the command handler then does nothing (extra-14, vita-checks-5).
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
                // In a replay `0x61f4df` plays system sound 0, `SYSTEMSE`'s `OK`, before the box (vita-checks-7).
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
            // How the PC brings Config in is unread: it shows at once, on the game page, the first the PC reads (dialog-19).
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
            // The PC's script went on from the page wait 60 ms after the menu's close (screens-11): the turn itself
            // is assumed, as `0x662600` is unread.
            menu::Command::Skip => self.switch_skip_on(sink),
            // `voice_btn` runs `0x41a`, the `V` key's replay of the slot (research/screens.md, "The menu").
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

    /// The menu's quick save: the slot, the system file, then a notice with one button, as the PC's run 1 did
    /// (research/screens.md, "The menu, drawn"). A failed write opens [`UNWRITTEN`] instead.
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

    /// Once none of the store's writes is on its way, tells how they ended: "saved" is said of a file on the card only.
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

    /// The writes just handed over are nobody's asking: whoever already waits to hear hears of them too.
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

    /// The choice's auto save from when its thumbnail is due: asks for the frame, waits for the platform to capture
    /// it, then saves the choice open, even past a pick made before then (`picked`, held by [`Engine::answer`]).
    fn auto_io(
        &mut self,
        store: &mut impl saves::slot::Store,
        asked: bool,
        picked: Option<Box<saves::Save>>,
    ) {
        if self.choice().is_none() && picked.is_none() {
            return;
        }
        // The display holds the frame the last step drew. The PC starts the save in the main loop's pass right after
        // the first frame that draws the options at the end of their fade in (saves-8 run c, Ctrl let go 11.5 s
        // before: options first drawn at alpha 0.210, then 0.847 to 0.999, the save's draw right after the frame at
        // 1.000, 632 ms after the first), so the thumbnail shows them whole.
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

    /// Saves the Save screen's pick into `slot` with the comment box's comment, then reads the page again.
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

    /// Opens the comment box for a save into `slot`, its field the slot's own comment, as `0x638860` reads it from
    /// the file's head (files-8); an empty or unreadable slot starts empty.
    fn ask_comment(&mut self, store: &impl saves::slot::Store, slot: saves::slot::Slot) {
        let start =
            saves::slot::load(store, slot).map_or_else(|_| String::new(), |(head, _)| head.comment);
        let prompt = self.prompt(translation::COMMENT);
        self.yes_no = Some(YesNo::comment(prompt, start, COMMENT_LIMIT));
        self.asking = Ask::Comment(slot);
    }

    /// Saves into the auto slot after the newest one, the six in a ring, as the PC's `0x627bc0` picks it (files-9),
    /// with no notice.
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

    /// Tells the player a write failed: the old file stands (`saves::dir`), so one line says so, in a notice of our
    /// own. The PC's save says nothing on a failed write (gaps-1); a full card is common on the Vita, so ours does.
    fn tell_unwritten(&mut self, error: String) {
        self.store_failed(error);
        if self.yes_no.is_some() {
            return;
        }
        self.yes_no = Some(YesNo::notice(UNWRITTEN.to_owned()));
        self.asking = Ask::Notice;
    }

    /// [`Engine::tell_unwritten`] for a write the player did not ask for: once, until one succeeds again.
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

    /// Tells the player a save did not load, by `notice`, and logs why. What stood on the screen stays.
    fn tell_unread(&mut self, notice: &str, error: &str) {
        self.store_failed(format!("save not loaded: {error}"));
        self.yes_no = Some(YesNo::notice(notice.to_owned()));
        self.asking = Ask::Notice;
    }

    /// The menu's quick load asks first, as the PC's `0x64ef00` does: with no quick slot nothing opens (screens-2); a
    /// newest one this build cannot read gets [`UNREAD_QUICK`]; a readable one gets a yes/no question.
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

    /// The quick load's Yes: the slot loads through the same path as the Load screen's, as the PC's `0x628680`.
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

    /// Loads the Load screen's `slot`, its black whole. One that does not load opens [`UNREAD_SAVE`] over the screen,
    /// which stays and reads its page again.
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

    /// Opens the Save and Load screen in `mode` whole under one mask sweep from the screen the last frame showed, as
    /// the PC's mask effect brings in the whole screen at once (research/screens.md, "The Save screen, drawn").
    /// It opens on the page it last showed, or on page 1 from a page the mode lacks, as its tabs turn.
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

    /// Asks for the next of [`dialog::AHEAD`]'s screens while the title or a page waits for the player. A failure
    /// waits for the screen's own opening, which reports it.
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

    /// Readies the screen the closing menu leads to, one part a frame, so that its open frame only draws. A command
    /// that opens nothing, as a replay's Save and Load, readies nothing.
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

    /// Shows page `page` of the Save and Load screen as `store` holds it. A store that fails shows an empty page.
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
        // Finding the newest opens every file of the kind: once a kind, not at each page turn.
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

    /// Writes the system file when a gallery mark, a Config change or a passed point of the script asks for it.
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

    /// Reads what the Save and Load screen waits for from `store`: the page it turned to, a save to a slot, or, once its
    /// black is whole, the slot it loads. A pick of a filled slot in Save mode asks yes or no first. Back gives back
    /// what stood under the screen once the mask has closed: the title with Load focused, or the story's page. The
    /// platform calls it after each input and step. A store that fails shows an empty page and joins `missing`. A
    /// picked slot that does not load opens [`UNREAD_SAVE`] over the screen, which stays and reads its page again.
    pub fn file_io(&mut self, store: &mut impl saves::slot::Store, pictures: &mut impl Pictures) {
        self.settle_writes(store);
        self.store_due_system(store);
        if self.quick_saved.is_none() && store.ready(&[]) {
            // A folder that does not list keeps the button alive: its press tells the player.
            let newest = saves::slot::newest(store, saves::slot::Kind::Quick);
            self.quick_saved = Some(!matches!(newest, Ok(None)));
        }
        // A save waits for the thumbnail the platform is still making rather than store an older one.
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
            // The PC builds the comment box's tween on the pick's frame clock: after the overwrite's Yes, on the
            // frame the slots got the focus back, so the cursor eases from 1 (leftovers-20 i2, both tweens at 510).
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

    /// The title and Extra, Story or the route dialog over it: the PC keeps the title's draws under Extra (extra-3, draws 2-9).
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

    /// Whether the scene the open choice belongs to is on screen: every command before the choice has applied, and no
    /// scene kept by a skip, nor the jump's black, shows in its place.
    fn choice_stands(&self) -> bool {
        self.held.is_empty()
            && !self.passing.standing()
            && self.passing.frozen.is_none()
            && !self.jump_covers()
    }

    /// Lays the logo, title and choice dialogs over the scene's layers.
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
        // PC main-15 `fade`: the options draw under the menu's bar, its yes/no boxes and the quick load's black.
        // reader-6, `hide7`: the options' plates and texts stop drawing on the frame of the player's hide at a choice
        // and draw again on the frame it ends, with no fade.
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

    /// Whether a load's black hides the whole scene at `time`, its fade in not begun: what changes under it is unseen.
    #[must_use]
    pub fn load_covers(&self, time: Micros) -> bool {
        self.load_black.is_some_and(|(start, _)| time <= start)
    }

    /// The black over everything at `time`: when it starts, how long it fades and from which opacity to the other end.
    /// End's yes and a quick load fade to black; a load's fade in from black ends it.
    fn black(
        &mut self,
        time: Micros,
        pictures: &mut impl Pictures,
    ) -> Option<(Micros, Micros, f32)> {
        // The fade in starts on a whole scene: a card slower than the hold keeps the black, as the PC's own loads do.
        // Before it begins it also waits for the restored pictures' exact copies, up to when the PC's began.
        // The previous frame's time or a microsecond before it: a frame lasts 33,333 or 33,334 us.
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

    /// Waits for the reader's advance; compare mode waits for the reveal alone.
    fn wait_for_reader(&mut self) {
        // The PC's `_ms_out` blocks until a frame shows the segment whole; the reader's advance comes after it.
        if self.run.mode == Mode::Play {
            self.reader_wait = ReaderWait::Advance;
            self.auto.page_wait_at = frame_time(self.frame);
            self.auto.page_wait_voice = None;
        } else {
            self.reader_wait = ReaderWait::Reveal;
            self.resume_at = Some(first_frame_at(self.reveal_end()).max(self.frame) + 1);
        }
    }

    /// Sets when the script resumes after `stop`, once every command it issued is applied.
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
        // No pick outlives its story: `kcsTitle_open` clears it on every title (research/route-select.md).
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
            // A src without a builder ends its wait at once, as the PC's done flag does.
            Stop::Wait(Wait::Effect) => {
                let end = self
                    .effect
                    .as_ref()
                    .map(|effect| effect.start + EFFECT_LENGTH);
                self.resume_at =
                    Some(end.map_or(self.frame + 1, |end| first_frame_at(end) + EFFECT_TAIL));
            }
            // A missing movie ends its wait at once, and so does one the skip passed.
            Stop::Wait(Wait::Movie) => {
                let film = self.back.as_ref().filter(|_| !self.film_passed());
                let end = film.and_then(Back::flat).and_then(Layer::movie_end);
                self.resume_at = Some(end.map_or(self.frame + 1, first_frame_at));
            }
            Stop::Wait(Wait::Key) => self.wait_for_reader(),
            Stop::Wait(Wait::Time(ms)) => self.resume_at = Some(timed_wait_end(self.frame, ms)),
            // The label starts now and waits out the logo, so the lookahead can run the scenario ahead during it.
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
            // A replayed label returns to nothing: its end goes back to the title as a scenario's does.
            Stop::End if self.replaying.is_some() => self.end_scenario()?,
            Stop::End => self.end = Some(End::Script),
            // The PC's message 117, which shows a choice, asks for an auto save (`0x64b569` -> `0x651f20(0)` ->
            // `0x652250`), taken on a later frame step once the `AutoSave` item is on (`0x61e170`; files-9, files-13),
            // its thumbnail the choice with its options drawn. A load restores a choice with no stop here, so it takes
            // no second auto save, as the PC's (files-18 run 4, 89805 ms).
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

    /// Takes a scenario's end: the script goes back to `main@title`, and the music and the `<se>` channel fade out
    /// before the title.
    fn end_scenario(&mut self) -> Result<(), String> {
        self.run.system_due = true;
        // Assumed: the title's reset leaves auto off.
        self.auto.on = false;
        // The PC's message 1000 switches the skip off (`0x61e3c0` -> `0x61ffc0(0)`), a jump to the next choice with it.
        self.skip.on = false;
        self.skip.reach = Reach::Unread;
        self.natives.result = return_to_title(&mut self.vm, self.exec)?;
        self.natives.restore(natives::State {
            track: 0,
            effect_loop: false,
            // Assumed: the title's next start runs the PC's game reset (`0x61ea00`), which drops every
            // character record (`0x65c230`): each one's slot and dress.
            records: Vec::new(),
            // The PC's game reset clears the open choice too (`0x651ef0`, from `0x61ea00` and `0x64e250`).
            unanswered: None,
            ..self.natives.state()
        });
        // The PC's message 1000 (`0x61e3c0`) fades the music (`0x6269d0(0x1f4)`) and the `<se>` channel
        // (`0x626d80(0x1f4)`), a looping effect with it, out over 500 ms before the title.
        // Under Wine the menu's Yes starts a 0.5 s `center2` wipe to black on the music fade's frame; the layers
        // clear under it, and the window hides once it ends (screens-15). No PC run of a script's own end exists:
        // assumed the same, as both post message 1000.
        self.held.push_back(Command::MusicStop { fade: 0.5 });
        self.held.push_back(Command::SeStop { ms: 500 });
        self.held.extend(clear());
        // The held fades apply on the next frame: the wipe starts with them.
        self.dialog_sweep = Some(Sweep::Due {
            mask: Some(title::CLOSE_MASK),
            ms: title::CLOSE_MS,
            at: Some(frame_time(self.frame + 1)),
        });
        self.back_to_title = Some(BackToTitle::Wiping);
        Ok(())
    }

    /// Plays `label` as the title's `playLabel` does, or [`Engine::jump`] in place of the story's first start.
    fn play_label(&mut self, label: &str, f: u32) -> Result<(), String> {
        self.reset_game();
        let jump = if label == title::SCENARIO {
            self.run.jump.take()
        } else {
            None
        };
        play(&mut self.vm, self.exec, jump.as_deref().unwrap_or(label), f)
    }

    /// The reset every label start from the title runs.
    fn reset_game(&mut self) {
        self.run.backlog.clear();
        // The PC's label start (`0x64ae50`, called at `0x64b596`) first runs the game reset (`0x61ea00`): both
        // picture filters back to none (messages 190 and 191's setters `0x61fd10`, `0x61fdd0` with the empty string
        // `0x71a570`), message 104's speed override off (`0x65fd80` zeroes `0x89129c` and `0x8912a0`, which `0x660090`
        // sets), the camera list rebuilt with one default camera (`0x6574a0`) and the running shake ended (`0x61eb3d`
        // hands the shake's parser an empty source). New Game after an end or the menu's
        // Title so starts with none of them.
        self.cg_filter = None;
        self.stands_in = None;
        self.cg_blur = None;
        self.chara_filter = None;
        self.text_speed = None;
        self.camera = Camera::default();
        self.shake = None;
        self.passing = skip_pass::Passing::default();
    }

    /// [`Input::Skip`] during a [`Wait::Movie`]: the movie stops on the frame it shows and the script resumes this
    /// frame. Elsewhere a skip does nothing, as skip mode is not ported.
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

    /// The engine time the segment being revealed shows whole.
    fn reveal_end(&self) -> Micros {
        if self.reveal_to == self.reveal_from {
            return self.reveal_start;
        }
        let ms = scene::text::reveal_ms(self.reveal_to - self.reveal_from, self.reveal_speed);
        let natural = self.reveal_start + ms * 1000;
        // A click during the window's show fade cuts the reveal as it starts: the PC shows the segment whole on the
        // fade's last frame and the key wait still holds (click-in-fade, 10 of 10 clicks under Wine).
        self.reveal_cut
            .map_or(natural, |cut| cut.clamp(self.reveal_start, natural))
    }

    /// The reader's click or tap. During a reveal it shows the segment whole from this frame, as on the PC, and the
    /// key wait keeps waiting: compare mode resumes a frame after the segment shows whole, as after a reveal that ran
    /// out, and play mode on the next advance. During the window's show fade the segment shows whole when the fade
    /// ends. Once the segment shows whole, it resumes play mode's key wait. Returns whether
    /// it did either: between segments it does nothing.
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

    /// The label the script runs in, as a slot's head names it.
    fn label(&self) -> Option<&format::exec::Label> {
        self.label_at(self.story_ip(self.vm.call_ips()))
    }

    /// Where the story stands, given `ips`, where its script runs and each caller, innermost first. A page waits inside
    /// a function the story calls (`_ms_page`), whose own name must not stand for the story's label.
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

    /// The last label at or before `ip` that the script names: the compiler's own (`$L...`) stand inside a story label.
    fn label_at(&self, ip: u32) -> Option<&format::exec::Label> {
        self.exec
            .labels
            .iter()
            .filter(|label| label.offset <= ip && !label.name.starts_with('$'))
            .max_by_key(|label| label.offset)
    }

    /// The last message the shown segment holds whole.
    fn last_whole_message(&self) -> Option<u32> {
        let whole = self
            .page_ends
            .iter()
            .rposition(|&end| end <= self.reveal_to)?;
        self.page.get(whole).copied()
    }

    /// Raises the label's read mark to the shown segment's last whole message, as the reader passes it: the PC's
    /// `MalieSystem_IncReadPage` raises a per-label high-water mark as the reader passes its furthest page
    /// (research/feature-gaps.md, "Read marks").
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

    /// The name a page of `edition` under `label` marks read. In a label that holds a cut the plain name counts its 18+
    /// pages alone, as Extra's Scenes tab asks for it, and the others have marks of their own beside it: the pages'
    /// indices do not follow the order they show in, so one mark would count pages never shown.
    fn mark_name(&self, label: &str, edition: Edition) -> String {
        match edition {
            Edition::AllAges => format!("{label}{ALL_AGES_MARK}"),
            Edition::Shared if self.editions.splits(label) => format!("{label}{SHARED_MARK}"),
            Edition::Shared | Edition::Adult => label.to_owned(),
        }
    }

    /// The read mark of the label the script runs in for pages such as the one shown, by
    /// [`saves::system::System::read`].
    #[must_use]
    pub fn read_mark(&self) -> Option<u32> {
        let shown = self.page.last();
        let edition = shown.map_or(Edition::Shared, |&message| self.editions.edition(message));
        self.mark_of(self.label(), edition)
    }

    /// The highest message read of the pages of `edition` under `label`. The plain mark counts for a shared page too: a
    /// system file from before the switch has no other, and the pages before an 18+ one read were read.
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

    /// Whether label `name` was read: any page of it the switch's way shows. `None` in a label that holds a cut when
    /// only its shared pages were read, or only the cut's: its first page then tells, at its own `_ms_out`.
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

    /// How far the window's page shows on the frame [`Engine::step`] last drew.
    #[must_use]
    pub fn reveal(&self) -> scene::text::Reveal {
        self.reveal_at(frame_time(self.frame.saturating_sub(1)))
    }

    /// Whether the page the script stopped at shows whole. A `<msgframe visibility=false>` before a page holds the page's
    /// commands back until the window has hidden, and until then [`Engine::reveal`] is still the page before's.
    #[must_use]
    pub fn page_shows_whole(&self) -> bool {
        self.stopped.is_none() && self.reveal().progress >= 1.0
    }

    /// How far the window's page shows at `time`, a time the frame [`Engine::step`] last drew shows: the PC fades each
    /// glyph at its own draw time, not in whole frames. Nothing shows while `<msgframe visibility=false>` hides the
    /// window.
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

    /// Counts the records and click pauses message `index` adds to the page.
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

    /// `_ms_clear`: the page files its backlog entry, whole, with its speaker (`0x61f1a0` calls `0x652530`; reader-1:
    /// three PC runs opened the backlog at a page's first pause and laid out only the page before it, one entry), then
    /// the page, its speaker and its reveal empty, and the platform gets the page.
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

    /// Empties the page, its speaker and its reveal, as the PC's `clear` (`0x61f090`) empties the window's page text
    /// (`0x6509d0`) with no backlog entry; returns the page it held.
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

    /// Applies a command that names something: the page's speaker or the label the script enters.
    fn name_command(&mut self, command: &Command, sink: &mut impl Sink) {
        match command {
            Command::Speaker { name } => self.speaker = Some(name.clone()),
            Command::Label { name } => self.enter_label(name, sink),
            _ => {}
        }
    }

    /// The PC's label (`0x6202e0`) starts the label's segment count at 0 and runs the `auto` gate (`0x620130`): the
    /// segment about to show is read when the label's record holds a read segment. A load's restore replays the label
    /// without asking.
    fn enter_label(&mut self, name: &str, sink: &mut impl Sink) {
        if self.restoring > 0 {
            return;
        }
        if let Some(segment) = self.label_state(name) {
            self.auto_gate(segment, sink);
        }
    }

    /// `SkipMode` `auto`'s gate (`0x620130`) on `segment`, the one about to show, at a label or an `_ms_out`: its rise to
    /// read plays `ok` and asks to jump to the next choice, before any of the segment's text shows.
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

    /// The page text's fill: Config's read colour over the script's `<message color>` once the shown segment was read
    /// before, under `EnableReadColor` (`0x65fc60`, asked at each `_ms_out` and as Config closes).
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

    /// Whether the page text has its black edge, Config's `OpenFace`: `0x6513b0` gives the text edge colour 0 without it.
    #[must_use]
    pub fn open_face(&self) -> bool {
        config::flag(&self.run.system, "OpenFace")
    }

    /// Whether auto with Config's `autovoice` off (`IsAutoMSG` `FALSE`) leaves the segment's window down, so only its
    /// voice plays: `0x522620` and `0x650810` give hidden when auto is on, `0x61e0e0` is 0, and the page's voice is
    /// one whose character's box is on (`0x627170`, `0x6293c0`). gaps-1 `av-off`: of 18 voiced pages, none revealed a
    /// glyph and the window faded to alpha 0; unvoiced pages showed as with it on.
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

    /// Switches auto as the PC does (`0x61e0b0` on, `0x61e100` off): each asks again whether the window shows
    /// (`0x662600`), so a voiced page auto left without its text shows it when auto stops.
    fn switch_auto(&mut self, on: bool) {
        self.auto.on = on;
        if !self.window.hidden && !self.reader_hidden {
            self.message_window
                .show(!self.voice_only(), frame_time(self.frame), self.skip.on);
        }
    }

    /// `_ms_out` at `time`: the next segment, up to the next click pause or the page's end, starts its reveal once
    /// the window has shown.
    fn next_segment(&mut self, time: Micros, sink: &mut impl Sink) {
        let from = self.reveal_to;
        let next = self.page_pauses[self.reveal_pauses.min(self.page_pauses.len())..]
            .iter()
            .position(|&pause| pause >= from)
            .map(|at| self.reveal_pauses + at);
        let to = next.map_or(self.page_records, |at| self.page_pauses[at]);
        self.reveal_pauses = next.map_or(self.page_pauses.len(), |at| at + 1);
        // `_ms_out` sets the window's flag again (`0x650bb0` calls `0x65fed0(1)`) and shows the window. The show
        // blocks the script until its fade ends (`0x662650`), and the reveal starts then (recorder-wine-11 to 16: 54
        // shows, the first `text_range` 0-4 ms after the show returns).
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

    /// Whether the shown screen ends inside its segment: the next advance shows the page's next screen, and the script
    /// stands.
    const fn cut_by_screen(&self) -> bool {
        self.reveal_to < self.segment_to
    }

    /// The segment goes on, on the page's next screen, and the page waits again. The voice plays on.
    fn next_screen(&mut self, sink: &mut impl Sink) {
        self.start_reveal(self.reveal_to, frame_time(self.frame), sink);
        self.wait_for_reader();
    }

    /// Whether a high skip passes the page the script reaches before it shows.
    fn passes_unseen(&self) -> bool {
        self.skip.on
            && self.skips_high()
            && self.run.mode == Mode::Play
            && self.restoring == 0
            && !self.in_a_screen()
            && self.choice().is_none()
            && self.may_pass_segment()
    }

    /// Splits a page left unsplit by [`Engine::next_segment`] and stands it on the segment's first screen.
    fn split_late(&mut self) {
        if std::mem::take(&mut self.screens.unsplit) {
            self.split_page();
            self.reveal_to = self.screens.end_in(&(self.reveal_from..self.segment_to));
        }
    }

    /// Splits the page as it stands into its screens, unless they are split already.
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

    /// The page as the window lays it out, for [`scene::page::Story`].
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

    /// The letters of the page's screen on show, by [`scene::story::Page`]'s count: none without [`Run::fonts`].
    #[must_use]
    pub fn screen(&self) -> Option<std::ops::Range<usize>> {
        if let Some(frozen) = self.drawn_frozen() {
            return frozen.screen.clone();
        }
        self.screens.at(self.reveal_to)
    }

    /// Reveals the segment from record `from` at `shown`, up to its end or its screen's.
    fn start_reveal(&mut self, from: usize, shown: Micros, sink: &mut impl Sink) {
        // A segment skip passes shows its first screen whole as its reveal starts, where a skip let go leaves the reader.
        // The frame that reaches its page wait can turn it with the screens after it: a page costs one step, as on the
        // PC, however many screens it takes here.
        let skipped = self.skip.on && self.may_pass_segment();
        self.reveal_from = from;
        self.reveal_to = self.screens.end_in(&(from..self.segment_to));
        self.reveal_start = shown;
        // A held hide hides the window at this `_ms_out` with `check`, and the reveal runs on hidden (reader-4
        // `hide4`: a Space 80 ms after a page-turning click).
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

    /// The end of a load's restore at `time`: the window shows with its fade, the saved speaker's name with it, and the saved
    /// page shows whole on the fade's last frame, as the PC's quick load does (load-resume: `msgframe_show 1`, then
    /// the plate's easeOutExpo, then `text_page` with `text_fade` 1, no re-reveal). Compare mode's key wait resumes
    /// after it, as after a reveal.
    fn show_restored(&mut self, time: Micros) {
        // The PC's save holds the window's shown flag (`0x7bd63c`, written by `0x65ff47`): a window hidden at the
        // save stays hidden. Ours holds the script's own hide alone, and the `<cg>` before a choice hides it too: no
        // choice of the game stands with its window (`tools choice-check`).
        let shown = if self.window.hidden || self.choice().is_some() {
            time
        } else {
            let shown = self.message_window.show(true, time, false);
            // The restore's show is no script's: the unbroken run traced its own show before the save.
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

    /// The prompt [`translation`] holds under `key`; a missing row is reported and the box asks nothing.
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

    /// The speaker's name the window shows in its name box, from message 172 until `_ms_clear`, as the page text at
    /// [`Self::text_alpha`] (choice-4 run 1: the name's glyphs draw from the `MALIE_NAME` call's frame, at the window's
    /// fade on a show and at full alpha on the frame `name_show` starts the plate's, and none from the `_ms_clear`
    /// frame on: 57 of 58 appearances and every drop in the run).
    #[must_use]
    pub fn name(&self) -> Option<&str> {
        if let Some(frozen) = self.drawn_frozen() {
            return frozen.name.as_deref();
        }
        let framed = self.text_boxes().name.is_some();
        self.speaker.as_deref().filter(|_| framed)
    }

    /// Where the window's frame lays out the page and the speaker name plate.
    #[must_use]
    pub fn text_boxes(&self) -> scene::text::Boxes {
        if let Some(frozen) = self.drawn_frozen() {
            return frozen.boxes;
        }
        self.message_window.boxes(&self.window)
    }

    /// The page text's alpha from the message window's fade on the frame last stepped: none under the Save and Load
    /// screen.
    #[must_use]
    pub fn text_alpha(&self) -> f32 {
        let (prev, prevprev) = passes_before(frame_time(self.frame.saturating_sub(1)));
        self.text_alpha_at(prev, prevprev)
    }

    /// The page text's alpha for a record whose two tween passes before ran at `prev` and `prevprev`: none under the
    /// Save and Load screen and under Config. A screen's sweep keeps it, as the page sweeps with the story it shows.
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

    /// At a message wait or the scenario start, requests the pictures the script names over the next messages, and at
    /// a choice over every branch's next messages, so they are resident before the change (architecture §3.4).
    /// Returns the pages it ran past ([`Self::ahead`]) and the tiles a filter set among them draws ([`Engine::filters_ahead`]).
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
            // The return wipes to black through the close's mask; the title dialog opens through the opening's.
            let _ = [title::CLOSE_MASK, title::OPEN_MASK].map(|mask| pictures.mask(mask).ok());
        }
        for (at, command) in commands.iter().enumerate() {
            if requested == LOOKAHEAD_PICTURES {
                break;
            }
            requested += 1;
            // A failed request is reported when the script applies the command; a lookahead only warms the load.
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

    /// The page on show once the held commands apply, then each page `runs` go through, as the window will lay it out.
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

    /// The picture tiles a filter the script sets over the next messages will draw through: the charas or the `<cg>`
    /// shown when the set comes, and each chara shown under it once resident.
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

    /// Runs the lookahead: keeps the messages it ran past and queues the tiles not offered before.
    fn look_ahead_now(&mut self, pictures: &mut impl Pictures) {
        let bakes;
        (self.ahead, bakes) = self.look_ahead(pictures);
        for bake in bakes {
            self.bakes.offer(bake);
        }
    }

    /// Whether every copy `layers` draw through a filter is baked or handed out ([`Engine::bake_ahead`]), queueing
    /// those never asked for. A scene waits for them, so its first frame bakes nothing.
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

    /// Whether `layers`, once drawn through `filter`, find every copy baked, on a platform that bakes them.
    fn baked_through(&mut self, mut layers: Vec<Layer>, filter: Option<gfx::Filter>) -> bool {
        if filter.is_none() {
            return true;
        }
        for layer in &mut layers {
            layer.filter = filter;
        }
        self.copies_baked(&layers)
    }

    /// Whether the story's scene at `time` finds every copy baked, on a platform that bakes them.
    fn stage_baked(&mut self, time: Micros) -> bool {
        let layers = self.stage_layers(time);
        self.copies_baked(&layers)
    }

    /// The next picture tile to bake through its filter ahead of the switch that draws it
    /// ([`gfx::Renderer::bake_ahead`]): one a frame, as the lookahead found them.
    pub fn bake_ahead(&mut self) -> Option<(TextureId, gfx::Filter)> {
        self.bakes.awaited = self.bakes.awaited.saturating_sub(1);
        self.bakes.queue.pop_front()
    }

    /// Lets [`Engine::bake_ahead`] hand out the bakes of `textures` again, whose texels the platform changed.
    pub fn forget_bakes(&mut self, textures: &[TextureId]) {
        if !textures.is_empty() {
            self.bakes.forget(textures);
        }
    }

    /// Whether a page stays off the screen until [`Engine::bake_ahead`] has handed out more bakes: the
    /// platform then takes as many a frame as the frame has time for.
    pub const fn page_awaits_bakes(&self) -> bool {
        self.bakes.awaited > 0
    }

    /// The scene commands the script issues over the next messages, one run for each branch at a choice, and whether one
    /// path returns to the title.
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

    /// Each character's dress once the held commands apply.
    fn held_dresses(&self) -> BTreeMap<&str, &str> {
        let mut dresses: BTreeMap<&str, &str> = self
            .charas
            .iter()
            // One that came before any dress stands undressed: its next `<char>` finds no picture to load.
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

    /// The `<cg>` picture shown and its blur once the held commands apply.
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

    /// A texture `list` samples that [`Self::textures`] misses, so the platform may free it while it still shows.
    fn unkept(&self, list: &DrawList) -> Option<TextureId> {
        let kept: HashSet<TextureId> = self.textures().chain([self.scene.white]).collect();
        list.textures().find(|texture| !kept.contains(texture))
    }

    /// Every texture the engine may still draw: the `<cg>` picture, story layers, characters with their leaving
    /// pictures, the message window's and the choice's, the open screens' pictures, and the running transitions' old
    /// layers and masks.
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
        // The old screen a running `<cg>` captured holds the stage as it was, crossfades and all.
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

    /// Runs a copy of the script [`LOOKAHEAD_MESSAGES`] message waits ahead with choices answered from `picks`, the open
    /// one first, adding the scene commands it issues. Returns where it stopped.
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

    /// Where the characters stand once the held commands apply.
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

    /// When the last running layer or character tween ends.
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

    /// Moves on to the next frame, the camera's clock with it: the PC's frame loop moves its animators' clock first
    /// in each frame (`0x53e200` -> `0x50ef10`) by the time passed, twice that under the skip, four times under
    /// `SkipSpeedHigh` (moving-2).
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

    /// Runs every animator `extra` ahead of the frame clock: the camera's, and each story layer's with its standing
    /// tag's start, so a save keeps the start on the frame clock.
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

    /// Drops the characters' leaving pictures and the `<shake>` whose time ended by `time`, and the `<ef>` whose tail
    /// frames ended.
    fn end_finished(&mut self, time: Micros) {
        // A character's `OL3D` change clamps p to its end once the skip check `0x5096f0` holds (`0x51eeb0`,
        // `0x51eef1`): under skip its entrance, change and leave show their end on the frame they start.
        if self.skip.on {
            // A `<layer parent='chara'>` slide shows its end on the PC's next page record under skip too (moving-4,
            // `ma_8_8_c` 15009: `36b731` at its end, 4 frames after the tag).
            for chara in &mut self.charas {
                chara.shown.opacity = Tween::constant(1.0);
                chara.slide = Tween::constant(chara.slide.to);
                chara.depth = Tween::constant(chara.depth.to);
            }
            self.exits.clear();
            self.stories.values_mut().for_each(Story::end_changes);
            // The PC's page records under skip hold the stage at rest 1 to 3 of its passes into a 0.2 s shake
            // (pages-9, `ka_13_13_l` 31231.0 to 31249.0). A looping one stays, at rest (`shake_moved`).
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

    /// [`Story::born`] for a layer made now: above every standing one's.
    fn next_layer_born(&self) -> u64 {
        let last = self.stories.values().map(|story| story.born).max();
        last.map_or(0, |last| last + 1)
    }

    /// The stage's layers at `time`, bottom first: the `<cg>` picture, the story layers of a `parent`, the characters,
    /// then the story layers of none, each kind in the order it was made, seen
    /// through the camera, which the running `<shake>` moves. The `<cg>` picture takes the camera as every PC layer
    /// does (`0x657330`; layer-camera-3: `event/32_d` drawn under the zoom-3 view at PC frame 3549).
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
        // The PC draws its story layers in the order it made them, and those of no `parent` over the characters: on
        // its page records (moving-8) layers `04`, `01`, `02` made in that order drew so (`ma_13_13_q` 34060.0), and a
        // layer made after a character drew over it (`ma_7_ma_7a` 10337.1, `r_2_2_i` 2751.0).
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
        // A leave draws through a slot as a change does: the old at 255 less p's byte, as the PC's slot quad leaves it.
        let mut drawn = Vec::new();
        for exit in &self.exits {
            if let Some(slot) = slots.next() {
                drawn.push((
                    exit.depth,
                    crossfade(slot, exit.progress, vec![exit.old.clone()], Vec::new()),
                ));
            }
        }
        // The PC sorts the `chara` container's windows by depth, the deepest first (`0x620b80`). At one depth a
        // leaving character drew under the one taking its slot (script-fixes-13 PC run 2, frames 1101-1103).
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

    /// The scene as it shows at `time`, a time the last [`Engine::step`]'s frame shows, with the two tween passes
    /// before at `prev` and `prevprev`: that step's scene with the stage and the `<ef>` placed at `time` itself and the
    /// message window's frame art faded on the two passes before, as the PC draws them at its own update times.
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

    /// The transition mask `name` names: pending while it is not resident, then none to fade evenly. A mask in no archive
    /// or one that fails is counted, and the change fades evenly as the PC's does.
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

    /// Applies a `<layer>`; false while its picture is not resident.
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
        // The PC's accel reader (`0x6577b0`) maps -1 to transition 0x20 and 1 to 0x1f, which its transition-name
        // table (`0x51cbf0`) names easeOutSine and easeInSine.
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
            // A change ends the running one first, its new picture becoming the old at full alpha (`0x51ef80`). An
            // empty layer has no old picture, so the new fades in over what lies under it.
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

    /// A `<layer parent='chara'>` naming a character shown, as message 162 builds: it slides from where it stands to page
    /// x `x` over `ms`, its depth running to the slot's with it. The tag's y is the slot's, the y every `<char>` stands
    /// at, and its scale 1, as `<char>`'s.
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

    /// Message 162's leave: the character other than `name` standing at page x `x`, if one does, fades out over 0.35 s.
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

    /// Sets the `<cg>` picture's filter or the characters' to `text`'s, on the pictures shown at once: the PC switches
    /// them in one frame, no fade (picture-filters-4, choice-4's PC trace frames 3840-3843 and 3868-3870). A
    /// character's leaving picture keeps its own.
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

    /// What the background on screen draws through: the script's filter, unless an old picture stands in for a passed one.
    fn back_filter(&self) -> Option<gfx::Filter> {
        self.stands_in
            .map_or(self.cg_filter, |stands_in| stands_in.filter)
    }

    /// Shows `back` as the script has it.
    fn show_back(&mut self, back: Option<Back>) {
        self.back = back;
        self.stands_in = None;
    }

    /// Switches the shown `<cg>` picture to its copy blurred as `text` asks, or back to the sharp one; false while
    /// that picture is not resident. The PC cuts to it in one frame (picture-filters-4), so the lookahead loads it
    /// before the set comes.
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

    /// The `<cg>` picture of `src` under `blur`, as [`back_source`]; a blurred copy the platform does not have (an
    /// older Vita install) is reported once in `missing` and the sharp picture shown in its place.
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

    /// Applies a `<char>`; false while its picture is not resident.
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
                // The PC's lookup (`0x65ce40`) finds no file, so the character's layer gets no picture: it vanishes
                // at once and keeps its place until its next `<char>` (script-fixes-18, PC run of `ma_8_8_d`).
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
        // A `<char pl>` sets the slot's position at once (`0x65ec2d`); without a place it stands where the slide has it.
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
            // A change ends the running one first, its new pictures becoming the old at full alpha: `OL3D`'s start
            // (`0x51f2c0`, `0x51f440`) calls its finish (`0x51ef80`), which drops the old list and swaps the new into it.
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

    /// Takes character `name` (none: every character) off the screen, fading it out over `ms` from `time`.
    /// Applies a `<layerclear>`: the story layer of `parent` and `id` goes, or every story layer under `parent` without
    /// an `id`. A layer that is not shown leaves the screen as it is, counted as an unknown tag.
    /// Above 0, `ms` makes each layer leave from `time` as a character does (`0x658800` -> `0x658900`).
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
            // A leave ends a running change first, as every `OL3D` start does (`0x51ef80`).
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
            // The clear handler's instant path empties its container at once (`0x6586e0` -> `0x65a540`, read for the
            // story layers'), so the leaving pictures go too.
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
        // A leave ends a running change first, as every `OL3D` start does (`0x51ef80`): the new picture, at full alpha.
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

    /// Starts a `<cg>` change; false while its picture or mask is not resident, so the old screen stays live and
    /// the transition starts once both are (architecture §3.4). With `hide`, the window hides first: `0x64c390` calls
    /// `0x661df0(0)`, which blocks until the frame whose tween pass reaches the fade's end, and the transition's first
    /// tick, so its start, is the next frame (layer-camera-17: 9 of 9 hides over 4 traces; recorder-wine-11 to 16: 36
    /// hides, `cg_apply` exits 8-80 ms after the hide's return plus the cg's `time`). That is a PC step after the
    /// fade's end, off marie's frame grid: the sweep reads its own clock, so marie's first frame after it shows what the
    /// PC's would (layer-camera-18: the PC starts 5 to 18 ms after the end over 7 changes; a start on marie's next
    /// frame erred +21.9 ms on average). A window already hidden or hiding is not hidden again: `0x661df0` returns at
    /// once when `[0x8912fc]` already holds the state it is asked for, which a hide sets as it starts
    /// (layer-camera-20: 34 of 34 PC `<cg>`s hide exactly when this rule says). The
    /// old screen and the window are captured at `time`, and the hiding window fades under that capture (mask-fix-13
    /// run 1: capture at frame 659, hide 666-670, sweep from 676). A movie's clock starts at `time`, before the hide:
    /// the PC loads the new layer first and plays it under the old screen's capture (movie-frame-7, `mv_11`). A movie
    /// changes as a `<cg>` with no mask, time or hide.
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
        // A shade's fade starts on the PC step after its capture, the step that blurs first (script-fixes-39 run 1).
        let start = if hidden > time {
            title_screen::pc_step(hidden, 1)
        } else if shade {
            title_screen::pc_step(time, 1)
        } else {
            time
        };
        // Skip runs the change at once, as the PC's does: its nine plain and six masked `<cg>`s from New Game to the
        // first choice take 9 PC frames at normal (dialog-26 `align.txt`), and a masked one draws its overlap whole
        // then the new picture alone (script-fixes-33).
        // Inside an `<imgblk>` the block's held capture is the transition: the change shows at the block's end.
        // Config's `cgeffect` at `high` runs it at once too: the handler raises the pictures' flag `0x876074` (`0x61e340`)
        // and takes the skip's branch at `0x64c4cd` when `0x61e380` answers `CGEffectSkip` under it.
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

    /// `<imgblk>`: refused until the characters' fades and moves end, then captures the screen and holds it, at full,
    /// over every change until the block's end.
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

    /// Whether an `<imgblk>`'s capture is held: inside the block.
    fn in_block(&self) -> bool {
        self.scene
            .overlap
            .as_ref()
            .is_some_and(|overlap| overlap.progress.start == BLOCK_HELD)
    }

    /// `</imgblk>`: the held capture fades out over the block's changes in `ms`, at once under skip as a `<cg>`'s.
    fn close_block(&mut self, ms: u32, time: Micros, sink: &mut impl Sink) -> bool {
        if !self.in_block() {
            return true;
        }
        // Config's `cgeffect` at `high` too: the overlap's builder (`0x5469d0`) zeroes the time of an effect whose
        // `type` is not `system` under `CGEffectSkip`, and the block's effect has no type.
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

    /// How far the running `<shake>` moves the camera's centre, in page units. The PC moves the stage's view by
    /// `amp` page units (layer-camera-3, `shake?amp=20` at PC frame 2399: the view's y 300 -> 319.96), so a zoom
    /// scales the shake on the display; the message window keeps its own view (pictures-1: the PC's draw list at
    /// `r_1_1_b`'s first shake moves only the stage). `0x4fbce0` only allocates a map's head node; the tween's target
    /// in `0x5605c0` is not read.
    fn shake_moved(&self, time: Micros) -> [f32; 2] {
        let Some(shake) = self.shake else {
            return [0.0; 2];
        };
        // The PC's tween update `0x642150` sets each tween's now to its end while the skip check `0x5096f0` holds, so
        // a looping shake's every pass ends on its first step and the stage stays at rest (moving-5).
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

    /// Hands a sound command to the mixer. Always applied: sound waits for no picture. A page a skip passes starts
    /// neither its voice nor its `<se>`: over 239 skipped pages at both speeds the PC formats 110 voice lines and traces 10
    /// `<se>` tag events, yet plays no `DirectSound` buffer but its three music tracks' (dialog-29 `voices.txt`); before
    /// the skip, its system voice plays through one. Music and
    /// the stops still apply, and so does a looping effect, which outlives its page (assumed: that stretch has none). The
    /// backlog keeps a passed page's voice.
    fn sound(&mut self, command: &Command, sink: &mut impl Sink) -> bool {
        if let Command::Voice { name } = command {
            self.run.backlog.voice(name);
            self.voice_slot = Some(name.clone());
        }
        let ends_with_its_page = matches!(
            command,
            Command::Se { looping: false, .. } | Command::Voice { .. }
        );
        // The play call (`0x6277d0`) starts no buffer while the jump to the next choice runs (`0x64f560`), yet marks
        // the channel playing: the jump's end starts what stands then.
        let silenced = matches!(command, Command::Sound { .. } | Command::Se { .. });
        if silenced && self.skip.reach == Reach::Choice {
            return true;
        }
        if ends_with_its_page && self.passing() {
            // The PC starts no buffer for a passed `<se>`, yet its handler still stops the effect playing: a looping one
            // ends there (main-11 run `pro`, `r_0_1_pro` under Ctrl: 3 ms after the tag).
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
            // Message 141's handler `0x64d8e0` passes fade 0 while the skip check `0x5096f0` holds: the PC stopped the
            // music at once under skip, no volume steps (main-1 run 1).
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

    /// The running `<ef>`'s capture and layers on a frame at `time` whose tween pass two before ran at `prevprev`,
    /// none once both passes have ended.
    fn effect_at(&self, time: Micros, prevprev: Micros) -> Option<scene::Effect> {
        let running = self.effect.as_ref()?;
        let layers = running.layers(time, prevprev);
        (!layers.is_empty()).then_some(scene::Effect {
            slot: EFFECT_SLOT,
            start: running.start,
            layers,
        })
    }

    /// Starts builder `src` over the display as this frame draws it.
    fn effect(&mut self, src: &str, time: Micros) -> bool {
        self.effect = Effect::build(src, time);
        if self.effect.is_none() {
            self.run
                .missing
                .push((self.frame, format!("effect {src}: no builder")));
        }
        true
    }

    /// Applies a window or screen command: the message window's look, a screen shake, the camera or a picture filter.
    fn stage(&mut self, command: &Command, time: Micros) -> bool {
        match command.clone() {
            Command::MessageFrame { src, visible } => {
                if src.is_some() {
                    self.window.frame = src;
                }
                if let Some(visible) = visible {
                    self.window.hidden = !visible;
                    if !visible {
                        // A hide held for a page the script closes instead would open the next one hidden, after a
                        // film even.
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

    /// Steps the music's dip under a voice, then plays a load's rising starts once they are due, then the story SVGs'
    /// sounds.
    fn play_due_sounds(&mut self, time: Micros, sink: &mut impl Sink) {
        self.duck_bgm(time);
        if self
            .load_rises
            .as_ref()
            .is_some_and(|(due, _)| time >= *due)
        {
            // The saved page still waits: no input and no skip turns it before this, so nothing the script plays comes first.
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
        // reader-12 `mute` run: with the speaker's box off (`Sound` entry `True,<volume>`), the page's voice, `V` and the
        // menu's Voice opened no file and started no buffer, where the box on played each at -40.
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

    /// Ends the logo at its time: the scenario's close starts, or the title opens.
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

    /// Plays focus as the title takes input, `onComplete`'s `newgame_btn.focus()` (logo-fix-24 run 1: 46 ms after it),
    /// before any input of that frame.
    fn first_focus(&mut self, time: Micros, sink: &mut impl Sink) {
        if self
            .title
            .as_mut()
            .is_some_and(|title| title.take_first_focus(time))
        {
            self.play(Audio::System(SystemSe::Focus), sink);
        }
    }

    /// Applies held commands in order until one waits for its pictures, counting each late one.
    /// Traces the pictures and masks found missing since the counts `missing` and `masks`.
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
    /// Stands every story layer's SVG and the `<cg>`'s at the cell it shows at `at`, as a load does, or runs them on
    /// again when `None`: `tools engine-sweep` holds a loaded run against one that was never saved, whose SVGs still move.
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

    /// Applies the held commands, starting what they start at `time`; captures still happen on this frame.
    fn apply(&mut self, time: Micros, sink: &mut impl Sink, pictures: &mut impl Pictures) {
        while self.restoring > 0 {
            // A `<layer>` runs on from where it started, so a pan running at the save goes on after the load as on
            // the PC (coverage-2: `ka_13_13_m`'s PC load moves on at the unbroken run's rate, not at its end; saves-6:
            // `r_1_1_d`'s 25 s layer fade, saved 2.68 s in, reached full 23.3 s after `loadgame`). A story SVG on a
            // layer then stands at the cell it showed (`StorySvg::stands_at`), and so does a `<cg>`'s (leftovers-7:
            // `re_12_12_e`'s `noise` `<cg>`, saved 3 s into its first `_ms_pause`, drew mirror y, the save run's last
            // cell, in all 253 draws over 20 s after `loadgame`). A `<layercamera>` runs on
            // the same way, as on the PC (saves-6: `ma_13_13_r2`'s 5 s pan saved 1.77 s in ends 3.97 s after
            // `loadgame`, not restarted and not at its end on the first frame).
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
        // The PC asks to jump through a modal box (`0x6217a0`): the script stands until the answer (reader-8 run 2: no
        // page message in the 115 s the box stood).
        while !(self.yes_no.is_some() && self.asking == Ask::NextChoice)
            && (self.pass_picture(time, sink)
                || !self.waits_for_passed()
                    && self.held_copies_baked(time, pictures)
                    && self.apply_one(time, sink, pictures))
        {}
    }

    /// Whether the scene the held commands leave can be drawn with no filtered copy left to bake: they wait for the
    /// copies as for the pictures. One whose picture still loads is asked again once it is in. A high skip keeps the
    /// last whole scene on screen for that ([`Engine::thaw`]), and the jump to the next choice draws none.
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
        // Set while a picture held behind it loads, a filter would show on the picture that one replaces.
        let early = !whole && matches!(self.held.front(), Some(Command::Filter { .. }));
        self.copies_baked(&layers) && !early
    }

    /// The pictures under a filter once the held commands apply, but for those that still load, and whether none does.
    /// An SVG's come whole: one it shows later is under the filter by then.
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

    /// Shows movie `src` as the background, to play once; false while it loads.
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

    /// Messages 173, 104 and 105: where the text block sits, how fast segments type and the text's size.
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

    /// The first held command, with no time of its own inside an `<imgblk>`.
    fn next_held(&self) -> Option<Command> {
        let mut command = self.held.front()?.clone();
        // The PC's reader of a `<layer>`'s, `<layerclear>`'s and `<char>`'s `time` (`0x65bac0`) returns 0 while the skip
        // check `0x5096f0` holds, as it does inside an `<imgblk>`; a tween already running then goes on, on the
        // animators' clock (`ka_13_13_m` 31436's pan crept on at 2x, `ka_13_13_x` 31556's, tagged under skip, stood at
        // its end). `<layercamera>` reads its own time. The command stands so, and a save after it keeps the end.
        // Config's `cheffect` and `cgeffect` at `high` take the time away too: the same reader gives a tag of
        // `type='char'` none under `CharaEffectSkip` (`0x6294e0`) and any other none under `CGEffectSkip` (`0x6294d0`).
        // Only `<char>`'s own `<layer>` carries that type (`0x65d980`'s format `0x76a948`; no tag of the exec's has it).
        // `<charclear>`'s handler (`0x65ed50`) raises the characters' flag `0x876078` and asks `0x61e380`, which
        // answers `CharaEffectSkip` under it.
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

    /// Applies the first held command; false while it waits for its pictures or none is held.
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

    /// Traces a window show or hide started since the last one traced.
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

    /// Traces the sweep start of a change recorded since the count `changes`, masked or not: the PC's `EFFECT_overlap`
    /// logs a `mask_tick` for both (layer-camera-13: `r_6_6_i`'s 1 s `<cg>` with `mask=''`).
    fn trace_sweep(&self, changes: usize, sink: &mut impl Sink) {
        if self.run.changes.count() > changes
            && let Some(overlap) = &self.scene.overlap
        {
            sink.event(&Event::Sweep {
                start: overlap.progress.start,
            });
        }
    }

    /// Marks what `command` shows in the Extra gallery, as the PC's `<cg>`, layer and movie handlers do at their `src`
    /// (`0x659db0`, `0x51d6f0`, `0x64ca30` -> `0x647d40`), and the scene a `<scene caption>` passes. A skipped page
    /// marks too: the PC's mark has no skip test. A load's replay of what stood marks nothing, as it runs no tag.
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

    /// Records `command`, applied `frames` frames after it was first refused, as a late start.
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

/// A story layer's picture once resident.
enum Shown {
    Flat(Layer),
    Svg(StorySvg),
}

/// What a `<layer>`'s source shows: a story picture, or a character's picture in the characters' `filter`, which the
/// PC hands the layer with it (`0x6596a1`-`0x65978e`).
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

/// Story picture `src` once it and every picture it names are resident; an SVG one starts its clock at `time`.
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

/// The `<cg>` picture's blur amount after filter string `text`, from `blur`: an unknown string leaves it.
fn cg_blur(text: &str, blur: Option<f32>) -> Option<f32> {
    match scene::filter::parse(text) {
        scene::filter::Setting::Blur(amount) => Some(amount),
        scene::filter::Setting::Clear | scene::filter::Setting::Set(_) => None,
        scene::filter::Setting::Unknown => blur,
    }
}

/// The picture a `<cg>` of `src` shows under `blur`: [`scene::filter::blurred`]'s copy, `black` never blurred.
fn cg_name(src: &str, blur: Option<f32>) -> String {
    match blur {
        Some(amount) if src != "black" => scene::filter::blurred(src, amount),
        _ => src.to_owned(),
    }
}

/// `<cg>` picture `src` once it and every picture it names are resident; a story SVG starts its clock at `time`.
fn back_source(
    src: &str,
    time: Micros,
    pictures: &mut impl Pictures,
) -> Result<Option<Back>, String> {
    // The PC's black is the 800x600 page: 1280x960 display px at zoom 1, 3200x2400 at zoom 2.5 (moving-2, page
    // records of l-035, l-061), so a zoomed camera panned near the page's top still shows no edge of it.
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

/// The archive path of every `<a:audio>` in `nodes`, below `dir`: a `.wav` href stands for the `.ogg` beside it
/// (**assumed** from the archive, which holds only the `.ogg`).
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

/// Every image href in `nodes`, `<defs>` included, each once.
fn images(nodes: &[screen::Node], hrefs: &mut Vec<String>) {
    for node in nodes {
        match &node.kind {
            screen::Kind::Image { href, .. } if !hrefs.contains(href) => hrefs.push(href.clone()),
            screen::Kind::Group { children, .. } => images(children, hrefs),
            _ => {}
        }
    }
}

/// Stamps a script run's calls with the PC step it resumes on (`start`), when that is not its frame's time.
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

/// The last tag of the PC's `clear` (`0x64e250`): `<msgframe src='normal' visibility='hidden'>`. The PC runs it at
/// engine start, after each load and on the return to the title (load-click run 2: 11 runs, each after a save's
/// `flag load`; title-start run 1 seq 70623, after the scenario end).
fn clear_frame() -> Command {
    Command::MessageFrame {
        src: Some(message_window::DEFAULT_FRAME.to_owned()),
        visible: Some(false),
    }
}

/// A layer that only marks where `content`'s text draws ([`scene::Mark`]).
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

/// From a return's wipe end to the title's open: the window's 300 ms hide, the 0.5 s effect over it and 1 s of black
/// (screens-15: 32464 to 34339 ms under Wine, 1875 ms).
const RETURN_HOLD: Micros = 1_800_000;

/// The PC's whole `clear` (`0x64e250`) but its `<msgframe>`, which the return runs once its wipe ends, as the return to the title runs it, but for its `<soundstop>`: message
/// 1000's music fade has already handed the channel's handle to the player and zeroed it (`0x627850`), so that
/// `<soundstop>` finds no handle and the fade runs its 500 ms. Its five `<layerclear>`s
/// (`back`, `chara`, bare, `cutin`, `front`) leave no story layer or character, which the clears here cover but for
/// `back`: marie keeps the `<cg>` picture (scoreboard, known differences). Marie shows no `front` layer.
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

/// A story SVG's clock `elapsed` in seconds, so a 15 fps cell's step lands on the frame of ours that reaches it
/// (main-30: in whole ms, show + 66.7 ms read 66 ms, short of the `noise` SVG's 1/3 step). [`frame_time`] rounds
/// down, so a span between two frames reads up to 1 us short: it counts up to its last us, as [`frame_at`] does.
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

/// The textures `layers` draw from, a crossfade's old and new layers and its rule picture too.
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
