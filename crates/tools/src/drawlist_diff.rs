//! `tools drawlist-diff [--times] [--all] [--trace <marie trace.jsonl> [--partial]] [--offset-ms <ms>] <pc.jsonl> <marie.jsonl>`: compares the PC recorder's draw list with
//! marie's `--drawlist` records (research/drawlist.md), quad by quad.
//!
//! The PC's draws are typed by the path that issued them (research/drawlist.md "What the PC draws"): `picture`,
//! `fill`, `transition`, `movie`, `glyph`. Marie's quads are typed by their texture name. Within a frame, quads pair
//! up by kind and their order within that kind. A glyph is one PC `dl_quad` (its edge copies batched in one draw)
//! against marie's run of quads on one `glyph:` texture: the edge copies, then the fill. The PC's `dl_quad.dest` is
//! the glyph rect `0x513c20` gets, before it moves the fill one unit right and down ([`GLYPH_FILL_SHIFT`]), so marie's
//! fill box is moved back by that unit before it is compared.
//!
//! Frames align by engine ms. The PC's clock starts at an arbitrary value, so with `--trace <marie trace.jsonl>` the
//! two runs are anchored on the script calls both made (the PC recorder's `script_call` and its
//! `svgScript_callFunction` log lines, its `setFocus <n> <layer>` log line as a dialog opens, its `<ef>` tags and each
//! mask sweep's start (`mask_tick`'s `start`); marie's `call`, `dialog_call`, `ef` tags and `sweep` starts; matched as a longest common subsequence by name): a PC frame keeps its distance from the latest anchor at or before it, and its
//! findings are keyed by marie's label at that anchor. Without a trace both sides are anchored at their first frame
//! that draws a quad; `--offset-ms` gives the marie ms that matches the PC's first `dl_frame` instead. Each PC frame is
//! compared with marie's latest record at or before the aligned time; the gap between the two times is reported,
//! since a coarse `--at-ms` step leaves tweens apart. `--times` prints those aligned times as an `--at-ms` list, so a
//! second marie run can write exactly them, each as `ms@prev@prevprev` with the PC's two passes before it (the message
//! window's elements land two passes late). After a resource cache wait the PC's scene pictures run ahead of its page
//! ([`PcCalls::picture_shift`]): they are compared with marie's record at the frame's time plus that shift, and
//! `--times` names that time too. Times are kept in us: the PC's clock ticks in whole ms, marie's records
//! and frames fall between (frame 226 is at 7,533.333 ms), and a marie call's time is its frame's exact time.
//! A PC frame with a `tween_tick` (the recorder logs the PC's tween pass in draw-list runs) takes that pass's update
//! time, base + now, instead of its `Present` ms: the PC evaluates every tween of the frame at that time.
//! `--all` prints every difference span, not only the first [`SHOWN`].
//!
//! Anchoring needs both runs to start at the same point ([`same_start`]): the PC at its `label_jump` label, else
//! `main`; marie at its trace header's `start`. A slice from the middle of a run embeds its common calls anywhere in a
//! whole run, and the longest common subsequence picks the embedding with most matches, not the true one (ef-19:
//! a trace from a save paired its tags with the PC's tags of another scene). The diff refuses such a pair; `--partial`
//! compares it anyway, for a deliberate partial comparison.
//!
//! A movie draw is named `movie:<file>@<frame>` on both sides; the PC's frame is the `dl_movie` count logged just
//! before the draw. Two frames of one file differ as one finding, marie's frame minus the PC's, so a steady offset
//! reads as one span. The PC's frame clear (`0x517106`) pairs with marie's display `dl_clear` by colour and rect.
//!
//! Marie draws a DZI picture as one quad per tile; the PC draws one quad per picture. A run of one DZI file's tile
//! quads that tiles one rect seamlessly (edge to edge, same colour and blend) is compared as one quad over that rect;
//! a run that does not stays per tile and is a finding.
//!
//! A PC draw's colour is texture stage 0's factor: its colour and alpha ops over the vertex diffuse and `TFACTOR`, the
//! texture counting as white. Traces from before the recorder logged `stage0` take the vertex diffuse, else the
//! `Sprite3D` window's colour at the window's inherited alpha (`dl_window`).
//!
//! A PC draw with untransformed `XYZ` vertices (pictures, fills, `<ef>` passes) is projected through its
//! `dl_transform` (world, view, projection, then the 1280x720 viewport); `EFFECT_ef` draws are the `effect` kind,
//! against marie's quads over capture slot 1 (the engine's `EFFECT_SLOT`); slot 0 is the transition's capture.
//!
//! Differences are exact but for one: a dest edge within one 1/256 px step ([`SUBPIXEL`]) of the PC's is the same edge,
//! since the PC's projected edges are snapped to that grid ([`POSITION_TOLERANCE`]). Equal findings on consecutive
//! frames merge into one span.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use serde_json::Value;

/// How many difference spans are printed in full.
const SHOWN: usize = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Picture,
    Fill,
    Transition,
    /// An `<ef>` effect pass over the captured screen (`EFFECT_ef` on the PC).
    Effect,
    Movie,
    Mask,
    Glyph,
    Clear,
    Other,
}

#[derive(Debug, Clone, PartialEq)]
struct Quad {
    kind: Kind,
    /// Left, top, right, bottom in the PC's 1280x720 pixels; `None` where the PC logs no vertices (`dp`).
    dest: Option<[f64; 4]>,
    /// The ARGB colour factor; `None` where the PC's vertices carry no diffuse colour.
    fill: Option<u32>,
    /// A glyph's edge colour.
    edge: Option<u32>,
    blend: Option<[i64; 4]>,
    /// The stable texture name; the PC has one only from drawlist-3 on.
    texture: Option<String>,
}

#[derive(Debug, Default)]
struct Frame {
    /// Engine time in us.
    us: i64,
    /// The PC's page reveal clock for the frame in engine us: `dl_frame`'s `now`, which the PC's glyph fades read.
    reveal_us: Option<i64>,
    quads: Vec<Quad>,
    /// Marie's DZI files whose tile quads do not tile one rect seamlessly, left per tile.
    unmerged: Vec<String>,
    /// A PC frame presented while a script call waits for the resource cache ([`RESOURCE_WAIT`]) or a tag decodes its
    /// picture ([`TagLoad`]): load, never paired.
    loading: bool,
    /// How far the PC's pictures run ahead of the frame's anchored time after a resource cache wait, in us
    /// ([`PcCalls::picture_shift`]).
    picture_shift: Option<i64>,
}

fn hex(value: &Value) -> Option<u32> {
    u32::from_str_radix(value.as_str()?.trim_start_matches("0x"), 16).ok()
}

/// How far `0x513c20` moves a glyph's fill from its rect, right and down: one rect unit, one 1280x720 pixel
/// (research/system-screens.md, "Text edge").
const GLYPH_FILL_SHIFT: f64 = 1.0;

/// How far apart, in each axis, two of one glyph's quads can sit in marie's list: its edge copies sit up to one unit
/// either side of the fill, one 1280x720 pixel (scene `text::edged`). The next glyph starts further along.
const GLYPH_EDGE_SPREAD: f64 = 2.0;

fn floats<const N: usize>(value: &Value) -> Option<[f64; N]> {
    let list = value.as_array()?;
    let mut out = [0.0; N];
    if list.len() != N {
        return None;
    }
    for (slot, item) in out.iter_mut().zip(list) {
        *slot = item.as_f64()?;
    }
    Some(out)
}

fn blend(value: &Value) -> Option<[i64; 4]> {
    let list = value.as_array()?;
    let mut out = [0; 4];
    if list.len() != 4 {
        return None;
    }
    for (slot, item) in out.iter_mut().zip(list) {
        *slot = item.as_i64()?;
    }
    Some(out)
}

fn read_lines(path: &Path) -> Result<Vec<Value>, String> {
    let text =
        std::fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(text
        .lines()
        .filter(|line| {
            line.contains("\"dl_")
                || line.contains("\"script_call\"")
                || line.contains("\"tween_tick\"")
                || line.contains("\"tween_build\"")
                || line.contains("\"text_speed\"")
                || line.contains(DIALOG_CALL)
                || line.contains(DIALOG_OPEN)
                || line.contains(EF_TAG)
                || line.contains(RESOURCE_WAIT)
                || (line.contains("\"tag\"") && line.contains(TAG_SRC))
                || line.contains("\"mask_tick\"")
                || line.contains("\"label_jump\"")
        })
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect())
}

/// The PC's log line as a dialog's `svgScript` function starts, followed by the function's name.
const DIALOG_CALL: &str = "svgScript_callFunction ";
/// The PC's log line as a dialog opens and takes the focus (`setFocus NULL` is its close), followed by the focus.
const DIALOG_OPEN: &str = "setFocus ";
/// The start of the PC's `<ef>` tag text, followed by the effect's name.
const EF_TAG: &str = "<ef src='";
/// The PC's log line as a script call waits for its resource cache: `_ms_message` waits for the page's text textures,
/// made on a loader thread while frames go on. Load time under Wine is not behaviour: marie makes them at once, so its
/// `_ms_message` and `_ms_out` are at one time (window-fade-14: the PC's 10 frames of `ResourceCache_wait 21` at
/// 127234767-127234914 ms set its empty screen against marie's window fading in at 10,528-10,675 ms).
const RESOURCE_WAIT: &str = "ResourceCache_wait ";
/// The attribute naming the picture a PC tag loads.
const TAG_SRC: &str = " src='";
/// The tag whose picture load [`TagLoad`] skips.
const LAYER_TAG: &str = "<layer ";
/// Marie's `dialog_call` name for [`DIALOG_OPEN`].
const SET_FOCUS: &str = "setFocus";

/// The PC's once-per-Present clear of the back buffer. Its other clear site, `0x50fa94`, clears a capture target or
/// the startup screen; marie's capture passes are left out of the diff too.
const FRAME_CLEAR: &str = "0x517106";

/// The whole 1280x720 back buffer, which a clear with no rect covers.
const VIEWPORT: [f64; 4] = [0.0, 0.0, 1280.0, 720.0];

/// The box a clear covers: the bounds of its rects, or the whole viewport when it has none.
fn clear_rect(rect: &Value) -> Option<[f64; 4]> {
    let Some(list) = rect.as_array() else {
        return Some(VIEWPORT);
    };
    list.iter().filter_map(floats::<4>).reduce(|a, b| {
        [
            a[0].min(b[0]),
            a[1].min(b[1]),
            a[2].max(b[2]),
            a[3].max(b[3]),
        ]
    })
}

/// A movie texture's stable name: `movie:<file>@<frame>`, the file as marie names it (`/` separators).
fn movie_name(file: &str, frame: i64) -> String {
    format!("movie:{}@{frame}", file.replace('\\', "/"))
}

/// The PC's draw path, by the return address of its D3D9 call.
fn pc_kind(draw: &Value) -> Option<Kind> {
    let call = draw["call"].as_str()?;
    if call == "clear" {
        return (draw["ret"].as_str()? == FRAME_CLEAR).then_some(Kind::Clear);
    }
    if call == "stretch" {
        return None;
    }
    if call == "dipup" {
        return Some(Kind::Glyph);
    }
    if draw["class"].as_str() == Some("EFFECT_ef") {
        return Some(Kind::Effect);
    }
    Some(match draw["ret"].as_str()? {
        "0x510352" => Kind::Picture,
        "0x5101d2" => Kind::Fill,
        "0x513315" | "0x513622" => Kind::Transition,
        "0x508c9d" => Kind::Movie,
        _ => Kind::Other,
    })
}

/// A draw's world, view and projection matrices (`dl_transform`), each row-major as D3D9 applies them to a row vector.
type Transform = [[f64; 16]; 3];

fn transform(event: &Value) -> Option<Transform> {
    Some([
        floats::<16>(&event["world"])?,
        floats::<16>(&event["view"])?,
        floats::<16>(&event["proj"])?,
    ])
}

/// D3D9's `D3DFVF_POSITION_MASK` and its untransformed `D3DFVF_XYZ`: such vertices go through the draw's transforms.
const FVF_POSITION_MASK: u32 = 0x400e;
const FVF_XYZ: u32 = 0x2;

/// The logged matrices are f32 decimals, so their product carries noise far below a pixel. Projected positions are
/// snapped to 1/256 px, finer than any D3D9 rasterizer's sub-pixel grid, so that noise is no finding.
const SUBPIXEL: f64 = 256.0;

/// The PC's projected edge is marie's exact edge rounded to the [`SUBPIXEL`] grid, so the two can sit up to half a step
/// apart, and marie's f32 edge on a step boundary rounds either way: one whole step is the widest gap that is still the
/// same edge (ef-15: 740 of 781 effect spans were such gaps, max 0.0021 px; snapping marie too left 44 boundary flips).
const POSITION_TOLERANCE: f64 = 1.0 / SUBPIXEL;

/// An `XYZ` vertex in the PC's 1280x720 pixels: world, view and projection, the divide by w, then the viewport.
fn project(transform: &Transform, x: f64, y: f64, z: f64) -> (f64, f64) {
    let mut v = [x, y, z, 1.0];
    for m in transform {
        v = std::array::from_fn(|j| (0..4).map(|k| v[k] * m[k * 4 + j]).sum());
    }
    let screen_x = f64::midpoint(v[0] / v[3], 1.0) * VIEWPORT[2];
    let screen_y = f64::midpoint(1.0, -v[1] / v[3]) * VIEWPORT[3];
    let snap = |value: f64| (value * SUBPIXEL).round() / SUBPIXEL;
    (snap(screen_x), snap(screen_y))
}

/// Bounding box and diffuse colour of an `UP` draw's logged vertices, projected through `transform` when the draw's
/// vertices are untransformed `XYZ`.
fn vertices(draw: &Value, transform: Option<&Transform>) -> (Option<[f64; 4]>, Option<u32>) {
    let Some(list) = draw["v"].as_array().filter(|list| !list.is_empty()) else {
        return (None, None);
    };
    let xyz = hex(&draw["fvf"]).is_some_and(|fvf| fvf & FVF_POSITION_MASK == FVF_XYZ);
    let transform = transform.filter(|_| xyz);
    let mut box_ = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for vertex in list {
        let (Some(x), Some(y)) = (vertex[0].as_f64(), vertex[1].as_f64()) else {
            return (None, None);
        };
        let z = vertex[2].as_f64().unwrap_or(0.0);
        let (x, y) = transform.map_or((x, y), |transform| project(transform, x, y, z));
        box_ = [
            box_[0].min(x),
            box_[1].min(y),
            box_[2].max(x),
            box_[3].max(y),
        ];
    }
    let diffuse = list[0].as_array().and_then(|v| v.iter().find_map(hex));
    (Some(box_), diffuse)
}

/// The colour factor texture stage 0 applies to the texture (research/drawlist.md "The record"): each of its colour
/// and alpha ops over its args, the texture itself counting as white, as its name identifies it. `None` for an op
/// other than `SELECTARG1`, `SELECTARG2` or `MODULATE`, or a trace from before the recorder logged stage 0. Traces from
/// ef-4 to logo-fix-9 carry stage 0 as `stage0`, later ones as `stages[0].ops`.
fn stage0_factor(draw: &Value, diffuse: Option<u32>) -> Option<u32> {
    let stage0 = if draw["stages"].is_array() {
        &draw["stages"][0]["ops"]
    } else {
        &draw["stage0"]
    };
    let ops: [i64; 6] = std::array::from_fn(|index| stage0[index].as_i64().unwrap_or(-1));
    let tfactor = hex(&draw["tfactor"]);
    let diffuse = diffuse.unwrap_or(0xffff_ffff);
    let arg = |code: i64| match code {
        D3DTA_DIFFUSE | D3DTA_CURRENT => Some(diffuse),
        D3DTA_TEXTURE => Some(0xffff_ffff),
        D3DTA_TFACTOR => tfactor,
        _ => None,
    };
    let combine = |op: i64, arg1: i64, arg2: i64, mask: u32| -> Option<u32> {
        let (a, b) = (arg(arg1)?, arg(arg2)?);
        let value = match op {
            D3DTOP_SELECTARG1 => a,
            D3DTOP_SELECTARG2 => b,
            D3DTOP_MODULATE => (0..4).fold(0, |out, byte| {
                let shift = byte * 8;
                let product = ((a >> shift) & 0xff) * ((b >> shift) & 0xff);
                out | ((product + 127) / 255) << shift
            }),
            _ => return None,
        };
        Some(value & mask)
    };
    let colour = combine(ops[0], ops[1], ops[2], 0x00ff_ffff)?;
    let alpha = combine(ops[3], ops[4], ops[5], 0xff00_0000)?;
    Some(alpha | colour)
}

const D3DTOP_SELECTARG1: i64 = 2;
const D3DTOP_SELECTARG2: i64 = 3;
const D3DTOP_MODULATE: i64 = 4;
const D3DTA_DIFFUSE: i64 = 0;
const D3DTA_CURRENT: i64 = 1;
const D3DTA_TEXTURE: i64 = 2;
const D3DTA_TFACTOR: i64 = 3;

/// The colour factor a `Sprite3D` window draws with: its `color` with the alpha byte scaled by the window's inherited
/// `alpha` (research/drawlist.md "Window and texture identity"). The picture draw's vertices carry no colour.
fn window_fill(window: &Value) -> Option<u32> {
    let color = hex(&window["color"])?;
    let alpha = window["alpha"].as_f64()?;
    let scaled = (f64::from(color >> 24) * alpha).round().clamp(0.0, 255.0);
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to 0..=255"
    )]
    let scaled = scaled as u32;
    Some((scaled << 24) | (color & 0x00ff_ffff))
}

/// The dialog function a PC `log` event starts, or [`SET_FOCUS`] as a dialog opens, if any.
fn dialog_call(event: &Value) -> Option<String> {
    let text = event["text"].as_str()?;
    if let Some(name) = text.strip_prefix(DIALOG_CALL) {
        return Some(name.to_owned());
    }
    let focus = text.strip_prefix(DIALOG_OPEN)?;
    (focus != "NULL").then(|| SET_FOCUS.to_owned())
}

/// Whether a PC `log` event starts a resource cache wait ([`RESOURCE_WAIT`]).
fn resource_wait(event: &Value) -> bool {
    event["text"]
        .as_str()
        .is_some_and(|text| text.starts_with(RESOURCE_WAIT))
}

/// A PC `<ef src='effectN'>` tag as the call name marie's `ef` tag reads as. The recorder logs each tag twice (its
/// `native` and its `log` source); only the `log` one is taken.
fn ef_tag(event: &Value) -> Option<String> {
    let src = event["text"]
        .as_str()?
        .strip_prefix(EF_TAG)?
        .strip_suffix("'>")?;
    Some(format!("<ef {src}>"))
}

/// The picture a PC `<layer>` tag native is loading, by its `src`. The PC presents frames inside the native while it
/// decodes the picture, before the picture's `dl_picture`; load time under Wine, not behaviour: marie decodes at once
/// (window-fade-15: frames 1630-1633 inside `<layer ... src='cut01'>` laid the old scene over marie's cut01 at
/// 47,664-47,728 ms). The load ends at that picture, a tween build, a mask tick or the next script call. `<cg>` natives
/// stay compared: they run fades and sweeps before their picture (window-fade-16: 31 and 85 frames of a 300 ms fade
/// inside `<cg src='black'>`).
#[derive(Default)]
struct TagLoad(Option<String>);

impl TagLoad {
    fn event(&mut self, event: &Value) {
        match event["ev"].as_str() {
            Some("tag") if event["source"] == "native" => self.tag(event),
            Some("dl_picture") => self.picture(event),
            Some("script_call" | "mask_tick" | "tween_build") => self.0 = None,
            _ => {}
        }
    }

    fn tag(&mut self, event: &Value) {
        self.0 = event["text"]
            .as_str()
            .filter(|text| text.starts_with(LAYER_TAG))
            .and_then(|text| text.split_once(TAG_SRC))
            .and_then(|(_, rest)| rest.split_once('\''))
            .map(|(src, _)| src.to_owned());
    }

    fn picture(&mut self, event: &Value) {
        let file = event["name"]
            .as_str()
            .and_then(|name| name.rsplit('\\').next())
            .map(|file| file.rsplit_once('.').map_or(file, |(stem, _)| stem));
        if self.0.as_deref() == file {
            self.0 = None;
        }
    }

    const fn loading(&self) -> bool {
        self.0.is_some()
    }
}

/// A PC script call: its name, the engine time in us it ran at, and the index of the first frame the PC presented after
/// it. Time alone cannot order a call against the frames: a call that builds tweens is at the last pass's time, the time
/// of the frame drawn before it.
#[derive(Debug, PartialEq, Eq)]
struct PcCall {
    name: String,
    us: i64,
    frame: usize,
}

/// The anchor a masked change's sweep start makes on both sides: the PC's `mask_tick` `start`, marie's `sweep` event.
/// A mask span's frames then keep their time since the sweep start, where both sides' progress is 0, whatever came
/// between the script call and the sweep (a window hide, pictures loading).
const SWEEP: &str = "<sweep>";

/// The anchor a message window show or hide makes on both sides: the PC's `tween_build` whose target is its window,
/// marie's `window` event. The PC builds a hide's tween after loading the next pictures, and load time under Wine is
/// not behaviour: the fade's frames keep their time since its start.
const WINDOW: &str = "<window>";

/// The PC's script calls each at the engine time of the first event after it that reads the clock: a `tween_build`, a
/// `tween_tick` or a `dl_frame`. A call before a tween pass, and a call that builds tweens, is at the tweener's time,
/// the clock the script ran on and its tweens start from: the last pass's update time while the tweener runs, or, when
/// the next pass shows a new base (an idle tweener takes the build's ms as its base), that base (diff-guard: cut01's
/// fade at 47.65 s starts at the last pass, 22 ms before the next one). A stalled frame leaves the last pass well before the call (ef-16: effect2's
/// build at 119829173 ms starts its tweens at base + 884, 119829098, 75 ms earlier).
#[derive(Default)]
struct PcCalls {
    calls: Vec<PcCall>,
    /// Calls not yet timed, with the index of the frame being built and their ordinal.
    pending: Vec<(String, usize, usize)>,
    /// Calls that built tweens, at the build's time, with their ordinal, until the next pass shows whether the tweener
    /// kept its base.
    built: Vec<(PcCall, usize)>,
    /// Calls registered so far; a call's ordinal is the count before it.
    registered: usize,
    /// Each timed call's time by ordinal.
    times: BTreeMap<usize, i64>,
    /// The call a resource cache wait started in, by ordinal.
    wait_from: Option<usize>,
    /// Each resource cache wait since the pictures' clock last restarted: the call it started in and the call it held,
    /// by ordinal ([`PcCalls::picture_shift`]).
    picture_waits: Vec<(usize, usize)>,
    /// The last pass's base and update time.
    last_pass: Option<(i64, i64)>,
    /// The latest sweep start: every tick of one sweep logs the same start.
    last_sweep: Option<i64>,
    /// Frames presented so far.
    frames: usize,
    /// The time of the last presented frame's tween pass, from its `clock`: a script call after its `Present` reads
    /// that clock.
    last_pass_clock: Option<i64>,
    /// Inside a resource cache wait ([`RESOURCE_WAIT`]), which the next call ends.
    loading: bool,
}

impl PcCalls {
    fn call(&mut self, name: String) {
        if let (true, Some(from)) = (self.loading, self.wait_from) {
            self.picture_waits.push((from, self.registered));
        }
        self.loading = false;
        self.pending.push((name, self.frames, self.registered));
        self.registered += 1;
    }

    /// A `ResourceCache_wait` log, in the call registered last.
    const fn resource_wait(&mut self) {
        if !self.loading {
            self.wait_from = self.registered.checked_sub(1);
        }
        self.loading = true;
    }

    /// A tween build, a picture tag or a sweep: the pictures run on the clock from here on.
    fn restart_pictures(&mut self) {
        self.picture_waits.clear();
    }

    /// After resource cache waits, the time from the call each wait started in to the call it held, summed: the PC
    /// presents frames during a wait, so its pictures' tweens, started before it, run that much ahead of the held call's
    /// anchor, while its page and window start from the held call (window-fade-16: cut01's fade and slide lead marie by
    /// `_ms_out` - `_ms_message` = 48 ms). Marie makes its resources at once. `None` once a tween build, a picture tag or
    /// a sweep restarts the pictures' clock.
    fn picture_shift(&self) -> Option<i64> {
        if self.picture_waits.is_empty() {
            return None;
        }
        self.picture_waits
            .iter()
            .map(|(from, held)| Some(self.times.get(held)? - self.times.get(from)?))
            .sum()
    }

    fn timed(&mut self, us: i64) -> Vec<(PcCall, usize)> {
        let timed: Vec<(PcCall, usize)> = std::mem::take(&mut self.pending)
            .into_iter()
            .map(|(name, frame, ordinal)| (PcCall { name, us, frame }, ordinal))
            .collect();
        self.times
            .extend(timed.iter().map(|(call, ordinal)| (*ordinal, call.us)));
        timed
    }

    fn keep(&mut self, timed: Vec<(PcCall, usize)>) {
        self.times
            .extend(timed.iter().map(|(call, ordinal)| (*ordinal, call.us)));
        self.calls.extend(timed.into_iter().map(|(call, _)| call));
    }

    /// A `tween_build`; one whose target is its window is a window fade ([`WINDOW`]).
    fn tween_build(&mut self, event: &Value) {
        if event["window"]
            .as_str()
            .is_some_and(|window| event["target"] == window)
        {
            self.call(WINDOW.to_owned());
        } else {
            self.restart_pictures();
        }
        let built = self.timed(event["ms"].as_i64().unwrap_or(0) * 1000);
        self.built.extend(built);
    }

    /// A tween pass at `us` with the tweener's `base` and its update time `update`.
    fn tween_tick(&mut self, us: i64, base: Option<i64>, update: Option<i64>) {
        let tweener_us = match (self.last_pass, base) {
            (Some((last_base, last_update)), Some(base)) if last_base == base => Some(last_update),
            (_, base) => base,
        };
        let built = std::mem::take(&mut self.built)
            .into_iter()
            .map(|(call, ordinal)| {
                let us = tweener_us.unwrap_or(call.us);
                (PcCall { us, ..call }, ordinal)
            })
            .collect();
        self.keep(built);
        let timed = self.timed(tweener_us.unwrap_or(us));
        self.keep(timed);
        if let (Some(base), Some(update)) = (base, update) {
            self.last_pass = Some((base, update));
        }
    }

    /// A `mask_tick` with its sweep's start at `start_us`. The sweep anchors the frame the tick is in, but its start
    /// can precede calls of that frame that were timed before the tick: it goes before them.
    fn mask_tick(&mut self, start_us: i64) {
        self.restart_pictures();
        if self.last_sweep == Some(start_us) {
            return;
        }
        self.last_sweep = Some(start_us);
        let frame = self.frames;
        let at = self
            .calls
            .iter()
            .rposition(|call| call.frame != frame || call.us <= start_us)
            .map_or(0, |index| index + 1);
        self.calls.insert(
            at,
            PcCall {
                name: SWEEP.to_owned(),
                us: start_us,
                frame,
            },
        );
    }

    /// A `Present` at `us`, of a frame whose tween pass ran (or would have) at `pass_clock`. A call before it with no
    /// tween pass between ran on the last frame's clock (window-fade-10: a `_ms_out` after a stalled frame starts its
    /// segment there), timed as that frame's pass.
    fn present(&mut self, us: i64, pass_clock: Option<i64>) {
        let built = std::mem::take(&mut self.built);
        self.keep(built);
        let timed = self.timed(self.last_pass_clock.unwrap_or(us));
        self.keep(timed);
        self.last_pass_clock = pass_clock;
        self.frames += 1;
    }
}

/// The PC run's frames, its script calls ([`PcCalls`]) and where it starts: `label:` the label the recorder plays at the
/// scenario start (`label_jump`), else first boot's `main`.
#[derive(Default)]
struct PcRun {
    frames: Vec<Frame>,
    calls: Vec<PcCall>,
    start: String,
}

fn read_pc(path: &Path) -> Result<PcRun, String> {
    let events = read_lines(path)?;
    let start = events
        .iter()
        .find(|event| event["ev"] == "label_jump")
        .map_or_else(
            || "label:main".to_owned(),
            |jump| format!("label:{}", jump["label"].as_str().unwrap_or("")),
        );
    let (frames, calls) = pc_frames(events);
    Ok(PcRun {
        frames,
        calls,
        start,
    })
}

fn pc_frames(events: Vec<Value>) -> (Vec<Frame>, Vec<PcCall>) {
    let mut glyph_quads: BTreeMap<(i64, i64), Value> = BTreeMap::new();
    let mut windows: BTreeMap<String, Value> = BTreeMap::new();
    let mut transforms: BTreeMap<i64, Transform> = BTreeMap::new();
    let mut draws: BTreeMap<i64, Vec<(Value, Option<u32>)>> = BTreeMap::new();
    let mut movies: BTreeMap<i64, Vec<String>> = BTreeMap::new();
    let mut frames = Vec::new();
    let (pass_lag, reveal) = reveal_clock(&events);
    let mut calls = PcCalls::default();
    let mut tag_load = TagLoad::default();
    let mut updates: BTreeMap<i64, i64> = BTreeMap::new();
    for event in events {
        let frame = event["frame"].as_i64().unwrap_or(-1);
        tag_load.event(&event);
        match event["ev"].as_str() {
            Some("script_call") => calls.call(event["name"].as_str().unwrap_or("").to_owned()),
            Some("log") => {
                if resource_wait(&event) {
                    calls.resource_wait();
                }
                if let Some(name) = dialog_call(&event) {
                    calls.call(name);
                }
            }
            Some("tag") if event["source"] == "native" => calls.restart_pictures(),
            Some("tag") if event["source"] == "log" => {
                if let Some(name) = ef_tag(&event) {
                    calls.call(name);
                }
            }
            Some("dl_quad") => {
                glyph_quads.insert((frame, event["order"].as_i64().unwrap_or(-1)), event);
            }
            Some("dl_movie") => movies.entry(frame).or_default().push(movie_name(
                event["file"].as_str().unwrap_or(""),
                event["decoded"].as_i64().unwrap_or(-1),
            )),
            Some("dl_transform") => {
                if let (Some(id), Some(matrices)) = (event["xform"].as_i64(), transform(&event)) {
                    transforms.insert(id, matrices);
                }
            }
            Some("dl_window") => {
                windows.insert(event["window"].as_str().unwrap_or("").to_owned(), event);
            }
            Some("dl_draw") => {
                let window = event["window"]
                    .as_str()
                    .and_then(|window| windows.get(window));
                let fill = window.and_then(window_fill);
                draws.entry(frame).or_default().push((event, fill));
            }
            Some("mask_tick") => calls.mask_tick(event["start"].as_i64().unwrap_or(0) * 1000),
            Some("tween_build") => calls.tween_build(&event),
            Some("tween_tick") => {
                let (base, update) = tween_update(&event);
                updates.extend(update.map(|update| (frame, update)));
                calls.tween_tick(event["ms"].as_i64().unwrap_or(0) * 1000, base, update);
            }
            Some("dl_frame") => {
                let present = event["ms"].as_i64().unwrap_or(0) * 1000;
                let pass_clock = micros(&event["clock"]).map(|clock| clock + pass_lag);
                calls.present(present, pass_clock);
                let us = updates.remove(&frame).unwrap_or(present);
                let loading = calls.loading || tag_load.loading();
                frames.push((frame, us, loading, calls.picture_shift()));
            }
            _ => {}
        }
    }
    let frames = frames
        .into_iter()
        .zip(reveal)
        .map(|((frame, us, loading, picture_shift), reveal_us)| {
            let mut list = draws.remove(&frame).unwrap_or_default();
            list.sort_by_key(|(draw, _)| draw["order"].as_i64());
            let mut movie_names = movies.remove(&frame).unwrap_or_default().into_iter();
            let quads = list
                .iter()
                .filter_map(|(draw, window_fill)| {
                    pc_quad(
                        draw,
                        *window_fill,
                        draw["xform"].as_i64().and_then(|id| transforms.get(&id)),
                        || movie_names.next(),
                        |order| glyph_quads.get(&(frame, order)),
                    )
                })
                .collect();
            Frame {
                us,
                reveal_us,
                quads,
                loading,
                picture_shift,
                ..Frame::default()
            }
        })
        .collect();
    (frames, calls.calls)
}

/// A `tween_tick`'s tweener base and its update time, base + now, in us.
fn tween_update(event: &Value) -> (Option<i64>, Option<i64>) {
    let base = event["base"].as_i64().map(|base| base * 1000);
    let update = base
        .zip(micros(&event["now"]))
        .map(|(base, now)| base + now);
    (base, update)
}

/// How long after a frame latches its `clock` its tween pass runs, the median over the frames with both (run 1: 3 ms),
/// and each frame's reveal time ([`reveal_times`]).
fn reveal_clock(events: &[Value]) -> (i64, Vec<Option<i64>>) {
    let mut updates: BTreeMap<i64, i64> = BTreeMap::new();
    let mut lags = Vec::new();
    let mut clocks = Vec::new();
    let mut segments = Vec::new();
    // Each frame's `clock`, `now` and tween pass update, the window show fade being built, its end, the segment
    // being revealed.
    let mut passes: Vec<Pass> = Vec::new();
    let mut fade_length = None;
    let mut fade_end = None;
    let mut segment: Option<(i64, Option<SegmentStart>)> = None;
    for event in events {
        let frame = event["frame"].as_i64().unwrap_or(-1);
        match event["ev"].as_str() {
            Some("tween_build")
                if event["window"].is_string() && event["window"] == event["target"] =>
            {
                fade_length = micros(&event["end"]);
            }
            Some("tween_tick") => {
                let (base, update) = tween_update(event);
                fade_end = base
                    .zip(fade_length.take())
                    .map(|(base, end)| base + end)
                    .or(fade_end);
                if let Some(update) = update {
                    updates.insert(frame, update);
                }
            }
            Some("text_speed") => {
                let start = micros(&event["start"]);
                if let Some(start) =
                    start.filter(|&start| segment.is_none_or(|(known, _)| known != start))
                {
                    let found = segment_start(&passes, start, fade_end);
                    if let Some((latched, start_at)) = found {
                        segments[latched..].fill(Some((start, start_at)));
                    }
                    segment = Some((start, found.map(|(_, start_at)| start_at)));
                }
            }
            Some("dl_frame") => {
                let clock = micros(&event["clock"]);
                let update = updates.remove(&frame);
                if let (Some(update), Some(clock)) = (update, clock) {
                    lags.push(update - clock);
                }
                let now = micros(&event["now"]);
                passes.push(Pass { clock, now, update });
                clocks.push(clock.zip(now));
                segments.push(segment.and_then(|(now, start)| start.map(|start| (now, start))));
            }
            _ => {}
        }
    }
    lags.sort_unstable();
    let pass_lag = lags.get(lags.len() / 2).copied().unwrap_or(0);
    (pass_lag, reveal_times(&clocks, &segments, pass_lag))
}

/// A PC frame's latched `clock` and reveal clock `now`, and its tween pass's update time.
struct Pass {
    clock: Option<i64>,
    now: Option<i64>,
    update: Option<i64>,
}

/// Where marie starts a segment the PC started at some `now`, on the PC's `clock`.
#[derive(Clone, Copy)]
enum SegmentStart {
    /// At the window show fade's end: the PC's script resumes from the show on the frame after the tween pass that
    /// reaches it, and starts the segment at that frame's `now` (window-fade-12: the 8 show segments of the prologue's
    /// 47, 3-35 ms after the fade's end).
    FadeEnd(i64),
    /// At the `_ms_out` call, after the Present of the frame whose `now` starts the segment, timed as [`PcCalls`] times
    /// it: at that frame's tween pass, or with no pass at its `clock` plus the pass lag.
    Call { pass: Option<i64>, clock: i64 },
}

/// Where the segment the PC started at `now` = `start` starts in marie: the frame that latched `start`, the last one,
/// and the window show fade's `end` if that frame's tween pass is the first to reach it. Also that frame's index: it
/// draws the segment at `now - start` = 0 though its `text_speed` comes a frame later (window-fade-18: frames 1241,
/// 1576 and 2058 of window-fade-11 run 1 draw none of the segment's glyphs).
fn segment_start(
    passes: &[Pass],
    start: i64,
    fade_end: Option<i64>,
) -> Option<(usize, SegmentStart)> {
    let index = passes.iter().rposition(|pass| pass.now == Some(start))?;
    let reached = |end| passes[index].update.is_some_and(|update| update >= end);
    let before = |end| {
        index
            .checked_sub(1)
            .and_then(|previous| passes[previous].update)
            .is_none_or(|update| update < end)
    };
    let start_at = match fade_end {
        Some(end) if reached(end) && before(end) => Some(SegmentStart::FadeEnd(end)),
        _ => passes[index].clock.map(|clock| SegmentStart::Call {
            pass: passes[index].update,
            clock,
        }),
    };
    start_at.map(|start_at| (index, start_at))
}

/// Each PC frame's reveal time in engine us. The PC's glyph alphas follow `now - start`, `now` being the reveal clock
/// the frame latched and `start` the one its segment started at (`segments`), so a frame's reveal is where marie
/// starts the segment ([`SegmentStart`]) plus `now - start`. `now` counts from its own origin and a frame can latch it
/// off its `clock` (window-fade-12: frame 1797, a page's glyph upload stall, 8 ms late), so timing it on `clock`
/// alone would show the PC's latch as a lead. A frame with no segment, or one whose start frame is not in the trace,
/// is timed on its `now` at the median `clock - now` of the frames around it (the origin moves when the reveal clock
/// pauses: window-fade-11 run 1, +100 ms at frame 590), plus `pass_lag`, the median time from a frame's `clock` to
/// its tween pass (run 1: 3 ms), as script calls are timed on the pass ([`PcCalls`]).
fn reveal_times(
    clocks: &[Option<(i64, i64)>],
    segments: &[Option<(i64, SegmentStart)>],
    pass_lag: i64,
) -> Vec<Option<i64>> {
    const AROUND: usize = 8;
    clocks
        .iter()
        .zip(segments)
        .enumerate()
        .map(|(index, (clock, segment))| {
            let (_, now) = (*clock)?;
            match segment {
                Some((start, SegmentStart::FadeEnd(end))) => return Some(end + now - start),
                Some((start, SegmentStart::Call { pass, clock })) => {
                    return Some(pass.unwrap_or(clock + pass_lag) + now - start);
                }
                None => {}
            }
            let mut origins: Vec<i64> = clocks
                [index.saturating_sub(AROUND)..clocks.len().min(index + AROUND + 1)]
                .iter()
                .flatten()
                .map(|(clock, now)| clock - now)
                .collect();
            origins.sort_unstable();
            Some(origins[origins.len() / 2] + now + pass_lag)
        })
        .collect()
}

/// One PC draw as a quad: `next_movie` names a movie draw, `glyph_quad` finds a glyph draw's `dl_quad` by its order.
fn pc_quad<'a>(
    draw: &Value,
    window_fill: Option<u32>,
    transform: Option<&Transform>,
    next_movie: impl FnOnce() -> Option<String>,
    glyph_quad: impl FnOnce(i64) -> Option<&'a Value>,
) -> Option<Quad> {
    let kind = pc_kind(draw)?;
    if kind == Kind::Clear {
        return Some(Quad {
            kind,
            dest: clear_rect(&draw["rect"]),
            fill: hex(&draw["color"]),
            edge: None,
            blend: None,
            texture: None,
        });
    }
    let texture = if kind == Kind::Movie {
        next_movie()
    } else {
        draw["texture"].as_str().map(str::to_owned)
    };
    let blend = blend(&draw["blend"]);
    if kind == Kind::Glyph {
        let quad = glyph_quad(draw["quad"].as_i64()?)?;
        return Some(Quad {
            kind,
            dest: floats::<4>(&quad["dest"]),
            fill: hex(&quad["fill"]),
            edge: hex(&quad["edge"]),
            blend,
            texture,
        });
    }
    let (dest, diffuse) = vertices(draw, transform);
    Some(Quad {
        kind,
        dest,
        fill: stage0_factor(draw, diffuse).or(diffuse).or(window_fill),
        edge: None,
        blend,
        texture,
    })
}

fn marie_kind(texture: &str) -> Kind {
    if texture == "capture:1" {
        return Kind::Effect;
    }
    match texture
        .split_once(':')
        .map_or(texture, |(prefix, _)| prefix)
    {
        "dzi" | "png" => Kind::Picture,
        "fill" => Kind::Fill,
        "capture" => Kind::Transition,
        "movie" => Kind::Movie,
        "mask" => Kind::Mask,
        "glyph" => Kind::Glyph,
        _ => Kind::Other,
    }
}

/// Marie's display quads per frame, with each glyph's edge copies folded into its fill quad. Quads drawn into a
/// capture target are left out: the PC's capture is not in its draw list.
fn read_marie(path: &Path) -> Result<Vec<Frame>, String> {
    let mut frames = Vec::new();
    let mut quads: Vec<Value> = Vec::new();
    let mut clears: Vec<Quad> = Vec::new();
    for event in read_lines(path)? {
        match event["ev"].as_str() {
            Some("dl_quad") => quads.push(event),
            Some("dl_clear") if event["target"].as_str() == Some("display") => clears.push(Quad {
                kind: Kind::Clear,
                dest: clear_rect(&event["rect"]),
                fill: hex(&event["color"]),
                edge: None,
                blend: None,
                texture: None,
            }),
            Some("dl_frame") => {
                let mut frame = Frame {
                    us: micros(&event["ms"]).unwrap_or(0),
                    reveal_us: None,
                    quads: std::mem::take(&mut clears),
                    ..Frame::default()
                };
                let mut edge: Option<u32> = None;
                let mut drawn: Vec<Value> = std::mem::take(&mut quads);
                drawn.sort_by_key(|quad| quad["order"].as_i64());
                for (index, quad) in drawn.iter().enumerate() {
                    if quad["target"].as_str() != Some("display") {
                        continue;
                    }
                    let texture = quad["texture"].as_str().unwrap_or("").to_owned();
                    let kind = marie_kind(&texture);
                    let fill = hex(&quad["fill"]);
                    let mut dest = floats::<4>(&quad["dest"]);
                    let same_glyph_next = drawn.get(index + 1).is_some_and(|next| {
                        let near =
                            dest.zip(floats::<4>(&next["dest"]))
                                .is_some_and(|(this, next)| {
                                    (this[0] - next[0]).abs() <= GLYPH_EDGE_SPREAD
                                        && (this[1] - next[1]).abs() <= GLYPH_EDGE_SPREAD
                                });
                        next["texture"].as_str() == Some(texture.as_str()) && near
                    });
                    if kind == Kind::Glyph && same_glyph_next {
                        edge = edge.or(fill);
                        continue;
                    }
                    if kind == Kind::Glyph {
                        dest = dest.map(|rect| rect.map(|edge| edge - GLYPH_FILL_SHIFT));
                    }
                    frame.quads.push(Quad {
                        kind,
                        dest,
                        fill,
                        edge: if kind == Kind::Glyph {
                            edge.take()
                        } else {
                            None
                        },
                        blend: blend(&quad["blend"]),
                        texture: Some(texture),
                    });
                }
                merge_tiles(&mut frame);
                frames.push(frame);
            }
            _ => {}
        }
    }
    Ok(frames)
}

/// A DZI tile's file and level, `dzi:<file>#<level>`, from its texture name `dzi:<file>#<level>/<tile>`.
fn dzi_file(quad: &Quad) -> Option<&str> {
    let texture = quad.texture.as_deref()?;
    if quad.kind != Kind::Picture || !texture.starts_with("dzi:") {
        return None;
    }
    let (file, _) = texture.split_once('#')?;
    let level = texture[file.len()..].split('/').next()?;
    Some(&texture[..file.len() + level.len()])
}

/// The one rect that `quads` cover edge to edge with no gap or overlap, when they share colour and blend.
fn seamless(quads: &[Quad]) -> Option<[f64; 4]> {
    let first = quads.first()?;
    // Marie writes tile edges through f32 (924 as 923.99994): snap them to the PC sub-pixel grid, which keeps the sums below exact.
    let snap = |rect: [f64; 4]| rect.map(|edge| (edge * SUBPIXEL).round() / SUBPIXEL);
    let rects: Vec<[f64; 4]> = quads
        .iter()
        .map(|quad| quad.dest.map(snap))
        .collect::<Option<_>>()?;
    if quads
        .iter()
        .any(|quad| quad.fill != first.fill || quad.blend != first.blend)
    {
        return None;
    }
    let area = |r: &[f64; 4]| (r[2] - r[0]) * (r[3] - r[1]);
    let union = rects.iter().copied().reduce(|a, b| {
        [
            a[0].min(b[0]),
            a[1].min(b[1]),
            a[2].max(b[2]),
            a[3].max(b[3]),
        ]
    })?;
    let overlap = |a: &[f64; 4], b: &[f64; 4]| {
        a[0].max(b[0]) < a[2].min(b[2]) && a[1].max(b[1]) < a[3].min(b[3])
    };
    let disjoint = rects
        .iter()
        .enumerate()
        .all(|(at, a)| rects[at + 1..].iter().all(|b| !overlap(a, b)));
    let covered: f64 = rects.iter().map(area).sum();
    // Exact once snapped: a gap or overlap shows in the sums.
    (disjoint && covered.to_bits() == area(&union).to_bits()).then_some(union)
}

/// Folds each run of one DZI file's tile quads into one `dzi:<file>#<level>` quad over their union when they tile it
/// seamlessly, since the PC draws one quad per picture; a run that does not stays per tile and is named in `unmerged`.
fn merge_tiles(frame: &mut Frame) {
    let mut out: Vec<Quad> = Vec::with_capacity(frame.quads.len());
    let mut quads = std::mem::take(&mut frame.quads).into_iter().peekable();
    while let Some(quad) = quads.next() {
        let Some(file) = dzi_file(&quad).map(str::to_owned) else {
            out.push(quad);
            continue;
        };
        let mut run = vec![quad];
        while let Some(next) = quads.next_if(|next| dzi_file(next) == Some(file.as_str())) {
            run.push(next);
        }
        if run.len() == 1 {
            out.extend(run);
            continue;
        }
        let Some(union) = seamless(&run) else {
            frame.unmerged.push(file);
            out.extend(run);
            continue;
        };
        out.push(Quad {
            dest: Some(union),
            texture: Some(file),
            ..run.swap_remove(0)
        });
    }
    frame.quads = out;
}

/// Left, top, right, bottom with left <= right and top <= bottom: mirrored layers log right < left.
const fn ordered(rect: [f64; 4]) -> [f64; 4] {
    [
        rect[0].min(rect[2]),
        rect[1].min(rect[3]),
        rect[0].max(rect[2]),
        rect[1].max(rect[3]),
    ]
}

/// Whether nothing drawn before `quad` shows through it: a clear, a draw with blending off, or an untextured fill at
/// full alpha. A textured quad at full alpha does not count: its texels may be transparent.
fn opaque(quad: &Quad) -> bool {
    match quad.kind {
        Kind::Clear => true,
        _ if quad.blend.is_some_and(|blend| blend[0] == 0) => true,
        Kind::Fill => quad.fill.is_some_and(|fill| fill >> 24 == 0xff),
        _ => false,
    }
}

/// Drops the quads a later opaque quad covers whole: they cannot show, so they are not differences. A frame's own
/// clear is kept, since every frame starts with one.
fn drop_hidden(frame: &mut Frame) {
    let covers: Vec<Option<[f64; 4]>> = frame
        .quads
        .iter()
        .map(|quad| quad.dest.filter(|_| opaque(quad)).map(ordered))
        .collect();
    let mut at = 0;
    frame.quads.retain(|quad| {
        let index = at;
        at += 1;
        let Some(dest) = quad.dest.map(ordered) else {
            return true;
        };
        let hidden = covers[index + 1..].iter().flatten().any(|cover| {
            cover[0] <= dest[0] && cover[1] <= dest[1] && cover[2] >= dest[2] && cover[3] >= dest[3]
        });
        quad.kind == Kind::Clear || !hidden
    });
}

fn first_drawing_us(frames: &[Frame]) -> Option<i64> {
    frames
        .iter()
        .find(|frame| !frame.quads.is_empty())
        .map(|frame| frame.us)
}

/// A record's `ms`, which marie writes with up to three decimals, in us.
fn micros(ms: &Value) -> Option<i64> {
    let text = ms.as_number()?.to_string();
    let (whole, fraction) = text.split_once('.').unwrap_or((&text, ""));
    if fraction.len() > 3 {
        return None;
    }
    Some(whole.parse::<i64>().ok()? * 1000 + format!("{fraction:0<3}").parse::<i64>().ok()?)
}

/// `us` as ms, with the fraction where there is one.
fn ms_text(us: i64) -> String {
    let sign = if us < 0 { "-" } else { "" };
    let (ms, fraction) = (us.abs() / 1000, us.abs() % 1000);
    if fraction == 0 {
        format!("{sign}{ms}")
    } else {
        format!("{sign}{ms}.{fraction:03}")
    }
}

/// A script call both runs made: the engine time in us it ran at on each side and marie's label at that point.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Anchor {
    pc_us: i64,
    /// The first PC frame after the call.
    pc_frame: usize,
    marie_us: i64,
    label: String,
    /// A window show or hide ([`WINDOW`]): the PC's frames before it pair with marie's at its start, not before it.
    window: bool,
}

/// One of marie's calls: name, engine time in us, the label entered last before it.
type MarieCall = (String, i64, String);

/// Marie's run from its `trace.jsonl`: where it starts (the header's `start`), and its script calls and `<ef>` tags:
/// name, engine time in us, and the last label entered before the call. The time is the call's frame's exact one: the
/// trace's `t` is cut to a whole ms.
fn read_marie_calls(path: &Path) -> Result<(String, Vec<MarieCall>), String> {
    let text =
        std::fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let start = text
        .lines()
        .next()
        .and_then(|line| serde_json::from_str::<Value>(line).ok())
        .and_then(|header| header["start"].as_str().map(str::to_owned))
        .ok_or_else(|| format!("{}: its header names no start", path.display()))?;
    let mut label = String::new();
    let mut calls = Vec::new();
    for event in text
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
    {
        let name = event["name"].as_str().unwrap_or("").to_owned();
        let call = match event["k"].as_str() {
            Some("label") => {
                label = name;
                continue;
            }
            Some("call" | "dialog_call") => name,
            Some("tag") if name == "ef" => {
                format!("<ef {}>", event["attrs"]["src"].as_str().unwrap_or(""))
            }
            Some(kind @ ("sweep" | "window")) => {
                let us = event["start_us"].as_i64().unwrap_or(0);
                let name = if kind == "sweep" { SWEEP } else { WINDOW };
                calls.push((name.to_owned(), us, label.clone()));
                continue;
            }
            _ => continue,
        };
        let frame = event["f"].as_u64().unwrap_or(0);
        let us = i64::try_from(engine::frame_time(frame)).unwrap_or(i64::MAX);
        calls.push((call, us, label.clone()));
    }
    calls.sort_by_key(|call| call.1);
    Ok((start, calls))
}

/// Refuses to anchor two runs that start at different points, unless `partial` asks for it.
fn same_start(pc: (&str, &Path), marie: (&str, &Path), partial: bool) -> Result<(), String> {
    if pc.0 == marie.0 {
        return Ok(());
    }
    let message = format!(
        "the runs start at different points: PC {} ({}), marie {} ({}); their anchors would pair calls of unrelated \
         parts. Run marie from the PC's start (--label), or pass --partial to compare a deliberate part",
        pc.0,
        pc.1.display(),
        marie.0,
        marie.1.display()
    );
    if !partial {
        return Err(message);
    }
    eprintln!("--partial: {message}");
    Ok(())
}

/// Calls whose time differs by design, so they anchor nothing: the PC's `_ms_out` blocks until the segment's reveal
/// ends, so its `_ms_pause` and `_ms_page` come after the reveal, marie's in the frame of its `_ms_out` (text-offset;
/// window-fade-8: anchoring on `_ms_page` laid the PC's shown page over marie's window show at 47.0 s). A page's frames
/// keep anchoring on its `_ms_out`.
const UNANCHORED: [&str; 2] = ["_ms_pause", "_ms_page"];

/// The calls both sides made, matched as their longest common subsequence by name, less [`UNANCHORED`], with the window
/// fades between them ([`window_anchors`]).
fn anchors(pc_calls: &[PcCall], marie_calls: &[(String, i64, String)]) -> Vec<Anchor> {
    let anchoring = |name: &String| !UNANCHORED.contains(&name.as_str()) && name != WINDOW;
    let pc: Vec<(usize, &PcCall)> = pc_calls
        .iter()
        .enumerate()
        .filter(|(_, call)| anchoring(&call.name))
        .collect();
    let marie: Vec<&(String, i64, String)> = marie_calls
        .iter()
        .filter(|call| anchoring(&call.0))
        .collect();
    let (n, m) = (pc.len(), marie.len());
    let mut table = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            table[i][j] = if pc[i].1.name == marie[j].0 {
                table[i + 1][j + 1] + 1
            } else {
                table[i + 1][j].max(table[i][j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    while i < n && j < m {
        let (index, call) = pc[i];
        if call.name == marie[j].0 {
            out.push((
                index,
                Anchor {
                    pc_us: call.us,
                    pc_frame: call.frame,
                    marie_us: marie[j].1,
                    label: marie[j].2.clone(),
                    window: false,
                },
            ));
            i += 1;
            j += 1;
        } else if table[i + 1][j] >= table[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    window_anchors(pc_calls, marie_calls, out)
}

/// `calls`, the PC's call indices with their anchors, with the window fades added between them. A PC window fade pairs
/// with marie's between the same two call anchors, the one nearest the time the anchor before gives it. Window fades
/// stay out of the name match: marie traces a show after the frame's later calls (`_ms_page`), the PC before them,
/// and the shifted match moved every later anchor (window-fade-7: 6,010 spans to 13,165).
fn window_anchors(
    pc: &[PcCall],
    marie: &[(String, i64, String)],
    calls: Vec<(usize, Anchor)>,
) -> Vec<Anchor> {
    let marie_windows: Vec<&(String, i64, String)> =
        marie.iter().filter(|call| call.0 == WINDOW).collect();
    let mut taken = 0;
    let mut out: Vec<Anchor> = Vec::new();
    let mut calls = calls.into_iter().peekable();
    for (index, call) in pc.iter().enumerate() {
        while let Some((_, anchor)) = calls.next_if(|(at, _)| *at < index) {
            out.push(anchor);
        }
        if call.name != WINDOW {
            continue;
        }
        let Some(latest) = out.last() else {
            continue;
        };
        let until = calls.peek().map_or(i64::MAX, |(_, next)| next.marie_us);
        let estimate = call.us - latest.pc_us + latest.marie_us;
        let nearest = marie_windows
            .iter()
            .enumerate()
            .skip(taken)
            .filter(|(_, window)| (latest.marie_us..=until).contains(&window.1))
            .min_by_key(|(_, window)| (window.1 - estimate).abs());
        let Some((at, window)) = nearest else {
            continue;
        };
        taken = at + 1;
        out.push(Anchor {
            pc_us: call.us,
            pc_frame: call.frame,
            marie_us: window.1,
            label: window.2.clone(),
            window: true,
        });
    }
    out.extend(calls.map(|(_, anchor)| anchor));
    out
}

/// For each PC frame inside marie's time range: its index, the marie time in us it aligns to, and the label of the anchor
/// it aligns on. With anchors, a frame keeps the time since the latest anchor whose call came before it in the trace
/// (the first anchor for frames before any), but stays before the next anchor's marie time: a PC stall between two
/// calls must not set a frame from before a call against marie after it (ef-16: the PC took 1,660 ms between the two
/// calls before effect2's second tag, marie 800 ms). Without anchors, both sides are anchored at their first drawn quad
/// or at `offset` (us). PC frames in a row at one script time are a stall, not behaviour: only the last pairs. A stall
/// clamped onto the next anchor is a load: the PC holds the old scene while script time waits, so none of it pairs
/// (mask-fix-22: frames 659-665 clamp onto the window hide's 11,533.333 while the cg loads; 666 shows it at 11,539.333).
/// Frames presented during a resource cache wait are load too ([`RESOURCE_WAIT`]) and none of them pairs.
fn aligned(
    pc: &[Frame],
    marie: &[Frame],
    anchors: &[Anchor],
    offset: Option<i64>,
) -> Result<Vec<(usize, i64, String)>, String> {
    let shift = if let Some(offset) = offset {
        offset - pc.first().map_or(0, |frame| frame.us)
    } else if anchors.is_empty() {
        let pc_first = first_drawing_us(pc).ok_or("the PC list draws no quad")?;
        let marie_first = first_drawing_us(marie).ok_or("marie's list draws no quad")?;
        marie_first - pc_first
    } else {
        0
    };
    let (Some(start), Some(end)) = (marie.first(), marie.last()) else {
        return Err("marie's list has no frame".to_owned());
    };
    let place = |index: usize, us: i64| -> (i64, String, bool) {
        if offset.is_some() {
            return (us + shift, String::new(), false);
        }
        let latest = anchors.partition_point(|anchor| anchor.pc_frame <= index);
        let Some(at) = latest
            .checked_sub(1)
            .or_else(|| (!anchors.is_empty()).then_some(0))
        else {
            return (us + shift, String::new(), false);
        };
        let anchor = &anchors[at];
        let kept = us - anchor.pc_us + anchor.marie_us;
        let before_next = anchors
            .get(latest)
            .filter(|_| latest > 0)
            .map_or(kept, |next| {
                if next.window {
                    kept.min(next.marie_us)
                } else if next.marie_us > anchor.marie_us {
                    kept.min(next.marie_us - 1)
                } else {
                    kept
                }
            });
        (before_next, anchor.label.clone(), before_next < kept)
    };
    let placed: Vec<(usize, i64, String, bool)> = pc
        .iter()
        .enumerate()
        .map(|(index, frame)| {
            let (us, label, clamped) = place(index, frame.us);
            (index, us, label, clamped)
        })
        .filter(|(index, us, _, _)| !pc[*index].loading && *us >= start.us && *us <= end.us)
        .collect();
    Ok(placed
        .chunk_by(|a, b| a.1 == b.1)
        .filter_map(|run| {
            let (index, us, label, clamped) = run.last()?.clone();
            let load_stall = run.len() > 1 && clamped;
            (!load_stall).then_some((index, us, label))
        })
        .collect())
}

const fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Picture => "picture",
        Kind::Fill => "fill",
        Kind::Transition => "transition",
        Kind::Effect => "effect",
        Kind::Movie => "movie",
        Kind::Mask => "mask",
        Kind::Glyph => "glyph",
        Kind::Clear => "clear",
        Kind::Other => "other",
    }
}

fn channels(a: u32, b: u32) -> String {
    let delta = |shift: u32| i64::from((b >> shift) & 0xff) - i64::from((a >> shift) & 0xff);
    format!(
        "a{:+} r{:+} g{:+} b{:+}",
        delta(24),
        delta(16),
        delta(8),
        delta(0)
    )
}

/// A `movie:<file>@<frame>` name's file and frame.
fn movie_frame(name: &str) -> Option<(&str, i64)> {
    let (file, frame) = name.strip_prefix("movie:")?.rsplit_once('@')?;
    Some((file, frame.parse().ok()?))
}

/// What differs between a PC quad and marie's, as finding texts (marie minus PC).
fn compare(pc: &Quad, marie: &Quad) -> Vec<String> {
    let mut out = Vec::new();
    let same = |a: [f64; 4], b: [f64; 4]| {
        a.iter()
            .zip(b)
            .all(|(a, b)| (a - b).abs() <= POSITION_TOLERANCE)
    };
    // A fill shows only inside the screen: two fills over the whole screen are the same however far past it they reach.
    let shown = |dest: Option<[f64; 4]>| {
        dest.map(|dest| {
            if pc.kind == Kind::Fill {
                [
                    dest[0].clamp(VIEWPORT[0], VIEWPORT[2]),
                    dest[1].clamp(VIEWPORT[1], VIEWPORT[3]),
                    dest[2].clamp(VIEWPORT[0], VIEWPORT[2]),
                    dest[3].clamp(VIEWPORT[1], VIEWPORT[3]),
                ]
            } else {
                dest
            }
        })
    };
    if let (Some(a), Some(b)) = (shown(pc.dest), shown(marie.dest))
        && !same(a, b)
    {
        let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2], b[3] - a[3]];
        out.push(format!(
            "dest {:?} vs PC {:?}: l{:+} t{:+} r{:+} b{:+} px",
            b, a, d[0], d[1], d[2], d[3]
        ));
    }
    if let (Some(a), Some(b)) = (pc.fill, marie.fill)
        && a != b
    {
        out.push(format!(
            "fill {b:#010x} vs PC {a:#010x}: {}",
            channels(a, b)
        ));
    }
    if let (Some(a), Some(b)) = (pc.edge, marie.edge)
        && a != b
    {
        out.push(format!(
            "edge {b:#010x} vs PC {a:#010x}: {}",
            channels(a, b)
        ));
    }
    if let (Some(a), Some(b)) = (pc.blend, marie.blend)
        && a != b
    {
        out.push(format!("blend {b:?} vs PC {a:?}"));
    }
    if let (Some(a), Some(b)) = (&pc.texture, &marie.texture)
        && a != b
    {
        match (movie_frame(a), movie_frame(b)) {
            (Some((pc_file, pc_frame)), Some((file, frame))) if pc_file == file => {
                out.push(format!("movie frame marie minus PC {:+}", frame - pc_frame));
            }
            _ => out.push(format!("texture {b} vs PC {a}")),
        }
    }
    out
}

/// A quad's texture and box; a movie's frame number is dropped so one movie's frames read as one span.
fn describe(quad: &Quad) -> String {
    let texture = quad
        .texture
        .as_deref()
        .map(|name| name.split_once('@').map_or(name, |(movie, _)| movie));
    match (texture, quad.dest) {
        (Some(texture), Some(dest)) => format!("{texture} at {dest:?}"),
        (None, Some(dest)) => format!("at {dest:?}"),
        (Some(texture), None) => texture.to_owned(),
        (None, None) => "no geometry logged".to_owned(),
    }
}

/// The PC quad a marie quad pairs with: the same texture name when both have one, else the nearest box (sum of the
/// four edges' distances), else the first left in draw order.
fn nearest(candidates: &[(usize, &Quad)], quad: &Quad) -> Option<usize> {
    if let Some(name) = &quad.texture
        && let Some(at) = candidates
            .iter()
            .position(|(_, pc)| pc.texture.as_ref() == Some(name))
    {
        return Some(at);
    }
    let distance = |pc: &Quad| -> Option<f64> {
        let (a, b) = (pc.dest?, quad.dest?);
        Some(a.iter().zip(b).map(|(x, y)| (x - y).abs()).sum())
    };
    let closest = candidates
        .iter()
        .enumerate()
        .filter_map(|(at, (_, pc))| Some((at, distance(pc)?)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(at, _)| at);
    closest.or_else(|| (!candidates.is_empty()).then_some(0))
}

/// Per-frame finding texts, each keyed by the quad it is about (kind and index within its kind).
fn diff_frame(pc: &Frame, marie: &Frame) -> Vec<String> {
    let mut out = Vec::new();
    let kinds = |frame: &Frame| -> Vec<Kind> { frame.quads.iter().map(|quad| quad.kind).collect() };
    let mut by_kind: BTreeMap<Kind, (Vec<&Quad>, Vec<&Quad>)> = BTreeMap::new();
    for quad in &pc.quads {
        by_kind.entry(quad.kind).or_default().0.push(quad);
    }
    for quad in &marie.quads {
        by_kind.entry(quad.kind).or_default().1.push(quad);
    }
    out.extend(
        marie
            .unmerged
            .iter()
            .map(|file| format!("picture: tiles of {file} do not tile one rect seamlessly")),
    );
    let mut counts_differ = false;
    for (kind, (pcs, maries)) in &by_kind {
        let name = kind_name(*kind);
        counts_differ |= pcs.len() != maries.len();
        let mut unmatched: Vec<(usize, &Quad)> = pcs.iter().copied().enumerate().collect();
        for theirs in maries {
            let Some(at) = nearest(&unmatched, theirs) else {
                out.push(format!("{name}: only in marie, {}", describe(theirs)));
                continue;
            };
            let (pc_index, ours) = unmatched.remove(at);
            let texture = dzi_file(theirs).or(theirs.texture.as_deref());
            let quad = match (*kind, texture) {
                (Kind::Picture, Some(texture)) => format!("{name} {pc_index} ({texture})"),
                _ => format!("{name} {pc_index}"),
            };
            out.extend(
                compare(ours, theirs)
                    .into_iter()
                    .map(|finding| format!("{quad}: {finding}")),
            );
        }
        for (pc_index, ours) in unmatched {
            out.push(format!(
                "{name} {pc_index}: only on the PC, {}",
                describe(ours)
            ));
        }
    }
    if !counts_differ && kinds(pc) != kinds(marie) {
        out.push("order: the kinds are drawn in another sequence".to_owned());
    }
    out
}

/// Marie's record shown at `us`.
fn record_at(marie: &[Frame], us: i64) -> Option<&Frame> {
    let at = marie.partition_point(|frame| frame.us <= us);
    at.checked_sub(1).and_then(|at| marie.get(at))
}

/// A PC frame against marie's record at its aligned time: the gap between the two times, the record's quads and the
/// differences.
struct Compared {
    gap: i64,
    marie_quads: usize,
    findings: Vec<String>,
}

/// The marie time the PC frame at `index`, aligned to `us`, shows its scene pictures at: `us` plus its picture shift
/// ([`Frame::picture_shift`]), before the next anchor's marie time, as [`aligned`] keeps frames: the next call starts
/// the scene on the page's clock (window-fade-17: after a `_ms_out` that held a 509 ms wait, frames at 11,038-11,141 ms
/// took marie's records past the `<cg>` tag at 11,533 ms, its transition over the PC's still scene).
fn picture_us(pc: &[Frame], anchors: &[Anchor], index: usize, us: i64) -> Option<i64> {
    let shifted = us + pc[index].picture_shift?;
    let next = anchors.partition_point(|anchor| anchor.pc_frame <= index);
    let before_next = anchors
        .get(next)
        .filter(|anchor| anchor.marie_us > us)
        .map_or(shifted, |anchor| shifted.min(anchor.marie_us - 1));
    Some(before_next)
}

/// Compares the PC frame `ours`, aligned to `us`, with marie's record at `us`, its scene quads with the record at
/// `picture_us` ([`picture_us`]).
fn diff_at(ours: &Frame, marie: &[Frame], us: i64, picture_us: Option<i64>) -> Option<Compared> {
    let page = record_at(marie, us)?;
    let pictures = picture_us.and_then(|picture_us| record_at(marie, picture_us));
    let merged = pictures.map(|pictures| on_picture_clock(page, pictures));
    let theirs = merged.as_ref().unwrap_or(page);
    Some(Compared {
        gap: us - page.us,
        marie_quads: theirs.quads.len(),
        findings: diff_frame(ours, theirs),
    })
}

/// Whether a quad runs on the scene's picture clock: a picture or movie of the scene's (`data/picture`), or a
/// transition. The message window's art (`data/screen`) and the glyphs run on the page's.
fn scene_clocked(quad: &Quad) -> bool {
    match quad.kind {
        Kind::Transition => true,
        Kind::Picture | Kind::Movie => quad
            .texture
            .as_deref()
            .is_some_and(|texture| texture.contains(SCENE_DIR)),
        _ => false,
    }
}

/// The directory of the scene's pictures and movies in marie's texture names.
const SCENE_DIR: &str = ":data/picture/";

/// `page`, the record at the frame's anchored time, with its scene quads ([`scene_clocked`]) taken from `pictures`,
/// the record at the PC's picture clock ([`Frame::picture_shift`]), in their places.
fn on_picture_clock(page: &Frame, pictures: &Frame) -> Frame {
    let mut scene = pictures.quads.iter().filter(|quad| scene_clocked(quad));
    let mut quads: Vec<Quad> = page
        .quads
        .iter()
        .filter_map(|quad| {
            if scene_clocked(quad) {
                scene.next().cloned()
            } else {
                Some(quad.clone())
            }
        })
        .collect();
    quads.extend(scene.cloned());
    let mut unmerged = page.unmerged.clone();
    unmerged.extend(
        pictures
            .unmerged
            .iter()
            .filter(|file| !page.unmerged.contains(file))
            .cloned(),
    );
    Frame {
        us: page.us,
        quads,
        unmerged,
        ..Frame::default()
    }
}

struct Span {
    first_us: i64,
    last_us: i64,
    frames: usize,
    /// The position in the compared pairs of the span's last frame.
    last: usize,
}

/// The PC's frames, marie's records, and the anchors between them (none without marie's `trace.jsonl`).
#[derive(Default)]
struct Loaded {
    pc: Vec<Frame>,
    marie: Vec<Frame>,
    anchors: Vec<Anchor>,
}

fn load(
    pc_path: &Path,
    marie_path: &Path,
    trace: Option<&Path>,
    partial: bool,
) -> Result<Loaded, String> {
    let PcRun {
        frames: mut pc,
        calls: pc_calls,
        start: pc_start,
    } = read_pc(pc_path)?;
    let mut marie = read_marie(marie_path)?;
    pc.iter_mut().chain(&mut marie).for_each(drop_hidden);
    let anchors = match trace {
        Some(trace) => {
            let (marie_start, marie_calls) = read_marie_calls(trace)?;
            same_start((&pc_start, pc_path), (&marie_start, trace), partial)?;
            anchors(&pc_calls, &marie_calls)
        }
        None => Vec::new(),
    };
    Ok(Loaded { pc, marie, anchors })
}

fn run(
    pc_path: &Path,
    marie_path: &Path,
    trace: Option<&Path>,
    offset: Option<i64>,
    all: bool,
    partial: bool,
) -> Result<(), String> {
    let Loaded { pc, marie, anchors } = load(pc_path, marie_path, trace, partial)?;
    let pairs = aligned(&pc, &marie, &anchors, offset)?;
    let mut spans: BTreeMap<String, Vec<Span>> = BTreeMap::new();
    let mut gaps: Vec<i64> = Vec::new();
    let mut frames_differing = 0;
    let mut counts = [0usize; 2];
    for (position, (index, us, label)) in pairs.iter().enumerate() {
        let (index, us) = (*index, *us);
        let ours = &pc[index];
        let Some(Compared {
            gap,
            marie_quads,
            findings,
        }) = diff_at(ours, &marie, us, picture_us(&pc, &anchors, index, us))
        else {
            continue;
        };
        gaps.push(gap);
        counts[0] += ours.quads.len();
        counts[1] += marie_quads;
        if !findings.is_empty() {
            frames_differing += 1;
        }
        for finding in findings {
            let finding = if label.is_empty() {
                finding
            } else {
                format!("[{label}] {finding}")
            };
            let list = spans.entry(finding).or_default();
            match list.last_mut() {
                Some(span) if span.last + 1 == position => {
                    span.last_us = us;
                    span.frames += 1;
                    span.last = position;
                }
                _ => list.push(Span {
                    first_us: us,
                    last_us: us,
                    frames: 1,
                    last: position,
                }),
            }
        }
    }
    gaps.sort_unstable();
    let mut report = String::new();
    let _ = writeln!(
        report,
        "frames compared {} (PC {} in {}, marie {} records); PC quads {}, marie quads {}; frames with a difference {}",
        pairs.len(),
        pc.len(),
        pc_path.display(),
        marie.len(),
        counts[0],
        counts[1],
        frames_differing,
    );
    let _ = writeln!(
        report,
        "anchors (shared script calls) {}{}",
        anchors.len(),
        anchors.iter().fold(String::new(), |mut list, anchor| {
            let _ = write!(
                list,
                " {}@{}/{}",
                anchor.label,
                ms_text(anchor.pc_us),
                ms_text(anchor.marie_us)
            );
            list
        })
    );
    let _ = writeln!(
        report,
        "time gap to marie's record (ms): median {}, max {}",
        ms_text(gaps.get(gaps.len() / 2).copied().unwrap_or(0)),
        ms_text(gaps.last().copied().unwrap_or(0))
    );
    let count = write_spans(&mut report, &spans, all);
    print!("{report}");
    if count == 0 {
        Ok(())
    } else {
        Err(format!("{count} difference spans"))
    }
}

/// Lists the difference spans by first time, every one with `all`, else the first [`SHOWN`]; returns how many there are.
fn write_spans(report: &mut String, spans: &BTreeMap<String, Vec<Span>>, all: bool) -> usize {
    let mut rows: Vec<(&String, &Span)> = spans
        .iter()
        .flat_map(|(finding, list)| list.iter().map(move |span| (finding, span)))
        .collect();
    rows.sort_by_key(|(finding, span)| (span.first_us, (*finding).clone()));
    let _ = writeln!(
        report,
        "difference spans {} (marie ms first..last, frames, finding):",
        rows.len()
    );
    let shown = if all { rows.len() } else { SHOWN };
    for (finding, span) in rows.iter().take(shown) {
        let _ = writeln!(
            report,
            "  {}..{} x{}: {finding}",
            ms_text(span.first_us),
            ms_text(span.last_us),
            span.frames
        );
    }
    if rows.len() > shown {
        let _ = writeln!(
            report,
            "  ... {} more (--all prints them)",
            rows.len() - shown
        );
    }
    rows.len()
}

pub fn main(args: &[String]) -> Result<(), String> {
    let mut args = args;
    let mut times_only = false;
    let mut all = false;
    let mut partial = false;
    let mut offset = None;
    let mut trace: Option<&str> = None;
    loop {
        match args {
            [flag, rest @ ..] if flag == "--times" => {
                times_only = true;
                args = rest;
            }
            [flag, rest @ ..] if flag == "--all" => {
                all = true;
                args = rest;
            }
            [flag, rest @ ..] if flag == "--partial" => {
                partial = true;
                args = rest;
            }
            [flag, path, rest @ ..] if flag == "--trace" => {
                trace = Some(path);
                args = rest;
            }
            [flag, ms, rest @ ..] if flag == "--offset-ms" => {
                let parsed: i64 = ms.parse().map_err(|_| format!("bad --offset-ms {ms}"))?;
                offset = Some(parsed * 1000);
                args = rest;
            }
            [pc, marie] if times_only => {
                return times(
                    Path::new(pc),
                    Path::new(marie),
                    trace.map(Path::new),
                    offset,
                    partial,
                );
            }
            [pc, marie] => {
                return run(
                    Path::new(pc),
                    Path::new(marie),
                    trace.map(Path::new),
                    offset,
                    all,
                    partial,
                );
            }
            _ => return Err(
                "usage: tools drawlist-diff [--times] [--all] [--trace <marie trace.jsonl> [--partial]] [--offset-ms <ms>] <pc.jsonl> <marie.jsonl>"
                    .to_owned(),
            ),
        }
    }
}

/// Prints the marie times the PC frames align to, as one `--at-ms` list in ms with their fractions, each after `@`
/// with the times of the PC's two tween passes before it, kept at the PC's own gaps: the message window's elements
/// land two passes late.
fn times(
    pc_path: &Path,
    marie_path: &Path,
    trace: Option<&Path>,
    offset: Option<i64>,
    partial: bool,
) -> Result<(), String> {
    let Loaded { pc, marie, anchors } = load(pc_path, marie_path, trace, partial)?;
    let aligned = aligned(&pc, &marie, &anchors, offset)?;
    let picture_times: Vec<i64> = aligned
        .iter()
        .filter_map(|&(index, us, _)| picture_us(&pc, &anchors, index, us))
        .collect();
    let list = paired_times(&pc, &aligned, &picture_times);
    println!("{}", list.join(","));
    Ok(())
}

/// Each aligned time once, ascending, as `ms@prev@prevprev` with the PC's two frames before it, fewer where the PC
/// has fewer, then `@reveal`, the frame's reveal clock, when it has both and the trace logs the clock. A frame whose
/// pictures run ahead after a resource cache wait names its picture clock's time ([`picture_us`]) too, in
/// `picture_times`, alone: only its scene quads are compared, and a frame's own time wins where the two meet.
fn paired_times(
    pc: &[Frame],
    aligned: &[(usize, i64, String)],
    picture_times: &[i64],
) -> Vec<String> {
    let frame_times = aligned.iter().map(|&(index, us, _)| {
        let frame = &pc[index];
        let mut before: Vec<i64> = (1..=2)
            .filter_map(|back| index.checked_sub(back))
            .map(|earlier| (us - (frame.us - pc[earlier].us)).max(0))
            .collect();
        if let (2, Some(reveal_us)) = (before.len(), frame.reveal_us) {
            before.push((us - (frame.us - reveal_us)).max(0));
        }
        (us, false, before)
    });
    let picture_times = picture_times.iter().map(|&us| (us, true, Vec::new()));
    let mut list: Vec<(i64, bool, Vec<i64>)> = frame_times.chain(picture_times).collect();
    list.sort_unstable();
    list.dedup_by_key(|(us, _, _)| *us);
    list.into_iter()
        .map(|(us, _, before)| {
            std::iter::once(us)
                .chain(before)
                .map(ms_text)
                .collect::<Vec<_>>()
                .join("@")
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(name: &str, lines: &[&str]) -> std::path::PathBuf {
        let path =
            std::env::temp_dir().join(format!("drawlist-diff-{}-{name}", std::process::id()));
        std::fs::write(&path, lines.join("\n")).unwrap_or_default();
        path
    }

    /// A PC picture fading in under a glyph, against marie's same frame with the glyph 28 px lower and a lighter fill.
    #[test]
    fn pairs_by_kind_and_folds_glyph_edges() {
        let pc = write(
            "pc.jsonl",
            &[
                r#"{"ev":"dl_frame","frame":0,"ms":1000,"quads":0}"#,
                r#"{"ev":"dl_draw","frame":1,"order":1,"call":"clear","ret":"0x517106","color":"0xff000000","blend":[1,5,6,1]}"#,
                r#"{"ev":"dl_draw","frame":1,"order":2,"call":"dpup","ret":"0x510352","fvf":"0x102","blend":[1,5,6,1],"v":[[0,0,0,0,0],[1280,0,0,1,0],[1280,720,0,1,1],[0,720,0,0,1]]}"#,
                r#"{"ev":"dl_quad","frame":1,"order":3,"dest":[10,20,28,39],"src":[0,0,18,19],"texture":"0x1","flags":"0x0","fill":"0xffffffff","fill_2":"0xffffffff","edge":"0xff000000"}"#,
                r#"{"ev":"dl_draw","frame":1,"order":4,"call":"dipup","ret":"0x5172a3","quad":3,"blend":[1,5,6,1]}"#,
                r#"{"ev":"dl_frame","frame":1,"ms":1100,"quads":1}"#,
            ],
        );
        let marie = write(
            "marie.jsonl",
            &[
                r#"{"ev":"dl_clear","frame":0,"target":"display","color":"0xff000000","rect":null}"#,
                r#"{"ev":"dl_quad","frame":0,"order":0,"target":"display","dest":[0,0,1280,720],"src":[0,0,1,1],"texture":"dzi:a.dzi#0/0","fill":"0xffffffff","blend":[1,5,6,1]}"#,
                r#"{"ev":"dl_quad","frame":0,"order":1,"target":"display","dest":[11,48,29,67],"src":[0,0,1,1],"texture":"glyph:65","fill":"0xff000000","blend":[1,5,6,1]}"#,
                r#"{"ev":"dl_quad","frame":0,"order":2,"target":"display","dest":[11,49,29,68],"src":[0,0,1,1],"texture":"glyph:65","fill":"0xfffefefe","blend":[1,5,6,1]}"#,
                r#"{"ev":"dl_frame","frame":0,"ms":0,"quads":3}"#,
            ],
        );
        let PcRun {
            frames: pc_frames, ..
        } = read_pc(&pc).unwrap_or_default();
        let marie_frames = read_marie(&marie).unwrap_or_default();
        let findings = diff_frame(&pc_frames[1], &marie_frames[0]);
        assert_eq!(
            findings,
            [
                "glyph 0: dest [10.0, 48.0, 28.0, 67.0] vs PC [10.0, 20.0, 28.0, 39.0]: l+0 t+28 r+0 b+28 px",
                "glyph 0: fill 0xfffefefe vs PC 0xffffffff: a+0 r-1 g-1 b-1",
            ]
        );
        let pairs = aligned(&pc_frames, &marie_frames, &[], None).unwrap_or_default();
        assert_eq!(pairs, [(1, 0, String::new())]);
    }

    /// A letter drawn twice in a row ("ee") is two glyphs on one texture: marie's fill of the first is followed by the
    /// second's edge copies, 13 px on, and is a glyph of its own (window-fade-13: 87 lines "only on the PC" were the
    /// second letter folded away). With the second letter really missing, the PC's is still reported.
    #[test]
    fn a_doubled_letter_is_two_glyphs() {
        let pc = write(
            "pc-doubled.jsonl",
            &[
                r#"{"ev":"dl_frame","frame":0,"ms":1000,"quads":0}"#,
                r#"{"ev":"dl_quad","frame":1,"order":1,"dest":[488,115,501,130],"src":[0,0,13,15],"texture":"0x1","flags":"0x0","fill":"0xffffffff","fill_2":"0xffffffff","edge":"0xff000000"}"#,
                r#"{"ev":"dl_draw","frame":1,"order":2,"call":"dipup","ret":"0x5172a3","quad":1,"blend":[1,5,6,1]}"#,
                r#"{"ev":"dl_quad","frame":1,"order":3,"dest":[502,115,515,130],"src":[0,0,13,15],"texture":"0x1","flags":"0x0","fill":"0xffffffff","fill_2":"0xffffffff","edge":"0xff000000"}"#,
                r#"{"ev":"dl_draw","frame":1,"order":4,"call":"dipup","ret":"0x5172a3","quad":3,"blend":[1,5,6,1]}"#,
                r#"{"ev":"dl_frame","frame":1,"ms":1100,"quads":2}"#,
            ],
        );
        let letter = |x: f64, order: usize| {
            [
                format!(
                    r#"{{"ev":"dl_quad","frame":0,"order":{order},"target":"display","dest":[{x},116,{},131],"src":[0,0,1,1],"texture":"glyph:101","fill":"0xff000000","blend":[1,5,6,1]}}"#,
                    x + 13.0
                ),
                format!(
                    r#"{{"ev":"dl_quad","frame":0,"order":{},"target":"display","dest":[{},116,{},131],"src":[0,0,1,1],"texture":"glyph:101","fill":"0xffffffff","blend":[1,5,6,1]}}"#,
                    order + 1,
                    x + 1.0,
                    x + 14.0
                ),
            ]
        };
        let frame = r#"{"ev":"dl_frame","frame":0,"ms":0,"quads":4}"#.to_owned();
        let both: Vec<String> = letter(488.0, 0)
            .into_iter()
            .chain(letter(502.0, 2))
            .chain([frame.clone()])
            .collect();
        let one: Vec<String> = letter(488.0, 0).into_iter().chain([frame]).collect();
        let PcRun {
            frames: pc_frames, ..
        } = read_pc(&pc).unwrap_or_default();
        let findings = |lines: &[String]| {
            let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
            let marie = read_marie(&write("marie-doubled.jsonl", &lines)).unwrap_or_default();
            diff_frame(&pc_frames[1], &marie[0])
        };
        assert_eq!(findings(&both), Vec::<String>::new());
        assert_eq!(
            findings(&one),
            ["glyph 1: only on the PC, at [502.0, 115.0, 515.0, 130.0]"]
        );
    }

    /// The PC logs a glyph's rect before `0x513c20` moves the fill one pixel right and down; marie logs the moved
    /// fill. The same glyph placed the same way is no difference (diff-triage: +1 px on every glyph was this).
    #[test]
    fn glyph_rect_compares_with_the_fill_moved_back() {
        let pc = write(
            "pc-glyph.jsonl",
            &[
                r#"{"ev":"dl_frame","frame":0,"ms":1000,"quads":0}"#,
                r#"{"ev":"dl_quad","frame":1,"order":3,"dest":[204,339,222,358],"src":[0,0,18,19],"texture":"0x1","flags":"0x0","fill":"0xffffffff","fill_2":"0xffffffff","edge":"0xff000000"}"#,
                r#"{"ev":"dl_draw","frame":1,"order":4,"call":"dipup","ret":"0x5172a3","quad":3,"blend":[1,5,6,1]}"#,
                r#"{"ev":"dl_frame","frame":1,"ms":1100,"quads":1}"#,
            ],
        );
        let marie = write(
            "marie-glyph.jsonl",
            &[
                r#"{"ev":"dl_quad","frame":0,"order":0,"target":"display","dest":[204,340,222,359],"src":[0,0,1,1],"texture":"glyph:77","fill":"0xff000000","blend":[1,5,6,1]}"#,
                r#"{"ev":"dl_quad","frame":0,"order":1,"target":"display","dest":[205,340,223,359],"src":[0,0,1,1],"texture":"glyph:77","fill":"0xffffffff","blend":[1,5,6,1]}"#,
                r#"{"ev":"dl_frame","frame":0,"ms":0,"quads":2}"#,
            ],
        );
        let PcRun {
            frames: pc_frames, ..
        } = read_pc(&pc).unwrap_or_default();
        let marie_frames = read_marie(&marie).unwrap_or_default();
        assert_eq!(
            diff_frame(&pc_frames[1], &marie_frames[0]),
            Vec::<String>::new()
        );
    }

    /// A picture under a later opaque full-screen fill cannot show: marie drawing it where the PC does not is no
    /// difference. A fill at partial alpha, or one that leaves an edge of the picture out, hides nothing.
    #[test]
    fn quads_a_later_opaque_quad_covers_are_not_differences() {
        let pc = write(
            "pc-hidden.jsonl",
            &[
                r#"{"ev":"dl_draw","frame":1,"order":1,"call":"clear","ret":"0x517106","color":"0xff000000","blend":[1,5,6,1]}"#,
                r#"{"ev":"dl_draw","frame":1,"order":2,"call":"dpup","ret":"0x5101d2","fvf":"0x44","blend":[1,5,6,1],"v":[[0,0,0,1,"0xff000000",0,0],[1280,0,0,1,"0xff000000",0,0],[1280,720,0,1,"0xff000000",0,0],[0,720,0,1,"0xff000000",0,0]]}"#,
                r#"{"ev":"dl_frame","frame":1,"ms":1000,"quads":0}"#,
            ],
        );
        let marie = |name: &str, fill: &str, right: u32| {
            let fill_quad = format!(
                r#"{{"ev":"dl_quad","frame":0,"order":1,"target":"display","dest":[0,0,{right},720],"src":[0,0,1,1],"texture":"fill","fill":"{fill}","blend":[1,5,6,1]}}"#
            );
            write(
                name,
                &[
                    r#"{"ev":"dl_clear","frame":0,"target":"display","color":"0xff000000","rect":null}"#,
                    r#"{"ev":"dl_quad","frame":0,"order":0,"target":"display","dest":[264,12,1020,352],"src":[0,0,1,1],"texture":"png:title.png","fill":"0xffffffff","blend":[1,5,6,1]}"#,
                    &fill_quad,
                    r#"{"ev":"dl_frame","frame":0,"ms":1000,"quads":2}"#,
                ],
            )
        };
        let findings = |marie_path: &Path| {
            let Loaded { pc, marie, .. } = load(&pc, marie_path, None, false).unwrap_or_default();
            diff_frame(&pc[0], &marie[0])
        };
        assert_eq!(
            findings(&marie("marie-hidden.jsonl", "0xff000000", 1280)),
            Vec::<String>::new()
        );
        let only_in_marie =
            "picture: only in marie, png:title.png at [264.0, 12.0, 1020.0, 352.0]".to_owned();
        assert!(
            findings(&marie("marie-translucent.jsonl", "0x80000000", 1280))
                .contains(&only_in_marie)
        );
        assert!(findings(&marie("marie-short.jsonl", "0xff000000", 1000)).contains(&only_in_marie));
    }

    /// A frame of the PC's movie, with its frame clear and a capture clear, against marie's same movie one frame on.
    #[test]
    fn movie_frames_and_clears() {
        let pc = write(
            "pc-movie.jsonl",
            &[
                r#"{"ev":"dl_draw","frame":0,"order":1,"call":"clear","ret":"0x50fa94","rect":null,"color":"0xff000000"}"#,
                r#"{"ev":"dl_draw","frame":0,"order":2,"call":"clear","ret":"0x517106","rect":null,"color":"0xff000000","blend":[1,5,6,1]}"#,
                r#"{"ev":"dl_movie","frame":0,"player":"0x5","file":"data\\picture\\event\\a.webm","decoded":5}"#,
                r#"{"ev":"dl_draw","frame":0,"order":3,"call":"dp","ret":"0x508c9d","blend":[1,5,6,1]}"#,
                r#"{"ev":"dl_frame","frame":0,"ms":1000}"#,
            ],
        );
        let marie = write(
            "marie-movie.jsonl",
            &[
                r#"{"ev":"dl_clear","frame":0,"target":"capture:0","color":"0x00000000","rect":null}"#,
                r#"{"ev":"dl_clear","frame":0,"target":"display","color":"0xff000000","rect":null}"#,
                r#"{"ev":"dl_quad","frame":0,"order":0,"target":"display","dest":[0,0,1280,720],"src":[0,0,1,1],"texture":"movie:data/picture/event/a.webm@6","fill":"0xffffffff","blend":[1,5,6,1]}"#,
                r#"{"ev":"dl_frame","frame":0,"ms":0,"quads":1}"#,
            ],
        );
        let PcRun {
            frames: pc_frames, ..
        } = read_pc(&pc).unwrap_or_default();
        let marie_frames = read_marie(&marie).unwrap_or_default();
        let kinds = |frame: &Frame| frame.quads.iter().map(|quad| quad.kind).collect::<Vec<_>>();
        assert_eq!(kinds(&pc_frames[0]), [Kind::Clear, Kind::Movie]);
        assert_eq!(kinds(&marie_frames[0]), [Kind::Clear, Kind::Movie]);
        assert_eq!(
            diff_frame(&pc_frames[0], &marie_frames[0]),
            ["movie 0: movie frame marie minus PC +1"]
        );
    }

    /// A logo at window alpha 0.01 under the PC's later clock, anchored on the script calls both runs made: the
    /// picture's colour comes from its window, and the frames after the dialog's `setFocus`, `showLogo` and
    /// `_ms_clear` keep their distance from those calls, from the exact time of the call's frame (frame 226's
    /// 7,533.333 ms, not the trace's whole 7533). The close's `setFocus NULL` is no anchor.
    #[test]
    fn window_alpha_and_script_call_anchors() {
        let pc = write(
            "pc-anchor.jsonl",
            &[
                r#"{"ev":"script_call","name":"run"}"#,
                r#"{"ev":"dl_window","frame":0,"window":"0x9","class":"Sprite3D","alpha":0.01,"color":"0xffffffff"}"#,
                r#"{"ev":"dl_draw","frame":0,"order":1,"call":"dpup","ret":"0x510352","window":"0x9","fvf":"0x102","blend":[1,5,6,1],"v":[[564,328,0,0,0],[716,392,0,1,1]]}"#,
                r#"{"ev":"log","text":"setFocus 0 pltTitle"}"#,
                r#"{"ev":"dl_frame","frame":0,"ms":5000}"#,
                r#"{"ev":"log","text":"svgScript_callFunction showLogo"}"#,
                r#"{"ev":"log","text":"setFocus NULL"}"#,
                r#"{"ev":"dl_frame","frame":1,"ms":6600}"#,
                r#"{"ev":"script_call","name":"_ms_clear"}"#,
                r#"{"ev":"dl_frame","frame":2,"ms":9000}"#,
                r#"{"ev":"dl_frame","frame":3,"ms":9040}"#,
            ],
        );
        let marie = write(
            "marie-anchor.jsonl",
            &[
                r#"{"ev":"dl_quad","frame":0,"order":0,"target":"display","dest":[564,328,716,392],"src":[0,0,1,1],"texture":"dzi:a.dzi#0/0","fill":"0x03ffffff","blend":[1,5,6,1]}"#,
                r#"{"ev":"dl_frame","frame":0,"ms":0,"quads":1}"#,
                r#"{"ev":"dl_frame","frame":1,"ms":7533.333,"quads":0}"#,
                r#"{"ev":"dl_frame","frame":2,"ms":7573.333,"quads":0}"#,
            ],
        );
        let trace = write(
            "trace-anchor.jsonl",
            &[
                r#"{"v":1,"producer":"marie","start":"label:main"}"#,
                r#"{"seq":0,"t":0,"f":0,"k":"label","name":"main"}"#,
                r#"{"seq":1,"t":0,"f":0,"k":"call","name":"run"}"#,
                r#"{"seq":2,"t":0,"f":0,"k":"dialog_call","name":"setFocus"}"#,
                r#"{"seq":2,"t":1000,"f":30,"k":"dialog_call","name":"showLogo"}"#,
                r#"{"seq":2,"t":7533,"f":226,"k":"label","name":"a0"}"#,
                r#"{"seq":3,"t":7533,"f":226,"k":"call","name":"_ms_clear"}"#,
            ],
        );
        let Loaded {
            pc: pc_frames,
            marie: marie_frames,
            anchors,
        } = load(&pc, &marie, Some(&trace), false).unwrap_or_default();
        assert_eq!(
            diff_frame(&pc_frames[0], &marie_frames[0]),
            Vec::<String>::new()
        );
        let pairs = aligned(&pc_frames, &marie_frames, &anchors, None).unwrap_or_default();
        assert_eq!(
            pairs,
            [
                (0, 0, "main".to_owned()),
                (1, 1_000_000, "main".to_owned()),
                (2, 7_533_333, "a0".to_owned()),
                (3, 7_573_333, "a0".to_owned())
            ]
        );
        assert_eq!(marie_frames[1].us, 7_533_333);
        assert_eq!(ms_text(7_533_333), "7533.333");
        assert_eq!(ms_text(-40_000), "-40");
    }

    /// A picture's difference names marie's texture, its DZI tiles merged to the file and level: an index alone does
    /// not say which picture differs.
    /// PC frames in a row at one script time are a stall: the PC's clock runs on while the script waits (frames 1 and 2
    /// both clamp just before `_ms_clear`'s marie time). A stall clamped onto an anchor is a load: none of it pairs.
    #[test]
    fn stalls_clamped_onto_an_anchor_do_not_pair() {
        let pc = write(
            "pc-stall.jsonl",
            &[
                r#"{"ev":"script_call","name":"run"}"#,
                r#"{"ev":"dl_frame","frame":0,"ms":5000}"#,
                r#"{"ev":"dl_frame","frame":1,"ms":6600}"#,
                r#"{"ev":"dl_frame","frame":2,"ms":6700}"#,
                r#"{"ev":"script_call","name":"_ms_clear"}"#,
                r#"{"ev":"dl_frame","frame":3,"ms":6800}"#,
            ],
        );
        let marie = write(
            "marie-stall.jsonl",
            &[
                r#"{"ev":"dl_frame","frame":0,"ms":0,"quads":0}"#,
                r#"{"ev":"dl_frame","frame":1,"ms":1000,"quads":0}"#,
            ],
        );
        let trace = write(
            "trace-stall.jsonl",
            &[
                r#"{"v":1,"producer":"marie","start":"label:main"}"#,
                r#"{"seq":0,"t":0,"f":0,"k":"label","name":"main"}"#,
                r#"{"seq":1,"t":0,"f":0,"k":"call","name":"run"}"#,
                r#"{"seq":2,"t":1000,"f":30,"k":"call","name":"_ms_clear"}"#,
            ],
        );
        let Loaded {
            pc: pc_frames,
            marie: marie_frames,
            anchors,
        } = load(&pc, &marie, Some(&trace), false).unwrap_or_default();
        let pairs = aligned(&pc_frames, &marie_frames, &anchors, None).unwrap_or_default();
        assert_eq!(
            pairs,
            [(0, 0, "main".to_owned()), (3, 1_000_000, "main".to_owned())]
        );
    }

    /// Frames the PC presents while `_ms_message` waits for its text textures are load: marie runs `_ms_message` and
    /// `_ms_out` at one time, and the waiting frames, set after `_ms_message`, would lie over marie's window fading in.
    /// A wait the PC does not log as a resource wait is behaviour: marie missing it still pairs those frames.
    #[test]
    fn frames_during_a_resource_wait_do_not_pair() {
        let pc_lines = |wait: &'static str| {
            [
                r#"{"ev":"script_call","name":"run"}"#,
                r#"{"ev":"dl_frame","frame":0,"ms":5000}"#,
                r#"{"ev":"script_call","name":"_ms_message"}"#,
                wait,
                r#"{"ev":"dl_frame","frame":1,"ms":5100}"#,
                r#"{"ev":"dl_frame","frame":2,"ms":5200}"#,
                r#"{"ev":"log","text":"5201[3] : ResourceCache_setEvent"}"#,
                r#"{"ev":"dl_frame","frame":3,"ms":5210}"#,
                r#"{"ev":"script_call","name":"_ms_out"}"#,
                r#"{"ev":"dl_frame","frame":4,"ms":5300}"#,
            ]
        };
        let marie = write(
            "marie-resource-wait.jsonl",
            &[
                r#"{"ev":"dl_frame","frame":0,"ms":0,"quads":0}"#,
                r#"{"ev":"dl_frame","frame":1,"ms":1000,"quads":0}"#,
                r#"{"ev":"dl_frame","frame":2,"ms":2000,"quads":0}"#,
            ],
        );
        let trace = write(
            "trace-resource-wait.jsonl",
            &[
                r#"{"v":1,"producer":"marie","start":"label:main"}"#,
                r#"{"seq":0,"t":0,"f":0,"k":"label","name":"main"}"#,
                r#"{"seq":1,"t":0,"f":0,"k":"call","name":"run"}"#,
                r#"{"seq":2,"t":1000,"f":30,"k":"call","name":"_ms_message"}"#,
                r#"{"seq":3,"t":1000,"f":30,"k":"call","name":"_ms_out"}"#,
            ],
        );
        let pairs = |name: &str, wait: &'static str| {
            let pc = write(name, &pc_lines(wait));
            let Loaded {
                pc: pc_frames,
                marie: marie_frames,
                anchors,
            } = load(&pc, &marie, Some(&trace), false).unwrap_or_default();
            aligned(&pc_frames, &marie_frames, &anchors, None).unwrap_or_default()
        };
        let main = |index, us| (index, us, "main".to_owned());
        assert_eq!(
            pairs(
                "pc-resource-wait.jsonl",
                r#"{"ev":"log","text":"ResourceCache_wait 2"}"#
            ),
            [main(0, 0), main(4, 1_000_000)]
        );
        assert_eq!(
            pairs(
                "pc-script-wait.jsonl",
                r#"{"ev":"log","text":"processCount = 1 (35)"}"#
            ),
            [
                main(0, 0),
                main(1, 1_000_000),
                main(2, 1_100_000),
                main(3, 1_110_000),
                main(4, 1_000_000)
            ]
        );
    }

    /// window-fade-15: the PC presents frames 1630-1633 inside `<layer ... src='cut01'>` while it decodes cut01, before
    /// cut01's `dl_picture`; those are load and never pair. Frames after the picture's load inside the tag pair, and
    /// so do a `<layer>` whose native builds a tween before its picture and a `<cg>` whose native fades and sweeps
    /// (window-fade-16), so a difference there is still reported.
    #[test]
    fn frames_inside_a_tag_before_its_picture_loads_do_not_pair() {
        let marie = write(
            "marie-tag-load.jsonl",
            &[
                r#"{"ev":"dl_frame","frame":0,"ms":0,"quads":0}"#,
                r#"{"ev":"dl_frame","frame":1,"ms":1000,"quads":0}"#,
                r#"{"ev":"dl_frame","frame":2,"ms":2000,"quads":0}"#,
            ],
        );
        let trace = write(
            "trace-tag-load.jsonl",
            &[
                r#"{"v":1,"producer":"marie","start":"label:main"}"#,
                r#"{"seq":0,"t":0,"f":0,"k":"label","name":"main"}"#,
                r#"{"seq":1,"t":0,"f":0,"k":"call","name":"run"}"#,
            ],
        );
        let pairs = |name: &str, lines: &[&str]| {
            let pc = write(name, lines);
            let Loaded {
                pc: pc_frames,
                marie: marie_frames,
                anchors,
            } = load(&pc, &marie, Some(&trace), false).unwrap_or_default();
            aligned(&pc_frames, &marie_frames, &anchors, None).unwrap_or_default()
        };
        let main = |index, us| (index, us, "main".to_owned());
        assert_eq!(
            pairs(
                "pc-tag-load.jsonl",
                &[
                    r#"{"ev":"script_call","name":"run"}"#,
                    r#"{"ev":"dl_frame","frame":0,"ms":5000}"#,
                    r#"{"ev":"tag","source":"native","text":"<layer id='01' opacity='0' src='cut01'>"}"#,
                    r#"{"ev":"dl_frame","frame":1,"ms":5100}"#,
                    r#"{"ev":"dl_picture","frame":2,"name":"data\\picture\\event\\mask7.png"}"#,
                    r#"{"ev":"dl_frame","frame":2,"ms":5200}"#,
                    r#"{"ev":"dl_picture","frame":3,"name":"data\\picture\\event\\cut01.dzi"}"#,
                    r#"{"ev":"dl_frame","frame":3,"ms":5300}"#,
                    r#"{"ev":"dl_frame","frame":4,"ms":5400}"#,
                ]
            ),
            [main(0, 0), main(3, 300_000), main(4, 400_000)]
        );
        assert_eq!(
            pairs(
                "pc-tag-sweep.jsonl",
                &[
                    r#"{"ev":"script_call","name":"run"}"#,
                    r#"{"ev":"dl_frame","frame":0,"ms":5000}"#,
                    r#"{"ev":"tag","source":"native","text":"<cg src='black' mask='' time='1000ms'>"}"#,
                    r#"{"ev":"dl_picture","frame":1,"name":"EFFECT$"}"#,
                    r#"{"ev":"mask_tick","frame":1,"ms":5100,"start":5090,"progress":0}"#,
                    r#"{"ev":"dl_frame","frame":1,"ms":5100}"#,
                    r#"{"ev":"mask_tick","frame":2,"ms":5200,"start":5090,"progress":0.1}"#,
                    r#"{"ev":"dl_frame","frame":2,"ms":5200}"#,
                ]
            ),
            [main(0, 0), main(1, 100_000), main(2, 200_000)]
        );
        assert_eq!(
            pairs(
                "pc-tag-tween.jsonl",
                &[
                    r#"{"ev":"script_call","name":"run"}"#,
                    r#"{"ev":"dl_frame","frame":0,"ms":5000}"#,
                    r#"{"ev":"tag","source":"native","text":"<layer id='01' opacity='0' src='cut01'>"}"#,
                    r#"{"ev":"tween_build","frame":1,"ms":5050,"target":"0x1"}"#,
                    r#"{"ev":"dl_frame","frame":1,"ms":5100}"#,
                    r#"{"ev":"dl_frame","frame":2,"ms":5200}"#,
                ]
            ),
            [main(0, 0), main(1, 100_000), main(2, 200_000)]
        );
        assert_eq!(
            pairs(
                "pc-tag-cg.jsonl",
                &[
                    r#"{"ev":"script_call","name":"run"}"#,
                    r#"{"ev":"dl_frame","frame":0,"ms":5000}"#,
                    r#"{"ev":"tag","source":"native","text":"<cg src='black' mask='mask1' time='500ms'>"}"#,
                    r#"{"ev":"dl_frame","frame":1,"ms":5100}"#,
                    r#"{"ev":"dl_frame","frame":2,"ms":5200}"#,
                ]
            ),
            [main(0, 0), main(1, 100_000), main(2, 200_000)]
        );
    }

    /// window-fade-16: `_ms_message` waits 48 ms for its page's text (`ResourceCache_wait`) while the PC presents
    /// frames and cut01's slide runs on; `_ms_out` then anchors the page. The PC's picture compares with marie's record
    /// 48 ms on, its glyph with the record at the anchor. Without the logged wait, a picture 48 ms behind is reported;
    /// with it, a picture 20 ms off the shifted record is reported too.
    #[test]
    fn pictures_keep_their_clock_across_a_resource_wait() {
        let pc_lines = |wait: &'static str| {
            [
                r#"{"ev":"script_call","name":"run"}"#,
                r#"{"ev":"dl_frame","frame":0,"ms":5000}"#,
                r#"{"ev":"script_call","name":"_ms_message"}"#,
                wait,
                r#"{"ev":"dl_frame","frame":1,"ms":5100}"#,
                r#"{"ev":"dl_frame","frame":2,"ms":5120}"#,
                r#"{"ev":"script_call","name":"_ms_out"}"#,
                r#"{"ev":"dl_window","frame":3,"window":"0x9","class":"Sprite3D","alpha":0.01,"color":"0xffffffff"}"#,
                r#"{"ev":"dl_draw","frame":3,"order":1,"call":"dpup","ret":"0x510352","window":"0x9","fvf":"0x102","blend":[1,5,6,1],"v":[[100,0,0,0,0],[1380,720,0,1,1]]}"#,
                r#"{"ev":"dl_quad","frame":3,"order":2,"dest":[10,20,28,39],"src":[0,0,18,19],"texture":"0x1","flags":"0x0","fill":"0xffffffff","fill_2":"0xffffffff","edge":"0xff000000"}"#,
                r#"{"ev":"dl_draw","frame":3,"order":3,"call":"dipup","ret":"0x5172a3","quad":2,"blend":[1,5,6,1]}"#,
                r#"{"ev":"dl_frame","frame":3,"ms":5148}"#,
            ]
        };
        let record = |ms: &str, picture_x: i64, glyph_y: i64| {
            [
                format!(
                    r#"{{"ev":"dl_quad","frame":0,"order":0,"target":"display","dest":[{picture_x},0,{},720],"src":[0,0,1,1],"texture":"dzi:data/picture/event/c.dzi#0/0","fill":"0x03ffffff","blend":[1,5,6,1]}}"#,
                    picture_x + 1280
                ),
                format!(
                    r#"{{"ev":"dl_quad","frame":0,"order":1,"target":"display","dest":[11,{glyph_y},29,{}],"src":[0,0,1,1],"texture":"glyph:65","fill":"0xff000000","blend":[1,5,6,1]}}"#,
                    glyph_y + 19
                ),
                format!(
                    r#"{{"ev":"dl_quad","frame":0,"order":2,"target":"display","dest":[11,{glyph_y},29,{}],"src":[0,0,1,1],"texture":"glyph:65","fill":"0xffffffff","blend":[1,5,6,1]}}"#,
                    glyph_y + 19
                ),
                format!(r#"{{"ev":"dl_frame","frame":0,"ms":{ms},"quads":3}}"#),
            ]
        };
        let trace = write(
            "trace-picture-clock.jsonl",
            &[
                r#"{"v":1,"producer":"marie","start":"label:main"}"#,
                r#"{"seq":0,"t":0,"f":0,"k":"label","name":"main"}"#,
                r#"{"seq":1,"t":0,"f":0,"k":"call","name":"run"}"#,
                r#"{"seq":2,"t":1000,"f":30,"k":"call","name":"_ms_message"}"#,
                r#"{"seq":3,"t":1000,"f":30,"k":"call","name":"_ms_out"}"#,
            ],
        );
        let findings = |name: &str, wait: &'static str, shifted_picture_x: i64| {
            let pc = write(&format!("pc-{name}"), &pc_lines(wait));
            let marie_lines: Vec<String> =
                std::iter::once(r#"{"ev":"dl_frame","frame":0,"ms":0,"quads":0}"#.to_owned())
                    .chain(record("1000", 148, 21))
                    .chain(record("1048", shifted_picture_x, 26))
                    .chain([r#"{"ev":"dl_frame","frame":0,"ms":2000,"quads":0}"#.to_owned()])
                    .collect();
            let marie_lines: Vec<&str> = marie_lines.iter().map(String::as_str).collect();
            let marie = write(&format!("marie-{name}"), &marie_lines);
            let Loaded {
                pc: pc_frames,
                marie: marie_frames,
                anchors,
            } = load(&pc, &marie, Some(&trace), false).unwrap_or_default();
            let pairs = aligned(&pc_frames, &marie_frames, &anchors, None).unwrap_or_default();
            let Some((index, us, _)) = pairs.last() else {
                return vec!["no pair".to_owned()];
            };
            assert_eq!(
                (*index, *us),
                (3, 1_000_000),
                "the frame after _ms_out pairs at its anchor"
            );
            let picture = picture_us(&pc_frames, &anchors, *index, *us);
            diff_at(&pc_frames[*index], &marie_frames, *us, picture)
                .map_or_else(Vec::new, |compared| compared.findings)
        };
        let wait = r#"{"ev":"log","text":"ResourceCache_wait 2"}"#;
        assert_eq!(
            findings("waited.jsonl", wait, 100),
            Vec::<String>::new(),
            "the picture 48 ms on, the glyph at the anchor"
        );
        let no_wait = r#"{"ev":"log","text":"processCount = 1 (35)"}"#;
        assert_eq!(
            findings("unwaited.jsonl", no_wait, 100),
            [
                "picture 0 (dzi:data/picture/event/c.dzi#0): dest [148.0, 0.0, 1428.0, 720.0] vs PC [100.0, 0.0, 1380.0, 720.0]: l+48 t+0 r+48 b+0 px"
            ],
            "a picture 48 ms late with no logged wait is reported"
        );
        assert_eq!(
            findings("waited-off.jsonl", wait, 120),
            [
                "picture 0 (dzi:data/picture/event/c.dzi#0): dest [120.0, 0.0, 1400.0, 720.0] vs PC [100.0, 0.0, 1380.0, 720.0]: l+20 t+0 r+20 b+0 px"
            ],
            "a picture 20 ms off inside a logged wait is reported"
        );
    }

    #[test]
    fn picture_findings_name_the_texture() {
        let pc = write(
            "pc-texture.jsonl",
            &[
                r#"{"ev":"dl_window","frame":0,"window":"0x9","class":"Sprite3D","alpha":0.01,"color":"0xffffffff"}"#,
                r#"{"ev":"dl_draw","frame":0,"order":1,"call":"dpup","ret":"0x510352","window":"0x9","fvf":"0x102","blend":[1,5,6,1],"v":[[564,328,0,0,0],[716,392,0,1,1]]}"#,
                r#"{"ev":"dl_frame","frame":0,"ms":0}"#,
            ],
        );
        let marie = write(
            "marie-texture.jsonl",
            &[
                r#"{"ev":"dl_quad","frame":0,"order":0,"target":"display","dest":[564,328,716,392],"src":[0,0,1,1],"texture":"dzi:a.dzi#0/0","fill":"0x04ffffff","blend":[1,5,6,1]}"#,
                r#"{"ev":"dl_frame","frame":0,"ms":0,"quads":1}"#,
            ],
        );
        let Loaded {
            pc: pc_frames,
            marie: marie_frames,
            ..
        } = load(&pc, &marie, None, false).unwrap_or_default();
        assert_eq!(
            diff_frame(&pc_frames[0], &marie_frames[0]),
            ["picture 0 (dzi:a.dzi#0): fill 0x04ffffff vs PC 0x03ffffff: a+1 r+0 g+0 b+0"]
        );
    }

    /// The `<ef>` tag is an anchor of its own: the PC's frames after `<ef src='effect2'>` (logged twice, `native` and
    /// `log`) keep their distance from marie's `ef` tag frame, not from the script call before it. A tag of another
    /// effect does not pair with it.
    #[test]
    fn ef_tags_are_anchors() {
        let pc = write(
            "pc-ef.jsonl",
            &[
                r#"{"ev":"script_call","name":"run"}"#,
                r#"{"ev":"dl_frame","frame":0,"ms":5000}"#,
                r#"{"ev":"tag","source":"native","text":"<ef src='effect2'>"}"#,
                r#"{"ev":"tag","source":"log","text":"<ef src='effect2'>"}"#,
                r#"{"ev":"tween_build","ms":6000}"#,
                r#"{"ev":"dl_frame","frame":1,"ms":6000}"#,
                r#"{"ev":"dl_frame","frame":2,"ms":6100}"#,
            ],
        );
        let marie = write(
            "marie-ef.jsonl",
            &[
                r#"{"ev":"dl_frame","frame":0,"ms":0,"quads":0}"#,
                r#"{"ev":"dl_frame","frame":1,"ms":2500,"quads":0}"#,
                r#"{"ev":"dl_frame","frame":2,"ms":2600,"quads":0}"#,
            ],
        );
        let trace = write(
            "trace-ef.jsonl",
            &[
                r#"{"v":1,"producer":"marie","start":"label:main"}"#,
                r#"{"seq":0,"t":0,"f":0,"k":"label","name":"main"}"#,
                r#"{"seq":1,"t":0,"f":0,"k":"call","name":"run"}"#,
                r#"{"seq":2,"t":1000,"f":30,"k":"tag","name":"ef","attrs":{"src":"effect1"}}"#,
                r#"{"seq":3,"t":2500,"f":75,"k":"tag","name":"ef","attrs":{"src":"effect2"}}"#,
            ],
        );
        let Loaded {
            pc: pc_frames,
            marie: marie_frames,
            anchors,
        } = load(&pc, &marie, Some(&trace), false).unwrap_or_default();
        assert_eq!(anchors.len(), 2);
        let pairs = aligned(&pc_frames, &marie_frames, &anchors, None).unwrap_or_default();
        assert_eq!(
            pairs,
            [
                (0, 0, "main".to_owned()),
                (1, 2_500_000, "main".to_owned()),
                (2, 2_600_000, "main".to_owned())
            ]
        );
    }

    /// Two DZI files drawn as tiles: one tiles its rect edge to edge and is compared as the PC's single quad; the
    /// other leaves a gap, so it stays per tile and is reported.
    #[test]
    fn seamless_dzi_tiles_merge_into_one_quad() {
        let tile = |name: &str, dest: &str| {
            format!(
                r#"{{"ev":"dl_quad","frame":0,"order":0,"target":"display","dest":{dest},"src":[0,0,1,1],"texture":"dzi:a/{name}.dzi#0/{name}\\0\\0","fill":"0xffffffff","blend":[1,5,6,1]}}"#
            )
        };
        let lines = [
            tile("frame", "[0,0,255.99998,256]"),
            tile("frame", "[255.99998,0,512,256]"),
            tile("frame", "[0,256,255.99998,299.99997]"),
            tile("frame", "[255.99998,256,512,299.99997]"),
            tile("gap", "[0,400,256,500]"),
            tile("gap", "[300,400,512,500]"),
            r#"{"ev":"dl_frame","frame":0,"ms":0,"quads":6}"#.to_owned(),
        ];
        let marie = write(
            "marie-tiles.jsonl",
            &lines.iter().map(String::as_str).collect::<Vec<_>>(),
        );
        let pc = write(
            "pc-tiles.jsonl",
            &[
                r#"{"ev":"dl_draw","frame":0,"order":1,"call":"dpup","ret":"0x510352","fvf":"0x142","blend":[1,5,6,1],"v":[[0,0,0,"0xffffffff",0,0],[512,0,0,"0xffffffff",1,0],[512,300,0,"0xffffffff",1,1],[0,300,0,"0xffffffff",0,1]]}"#,
                r#"{"ev":"dl_frame","frame":0,"ms":1000}"#,
            ],
        );
        let PcRun {
            frames: pc_frames, ..
        } = read_pc(&pc).unwrap_or_default();
        let marie_frames = read_marie(&marie).unwrap_or_default();
        let textures: Vec<&str> = marie_frames[0]
            .quads
            .iter()
            .filter_map(|quad| quad.texture.as_deref())
            .collect();
        assert_eq!(textures[0], "dzi:a/frame.dzi#0");
        assert_eq!(textures.len(), 3);
        assert_eq!(
            diff_frame(&pc_frames[0], &marie_frames[0]),
            [
                "picture: tiles of dzi:a/gap.dzi#0 do not tile one rect seamlessly",
                r"picture: only in marie, dzi:a/gap.dzi#0/gap\0\0 at [0.0, 400.0, 256.0, 500.0]",
                r"picture: only in marie, dzi:a/gap.dzi#0/gap\0\0 at [300.0, 400.0, 512.0, 500.0]",
            ]
        );
    }

    /// The PC's logo call starts its tweens, and its tween pass runs a few ms before each `Present`: the call is
    /// anchored at the tweens' base, and each frame at its pass's update time.
    #[test]
    fn pc_frames_take_their_tween_update_time() {
        let pc = write(
            "pc-ticks.jsonl",
            &[
                r#"{"ev":"dl_frame","frame":0,"ms":990}"#,
                r#"{"ev":"log","text":"svgScript_callFunction showLogo"}"#,
                r#"{"ev":"tween_build","frame":1,"ms":999,"start":1000,"end":2000}"#,
                r#"{"ev":"tween_tick","frame":1,"ms":1001,"base":999,"now":2}"#,
                r#"{"ev":"dl_frame","frame":1,"ms":1010}"#,
                r#"{"ev":"dl_frame","frame":2,"ms":1020}"#,
            ],
        );
        let PcRun { frames, calls, .. } = read_pc(&pc).unwrap_or_default();
        let times: Vec<i64> = frames.iter().map(|frame| frame.us).collect();
        assert_eq!(times, [990_000, 1_001_000, 1_020_000]);
        assert_eq!(
            calls,
            [PcCall {
                name: "showLogo".to_owned(),
                us: 999_000,
                frame: 1
            }]
        );

        let aligned = [
            (0, 5_000, String::new()),
            (1, 16_000, String::new()),
            (2, 35_000, String::new()),
        ];
        assert_eq!(
            paired_times(&frames, &aligned, &[]),
            ["5", "16@5", "35@16@5"],
            "each record names the PC's two passes before it, at the PC's own gaps"
        );
    }

    /// A sweep that started before a call timed earlier in its frame goes before that call; a later call of the frame
    /// stays after it, and one sweep's ticks add it once.
    #[test]
    fn a_sweep_start_goes_before_its_frames_later_calls() {
        let pc = write(
            "pc-sweep-order.jsonl",
            &[
                r#"{"ev":"dl_frame","frame":1,"ms":1000}"#,
                r#"{"ev":"script_call","name":"_hide"}"#,
                r#"{"ev":"tween_tick","frame":2,"ms":1490}"#,
                r#"{"ev":"mask_tick","frame":2,"ms":1500,"start":1480,"progress":0}"#,
                r#"{"ev":"script_call","name":"_cg"}"#,
                r#"{"ev":"dl_frame","frame":2,"ms":1500}"#,
                r#"{"ev":"mask_tick","frame":3,"ms":1517,"start":1480,"progress":0.017}"#,
                r#"{"ev":"dl_frame","frame":3,"ms":1517}"#,
            ],
        );
        let PcRun { calls, .. } = read_pc(&pc).unwrap_or_default();
        let names: Vec<(&str, usize)> = calls
            .iter()
            .map(|call| (call.name.as_str(), call.frame))
            .collect();
        assert_eq!(names, [(SWEEP, 1), ("_hide", 1), ("_cg", 1)]);
    }

    /// effect2's two tags (ef-12 run 1): the first builds on an idle tweener, which takes the build's ms as its base;
    /// the second builds while the tweener runs, after a stalled frame, so its tweens start at the last pass, 75 ms
    /// before the tag.
    #[test]
    fn calls_that_build_tweens_take_the_tweeners_time() {
        let pc = write(
            "pc-tweener.jsonl",
            &[
                r#"{"ev":"tag","source":"log","text":"<ef src='effect2'>"}"#,
                r#"{"ev":"tween_build","frame":1407,"ms":119824329,"start":0,"end":0}"#,
                r#"{"ev":"tween_tick","frame":1407,"ms":119824331,"base":119824329,"now":2}"#,
                r#"{"ev":"dl_frame","frame":1407,"ms":119824332}"#,
                r#"{"ev":"tween_tick","frame":1806,"ms":119829098,"base":119828214,"now":884}"#,
                r#"{"ev":"dl_frame","frame":1806,"ms":119829140}"#,
                r#"{"ev":"tag","source":"log","text":"<ef src='effect2'>"}"#,
                r#"{"ev":"tween_build","frame":1807,"ms":119829173,"start":884,"end":884}"#,
                r#"{"ev":"tween_tick","frame":1807,"ms":119829181,"base":119828214,"now":967}"#,
                r#"{"ev":"dl_frame","frame":1807,"ms":119829185}"#,
            ],
        );
        let PcRun { calls, .. } = read_pc(&pc).unwrap_or_default();
        let call = |us, frame| PcCall {
            name: "<ef effect2>".to_owned(),
            us,
            frame,
        };
        assert_eq!(calls, [call(119_824_329_000, 0), call(119_829_098_000, 2)]);
    }

    /// A `_ms_out` after a frame, before a frame stalled 100 ms (window-fade-10, frames 2132-2134): the PC starts the
    /// segment at the clock the last frame latched, so the call is at that frame's clock plus the pass lag (3 ms, from
    /// frame 1). Each frame's reveal time is its `now` on the median origin around it, the lag added: frame 2's `now`
    /// latched 2 ms late, and `--times` names it as the fourth value.
    #[test]
    fn calls_after_a_present_take_the_last_frames_clock() {
        let pc = write(
            "pc-stale-clock.jsonl",
            &[
                r#"{"ev":"tween_tick","frame":1,"ms":1003,"base":1000,"now":3}"#,
                r#"{"ev":"dl_frame","frame":1,"ms":1005,"clock":1000,"now":100}"#,
                r#"{"ev":"dl_frame","frame":2,"ms":1025,"clock":1020,"now":122}"#,
                r#"{"ev":"script_call","name":"_ms_out"}"#,
                r#"{"ev":"dl_frame","frame":3,"ms":1125,"clock":1120,"now":220}"#,
            ],
        );
        let PcRun { frames, calls, .. } = read_pc(&pc).unwrap_or_default();
        assert_eq!(
            calls,
            [PcCall {
                name: "_ms_out".to_owned(),
                us: 1_023_000,
                frame: 2
            }]
        );
        let reveals: Vec<Option<i64>> = frames.iter().map(|frame| frame.reveal_us).collect();
        assert_eq!(reveals, [Some(1_003_000), Some(1_025_000), Some(1_123_000)]);

        let aligned = [
            (0, 5_000, String::new()),
            (1, 25_000, String::new()),
            (2, 125_000, String::new()),
        ];
        assert_eq!(
            paired_times(&frames, &aligned, &[]),
            ["5", "25@3", "125@25@3@123"],
            "a frame with its two passes before names its reveal time, at its gap from the frame"
        );
    }

    /// The prologue's cut01 page (mask-fix-6 run 2, frames 3409-3410): `_ms_out` runs after frame 3409's pass, whose
    /// update is 120057432, and before the next pass at 120057454. The script ran on the last pass's clock, as cut01's
    /// fade shows, so the call is at 120057432.
    #[test]
    fn calls_before_a_tween_pass_take_the_last_pass_time() {
        let pc = write(
            "pc-last-pass.jsonl",
            &[
                r#"{"ev":"tween_tick","frame":3409,"ms":120057430,"base":120000000,"now":57432}"#,
                r#"{"ev":"dl_frame","frame":3409,"ms":120057434}"#,
                r#"{"ev":"script_call","name":"_ms_out"}"#,
                r#"{"ev":"tween_tick","frame":3410,"ms":120057452,"base":120000000,"now":57454}"#,
                r#"{"ev":"dl_frame","frame":3410,"ms":120057456}"#,
            ],
        );
        let PcRun { calls, .. } = read_pc(&pc).unwrap_or_default();
        assert_eq!(
            calls,
            [PcCall {
                name: "_ms_out".to_owned(),
                us: 120_057_432_000,
                frame: 1
            }]
        );
    }

    /// The page at 47.32 s (window-fade-11 run 1, frames 1541-1577): the window's show fade ends at 127289484 + 301,
    /// frame 1576's pass is the first past it, and the segment starts at that frame's `now`, 66697, 7 ms after the fade
    /// ends. Frame 1577's reveal is 11 ms after the fade's end, where marie starts the segment, not 11 ms after the
    /// frame's clock. Frame 1576 latched the segment's start and draws none of its glyphs: its reveal is the fade's end,
    /// not its clock's 47,310 where marie is 10 ms into the segment (window-fade-17 run d: glyph 34 at a 0x32).
    #[test]
    fn a_segment_after_a_window_show_reveals_from_the_fades_end() {
        let pc = write(
            "pc-window-show.jsonl",
            &[
                r#"{"ev":"tween_build","frame":1541,"ms":127289488,"target":"0x4133358","start":1,"end":301,"window":"0x4133358"}"#,
                r#"{"ev":"tween_tick","frame":1541,"ms":127289489,"base":127289484,"now":5}"#,
                r#"{"ev":"dl_frame","frame":1541,"ms":127289492,"clock":127289488,"now":66393}"#,
                r#"{"ev":"tween_tick","frame":1575,"ms":127289783,"base":127289484,"now":299}"#,
                r#"{"ev":"dl_frame","frame":1575,"ms":127289792,"clock":127289780,"now":66686}"#,
                r#"{"ev":"tween_tick","frame":1576,"ms":127289793,"base":127289484,"now":309}"#,
                r#"{"ev":"dl_frame","frame":1576,"ms":127289801,"clock":127289792,"now":66697}"#,
                r#"{"ev":"text_speed","frame":1577,"ms":127289805,"now":66708,"start":66697}"#,
                r#"{"ev":"tween_tick","frame":1577,"ms":127289805,"base":127289484,"now":321}"#,
                r#"{"ev":"dl_frame","frame":1577,"ms":127289811,"clock":127289801,"now":66708}"#,
            ],
        );
        let PcRun { frames, .. } = read_pc(&pc).unwrap_or_default();
        let reveals: Vec<Option<i64>> = frames.iter().map(|frame| frame.reveal_us).collect();
        assert_eq!(reveals[2..], [Some(127_289_785_000), Some(127_289_796_000)]);
    }

    /// The page at 52.4 s (window-fade-11 run 1, frames 1796-1798): frame 1797 stalls on the page's glyph uploads and
    /// latches `now` 8 ms off its `clock` (`clock - now` 127223087 against 127223095 around it). `_ms_out` runs after
    /// its Present, timed at its clock, and the segment starts at its `now`, so frame 1798's reveal is that call plus
    /// `now - start`, 74 ms, not frame 1798's `now` on the median origin (127296611).
    #[test]
    fn a_segment_reveals_from_its_call_plus_the_pcs_elapsed_now() {
        let pc = write(
            "pc-stall-latch.jsonl",
            &[
                r#"{"ev":"dl_frame","frame":1796,"ms":127296531,"clock":127296452,"now":73357}"#,
                r#"{"ev":"dl_frame","frame":1797,"ms":127296611,"clock":127296531,"now":73444}"#,
                r#"{"ev":"script_call","name":"_ms_out"}"#,
                r#"{"ev":"text_speed","frame":1798,"ms":127296616,"now":73518,"start":73444}"#,
                r#"{"ev":"dl_frame","frame":1798,"ms":127296619,"clock":127296611,"now":73518}"#,
            ],
        );
        let PcRun { frames, calls, .. } = read_pc(&pc).unwrap_or_default();
        assert_eq!(calls[0].us, 127_296_531_000);
        assert_eq!(
            frames[1].reveal_us,
            Some(127_296_531_000),
            "the frame that latched the start is at the segment's start"
        );
        assert_eq!(frames[2].reveal_us, Some(127_296_605_000));
    }

    /// As the page at 47.63 s (window-fade-11 run 1, frames 1637-1638) has it: `_ms_out` runs after frame 3's Present,
    /// before frame 4's pass on the same tweener, so it is timed at frame 3's pass, 1 ms after its clock where the
    /// run's pass lag is 3 ms. Frame 4's reveal is that pass plus `now - start`, 10 ms.
    #[test]
    fn a_segment_after_a_tween_pass_reveals_from_that_pass() {
        let pc = write(
            "pc-pass-start.jsonl",
            &[
                r#"{"ev":"tween_tick","frame":1,"ms":1003,"base":1000,"now":3}"#,
                r#"{"ev":"dl_frame","frame":1,"ms":1005,"clock":1000,"now":100}"#,
                r#"{"ev":"tween_tick","frame":2,"ms":1013,"base":1000,"now":13}"#,
                r#"{"ev":"dl_frame","frame":2,"ms":1015,"clock":1010,"now":110}"#,
                r#"{"ev":"tween_tick","frame":3,"ms":1021,"base":1000,"now":21}"#,
                r#"{"ev":"dl_frame","frame":3,"ms":1025,"clock":1020,"now":120}"#,
                r#"{"ev":"script_call","name":"_ms_out"}"#,
                r#"{"ev":"text_speed","frame":4,"ms":1032,"now":130,"start":120}"#,
                r#"{"ev":"tween_tick","frame":4,"ms":1033,"base":1000,"now":33}"#,
                r#"{"ev":"dl_frame","frame":4,"ms":1035,"clock":1030,"now":130}"#,
            ],
        );
        let PcRun { frames, calls, .. } = read_pc(&pc).unwrap_or_default();
        assert_eq!(calls[0].us, 1_021_000);
        assert_eq!(frames[3].reveal_us, Some(1_031_000));
    }

    /// `250_a` at its first tag (ef-4 run 1, frame 500): the picture's raw 1600x2400 vertices go through its window's
    /// world matrix (page -400,-1500), the page view and the projection to page x1.6, y x1.6-120 in 1280x720, as
    /// tall-pc-2 placed it by hand. Its colour is stage 0's texture times TFACTOR; a fill's is its black diffuse times
    /// TFACTOR. An `EFFECT_ef` draw is an effect pass.
    #[test]
    fn xyz_draws_project_through_their_transforms() {
        let pc = write(
            "pc-xyz.jsonl",
            &[
                r#"{"ev":"dl_transform","frame":0,"xform":7,"world":[1,0,0,0,0,1,0,0,0,0,1,0,-399.99997,-1499.9999,0,1],"view":[0.99999994,0,0,0,0,0.9999999,0,0,0,0,0.99999994,0,-399.99994,-299.99994,299.99994,1],"proj":[0.0025,0,0,0,0,-0.0044444446,0,0,0,0,0.001001001,0,0,0,-0.001001001,1]}"#,
                r#"{"ev":"dl_draw","frame":0,"order":1,"call":"dpup","ret":"0x510352","class":"Sprite3D","fvf":"0x102","blend":[1,5,6,1],"stages":[{"ops":[4,2,3,4,2,3,0,1,1,1],"tex":"0x1"}],"tfactor":"0x80ffffff","xform":7,"v":[[0,0,0,0,0],[1600,0,0,1,0],[1600,2400,0,1,1],[0,2400,0,0,1]]}"#,
                r#"{"ev":"dl_transform","frame":0,"xform":8,"world":[1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1],"view":[0.99999994,0,0,0,0,0.9999999,0,0,0,0,0.99999994,0,-399.99994,-299.99994,299.99994,1],"proj":[0.0025,0,0,0,0,-0.0044444446,0,0,0,0,0.001001001,0,0,0,-0.001001001,1]}"#,
                r#"{"ev":"dl_draw","frame":0,"order":2,"call":"dpup","ret":"0x5101d2","class":"Sprite3D","fvf":"0x42","blend":[1,5,6,1],"stage0":[4,0,3,4,0,3],"tfactor":"0x80ffffff","xform":8,"v":[[0,0,0,"0xff000000"],[800,0,0,"0xff000000"],[800,600,0,"0xff000000"],[0,600,0,"0xff000000"]]}"#,
                r#"{"ev":"dl_draw","frame":0,"order":3,"call":"dpup","ret":"0x542d1a","class":"EFFECT_ef","fvf":"0x102","blend":[1,5,2,1],"stage0":[4,2,3,4,2,3],"tfactor":"0x40ffffff","xform":8,"v":[[0,0,0,0,0],[800,600,0,1,1]]}"#,
                r#"{"ev":"dl_frame","frame":0,"ms":1000}"#,
            ],
        );
        let PcRun { frames, .. } = read_pc(&pc).unwrap_or_default();
        let quads: Vec<(Kind, Option<[f64; 4]>, Option<u32>)> = frames[0]
            .quads
            .iter()
            .map(|quad| (quad.kind, quad.dest, quad.fill))
            .collect();
        assert_eq!(
            quads,
            [
                (
                    Kind::Picture,
                    Some([-640.0, -2520.0, 1920.0, 1320.0]),
                    Some(0x80ff_ffff)
                ),
                (
                    Kind::Fill,
                    Some([0.0, -120.0, 1280.0, 840.0]),
                    Some(0x8000_0000)
                ),
                (
                    Kind::Effect,
                    Some([0.0, -120.0, 1280.0, 840.0]),
                    Some(0x40ff_ffff)
                ),
            ]
        );
    }

    /// marie's `<ef>` pass samples capture slot 1: it pairs with the PC's `EFFECT_ef` draw; slot 0 stays a transition.
    #[test]
    fn effect_passes_pair_with_capture_slot_one() {
        let pc = write(
            "pc-effect.jsonl",
            &[
                r#"{"ev":"dl_transform","frame":0,"xform":8,"world":[1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1],"view":[1,0,0,0,0,1,0,0,0,0,1,0,-400,-300,300,1],"proj":[0.0025,0,0,0,0,-0.0033333334,0,0,0,0,0.001001001,0,0,0,-0.001001001,1]}"#,
                r#"{"ev":"dl_draw","frame":0,"order":1,"call":"dpup","ret":"0x542d1a","class":"EFFECT_ef","fvf":"0x102","blend":[1,5,2,1],"stage0":[4,2,3,4,2,3],"tfactor":"0x40ffffff","xform":8,"v":[[0,0,0,0,0],[800,600,0,1,1]]}"#,
                r#"{"ev":"dl_frame","frame":0,"ms":1000}"#,
            ],
        );
        let marie = write(
            "marie-effect.jsonl",
            &[
                r#"{"ev":"dl_quad","frame":0,"order":0,"target":"display","dest":[0,0,1280,720],"src":[0,0,1,1],"texture":"capture:1","fill":"0x40ffffff","blend":[1,5,2,1]}"#,
                r#"{"ev":"dl_frame","frame":0,"ms":0,"quads":1}"#,
            ],
        );
        let PcRun {
            frames: pc_frames, ..
        } = read_pc(&pc).unwrap_or_default();
        let marie_frames = read_marie(&marie).unwrap_or_default();
        assert_eq!(marie_frames[0].quads[0].kind, Kind::Effect);
        assert_eq!(
            diff_frame(&pc_frames[0], &marie_frames[0]),
            Vec::<String>::new()
        );
        assert_eq!(marie_kind("capture:0"), Kind::Transition);
    }

    /// A dest edge the PC projects to -0 is marie's 0: no finding.
    #[test]
    fn negative_zero_is_zero() {
        let quad = |top: f64| Quad {
            kind: Kind::Effect,
            dest: Some([0.0, top, 1280.0, 720.0]),
            fill: None,
            edge: None,
            blend: None,
            texture: None,
        };
        assert_eq!(compare(&quad(-0.0), &quad(0.0)), Vec::<String>::new());
        assert_eq!(compare(&quad(-0.5), &quad(0.0)).len(), 1);
    }

    /// ef-15's effect edge: marie's -8.906006 against the PC's -8.90625, snapped to 1/256 px, is the same edge; an edge
    /// more than one step off is a finding.
    #[test]
    fn edges_within_one_subpixel_step_are_equal() {
        let quad = |left: f64| Quad {
            kind: Kind::Effect,
            dest: Some([left, 0.0, 1280.0, 720.0]),
            fill: None,
            edge: None,
            blend: None,
            texture: None,
        };
        let pc = quad(-8.906_25);
        assert_eq!(compare(&pc, &quad(-8.906_006)), Vec::<String>::new());
        assert_eq!(
            compare(&pc, &quad(-8.906_25 + 1.0 / 256.0)),
            Vec::<String>::new()
        );
        assert_eq!(compare(&pc, &quad(-8.906_25 + 2.0 / 256.0)).len(), 1);
    }

    /// A whole-screen fill the PC projects past the screen's edges is marie's fill over the screen.
    #[test]
    fn fills_compare_inside_the_screen() {
        let quad = |dest: [f64; 4]| Quad {
            kind: Kind::Fill,
            dest: Some(dest),
            fill: None,
            edge: None,
            blend: None,
            texture: None,
        };
        let pc = quad([0.0, -120.0, 1280.0, 840.0]);
        assert_eq!(
            compare(&pc, &quad([0.0, -2.667, 1280.0, 722.667])),
            Vec::<String>::new()
        );
        assert_eq!(compare(&pc, &quad([0.0, 10.0, 1280.0, 720.0])).len(), 1);
    }

    /// A masked change whose sweep starts after a window hide: the PC's frames in the sweep keep their time since its
    /// `mask_tick` start, not since the `<cg>`'s call, so each pairs with marie's frame at the same progress however
    /// long the hide took on either side (mask-fix-11: the first story mask's sweep starts at clock 122,457,177).
    #[test]
    fn mask_frames_align_on_the_sweep_start() {
        let pc = write(
            "sweep-pc.jsonl",
            &[
                r#"{"ev":"script_call","name":"_cg"}"#,
                r#"{"ev":"dl_frame","frame":1,"ms":1000}"#,
                r#"{"ev":"mask_tick","frame":2,"ms":1500,"clock":1500,"start":1480,"progress":0}"#,
                r#"{"ev":"dl_frame","frame":2,"ms":1500}"#,
                r#"{"ev":"mask_tick","frame":3,"ms":1517,"clock":1517,"start":1480,"progress":0.017}"#,
                r#"{"ev":"dl_frame","frame":3,"ms":1517}"#,
            ],
        );
        let marie = write(
            "sweep-marie.jsonl",
            &[
                r#"{"v":1,"producer":"marie","start":"label:main"}"#,
                r#"{"seq":0,"t":33,"f":1,"k":"label","name":"scene"}"#,
                r#"{"seq":1,"t":33,"f":1,"k":"call","name":"_cg"}"#,
                r#"{"seq":2,"t":33,"f":1,"k":"sweep","start_us":333333}"#,
            ],
        );
        let PcRun {
            frames,
            calls: pc_calls,
            ..
        } = read_pc(&pc).unwrap_or_default();
        let marie_calls = read_marie_calls(&marie).unwrap_or_default().1;
        let found = anchors(&pc_calls, &marie_calls);
        let at = |us| Frame {
            us,
            reveal_us: None,
            ..Frame::default()
        };
        let placed = aligned(&frames, &[at(0), at(1_000_000)], &found, None).unwrap_or_default();
        assert_eq!(
            placed
                .iter()
                .map(|(index, us, _)| (*index, *us))
                .collect::<Vec<_>>(),
            [(0, 33_333), (1, 353_333), (2, 370_333)]
        );
    }

    /// A window hide the PC builds after loading the next pictures (window-fade-6: 118 ms after the anchor before it,
    /// a picture's tiles under Wine): its frames keep their time since the hide's `tween_build`, and the load's frames
    /// clamp onto marie's hide start, which marie's call before shares: a load stall, so none of them pairs.
    #[test]
    fn window_fades_align_on_the_windows_tween_build() {
        let pc = write(
            "window-pc.jsonl",
            &[
                r#"{"ev":"script_call","name":"_ms_clear"}"#,
                r#"{"ev":"dl_frame","frame":1,"ms":1000}"#,
                r#"{"ev":"dl_frame","frame":2,"ms":1100}"#,
                r#"{"ev":"tween_build","frame":3,"ms":1118,"target":"0x41273e0","start":0,"end":300,"window":"0x41273e0"}"#,
                r#"{"ev":"tween_build","frame":3,"ms":1118,"target":"0x4127e60","start":0,"end":0,"window":"0x41273e0"}"#,
                r#"{"ev":"dl_frame","frame":3,"ms":1133}"#,
                r#"{"ev":"dl_frame","frame":4,"ms":1150}"#,
            ],
        );
        let marie = write(
            "window-marie.jsonl",
            &[
                r#"{"v":1,"producer":"marie","start":"label:main"}"#,
                r#"{"seq":0,"t":33,"f":1,"k":"label","name":"scene"}"#,
                r#"{"seq":1,"t":33,"f":1,"k":"call","name":"_ms_clear"}"#,
                r#"{"seq":2,"t":33,"f":1,"k":"window","start_us":33333,"shown":false}"#,
            ],
        );
        let PcRun {
            frames,
            calls: pc_calls,
            ..
        } = read_pc(&pc).unwrap_or_default();
        let found = anchors(&pc_calls, &read_marie_calls(&marie).unwrap_or_default().1);
        let at = |us| Frame {
            us,
            ..Frame::default()
        };
        let placed = aligned(&frames, &[at(0), at(1_000_000)], &found, None).unwrap_or_default();
        assert_eq!(
            placed
                .iter()
                .map(|(index, us, _)| (*index, *us))
                .collect::<Vec<_>>(),
            [(2, 48_333), (3, 65_333)]
        );
    }

    /// effect2's second tag (ef-12 run 1): the PC frame drawn at the pass the tag's tweens start from came before the
    /// tag, so it keeps its distance from the call before; stalled PC frames still before the tag clamp just before
    /// marie's tag frame, a load stall, so none of them pairs.
    #[test]
    fn frames_align_on_the_calls_before_them_in_the_trace() {
        let frame = |us| Frame {
            us,
            ..Frame::default()
        };
        let pc = [
            frame(1_000_000),
            frame(2_900_000),
            frame(3_000_000),
            frame(3_083_000),
        ];
        let marie = [frame(0), frame(9_000_000)];
        let anchor = |pc_us, pc_frame, marie_us| Anchor {
            pc_us,
            pc_frame,
            marie_us,
            label: "page".to_owned(),
            window: false,
        };
        let anchors = [
            anchor(1_000_000, 0, 5_000_000),
            anchor(3_000_000, 3, 5_800_000),
        ];
        let times: Vec<i64> = aligned(&pc, &marie, &anchors, None)
            .unwrap_or_default()
            .into_iter()
            .map(|(_, us, _)| us)
            .collect();
        assert_eq!(times, [5_000_000, 5_883_000]);
    }

    /// The PC calls `_ms_pause` and `_ms_page` after the segment's reveal and marie in its `_ms_out` frame: the PC's
    /// frames after them keep their distance from `_ms_out` (text-offset, window-fade-8: re-anchoring on them set the
    /// PC's shown page against marie's fade).
    #[test]
    fn ms_pause_and_ms_page_anchor_nothing() {
        let call = |name: &str, us, frame| PcCall {
            name: name.to_owned(),
            us,
            frame,
        };
        let pc = [
            call("_ms_out", 1_000_000, 4),
            call("_ms_pause", 2_140_000, 9),
            call("_ms_out", 3_000_000, 14),
            call("_ms_page", 3_640_000, 19),
        ];
        let marie = [
            ("_ms_out".to_owned(), 10_166_666, "page".to_owned()),
            ("_ms_pause".to_owned(), 10_166_666, "page".to_owned()),
            ("_ms_out".to_owned(), 12_000_000, "page".to_owned()),
            ("_ms_page".to_owned(), 12_000_000, "page".to_owned()),
        ];
        let anchor = |pc_us, pc_frame, marie_us| Anchor {
            pc_us,
            pc_frame,
            marie_us,
            label: "page".to_owned(),
            window: false,
        };
        assert_eq!(
            anchors(&pc, &marie),
            [
                anchor(1_000_000, 4, 10_166_666),
                anchor(3_000_000, 14, 12_000_000)
            ]
        );
    }

    /// A marie trace from a save against a PC run from a label (ef-19's late diff), or from another label, is refused
    /// with both start points named; `--partial` compares it anyway, and runs from one label anchor as before.
    #[test]
    fn runs_from_different_start_points_are_refused() {
        let pc = write(
            "start-pc.jsonl",
            &[
                r#"{"ev":"label_jump","label":"scene"}"#,
                r#"{"ev":"script_call","name":"_cg"}"#,
                r#"{"ev":"dl_frame","frame":0,"ms":1000}"#,
            ],
        );
        let pc_boot = write(
            "start-pc-boot.jsonl",
            &[
                r#"{"ev":"script_call","name":"_cg"}"#,
                r#"{"ev":"dl_frame","frame":0,"ms":1000}"#,
            ],
        );
        let marie = write(
            "start-marie.jsonl",
            &[r#"{"ev":"dl_frame","frame":0,"ms":0,"quads":0}"#],
        );
        let trace = |name: &str, start: &str| {
            write(
                name,
                &[
                    &format!(r#"{{"v":1,"producer":"marie","start":"{start}"}}"#),
                    r#"{"seq":0,"t":0,"f":0,"k":"call","name":"_cg"}"#,
                ],
            )
        };
        let from_save = trace("start-save.jsonl", "save:late.sav");
        let from_label = trace("start-label.jsonl", "label:scene");
        let from_boot = trace("start-boot.jsonl", "label:main");
        let headerless = write(
            "start-headerless.jsonl",
            &[r#"{"seq":0,"t":0,"f":0,"k":"call","name":"_cg"}"#],
        );
        let refused = |pc: &Path, trace: &Path| load(pc, &marie, Some(trace), false).err();

        let error = refused(&pc, &from_save).unwrap_or_default();
        assert!(error.contains("PC label:scene"), "{error}");
        assert!(error.contains("marie save:late.sav"), "{error}");
        assert!(refused(&pc, &from_boot).is_some());
        assert!(refused(&pc_boot, &from_label).is_some());
        assert!(refused(&pc, &headerless).is_some());

        assert_eq!(refused(&pc, &from_label), None);
        assert_eq!(refused(&pc_boot, &from_boot), None);
        let partial = load(&pc, &marie, Some(&from_save), true).unwrap_or_default();
        assert_eq!(partial.anchors.len(), 1);
    }
}
