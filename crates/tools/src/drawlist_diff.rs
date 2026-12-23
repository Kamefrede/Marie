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
//! `svgScript_callFunction` log lines, its `setFocus <n> <layer>` log line as a dialog opens, its `<ef>`, `<layer>` and
//! `<shake>` tags and each mask sweep's start (`mask_tick`'s `start`); marie's `call`, `dialog_call`, those tags and `sweep`
//! starts; matched as a longest common subsequence by name): a PC frame keeps its distance from the latest anchor at or before it, and its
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
//! A frame with no `tween_tick` but a `clock` is at its clock plus the pass lag, where its pass would run
//! ([`reveal_clock`]): its pictures fade on to that time, not to its `Present`.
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
//! Marie draws a DZI picture as one quad per tile, in row-major order, and none for a fully transparent tile; the PC
//! draws one quad per picture. A run of one DZI file's tile quads splits into pictures where the order restarts; a
//! picture whose tiles sit on one grid with no overlap (same colour and blend, whole cells may be missing) is compared
//! as one quad over their union; one that does not stays per tile and is a finding. A tile that carries its place in
//! the picture (`dl_quad.picture`) also names the cells that are empty in the source; a cell marie draws no tile for
//! that is not empty is a finding, since the PC's one quad would cover the hole.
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
//!
//! The PC's clock reads whole ms, so a PC value may be marie's at up to 1 ms either side of the frame's time. A
//! finding whose PC value lies between marie's records one ms before and one ms after (`--times` names both for every
//! time) is listed in its own class, "within the PC clock's 1 ms", with its count on every run; it still fails the run.
//! A tween whose every frame is such a finding, all leading one way, is a steady lead, not the clock: ordinary.
//!
//! The PC reads its camera's clock once a frame, between its previous `Present` and its tween pass, so a camera-drawn
//! quad (marie's scene pictures, movies and transitions) may show the camera up to that window's length behind the
//! frame's time. A frame whose quads moved since the PC's frame before, where one whole ms in that window puts every
//! one of its camera-drawn quads on the PC's, lists their position findings in a third class, "within the PC camera's
//! window", with its count; `--times` names those ms. It still fails the run.

use std::collections::{BTreeMap, BTreeSet};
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
    /// A character's picture change (research/layers-and-characters.md): `dest` the area, `fill`'s alpha the progress
    /// p, `texture` the old and new pictures' files ([`crossfade`]).
    Crossfade,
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
    /// A picture's filter as the PC names it, `inv 100`: the PC's from its picture's name after the `@`, marie's
    /// from its program.
    filter: Option<String>,
    /// The texture's top-left, bottom-left, top-right and bottom-right corners on screen, as marie's `dl_quad.corners`
    /// and the PC's vertices keyed by their UV give them: a turned quad compares by these, its `dest` being their box.
    corners: Option<[[f64; 2]; 4]>,
    /// A marie picture tile's place in its picture.
    cell: Option<Cell>,
    /// The picture's part shown, left, top, right, bottom in its texels: a tile's cell, a joined picture's whole.
    texels: Option<[f64; 4]>,
    /// A masked scene change's draw: its mask and sweep.
    mask: Option<MaskSweep>,
}

/// A masked scene change's draw ([`gfx::Program::MaskWeight`]): the mask's file, `data/...`, where known, and the
/// signed sweep byte. The PC's is its `TFACTOR` byte, added to `1 - mask` in texture stage 1 (`ADD`) while the change
/// is under half way and subtracted (`SUBTRACT`) after; marie's is its program's parameter.
#[derive(Debug, Clone, PartialEq, Eq)]
struct MaskSweep {
    file: Option<String>,
    sweep: i16,
    /// Marie's engine frame whose recorded capture pass names `file`. None on the PC, and on a marie draw whose
    /// change's capture is not in the list ([`forget_stale_masks`]): its mask is unknown.
    captured: Option<u64>,
}

/// marie's `dl_quad.picture`: a tile's shown texels in its picture, left, top, right, bottom, the picture's width and
/// height, its grid's pitch in texels, and the grid's cells, row-major, that are fully transparent in the source.
#[derive(Debug, Clone, PartialEq)]
struct Cell {
    texels: [u32; 4],
    size: [u32; 2],
    pitch: u32,
    empty: Vec<u32>,
}

#[derive(Debug, Clone, Default)]
struct Frame {
    /// Engine time in us.
    us: i64,
    /// The PC's page reveal clock for the frame in engine us: `dl_frame`'s `now`, which the PC's glyph fades read.
    reveal_us: Option<i64>,
    quads: Vec<Quad>,
    /// Marie's DZI files whose tile quads do not tile one rect seamlessly, left per tile.
    unmerged: Vec<String>,
    /// Marie's DZI files with the grid cells, row-major, that it draws no tile for though they are not empty in the
    /// source ([`missing_cells`]).
    missing: Vec<(String, Vec<u32>)>,
    /// A PC frame presented while a script call waits for the resource cache ([`RESOURCE_WAIT`]) or a tag decodes its
    /// picture ([`TagLoad`]): load, never paired.
    loading: bool,
    /// How far the PC's pictures run ahead of the frame's anchored time after a resource cache wait, in us
    /// ([`PcCalls::picture_shift`]).
    picture_shift: Option<i64>,
    /// How long before the frame's time the PC's previous `Present` ran, in us: the PC reads its camera's clock
    /// somewhere in that window, not at the tween pass ([`camera_time`]).
    camera_window: Option<i64>,
    /// The PC's clock in engine us when the frame ticked its scene change's mask (`mask_tick`'s `clock`): a transition's
    /// opacity reads that clock, not the frame's tween pass (layer-camera-13: floor(255 x (1 - (clock - start) / time))
    /// on it in 119 of 119 frames).
    effect_us: Option<i64>,
}

fn hex(value: &Value) -> Option<u32> {
    u32::from_str_radix(value.as_str()?.trim_start_matches("0x"), 16).ok()
}

/// How far `0x513c20` moves a glyph's fill from its rect, right and down: one rect unit, one 1280x720 pixel
/// (research/system-screens.md, "Text edge").
const GLYPH_FILL_SHIFT: f64 = 1.0;

/// How far apart, in each axis, two of one glyph's quads can sit in marie's list: its edge copies sit up to one unit
/// either side of the fill, one 1280x720 pixel (scene `text::edged`). The next glyph starts further along. The
/// list's places are `f32`: 513 to 510.99997 is one such pair.
const GLYPH_EDGE_SPREAD: f64 = 2.001;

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
                || line.contains(RESOURCE_WAIT)
                || (line.contains("\"tag\"")
                    && (line.contains(TAG_SRC)
                        || ANCHOR_TAGS
                            .iter()
                            .any(|tag| line.contains(&format!("<{tag} ")))))
                || line.contains("\"mask_tick\"")
                || line.contains("\"cg_apply\"")
                || line.contains("\"label_jump\"")
        })
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect())
}

/// The PC's log line as a dialog's `svgScript` function starts, followed by the function's name.
const DIALOG_CALL: &str = "svgScript_callFunction ";
/// The PC's log line as a dialog opens and takes the focus (`setFocus NULL` is its close), followed by the focus.
const DIALOG_OPEN: &str = "setFocus ";
/// The tags that anchor ([`tag_call`]): `<ef>`, and the tags that start a picture's tweens at their own time. The PC can
/// hold the script on a `<layer>` tag while it decodes the picture under Wine (layer-camera-9: 151 ms in a scene), load
/// time, not behaviour, and ends a `<wait>` on its next frame (layer-camera-11: a `<shake>` 4-5 ms after marie's), its
/// frame grain: a tween keeps its time since its own tag on each side.
const ANCHOR_TAGS: [&str; 3] = ["ef", "layer", "shake"];
/// The PC's log line as a script call waits for its resource cache: `_ms_message` waits for the page's text textures,
/// made on a loader thread while frames go on. Load time under Wine is not behaviour: marie makes them at once, so its
/// `_ms_message` and `_ms_out` are at one time (window-fade-14: the PC's 10 frames of `ResourceCache_wait 21` at
/// 127234767-127234914 ms set its empty screen against marie's window fading in at 10,528-10,675 ms).
const RESOURCE_WAIT: &str = "ResourceCache_wait ";
/// The script call that starts a page's reveal segment.
const MS_OUT: &str = "_ms_out";
/// The attribute naming the picture a PC tag loads.
const TAG_SRC: &str = " src='";
/// The tag whose picture load [`TagLoad`] skips.
const LAYER_TAG: &str = "<layer ";
/// Marie's `dialog_call` name for [`DIALOG_OPEN`].
const SET_FOCUS: &str = "setFocus";

/// The PC's once-per-Present clear of the back buffer. Its other clear site, `0x50fa94`, clears a capture target or
/// the startup screen; marie's capture passes are left out of the diff too.
const FRAME_CLEAR: &str = "0x517106";

/// The return address inside `EFFECT_overlap`'s create (`0x546810`) of its `0x50fa94` clear: a transition's capture
/// starts, and the draws up to the next [`FRAME_CLEAR`] paint the old screen into it, not onto the display.
const CAPTURE_CLEAR_CALLER: &str = "0x546acf";

/// `list` (one frame's draws in order) without the draws of a transition's capture pass ([`CAPTURE_CLEAR_CALLER`]),
/// as marie leaves out the quads it draws into a capture target.
fn display_draws(list: Vec<(Value, Option<u32>)>) -> Vec<(Value, Option<u32>)> {
    let mut capturing = false;
    list.into_iter()
        .filter(|(draw, _)| {
            let ret = draw["ret"].as_str();
            if draw["call"] == "clear" && ret == Some(FRAME_CLEAR) {
                capturing = false;
            } else if draw["call"] == "clear" && draw["stack"][0] == CAPTURE_CLEAR_CALLER {
                capturing = true;
            }
            !capturing
        })
        .collect()
}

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
    match draw["class"].as_str() {
        Some("EFFECT_ef") => return Some(Kind::Effect),
        Some("EFFECT_overlap") => return Some(Kind::Transition),
        _ => {}
    }
    Some(match draw["ret"].as_str()? {
        "0x510352" => Kind::Picture,
        // The second: an untextured quad in `tfactor`, the backlog's marks (backlog-14).
        "0x5101d2" | "0x5172d7" => Kind::Fill,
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

/// D3D9's `D3DFVF_TEXCOUNT_MASK`: a draw whose vertices carry texture coordinates logs the first pair last.
const FVF_TEXCOUNT_MASK: u32 = 0xf00;

/// An `UP` draw's logged vertices, projected through `transform` when they are untransformed `XYZ`.
struct Vertices {
    /// Their bounding box.
    dest: [f64; 4],
    /// The first vertex's diffuse colour.
    diffuse: Option<u32>,
    /// The texture's corners as [`Quad::corners`] orders them, each the vertex whose UV lies on that side of the UVs'
    /// middle in both axes; `None` without UVs or without a vertex for each corner.
    corners: Option<[[f64; 2]; 4]>,
}

fn vertices(draw: &Value, transform: Option<&Transform>) -> Option<Vertices> {
    let list = draw["v"].as_array().filter(|list| !list.is_empty())?;
    let fvf = hex(&draw["fvf"]);
    let xyz = fvf.is_some_and(|fvf| fvf & FVF_POSITION_MASK == FVF_XYZ);
    let textured = fvf.is_some_and(|fvf| fvf & FVF_TEXCOUNT_MASK != 0);
    let transform = transform.filter(|_| xyz);
    let mut dest = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    let mut placed = Vec::with_capacity(list.len());
    for vertex in list {
        let numbers: Vec<f64> = vertex
            .as_array()?
            .iter()
            .filter_map(Value::as_f64)
            .collect();
        let (&x, &y) = (numbers.first()?, numbers.get(1)?);
        let z = numbers.get(2).copied().unwrap_or(0.0);
        let (x, y) = transform.map_or((x, y), |transform| project(transform, x, y, z));
        dest = [
            dest[0].min(x),
            dest[1].min(y),
            dest[2].max(x),
            dest[3].max(y),
        ];
        let uv = numbers
            .len()
            .checked_sub(2)
            .filter(|&at| textured && at >= 3)
            .map(|at| [numbers[at], numbers[at + 1]]);
        placed.push(([x, y], uv));
    }
    let diffuse = list[0].as_array().and_then(|v| v.iter().find_map(hex));
    Some(Vertices {
        dest,
        diffuse,
        corners: uv_corners(&placed),
    })
}

/// The corners of a quad's vertices keyed by their UV: top-left, bottom-left, top-right, bottom-right of the texture.
fn uv_corners(placed: &[([f64; 2], Option<[f64; 2]>)]) -> Option<[[f64; 2]; 4]> {
    let uvs: Vec<[f64; 2]> = placed.iter().map(|(_, uv)| *uv).collect::<Option<_>>()?;
    let middle = [0, 1].map(|axis| {
        let (low, high) = uvs.iter().fold((f64::MAX, f64::MIN), |(low, high), uv| {
            (low.min(uv[axis]), high.max(uv[axis]))
        });
        f64::midpoint(low, high)
    });
    let corner = |right: bool, bottom: bool| {
        placed.iter().zip(&uvs).find_map(|((at, _), uv)| {
            (((uv[0] > middle[0]) == right) && ((uv[1] > middle[1]) == bottom)).then_some(*at)
        })
    };
    Some([
        corner(false, false)?,
        corner(false, true)?,
        corner(true, false)?,
        corner(true, true)?,
    ])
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
const D3DTOP_ADD: i64 = 7;
const D3DTOP_SUBTRACT: i64 = 10;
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

/// A PC tag of [`ANCHOR_TAGS`] as its call name ([`tag_call`]). The recorder logs each tag twice (its `native` and its
/// `log` source); only the `log` one is taken.
fn pc_tag(event: &Value) -> Option<String> {
    let text = event["text"]
        .as_str()?
        .strip_prefix('<')?
        .strip_suffix('>')?;
    let (name, attrs) = text.split_once(' ')?;
    let attrs = attrs
        .split("' ")
        .map(|pair| {
            let (key, value) = pair.split_once("='")?;
            Some((key, value.trim_end_matches('\'')))
        })
        .collect::<Option<Vec<_>>>()?;
    tag_call(name, attrs)
}

/// A tag of [`ANCHOR_TAGS`] as the call name both sides give it: `<ef effectN>` by its effect, the others by all their
/// attributes, sorted. The PC's `<layer>` tags a `<char>` or `<cg>` makes carry attributes no script `<layer>` writes,
/// so they pair with nothing.
fn tag_call<'a>(name: &str, mut attrs: Vec<(&'a str, &'a str)>) -> Option<String> {
    if !ANCHOR_TAGS.contains(&name) {
        return None;
    }
    if name == "ef" {
        let (_, src) = attrs.iter().find(|(key, _)| *key == "src")?;
        return Some(format!("<ef {src}>"));
    }
    attrs.sort_unstable();
    let attrs: Vec<String> = attrs
        .iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect();
    Some(format!("<{name} {}>", attrs.join(" ")))
}

/// The picture a PC `<layer>` tag native is loading, by its `src`. The PC presents frames inside the native while it
/// decodes the picture, before the picture's `dl_picture`; load time under Wine, not behaviour: marie decodes at once
/// (window-fade-15: frames 1630-1633 inside `<layer ... src='cut01'>` laid the old scene over marie's cut01 at
/// 47,664-47,728 ms). The load ends at that picture, a tween build, a mask tick or the next script call. `<cg>` natives
/// stay compared: they run fades and sweeps before their picture (window-fade-16: 31 and 85 frames of a 300 ms fade
/// inside `<cg src='black'>`). Only a `<cg>`'s frames from its `cg_apply` to its window hide's tween build or its
/// first mask tick are load: the PC presents them while the new picture's tiles decode, and with the picture resident
/// it ticks the change in the apply's own frame (layer-camera-17: 14 of 34 `<cg>`s over 4 traces start in the frame,
/// or the one after, that makes the picture resident, 11 in the apply's frame, 9 after a hide).
#[derive(Default)]
struct TagLoad {
    layer: Option<String>,
    cg: bool,
}

impl TagLoad {
    fn event(&mut self, event: &Value) {
        match event["ev"].as_str() {
            Some("tag") if event["source"] == "native" => self.tag(event),
            Some("dl_picture") => self.picture(event),
            Some("cg_apply") => self.cg = event["point"] == "enter",
            Some("mask_tick") => *self = Self::default(),
            Some("tween_build") => {
                self.layer = None;
                self.cg &= event["window"]
                    .as_str()
                    .is_none_or(|window| event["target"] != window);
            }
            Some("script_call") => self.layer = None,
            _ => {}
        }
    }

    fn tag(&mut self, event: &Value) {
        self.layer = event["text"]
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
        if self.layer.as_deref() == file {
            self.layer = None;
        }
    }

    const fn loading(&self) -> bool {
        self.layer.is_some() || self.cg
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
    /// Each [`MS_OUT`] call's ordinal, in order.
    ms_outs: Vec<usize>,
    /// The call a resource cache wait started in, by ordinal.
    wait_from: Option<usize>,
    /// Each resource cache wait since the pictures' clock last restarted: the call it started in and the call it held,
    /// by ordinal ([`PcCalls::picture_shift`]).
    picture_waits: Vec<(usize, usize)>,
    /// The last pass's base and update time.
    last_pass: Option<(i64, i64)>,
    /// The latest sweep start: every tick of one sweep logs the same start.
    last_sweep: Option<i64>,
    /// The mask clock of the frame being built ([`Frame::effect_us`]).
    effect_us: Option<i64>,
    /// Frames presented so far.
    frames: usize,
    /// The time of the last presented frame's tween pass, from its `clock`: a script call after its `Present` reads
    /// that clock.
    last_pass_clock: Option<i64>,
    /// The last presented frame's `Present` time.
    last_present: Option<i64>,
    /// Inside a resource cache wait ([`RESOURCE_WAIT`]), which the next call ends.
    loading: bool,
}

impl PcCalls {
    fn call(&mut self, name: String) {
        if let (true, Some(from)) = (self.loading, self.wait_from) {
            self.picture_waits.push((from, self.registered));
        }
        self.loading = false;
        if name == MS_OUT {
            self.ms_outs.push(self.registered);
        }
        self.pending.push((name, self.frames, self.registered));
        self.registered += 1;
    }

    /// The time of the run's `ms_out`th [`MS_OUT`] call, once timed.
    fn ms_out_us(&self, ms_out: usize) -> Option<i64> {
        let ordinal = self.ms_outs.get(ms_out)?;
        self.times.get(ordinal).copied()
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

    /// A `mask_tick`, its sweep's start at `start` and the frame's mask clock at `clock`. The sweep anchors the frame the
    /// tick is in, but its start can precede calls of that frame that were timed before the tick: it goes before them.
    fn mask_tick(&mut self, event: &Value) {
        let start_us = event["start"].as_i64().unwrap_or(0) * 1000;
        self.effect_us = event["clock"].as_i64().map(|clock| clock * 1000);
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
    /// segment there), timed as that frame's pass. Returns the frame, timed at `frame_us`, with what the calls know of
    /// it and no quads.
    fn present(&mut self, us: i64, pass_clock: Option<i64>, frame_us: i64) -> Frame {
        let built = std::mem::take(&mut self.built);
        self.keep(built);
        let timed = self.timed(self.last_pass_clock.unwrap_or(us));
        self.keep(timed);
        self.last_pass_clock = pass_clock;
        self.frames += 1;
        let window = self
            .last_present
            .map(|last| frame_us - last)
            .filter(|window| *window > 0);
        self.last_present = Some(us);
        Frame {
            us: frame_us,
            loading: self.loading,
            picture_shift: self.picture_shift(),
            camera_window: window,
            effect_us: self.effect_us.take(),
            ..Frame::default()
        }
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
    let mut pictures: BTreeMap<String, String> = BTreeMap::new();
    let mut transforms: BTreeMap<i64, Transform> = BTreeMap::new();
    let mut draws: BTreeMap<i64, Vec<(Value, Option<u32>)>> = BTreeMap::new();
    let mut movies: BTreeMap<i64, Vec<String>> = BTreeMap::new();
    let mut frames = Vec::new();
    let (pass_lag, clocks, segments) = reveal_clock(&events);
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
                if let Some(name) = pc_tag(&event) {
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
            Some("dl_picture") => pictures.extend(picture_name(&event)),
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
            Some("mask_tick") => calls.mask_tick(&event),
            Some("tween_build") => calls.tween_build(&event),
            Some("tween_tick") => {
                let (base, update) = tween_update(&event);
                updates.extend(update.map(|update| (frame, update)));
                calls.tween_tick(event["ms"].as_i64().unwrap_or(0) * 1000, base, update);
            }
            Some("dl_frame") => {
                let present = event["ms"].as_i64().unwrap_or(0) * 1000;
                let pass_clock = micros(&event["clock"]).map(|clock| clock + pass_lag);
                let us = updates.remove(&frame).or(pass_clock).unwrap_or(present);
                let mut shell = calls.present(present, pass_clock, us);
                shell.loading |= tag_load.loading();
                frames.push((frame, shell));
            }
            _ => {}
        }
    }
    let reveal = reveal_times(&clocks, &segments, pass_lag, &calls);
    let mut calls = calls.calls;
    time_layer_tweens(&mut calls, &clocks, pass_lag);
    let frames = frames
        .into_iter()
        .zip(reveal)
        .map(|((frame, shell), reveal_us)| {
            let mut list = draws.remove(&frame).unwrap_or_default();
            list.sort_by_key(|(draw, _)| draw["order"].as_i64());
            let list = display_draws(list);
            let mut movie_names = movies.remove(&frame).unwrap_or_default().into_iter();
            let quads = list.iter().filter_map(|(draw, window_fill)| {
                let quad = pc_quad(
                    draw,
                    *window_fill,
                    draw["xform"].as_i64().and_then(|id| transforms.get(&id)),
                    || movie_names.next(),
                    |order| glyph_quads.get(&(frame, order)),
                )?;
                Some((draw, pc_named(quad, draw, &pictures)))
            });
            Frame {
                reveal_us,
                quads: pc_crossfades(quads, &pictures),
                ..shell
            }
        })
        .collect();
    (frames, calls)
}

/// Times each `<layer>` tag with a `time`, a tween on the PC's reveal clock `now`, at the `now` of the last frame
/// presented before it: the tween starts there (layer-camera-12: 8 of 8 `<layerwait>`s after one wait from that `now`).
/// Behind a picture load that frame latches `now` 16-18 ms after its `clock` (`re_9_9_f` frame 6733: 17 ms), so the
/// `clock` other calls after a `Present` read would start the tween that much early.
fn time_layer_tweens(calls: &mut [PcCall], clocks: &[Option<(i64, i64)>], pass_lag: i64) {
    let tweens = calls
        .iter_mut()
        .filter(|call| call.name.starts_with(LAYER_TAG) && call.name.contains(" time="));
    for call in tweens {
        let started = call.frame.checked_sub(1).and_then(|last| {
            let (_, now) = clocks.get(last).copied().flatten()?;
            Some(now_us(clocks, last, now, pass_lag))
        });
        call.us = started.unwrap_or(call.us);
    }
}

/// `quad` with what its pictures' names give it: its filter, when it draws a picture whose name carries one after its
/// `@`, and its mask, when it draws a masked change.
fn pc_named(mut quad: Quad, draw: &Value, pictures: &BTreeMap<String, String>) -> Quad {
    quad.mask = pc_mask(draw, pictures);
    if quad.kind == Kind::Picture {
        let name = draw["tex"].as_str().and_then(|tex| pictures.get(tex));
        quad.filter = name
            .and_then(|name| name.rsplit_once('@'))
            .map(|(_, filter)| filter.to_owned());
    }
    quad
}

/// A masked `EFFECT_overlap` draw's mask and sweep ([`MaskSweep`]): texture stage 0 takes `1 - mask` from the mask,
/// stage 1 adds or subtracts `TFACTOR`.
fn pc_mask(draw: &Value, pictures: &BTreeMap<String, String>) -> Option<MaskSweep> {
    if draw["class"] != "EFFECT_overlap" {
        return None;
    }
    let stages = draw["stages"].as_array()?;
    let ops = |stage: usize| -> Option<[i64; 3]> {
        let ops = &stages.get(stage)?["ops"];
        Some(std::array::from_fn(|at| ops[at].as_i64().unwrap_or(-1)))
    };
    let sign = match ops(1)? {
        [D3DTOP_ADD, D3DTA_CURRENT, D3DTA_TFACTOR] => 1,
        [D3DTOP_SUBTRACT, D3DTA_CURRENT, D3DTA_TFACTOR] => -1,
        _ => return None,
    };
    let byte = i16::try_from(hex(&draw["tfactor"])? & 0xff).ok()?;
    let file = stages[0]["tex"]
        .as_str()
        .and_then(|tex| pictures.get(tex))
        .map(|name| name.replace('\\', "/"));
    Some(MaskSweep {
        file,
        sweep: sign * byte,
        captured: None,
    })
}

/// Marie's filter as the PC names it, from a quad's `program`: `["filtered", "inv", weight, premultiply]` or
/// `["filtered", "col", weight, [h, l, s], premultiply]`.
fn marie_filter(program: &Value) -> Option<String> {
    let byte = |value: &Value| value.as_u64().and_then(|value| u8::try_from(value).ok());
    let weight = byte(&program[2])?;
    let filter = match program[1].as_str()? {
        "inv" => gfx::Filter::Inv { weight },
        "col" => gfx::Filter::Col {
            weight,
            hls: [0, 1, 2].map(|at| byte(&program[3][at]).unwrap_or(0)),
        },
        _ => return None,
    };
    (program[0] == "filtered").then(|| scene::filter::describe(filter))
}

/// A `dl_picture` line's texture and the picture file it holds.
fn picture_name(event: &Value) -> Option<(String, String)> {
    Some((
        event["tex"].as_str()?.to_owned(),
        event["name"].as_str()?.to_owned(),
    ))
}

/// A draw's part in an `OL3D` window's crossfade (exe `0x51e250`, research/layers-and-characters.md), by its class or
/// the callback's return address in its stack: the old pictures drawn onto the screen at their own alpha, the new
/// pictures drawn into slot `OL3D_0$`, and that slot's quad over the area at p.
#[derive(Clone, Copy)]
enum Ol3d {
    Old,
    New,
    Progress,
}

const OL3D_OLD: &str = "0x51eada";
const OL3D_NEW: &str = "0x51eb81";

fn ol3d_role(draw: &Value) -> Option<Ol3d> {
    if draw["class"] == "OL3D" && draw["call"] == "dpup" {
        return Some(Ol3d::Progress);
    }
    let stack = draw["stack"].as_array()?;
    let calls = |address: &str| stack.iter().any(|at| at == address);
    if calls(OL3D_OLD) {
        Some(Ol3d::Old)
    } else if calls(OL3D_NEW) {
        Some(Ol3d::New)
    } else {
        None
    }
}

/// A PC frame's quads with each `OL3D` window's old pictures, new pictures and slot quad folded into its [`crossfade`]
/// at the slot quad's place. A picture is weighted by its own alpha and the slot quad's p: the old shows at
/// (1 - p) x its alpha, the new at p x its alpha.
/// `pictures` names each texture, from the trace's `dl_picture` lines.
fn pc_crossfades<'a>(
    drawn: impl Iterator<Item = (&'a Value, Quad)>,
    pictures: &BTreeMap<String, String>,
) -> Vec<Quad> {
    let mut out = Vec::new();
    let (mut old, mut new) = (None, None);
    for (draw, quad) in drawn {
        let file = draw["tex"]
            .as_str()
            .and_then(|tex| pictures.get(tex))
            .map(|name| name.replace('\\', "/"));
        match ol3d_role(draw) {
            None => out.push(quad),
            Some(Ol3d::Old) => old = Some((quad, file)),
            Some(Ol3d::New) => new = Some((quad, file)),
            Some(Ol3d::Progress) => {
                let progress = quad.fill.map_or(0, |fill| fill >> 24);
                let faded = |(picture, file): (Quad, Option<String>), weight: u32| {
                    let alpha = picture.fill.map_or(0xff, |fill| fill >> 24);
                    Faded {
                        picture,
                        file,
                        weight: alpha * weight / 0xff,
                    }
                };
                let old = old.take().map(|side| faded(side, 0xff - progress));
                let new = new.take().map(|side| faded(side, progress));
                out.extend(crossfade(old, new, progress, quad.dest));
            }
        }
    }
    out.extend(old.into_iter().chain(new).map(|(quad, _)| quad));
    out
}

/// A `tween_tick`'s tweener base and its update time, base + now, in us.
fn tween_update(event: &Value) -> (Option<i64>, Option<i64>) {
    let base = event["base"].as_i64().map(|base| base * 1000);
    let update = base
        .zip(micros(&event["now"]))
        .map(|(base, now)| base + now);
    (base, update)
}

/// Each PC frame's latched `clock` and `now`.
type Clocks = Vec<Option<(i64, i64)>>;
/// Each PC frame's segment: the `now` it started at and where marie starts it.
type Segments = Vec<Option<(i64, SegmentStart)>>;

/// How long after a frame latches its `clock` its tween pass runs, the median over the frames with both (run 1: 3 ms),
/// and each frame's clocks and segment, which [`reveal_times`] turns into its reveal time.
fn reveal_clock(events: &[Value]) -> (i64, Clocks, Segments) {
    let mut updates: BTreeMap<i64, i64> = BTreeMap::new();
    let mut lags = Vec::new();
    let mut clocks = Vec::new();
    let mut segments = Vec::new();
    // Each frame's `clock`, `now` and tween pass update, the window show fade being built, its end, the segment
    // being revealed.
    let mut passes: Vec<Pass> = Vec::new();
    let mut fade_length = None;
    let mut fade_end = None;
    let mut show_built = None;
    let mut segment: Option<(i64, Option<SegmentStart>)> = None;
    let mut ms_outs: usize = 0;
    for event in events {
        let frame = event["frame"].as_i64().unwrap_or(-1);
        match event["ev"].as_str() {
            Some("script_call") if event["name"] == MS_OUT => ms_outs += 1,
            Some("tween_build")
                if event["window"].is_string() && event["window"] == event["target"] =>
            {
                fade_length = micros(&event["end"]);
                show_built = Some(passes.len());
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
                    let found =
                        segment_start(&passes, start, fade_end.take(), ms_outs.checked_sub(1));
                    let built = show_built.take();
                    if let Some((latched, start_at)) = found {
                        let first = match (start_at, built) {
                            (SegmentStart::FadeEnd(_), Some(built)) => built.min(latched),
                            _ => latched,
                        };
                        segments[first..].fill(Some((start, start_at)));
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
    (pass_lag, clocks, segments)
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
    /// At the `_ms_out` call (`ms_out` counts the run's `_ms_out` calls before it), after the Present of the frame whose
    /// `now` starts the segment, at the time [`PcCalls`] gives that call, as marie's call is the anchor her page
    /// starts on. A call a fresh tween build times at the build's ms is that late: the name plate's fade
    /// (page-reveal, choice-4 run 1 frame 3995: `_ms_out` at the plate's build 3329577, 36 ms after frame 3994's
    /// clock that latched the segment's start). With no time for the call, at the frame's tween pass, or with no pass
    /// at its `clock` plus the pass lag.
    Call {
        ms_out: Option<usize>,
        pass: Option<i64>,
        clock: i64,
    },
}

/// Where the segment the PC started at `now` = `start` starts in marie: the frame that latched `start`, the last one,
/// and the window show fade's `end` if that frame's tween pass is the first to reach it. Also that frame's index: it
/// draws the segment at `now - start` = 0 though its `text_speed` comes a frame later (window-fade-18: frames 1241,
/// 1576 and 2058 of window-fade-11 run 1 draw none of the segment's glyphs).
fn segment_start(
    passes: &[Pass],
    start: i64,
    fade_end: Option<i64>,
    ms_out: Option<usize>,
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
            ms_out,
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
/// alone would show the PC's latch as a lead. A segment that starts at the window show fade's end takes the frames
/// from the show's `tween_build` on too: their `now` lies before the segment's start, so they reveal before marie's
/// page starts, as the PC draws none of its glyphs (window-fade-20: frame 2057, 7 ms before the start, was timed on
/// the median origin 1 ms into marie's page). A frame with no segment, or one whose start frame is not in the trace,
/// is timed on its `now` ([`now_us`]); `pass_lag` is the median time from a frame's `clock` to its tween pass (run 1:
/// 3 ms).
fn reveal_times(
    clocks: &[Option<(i64, i64)>],
    segments: &[Option<(i64, SegmentStart)>],
    pass_lag: i64,
    calls: &PcCalls,
) -> Vec<Option<i64>> {
    clocks
        .iter()
        .zip(segments)
        .enumerate()
        .map(|(index, (clock, segment))| {
            let (_, now) = (*clock)?;
            match segment {
                Some((start, SegmentStart::FadeEnd(end))) => return Some(end + now - start),
                Some((
                    start,
                    SegmentStart::Call {
                        ms_out,
                        pass,
                        clock,
                    },
                )) => {
                    let call = ms_out.and_then(|ms_out| calls.ms_out_us(ms_out));
                    return Some(call.or(*pass).unwrap_or(clock + pass_lag) + now - start);
                }
                None => {}
            }
            Some(now_us(clocks, index, now, pass_lag))
        })
        .collect()
}

/// The engine time in us of the `now` frame `index` latched: on the median `clock - now` of the frames around it (the
/// reveal clock's origin moves when it pauses: window-fade-11 run 1, +100 ms at frame 590), plus `pass_lag`, as script
/// calls are timed on the tween pass ([`PcCalls`]).
fn now_us(clocks: &[Option<(i64, i64)>], index: usize, now: i64, pass_lag: i64) -> i64 {
    const AROUND: usize = 8;
    let mut origins: Vec<i64> = clocks
        [index.saturating_sub(AROUND)..clocks.len().min(index + AROUND + 1)]
        .iter()
        .flatten()
        .map(|(clock, now)| clock - now)
        .collect();
    origins.sort_unstable();
    origins[origins.len() / 2] + now + pass_lag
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
            filter: None,
            corners: None,
            cell: None,
            texels: None,
            mask: None,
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
        let placed = floats::<4>(&quad["dest"]).map(|dest| glyph_dest(draw, dest, transform));
        return Some(Quad {
            kind,
            dest: placed.map(|(dest, _)| dest),
            fill: hex(&quad["fill"]),
            edge: hex(&quad["edge"]),
            blend,
            texture,
            filter: None,
            corners: placed.and_then(|(_, corners)| corners),
            cell: None,
            texels: None,
            mask: None,
        });
    }
    let vertices = vertices(draw, transform);
    // A fill with no area draws nothing: the backlog's empty voice ranges (backlog-10 f3112, orders 9 and 10).
    if kind == Kind::Fill
        && vertices.as_ref().is_some_and(|vertices| {
            vertices.dest[0] >= vertices.dest[2] || vertices.dest[1] >= vertices.dest[3]
        })
    {
        return None;
    }
    let diffuse = vertices.as_ref().and_then(|vertices| vertices.diffuse);
    Some(Quad {
        kind,
        dest: vertices.as_ref().map(|vertices| vertices.dest),
        fill: stage0_factor(draw, diffuse).or(diffuse).or(window_fill),
        edge: None,
        blend,
        texture,
        filter: None,
        corners: vertices.and_then(|vertices| vertices.corners),
        cell: None,
        texels: None,
        mask: None,
    })
}

/// A glyph's rect on screen and, when it is not upright, its corners. `0x513c20` logs it in its window's units: a
/// window that is moved or scaled (the backlog's entries: world 0.8 and a translation, in 1024x576 logical units)
/// places it through the draw's transform, as its untransformed `XYZ` vertices are. An italic glyph's world matrix
/// is sheared (`0x513c87`), so its corners are projected one by one and its rect is their box.
fn glyph_dest(
    draw: &Value,
    dest: [f64; 4],
    transform: Option<&Transform>,
) -> ([f64; 4], Option<[[f64; 2]; 4]>) {
    let xyz = hex(&draw["fvf"]).is_some_and(|fvf| fvf & FVF_POSITION_MASK == FVF_XYZ);
    let Some(transform) = transform.filter(|_| xyz) else {
        return (dest, None);
    };
    let corner = |x: f64, y: f64| <[f64; 2]>::from(project(transform, x, y, 0.0));
    let corners = [
        corner(dest[0], dest[1]),
        corner(dest[0], dest[3]),
        corner(dest[2], dest[1]),
        corner(dest[2], dest[3]),
    ];
    if turned(&corners) {
        return (bounds(corners), Some(corners));
    }
    let [top_left, _, _, bottom_right] = corners;
    (
        [top_left[0], top_left[1], bottom_right[0], bottom_right[1]],
        None,
    )
}

/// One side of a character's crossfade: the picture and the weight, a byte, it reaches the screen with.
struct Faded {
    picture: Quad,
    /// The picture's file, `data/...`.
    file: Option<String>,
    weight: u32,
}

/// A character's crossfade as one quad, the same on both sides: the screen shows (1 - p) x (under + old) +
/// p x (under + new) over `area` (research/layers-and-characters.md). With both pictures showing it is a
/// [`Kind::Crossfade`]; with one, or one at weight 0, that picture at its weight, which is what the screen shows.
fn crossfade(
    old: Option<Faded>,
    new: Option<Faded>,
    progress: u32,
    area: Option<[f64; 4]>,
) -> Option<Quad> {
    let showing = |side: Option<Faded>| side.filter(|side| side.weight > 0);
    let at_weight = |side: Faded| Quad {
        fill: Some(side.weight << 24 | side.picture.fill.unwrap_or(0xffff_ffff) & 0x00ff_ffff),
        ..side.picture
    };
    match (showing(old), showing(new)) {
        (Some(old), Some(new)) => {
            let file = |side: &Faded| side.file.clone().unwrap_or_else(|| "?".to_owned());
            Some(Quad {
                kind: Kind::Crossfade,
                dest: area,
                fill: Some(progress << 24 | 0x00ff_ffff),
                edge: None,
                blend: None,
                texture: Some(format!("old {} new {}", file(&old), file(&new))),
                filter: None,
                corners: None,
                cell: None,
                texels: None,
                mask: None,
            })
        }
        (Some(side), None) | (None, Some(side)) => Some(at_weight(side)),
        (None, None) => None,
    }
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
    Ok(marie_frames(read_lines(path)?))
}

fn marie_frames(events: impl IntoIterator<Item = Value>) -> Vec<Frame> {
    let mut frames = Vec::new();
    let mut quads: Vec<Value> = Vec::new();
    let mut clears: Vec<Quad> = Vec::new();
    // A capture keeps the mask its pass drew, while marie records only some frames: each slot's last pass names it.
    let mut capture_masks: BTreeMap<String, (u64, Option<String>)> = BTreeMap::new();
    for event in events {
        match event["ev"].as_str() {
            Some("dl_quad") => quads.push(event),
            Some("dl_clear") if event["target"].as_str() == Some("display") => clears.push(Quad {
                kind: Kind::Clear,
                dest: clear_rect(&event["rect"]),
                fill: hex(&event["color"]),
                edge: None,
                blend: None,
                texture: None,
                filter: None,
                corners: None,
                cell: None,
                texels: None,
                mask: None,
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
                let mut slots: BTreeMap<String, Vec<Quad>> = BTreeMap::new();
                let engine_frame = event["frame"].as_u64().unwrap_or(0);
                note_capture_masks(&drawn, engine_frame, &mut capture_masks);
                for (index, quad) in drawn.iter().enumerate() {
                    let target = quad["target"].as_str().unwrap_or("");
                    if crossfade_slot(target) {
                        slots
                            .entry(target.to_owned())
                            .or_default()
                            .push(marie_quad(quad));
                        continue;
                    }
                    if target != "display" {
                        continue;
                    }
                    let texture = quad["texture"].as_str().unwrap_or("").to_owned();
                    if crossfade_slot(&texture) {
                        let pictures = slots.remove(&texture).unwrap_or_default();
                        frame
                            .quads
                            .extend(marie_crossfade(pictures, floats::<4>(&quad["dest"])));
                        continue;
                    }
                    let kind = marie_kind(&texture);
                    let fill = hex(&quad["fill"]);
                    let dest = floats::<4>(&quad["dest"]);
                    let same_glyph_next = drawn.get(index + 1).is_some_and(|next| {
                        let near =
                            dest.zip(floats::<4>(&next["dest"]))
                                .is_some_and(|(this, next)| {
                                    (this[0] - next[0]).abs() <= GLYPH_EDGE_SPREAD
                                        && (this[1] - next[1]).abs() <= GLYPH_EDGE_SPREAD
                                });
                        next["texture"].as_str() == Some(texture.as_str()) && near
                    });
                    // A glyph's edge copies share one colour; the first quad of another colour is its fill, even
                    // when the next glyph's first copy sits within the spread (a 2 px wide glyph, pages-7).
                    let still_edge = edge.is_none_or(|edge| fill == Some(edge));
                    if kind == Kind::Glyph && same_glyph_next && still_edge {
                        edge = edge.or(fill);
                        continue;
                    }
                    let (mut dest, corners) = as_logged(kind, dest, marie_corners(quad));
                    let mask = marie_mask(quad, &capture_masks);
                    if let Some(turned) = corners.filter(turned) {
                        dest = Some(bounds(turned));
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
                        filter: marie_filter(&quad["program"]),
                        corners,
                        cell: marie_cell(quad),
                        texels: marie_cell(quad).map(|cell| cell.texels.map(f64::from)),
                        mask,
                    });
                }
                merge_tiles(&mut frame);
                frames.push(frame);
            }
            _ => {}
        }
    }
    frames
}

/// A marie quad's rect and corners where the PC logs them: a glyph's fill moved back by [`GLYPH_FILL_SHIFT`].
fn as_logged(
    kind: Kind,
    dest: Option<[f64; 4]>,
    corners: Option<[[f64; 2]; 4]>,
) -> (Option<[f64; 4]>, Option<[[f64; 2]; 4]>) {
    if kind != Kind::Glyph {
        return (dest, corners);
    }
    let back = |at: f64| at - GLYPH_FILL_SHIFT;
    (
        dest.map(|dest| dest.map(back)),
        corners.map(|corners| corners.map(|corner| corner.map(back))),
    )
}

/// Records, for each capture slot a frame paints, the engine frame and the mask its pass draws there, or none.
fn note_capture_masks(
    drawn: &[Value],
    engine_frame: u64,
    capture_masks: &mut BTreeMap<String, (u64, Option<String>)>,
) {
    let painted: BTreeSet<&str> = drawn
        .iter()
        .filter_map(|quad| quad["target"].as_str())
        .filter(|target| target.starts_with("capture:"))
        .collect();
    for target in painted {
        let mask = drawn.iter().find_map(|quad| {
            (quad["target"].as_str() == Some(target))
                .then(|| quad["texture"].as_str()?.strip_prefix("mask:"))
                .flatten()
        });
        capture_masks.insert(target.to_owned(), (engine_frame, mask.map(str::to_owned)));
    }
}

/// Marie's crossfades fill capture slots 2 and up; 0 and 1 hold the screen captures of transitions and effects.
fn crossfade_slot(name: &str) -> bool {
    name.strip_prefix("capture:")
        .and_then(|slot| slot.parse::<u32>().ok())
        .is_some_and(|slot| slot >= 2)
}

/// One frame's display quads in marie's draw-list record, read as `drawlist-diff` reads them (tiles joined into their
/// picture, a glyph's edge copies folded into its fill and the fill moved back to where the PC logs it), for
/// `tools page-fold`: each picture's file, rect, ARGB fill and blend, and each glyph's rect, in draw order.
#[derive(Debug, Default, PartialEq)]
pub struct PageQuads {
    pub pictures: Vec<PagePicture>,
    pub glyphs: Vec<[f64; 4]>,
    /// Each glyph's ARGB fill and edge, in `glyphs`' order; white and `None` where the quad carries none.
    pub glyph_colours: Vec<(u32, Option<u32>)>,
    /// The display clear's ARGB colour.
    pub clear: Option<u32>,
    /// The display quads of every other kind, by kind: a page record holds no clear, crossfade or capture quad.
    pub left_out: BTreeMap<&'static str, usize>,
}

#[derive(Debug, PartialEq)]
pub struct PagePicture {
    /// The texture name up to its DZI level, `dzi:<file>` or `png:<file>`, or a fill's `colour:rrggbb`.
    pub texture: String,
    pub dest: [f64; 4],
    /// ARGB; white where the quad carries no colour.
    pub fill: u32,
    /// Enable, source, destination, operation, as D3D9 render states.
    pub blend: [i64; 4],
    /// The texture part shown in the picture's texels, where marie's list names the picture's grid.
    pub texels: Option<[f64; 4]>,
    /// The texture's top-left, bottom-left, top-right and bottom-right corners on screen.
    pub corners: Option<[[f64; 2]; 4]>,
}

/// The quads of the last frame in `events`, one frame's `dl_clear`, `dl_quad` and `dl_frame` lines.
pub fn page_quads(events: Vec<Value>) -> PageQuads {
    let frame = marie_frames(events).pop().unwrap_or_default();
    let mut page = PageQuads::default();
    for quad in frame.quads {
        if quad.kind == Kind::Clear {
            page.clear = quad.fill;
        }
        let Some(dest) = quad.dest else {
            continue;
        };
        match quad.kind {
            // The PC's record logs an italic glyph's rect before its world matrix shears it (`0x513c87`); marie's
            // corners carry the shear, whose bottom edge stays where the rect's is (moving-4, `ma_8_8_b` 14831).
            Kind::Glyph => {
                page.glyphs
                    .push(quad.corners.filter(turned).map_or(dest, unsheared));
                page.glyph_colours
                    .push((quad.fill.unwrap_or(u32::MAX), quad.edge));
            }
            Kind::Picture => {
                let texture = quad.texture.unwrap_or_default();
                let texture = texture
                    .split_once('#')
                    .map_or(texture.as_str(), |(file, _)| file);
                page.pictures.push(PagePicture {
                    texture: texture.to_owned(),
                    dest,
                    fill: quad.fill.unwrap_or(u32::MAX),
                    blend: quad.blend.unwrap_or_default(),
                    texels: quad.texels,
                    corners: quad.corners,
                });
            }
            // The PC draws a colour as a quad with no texture, which its record names `colour:rrggbb`.
            Kind::Fill => {
                let fill = quad.fill.unwrap_or(u32::MAX);
                page.pictures.push(PagePicture {
                    texture: format!("colour:{:06x}", fill & 0x00ff_ffff),
                    dest,
                    fill,
                    blend: quad.blend.unwrap_or_default(),
                    texels: None,
                    corners: None,
                });
            }
            kind => *page.left_out.entry(kind_name(kind)).or_default() += 1,
        }
    }
    page
}

fn marie_quad(quad: &Value) -> Quad {
    let texture = quad["texture"].as_str().unwrap_or("").to_owned();
    let corners = marie_corners(quad);
    Quad {
        kind: marie_kind(&texture),
        dest: corners
            .filter(turned)
            .map(bounds)
            .or_else(|| floats::<4>(&quad["dest"])),
        fill: hex(&quad["fill"]),
        edge: None,
        blend: blend(&quad["blend"]),
        texture: Some(texture),
        filter: marie_filter(&quad["program"]),
        corners,
        cell: marie_cell(quad),
        texels: marie_cell(quad).map(|cell| cell.texels.map(f64::from)),
        mask: None,
    }
}

/// A marie masked change draw's sweep, from its program `["mask_weight", sweep]` or `["mask", sweep]`, and the mask
/// its capture slot's last recorded pass drew.
fn marie_mask(
    quad: &Value,
    capture_masks: &BTreeMap<String, (u64, Option<String>)>,
) -> Option<MaskSweep> {
    let program = &quad["program"];
    if !matches!(program[0].as_str(), Some("mask_weight" | "mask")) {
        return None;
    }
    let sweep = i16::try_from(program[1].as_i64()?).ok()?;
    let (captured, file) = quad["texture"]
        .as_str()
        .and_then(|slot| capture_masks.get(slot).cloned())
        .map_or((None, None), |(frame, file)| (Some(frame), file));
    Some(MaskSweep {
        file,
        sweep,
        captured,
    })
}

/// Marie records only the requested times, so a change's capture frame is in the list only when a time falls in it.
/// A masked draw whose slot's last recorded capture is older than a change marie's trace started at or before the
/// draw (`changes`, the engine frames of its `sweep` events) names an earlier change's mask: it becomes unknown.
fn forget_stale_masks(frames: &mut [Frame], changes: &[u64]) {
    for frame in frames {
        let us = frame.us;
        for mask in frame.quads.iter_mut().filter_map(|quad| quad.mask.as_mut()) {
            let Some(captured) = mask.captured else {
                continue;
            };
            let later_change = changes.iter().any(|&change| {
                change > captured
                    && i64::try_from(engine::frame_time(change)).is_ok_and(|start| start <= us)
            });
            if later_change {
                mask.file = None;
                mask.captured = None;
            }
        }
    }
}

/// The engine frames of the scene changes in marie's trace: its `sweep` events' `f`.
fn read_marie_changes(path: &Path) -> Result<Vec<u64>, String> {
    let text =
        std::fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(text
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|event| event["k"].as_str() == Some("sweep"))
        .filter_map(|event| event["f"].as_u64())
        .collect())
}

/// Marie's `dl_quad.corners`, in [`Quad::corners`]'s order.
fn marie_corners(quad: &Value) -> Option<[[f64; 2]; 4]> {
    let list = quad["corners"].as_array().filter(|list| list.len() == 4)?;
    let corners: Vec<[f64; 2]> = list.iter().map(floats::<2>).collect::<Option<_>>()?;
    corners.try_into().ok()
}

fn marie_cell(quad: &Value) -> Option<Cell> {
    let picture = &quad["picture"];
    let whole = |value: &Value| value.as_u64().and_then(|value| u32::try_from(value).ok());
    let wholes =
        |value: &Value| -> Option<Vec<u32>> { value.as_array()?.iter().map(whole).collect() };
    Some(Cell {
        texels: wholes(&picture["texels"])?.try_into().ok()?,
        size: wholes(&picture["size"])?.try_into().ok()?,
        pitch: whole(&picture["pitch"]).filter(|pitch| *pitch > 0)?,
        empty: wholes(&picture["empty"])?,
    })
}

/// The cells of `run`'s picture grid that marie draws no tile for, that are not empty in the source and that reach the
/// display, row-major: an opaque part of the picture marie failed to draw. The PC's one quad covers them, so the joined
/// quad alone would hide the hole. `corners` are the whole picture's; marie draws no tile wholly past one display edge.
fn missing_cells(run: &[Quad], corners: [[f64; 2]; 4]) -> Vec<u32> {
    let Some(first) = run.first().and_then(|tile| tile.cell.as_ref()) else {
        return Vec::new();
    };
    let [columns, rows] = first.size.map(|side| side.div_ceil(first.pitch));
    let drawn: BTreeSet<u32> = run
        .iter()
        .filter_map(|tile| tile.cell.as_ref())
        .map(|cell| {
            let [column, row] = [cell.texels[0], cell.texels[1]].map(|at| at / first.pitch);
            row * columns + column
        })
        .collect();
    let [width, height] = first.size.map(f64::from);
    let [top_left, bottom_left, top_right, _] = corners;
    let at = |x: u32, y: u32| -> [f64; 2] {
        let [x, y] = [
            f64::from(x.min(first.size[0])) / width,
            f64::from(y.min(first.size[1])) / height,
        ];
        [0, 1].map(|axis| {
            y.mul_add(
                bottom_left[axis] - top_left[axis],
                x.mul_add(top_right[axis] - top_left[axis], top_left[axis]),
            )
        })
    };
    let [left, top, right, bottom] = trace::drawlist::display();
    let on_display = |cell: u32| {
        let [x, y] = [cell % columns, cell / columns].map(|at| at * first.pitch);
        let [x1, y1] = [x + first.pitch, y + first.pitch];
        let corners = [at(x, y), at(x, y1), at(x1, y), at(x1, y1)];
        let all = |test: &dyn Fn([f64; 2]) -> bool| corners.iter().all(|corner| test(*corner));
        !(all(&|[x, _]| x <= left)
            || all(&|[_, y]| y <= top)
            || all(&|[x, _]| x >= right)
            || all(&|[_, y]| y >= bottom))
    };
    (0..columns * rows)
        .filter(|cell| !drawn.contains(cell) && !first.empty.contains(cell) && on_display(*cell))
        .collect()
}

/// Whether a quad's texture edges leave the screen's axes: its top edge not level or its left edge not upright.
fn turned(corners: &[[f64; 2]; 4]) -> bool {
    let [top_left, bottom_left, top_right, _] = *corners;
    (top_right[1] - top_left[1]).abs() > POSITION_TOLERANCE
        || (bottom_left[0] - top_left[0]).abs() > POSITION_TOLERANCE
}

/// The rect a glyph's corners were sheared from: its bottom edge's ends, its top and its bottom.
fn unsheared(corners: [[f64; 2]; 4]) -> [f64; 4] {
    let [_, bottom_left, _, bottom_right] = corners;
    let [_, top, _, bottom] = bounds(corners);
    [bottom_left[0], top, bottom_right[0], bottom]
}

/// The box around `corners`, left, top, right, bottom.
fn bounds(corners: [[f64; 2]; 4]) -> [f64; 4] {
    corners.iter().fold(
        [f64::MAX, f64::MAX, f64::MIN, f64::MIN],
        |[left, top, right, bottom], [x, y]| {
            [left.min(*x), top.min(*y), right.max(*x), bottom.max(*y)]
        },
    )
}

/// How far a tile's corner may sit from where the picture's first tile puts it and still tile the picture: marie writes
/// corners through f32, and the first tile's map carries that error across the picture.
const TILE_TOLERANCE: f64 = 2.0 / SUBPIXEL;

/// The whole picture's corners when every tile of `run` carries its [`Quad::cell`] and sits where the first tile's
/// texel-to-screen map puts its cell, in any turn or mirror: the PC draws the picture as one quad of its full size, so
/// cells marie draws no tile for, fully transparent ones, count too.
fn picture_corners(run: &[Quad]) -> Option<[[f64; 2]; 4]> {
    let first = run.first()?;
    let cell = first.cell.as_ref()?;
    let [left, top, right, bottom] = cell.texels.map(f64::from);
    let [width, height] = cell.size.map(f64::from);
    let [top_left, bottom_left, top_right, _] = first.corners?;
    let across = [0, 1].map(|axis| (top_right[axis] - top_left[axis]) / (right - left));
    let down = [0, 1].map(|axis| (bottom_left[axis] - top_left[axis]) / (bottom - top));
    let at = |x: f64, y: f64| -> [f64; 2] {
        [0, 1].map(|axis| {
            (y - top).mul_add(down[axis], (x - left).mul_add(across[axis], top_left[axis]))
        })
    };
    let on_map = run.iter().all(|tile| {
        let (Some(cell), Some(corners)) = (&tile.cell, tile.corners) else {
            return false;
        };
        let [left, top, right, bottom] = cell.texels.map(f64::from);
        let expected = [
            at(left, top),
            at(left, bottom),
            at(right, top),
            at(right, bottom),
        ];
        let same_look = tile.fill == first.fill && tile.blend == first.blend;
        same_look
            && expected.iter().zip(corners).all(|(expected, corner)| {
                (0..2).all(|axis| (expected[axis] - corner[axis]).abs() <= TILE_TOLERANCE)
            })
    });
    let snap = |[x, y]: [f64; 2]| [x, y].map(|value| (value * SUBPIXEL).round() / SUBPIXEL);
    on_map.then(|| {
        [
            at(0.0, 0.0),
            at(0.0, height),
            at(width, 0.0),
            at(width, height),
        ]
        .map(snap)
    })
}

/// A crossfade slot's pass, its old pictures then its new ones each weighted in its alpha, as the [`crossfade`] its quad
/// over the display at `area` shows: p is the new pictures' weight.
fn marie_crossfade(pictures: Vec<Quad>, area: Option<[f64; 4]>) -> Option<Quad> {
    let mut slot = Frame {
        quads: pictures,
        ..Frame::default()
    };
    merge_tiles(&mut slot);
    // The slot's sum blend is no screen blend: the screen blends the slot over itself, as the PC blends its pictures.
    let mut sides = slot.quads.into_iter().map(|picture| Faded {
        weight: picture.fill.map_or(0, |fill| fill >> 24),
        file: dzi_file(&picture).map(|file| {
            let file = file.strip_prefix("dzi:").unwrap_or(file);
            file.split_once('#')
                .map_or(file, |(file, _)| file)
                .to_owned()
        }),
        picture: Quad {
            blend: None,
            ..picture
        },
    });
    let (old, new) = (sides.next(), sides.next());
    let progress = new.as_ref().map_or(0, |new| new.weight);
    crossfade(old, new, progress, area)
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

/// The one rect that `quads` tile on one grid with no overlap, when they share colour and blend. A DZI's fully
/// transparent tiles have no file and draw nothing, so whole grid cells may be missing; a tile off the grid, or narrower
/// or shorter than the grid's pitch short of the rect's right or bottom edge, is not a tiling. A picture whose missing
/// cells line its edge gets a smaller rect than the PC's quad, a dest finding.
fn seamless(quads: &[Quad]) -> Option<[f64; 4]> {
    let first = quads.first()?;
    // Marie writes tile edges through f32 (924 as 923.99994): snap them to the PC sub-pixel grid.
    let snap = |rect: [f64; 4]| ordered(rect).map(|edge| (edge * SUBPIXEL).round() / SUBPIXEL);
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
    let pitch = [0, 1].map(|axis| {
        rects
            .iter()
            .map(|rect| rect[axis + 2] - rect[axis])
            .fold(0.0, f64::max)
    });
    let on_grid = rects.iter().all(|rect| {
        (0..2).all(|axis| {
            let offset = rect[axis] - union[axis];
            let cell = (offset / pitch[axis]).round();
            // Each snapped edge is off by up to half a step, so a cell's offset drifts one step per pitch.
            let tolerance = (cell + 1.0) / SUBPIXEL;
            let size = rect[axis + 2] - rect[axis];
            cell.mul_add(-pitch[axis], offset).abs() <= tolerance
                && ((size - pitch[axis]).abs() <= tolerance
                    || rect[axis + 2].to_bits() == union[axis + 2].to_bits())
        })
    });
    (disjoint && on_grid).then_some(union)
}

/// Whether `next` goes on with `previous`'s picture in the row-major order marie draws a DZI's tiles in: beside it on
/// the same row, or whole tile heights below it. One file's pictures drawn back to back split where this fails.
fn continues(previous: &Quad, next: &Quad) -> bool {
    if let (Some(previous), Some(next)) = (&previous.cell, &next.cell) {
        let (previous, next) = (previous.texels, next.texels);
        return match next[1].cmp(&previous[1]) {
            std::cmp::Ordering::Greater => true,
            std::cmp::Ordering::Equal => next[0] >= previous[2],
            std::cmp::Ordering::Less => false,
        };
    }
    let (Some(previous), Some(next)) = (previous.dest.map(ordered), next.dest.map(ordered)) else {
        return true;
    };
    let near = |a: f64, b: f64| (a - b).abs() <= 2.0 * POSITION_TOLERANCE;
    let beside =
        next[0] >= previous[2] - POSITION_TOLERANCE || next[2] <= previous[0] + POSITION_TOLERANCE;
    if near(next[1], previous[1]) {
        return beside;
    }
    let height = previous[3] - previous[1];
    let rows = ((next[1] - previous[1]) / height).round();
    rows >= 1.0 && near(next[1], rows.mul_add(height, previous[1]))
}

/// Folds each picture of one DZI file's tile quads into one `dzi:<file>#<level>` quad over their union when they tile it
/// seamlessly, since the PC draws one quad per picture; a picture that does not stays per tile and is named in
/// `unmerged`.
fn merge_tiles(frame: &mut Frame) {
    let mut out: Vec<Quad> = Vec::with_capacity(frame.quads.len());
    let mut quads = std::mem::take(&mut frame.quads).into_iter().peekable();
    while let Some(quad) = quads.next() {
        let Some(file) = dzi_file(&quad).map(str::to_owned) else {
            out.push(quad);
            continue;
        };
        let mut run = vec![quad];
        while let Some(next) = quads.next_if(|next| {
            dzi_file(next) == Some(file.as_str())
                && run.last().is_some_and(|last| continues(last, next))
        }) {
            run.push(next);
        }
        if run.iter().all(|tile| tile.cell.is_some()) {
            let Some(corners) = picture_corners(&run) else {
                if !frame.unmerged.contains(&file) {
                    frame.unmerged.push(file);
                }
                out.extend(run);
                continue;
            };
            let missing = missing_cells(&run, corners);
            if !missing.is_empty() && !frame.missing.iter().any(|(known, _)| *known == file) {
                frame.missing.push((file.clone(), missing));
            }
            let whole = run[0]
                .cell
                .as_ref()
                .map(|cell| [0.0, 0.0, f64::from(cell.size[0]), f64::from(cell.size[1])]);
            out.push(Quad {
                dest: Some(bounds(corners)),
                texture: Some(file),
                corners: Some(corners),
                cell: None,
                texels: whole,
                mask: None,
                ..run.swap_remove(0)
            });
            continue;
        }
        if run.len() == 1 {
            out.extend(run);
            continue;
        }
        let Some(union) = seamless(&run) else {
            if !frame.unmerged.contains(&file) {
                frame.unmerged.push(file);
            }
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

/// Marie's run from its `trace.jsonl`: where it starts (the header's `start`), and its script calls and anchoring tags:
/// name, engine time in us, and the last label entered before the call. The time is the call's `start_us`, the PC step
/// it models, else its frame's exact time: the trace's `t` is cut to a whole ms.
///
/// A call traced after `<msgframe visibility=false>` takes effect when the hide's fade ends: marie's VM runs on in the
/// hide's frame and holds the commands until then, where the PC's tag blocks the script (layer-camera-6: the turn after
/// a hide sat 300 ms early). Such calls are anchored at the end of the `window` hide traced after them.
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
    let mut calls: Vec<MarieCall> = Vec::new();
    let mut held_from: Option<usize> = None;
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
            Some("tag") if name == "msgframe" => {
                if matches!(
                    event["attrs"]["visibility"].as_str(),
                    Some("false" | "hidden")
                ) {
                    held_from = Some(calls.len());
                }
                continue;
            }
            Some("tag") => {
                let attrs = event["attrs"].as_object().map_or_else(Vec::new, |attrs| {
                    attrs
                        .iter()
                        .map(|(key, value)| (key.as_str(), value.as_str().unwrap_or("")))
                        .collect()
                });
                let Some(call) = tag_call(&name, attrs) else {
                    continue;
                };
                call
            }
            Some(kind @ ("sweep" | "window")) => {
                let us = event["start_us"].as_i64().unwrap_or(0);
                let hide = kind == "window" && event["shown"].as_bool() == Some(false);
                if let Some(from) = held_from.take_if(|_| hide) {
                    let applied = us + i64::try_from(engine::message_window::FADE).unwrap_or(0);
                    for call in &mut calls[from..] {
                        call.1 = call.1.max(applied);
                    }
                }
                let name = if kind == "sweep" { SWEEP } else { WINDOW };
                calls.push((name.to_owned(), us, label.clone()));
                continue;
            }
            _ => continue,
        };
        let frame = event["f"].as_u64().unwrap_or(0);
        let us = event["start_us"]
            .as_i64()
            .unwrap_or_else(|| i64::try_from(engine::frame_time(frame)).unwrap_or(i64::MAX));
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
/// fades and sweep starts between them ([`timed_anchors`]).
fn anchors(pc_calls: &[PcCall], marie_calls: &[(String, i64, String)]) -> Vec<Anchor> {
    let anchoring =
        |name: &String| !UNANCHORED.contains(&name.as_str()) && !TIMED.contains(&name.as_str());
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
    timed_anchors(pc_calls, marie_calls, out)
}

/// The anchors paired by time rather than by name ([`timed_anchors`]): window fades and sweep starts.
const TIMED: [&str; 2] = [WINDOW, SWEEP];

/// `calls`, the PC's call indices with their anchors, with the window fades and sweep starts added between them. A PC
/// window fade or sweep start pairs with marie's of its kind between the same two call anchors, the one nearest the
/// time the anchor before gives it, and in order. Both stay out of the name match: marie traces a show after the
/// frame's later calls (`_ms_page`), the PC before them, and the shifted match moved every later anchor (window-fade-7:
/// 6,010 spans to 13,165); the PC logs a 0 ms `<cg>`'s sweep before the calls of its frame that are timed after the
/// tick, marie after them, and the match paired the PC's masked change after it with marie's 0 ms sweep
/// (layer-camera-20: 92 and 131 spans in `r_6_6_i`'s 53,800-54,600 and 148,150-148,900).
fn timed_anchors(
    pc: &[PcCall],
    marie: &[(String, i64, String)],
    calls: Vec<(usize, Anchor)>,
) -> Vec<Anchor> {
    let marie_timed = TIMED.map(|name| -> Vec<&(String, i64, String)> {
        marie.iter().filter(|call| call.0 == name).collect()
    });
    let mut taken = [0; TIMED.len()];
    let mut out: Vec<Anchor> = Vec::new();
    let mut calls = calls.into_iter().peekable();
    for (index, call) in pc.iter().enumerate() {
        while let Some((_, anchor)) = calls.next_if(|(at, _)| *at < index) {
            out.push(anchor);
        }
        let Some(kind) = TIMED.iter().position(|name| *name == call.name) else {
            continue;
        };
        let Some(latest) = out.last() else {
            continue;
        };
        let until = calls.peek().map_or(i64::MAX, |(_, next)| next.marie_us);
        let estimate = call.us - latest.pc_us + latest.marie_us;
        let nearest = marie_timed[kind]
            .iter()
            .enumerate()
            .skip(taken[kind])
            .filter(|(_, timed)| (latest.marie_us..=until).contains(&timed.1))
            .min_by_key(|(_, timed)| (timed.1 - estimate).abs());
        let Some((at, timed)) = nearest else {
            continue;
        };
        taken[kind] = at + 1;
        out.push(Anchor {
            pc_us: call.us,
            pc_frame: call.frame,
            marie_us: timed.1,
            label: timed.2.clone(),
            window: call.name == WINDOW,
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
        Kind::Crossfade => "crossfade",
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

/// The part of a quad a finding is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    Dest,
    Fill,
    Edge,
    /// A masked change's sweep byte ([`MaskSweep`]).
    Sweep,
    Other,
}

/// What differs between a PC quad and marie's, as findings with their texts (marie minus PC).
/// The PC draws a screen (`INVDESTCOLOR`, `ONE`: `src * (1 - dst) + dst`) where marie writes `ONE`, `INVSRCCOLOR`
/// (`src + dst * (1 - src)`): the same colour for the same premultiplied source. Every PC draw with that blend
/// premultiplies its source in texture stage 1 (`BLENDCURRENTALPHA` against a black `TFACTOR`; logo-fix-24, 2,867 draws
/// in two traces), so both compare as marie's form.
const fn canonical_blend(blend: [i64; 4]) -> [i64; 4] {
    match blend {
        [1, 10, 2, op] => [1, 2, 4, op],
        other => other,
    }
}

fn compare(pc: &Quad, marie: &Quad) -> Vec<(Field, String)> {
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
    let by_corners = pc
        .corners
        .zip(marie.corners)
        .filter(|(a, b)| turned(a) || turned(b));
    if let Some((a, b)) = by_corners {
        let off = a
            .iter()
            .zip(b)
            .flat_map(|(a, b)| [b[0] - a[0], b[1] - a[1]])
            .fold(0.0, |most: f64, d| most.max(d.abs()));
        if off > POSITION_TOLERANCE {
            out.push((
                Field::Dest,
                format!("corners {b:?} vs PC {a:?}: up to {off} px"),
            ));
        }
    } else if let (Some(a), Some(b)) = (shown(pc.dest), shown(marie.dest))
        && !same(a, b)
    {
        let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2], b[3] - a[3]];
        out.push((
            Field::Dest,
            format!(
                "dest {:?} vs PC {:?}: l{:+} t{:+} r{:+} b{:+} px",
                b, a, d[0], d[1], d[2], d[3]
            ),
        ));
    }
    if let (Some(a), Some(b)) = (pc.fill, marie.fill)
        && a != b
    {
        out.push((
            Field::Fill,
            format!("fill {b:#010x} vs PC {a:#010x}: {}", channels(a, b)),
        ));
    }
    if let (Some(a), Some(b)) = (pc.edge, marie.edge)
        && a != b
    {
        out.push((
            Field::Edge,
            format!("edge {b:#010x} vs PC {a:#010x}: {}", channels(a, b)),
        ));
    }
    out.extend(compare_masks(pc.mask.as_ref(), marie.mask.as_ref()));
    if let (Some(a), Some(b)) = (pc.blend, marie.blend)
        && canonical_blend(a) != canonical_blend(b)
    {
        out.push((Field::Other, format!("blend {b:?} vs PC {a:?}")));
    }
    if pc.kind == Kind::Picture && pc.filter != marie.filter {
        let name = |filter: &Option<String>| filter.clone().unwrap_or_else(|| "none".to_owned());
        out.push((
            Field::Other,
            format!("filter {} vs PC {}", name(&marie.filter), name(&pc.filter)),
        ));
    }
    if let (Some(a), Some(b)) = (&pc.texture, &marie.texture)
        && a != b
    {
        match (movie_frame(a), movie_frame(b)) {
            (Some((pc_file, pc_frame)), Some((file, frame))) if pc_file == file => {
                out.push((
                    Field::Other,
                    format!("movie frame marie minus PC {:+}", frame - pc_frame),
                ));
            }
            _ => out.push((Field::Other, format!("texture {b} vs PC {a}"))),
        }
    }
    out
}

/// A masked change's sweep and mask file, marie's against the PC's.
fn compare_masks(pc: Option<&MaskSweep>, marie: Option<&MaskSweep>) -> Vec<(Field, String)> {
    let mut out = Vec::new();
    match (pc, marie) {
        (Some(a), Some(b)) => {
            if a.sweep != b.sweep {
                out.push((
                    Field::Sweep,
                    format!(
                        "mask sweep {} vs PC {}: {:+}",
                        b.sweep,
                        a.sweep,
                        b.sweep - a.sweep
                    ),
                ));
            }
            let marie_file = if b.captured.is_some() {
                b.file.clone().unwrap_or_else(|| "?".to_owned())
            } else {
                "unknown".to_owned()
            };
            if b.captured.is_none() || a.file != b.file {
                let name = |file: &Option<String>| file.clone().unwrap_or_else(|| "?".to_owned());
                out.push((
                    Field::Other,
                    format!("mask {marie_file} vs PC {}", name(&a.file)),
                ));
            }
        }
        (None, None) => {}
        (a, b) => {
            let side =
                |mask: Option<&MaskSweep>| if mask.is_some() { "masked" } else { "unmasked" };
            out.push((Field::Other, format!("{} vs PC {}", side(b), side(a))));
        }
    }
    out
}

/// A quad's texture and box; a movie's frame number is dropped so one movie's frames read as one span.
fn describe(quad: &Quad) -> String {
    let texture = quad.texture.as_deref().map(|name| {
        movie_frame(name).map_or(name, |_| {
            name.split_once('@').map_or(name, |(movie, _)| movie)
        })
    });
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

/// A frame's pairing: a PC quad and marie's it pairs with, named by kind and the PC quad's index within that kind, or
/// a finding about quads that do not pair.
enum Paired<'a> {
    Quads(String, &'a Quad, &'a Quad),
    Unpaired(String),
}

/// Pairs a PC frame's quads with marie's record's, in finding order.
fn pair_frame<'a>(pc: &'a Frame, marie: &'a Frame) -> Vec<Paired<'a>> {
    let mut out = Vec::new();
    let kinds = |frame: &Frame| -> Vec<Kind> { frame.quads.iter().map(|quad| quad.kind).collect() };
    let mut by_kind: BTreeMap<Kind, (Vec<&Quad>, Vec<&Quad>)> = BTreeMap::new();
    for quad in &pc.quads {
        by_kind.entry(quad.kind).or_default().0.push(quad);
    }
    for quad in &marie.quads {
        by_kind.entry(quad.kind).or_default().1.push(quad);
    }
    out.extend(marie.unmerged.iter().map(|file| {
        Paired::Unpaired(format!(
            "picture: tiles of {file} do not tile one rect seamlessly"
        ))
    }));
    out.extend(marie.missing.iter().map(|(file, cells)| {
        Paired::Unpaired(format!(
            "picture: {file} draws no tile for cells {cells:?}, which are not empty in the source"
        ))
    }));
    let mut counts_differ = false;
    for (kind, (pcs, maries)) in &by_kind {
        let name = kind_name(*kind);
        counts_differ |= pcs.len() != maries.len();
        let mut unmatched: Vec<(usize, &Quad)> = pcs.iter().copied().enumerate().collect();
        for theirs in maries {
            let Some(at) = nearest(&unmatched, theirs) else {
                out.push(Paired::Unpaired(format!(
                    "{name}: only in marie, {}",
                    describe(theirs)
                )));
                continue;
            };
            let (pc_index, ours) = unmatched.remove(at);
            let texture = dzi_file(theirs).or(theirs.texture.as_deref());
            let quad = match (*kind, texture) {
                (Kind::Picture, Some(texture)) => format!("{name} {pc_index} ({texture})"),
                _ => format!("{name} {pc_index}"),
            };
            out.push(Paired::Quads(quad, ours, theirs));
        }
        for (pc_index, ours) in unmatched {
            out.push(Paired::Unpaired(format!(
                "{name} {pc_index}: only on the PC, {}",
                describe(ours)
            )));
        }
    }
    if !counts_differ && kinds(pc) != kinds(marie) {
        out.push(Paired::Unpaired(
            "order: the kinds are drawn in another sequence".to_owned(),
        ));
    }
    out
}

/// Per-frame finding texts, each keyed by the quad it is about (kind and index within its kind).
#[cfg(test)]
fn diff_frame(pc: &Frame, marie: &Frame) -> Vec<String> {
    pair_frame(pc, marie)
        .into_iter()
        .flat_map(|paired| match paired {
            Paired::Quads(quad, ours, theirs) => compare(ours, theirs)
                .into_iter()
                .map(|(_, finding)| format!("{quad}: {finding}"))
                .collect(),
            Paired::Unpaired(finding) => vec![finding],
        })
        .collect()
}

/// Marie's record shown at `us`.
fn record_at(marie: &[Frame], us: i64) -> Option<&Frame> {
    let at = marie.partition_point(|frame| frame.us <= us);
    at.checked_sub(1).and_then(|at| marie.get(at))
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

/// Marie's quads in `record` by the name of the PC quad in `pc` each pairs with ([`pair_frame`]).
fn named(pc: &Frame, record: Option<Frame>) -> BTreeMap<String, Quad> {
    record.map_or_else(BTreeMap::new, |record| {
        pair_frame(pc, &record)
            .into_iter()
            .filter_map(|paired| match paired {
                Paired::Quads(name, _, theirs) => Some((name, theirs.clone())),
                Paired::Unpaired(_) => None,
            })
            .collect()
    })
}

/// One tick of the PC's clock, in us: it reads whole ms.
const CLOCK_TICK: i64 = 1000;

/// Marie's time for the effect clock of the PC frame `frame`, aligned to `us` ([`Frame::effect_us`]).
fn effect_us(frame: &Frame, us: i64) -> Option<i64> {
    Some(us - (frame.us - frame.effect_us?))
}

/// Marie's record the PC frame `pc` aligned to `us` is compared with: the record shown at `us`, its scene quads taken
/// from the record at `picture_us` ([`picture_us`]) and its transitions from the record at its effect clock's time
/// ([`effect_us`]). With `exact` only records written at exactly those times count.
fn shown(
    marie: &[Frame],
    pc: &Frame,
    us: i64,
    picture_us: Option<i64>,
    exact: bool,
) -> Option<Frame> {
    let at = |us: i64| record_at(marie, us).filter(|record| !exact || record.us == us);
    let page = at(us)?;
    let effect_us = effect_us(pc, us);
    let pictures = picture_us.and_then(at);
    let effect = effect_us.and_then(at);
    if exact
        && (picture_us.is_some() && pictures.is_none() || effect_us.is_some() && effect.is_none())
    {
        return None;
    }
    let scene = pictures.map_or_else(
        || page.clone(),
        |pictures| on_picture_clock(page, pictures, scene_clocked),
    );
    Some(match effect {
        Some(effect) => on_picture_clock(&scene, effect, |quad| quad.kind == Kind::Transition),
        None => scene,
    })
}

/// A field's values to weigh against a clock tick: a dest's four edges, a colour's four channels.
fn values(field: Field, quad: &Quad) -> Option<Vec<f64>> {
    let channels = |colour: u32| {
        [24, 16, 8, 0]
            .map(|shift| f64::from((colour >> shift) & 0xff))
            .to_vec()
    };
    match field {
        Field::Dest => quad
            .corners
            .filter(turned)
            .map(|corners| corners.concat())
            .or_else(|| quad.dest.map(|dest| dest.to_vec())),
        Field::Fill => quad.fill.map(channels),
        Field::Edge => quad.edge.map(channels),
        Field::Sweep => quad.mask.as_ref().map(|mask| vec![f64::from(mask.sweep)]),
        Field::Other => None,
    }
}

/// Where the PC's value of a field sits within marie's one clock tick before and after the frame: `Some(lead)` when
/// every value lies between the two, both included, `lead` +1 where the PC is on the after side of marie's value at
/// the frame, -1 on the before side.
fn within_a_tick(field: Field, pc: &Quad, quads: [&Quad; 3]) -> Option<i8> {
    let slack = if field == Field::Dest {
        POSITION_TOLERANCE
    } else {
        0.0
    };
    let ours = values(field, pc)?;
    let [before, at, after] = quads.map(|quad| values(field, quad));
    let (before, at, after) = (before?, at?, after?);
    let between = ours.iter().enumerate().all(|(i, value)| {
        *value >= before[i].min(after[i]) - slack && *value <= before[i].max(after[i]) + slack
    });
    if !between {
        return None;
    }
    let differing = (0..ours.len()).find(|&i| (ours[i] - at[i]).abs() > slack)?;
    let toward_after = (ours[differing] - at[differing]) * (after[differing] - before[differing]);
    Some(if toward_after > 0.0 { 1 } else { -1 })
}

/// The PC reads its camera's clock once a frame, between its previous `Present` and its tween pass, not at the pass
/// the frame is timed by (layer-camera-9: 0-5 ms behind the pass on all 161 frames of `r_6_6_i`'s turn, zoom and turn
/// agreeing to 0.00 ms). The time in the frame's [`Frame::camera_window`], on whole ms before `us`, at which marie's
/// record puts every camera-drawn quad of the frame (marie's [`scene_clocked`] quads) where the PC drew it; `None`
/// when no one time does, or marie has no record at those times (`--times` names them).
fn camera_time(pc: &Frame, marie: &[Frame], us: i64, picture_us: Option<i64>) -> Option<i64> {
    let window = pc.camera_window?;
    (1..=window / CLOCK_TICK)
        .map(|back| us - back * CLOCK_TICK)
        .find(|&at| {
            let picture_at = picture_us.map(|picture| picture - (us - at));
            shown(marie, pc, at, picture_at, true).is_some_and(|record| {
                pair_frame(pc, &record).iter().all(|paired| match paired {
                    Paired::Quads(_, ours, theirs) => {
                        !scene_clocked(theirs)
                            || compare(ours, theirs)
                                .iter()
                                .all(|(field, _)| *field != Field::Dest)
                    }
                    Paired::Unpaired(_) => true,
                })
            })
        })
}

/// What a finding reads as: an ordinary difference, a value within the PC clock's tick ([`within_a_tick`]), or a
/// camera-drawn quad the PC drew at one time in its camera's window ([`camera_time`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Ordinary,
    Tick,
    Camera,
}

impl Class {
    const fn of(camera: bool, lead: Option<i8>) -> Self {
        match (camera, lead) {
            (true, _) => Self::Camera,
            (false, Some(_)) => Self::Tick,
            (false, None) => Self::Ordinary,
        }
    }
}

/// A finding on one compared frame.
struct Finding {
    position: usize,
    us: i64,
    text: String,
    class: Class,
}

/// A frame of a quad's field while marie's value moves: the PC's value is the same, a finding within the PC clock's
/// tick with its lead, or another finding.
enum Step {
    Same,
    Within(usize, i8),
    Other,
}

/// A quad's field over consecutive compared frames: the last frame seen, marie's value there, and the steps of the
/// tween it is in. A frame is in a tween while marie's value moves: since the frame before, or within its own clock
/// tick, as every finding within the tick does.
struct Tween {
    last: usize,
    values: Option<Vec<f64>>,
    steps: Vec<Step>,
}

impl Tween {
    /// Adds the frame at `position` to the tween when marie's value moves on from the tween's last frame, else
    /// settles the tween and starts the next one.
    fn track(
        &mut self,
        position: usize,
        step: Step,
        current: Option<Vec<f64>>,
        findings: &mut [Finding],
    ) {
        let follows = self.last + 1 == position;
        let moving = (follows && self.values != current) || matches!(step, Step::Within(..));
        if !(moving && follows && !self.steps.is_empty()) {
            settle(&self.steps, findings);
            self.steps.clear();
        }
        if moving {
            self.steps.push(step);
        }
        self.last = position;
        self.values = current;
    }
}

/// A tween whose every frame is a finding within the clock tick, all with one lead, is not the PC's clock reading
/// 1 ms off: its findings are ordinary.
fn settle(steps: &[Step], findings: &mut [Finding]) {
    let leads: Vec<(usize, i8)> = steps
        .iter()
        .filter_map(|step| match step {
            Step::Within(finding, lead) => Some((*finding, *lead)),
            _ => None,
        })
        .collect();
    let steady = steps.len() >= 2
        && leads.len() == steps.len()
        && leads.iter().all(|(_, lead)| *lead == leads[0].1);
    if steady {
        for (finding, _) in leads {
            findings[finding].class = Class::Ordinary;
        }
    }
}

/// The findings of every compared pair, in order, each weighed against marie's records one clock tick before and
/// after ([`within_a_tick`], [`settle`]); with the time gaps to marie's records, the quad counts and how many frames
/// differ.
struct Compared {
    findings: Vec<Finding>,
    gaps: Vec<i64>,
    counts: [usize; 2],
    frames_differing: usize,
}

fn findings(
    pc: &[Frame],
    marie: &[Frame],
    anchors: &[Anchor],
    pairs: &[(usize, i64, String)],
) -> Compared {
    let mut out = Compared {
        findings: Vec::new(),
        gaps: Vec::new(),
        counts: [0; 2],
        frames_differing: 0,
    };
    let mut tweens: BTreeMap<String, Tween> = BTreeMap::new();
    for (position, (index, us, label)) in pairs.iter().enumerate() {
        let (index, us) = (*index, *us);
        let ours = &pc[index];
        let picture = picture_us(pc, anchors, index, us);
        let (Some(page), Some(theirs)) =
            (record_at(marie, us), shown(marie, ours, us, picture, false))
        else {
            continue;
        };
        out.gaps.push(us - page.us);
        out.counts[0] += ours.quads.len();
        out.counts[1] += theirs.quads.len();
        let ticked = |by: i64| shown(marie, ours, us + by, picture.map(|at| at + by), true);
        let (before, after) = (ticked(-CLOCK_TICK), ticked(CLOCK_TICK));
        let (before, after) = (named(ours, before), named(ours, after));
        let labelled = |finding: String| {
            if label.is_empty() {
                finding
            } else {
                format!("[{label}] {finding}")
            }
        };
        let first = out.findings.len();
        let on_camera_time = index > 0
            && scene_moves(&pc[index - 1], ours)
            && camera_time(ours, marie, us, picture).is_some();
        for paired in pair_frame(ours, &theirs) {
            let (name, pc_quad, marie_quad) = match paired {
                Paired::Unpaired(finding) => {
                    out.findings.push(Finding {
                        position,
                        us,
                        text: labelled(finding),
                        class: Class::Ordinary,
                    });
                    continue;
                }
                Paired::Quads(name, pc_quad, marie_quad) => (name, pc_quad, marie_quad),
            };
            let differences = compare(pc_quad, marie_quad);
            for (field, finding) in &differences {
                if *field == Field::Other {
                    out.findings.push(Finding {
                        position,
                        us,
                        text: labelled(format!("{name}: {finding}")),
                        class: Class::Ordinary,
                    });
                }
            }
            for field in [Field::Dest, Field::Fill, Field::Edge, Field::Sweep] {
                let finding = differences.iter().find(|(found, _)| *found == field);
                let step = match finding {
                    None => Step::Same,
                    Some((_, finding)) => {
                        let camera =
                            field == Field::Dest && scene_clocked(marie_quad) && on_camera_time;
                        let lead = before
                            .get(&name)
                            .zip(after.get(&name))
                            .filter(|_| !camera)
                            .and_then(|(before, after)| {
                                within_a_tick(field, pc_quad, [before, marie_quad, after])
                            });
                        out.findings.push(Finding {
                            position,
                            us,
                            text: labelled(format!("{name}: {finding}")),
                            class: Class::of(camera, lead),
                        });
                        let at = out.findings.len() - 1;
                        lead.map_or(Step::Other, |lead| Step::Within(at, lead))
                    }
                };
                let current = values(field, marie_quad);
                let tween = tweens
                    .entry(labelled(format!("{name} {field:?}")))
                    .or_insert_with(|| Tween {
                        last: position,
                        values: current.clone(),
                        steps: Vec::new(),
                    });
                tween.track(position, step, current, &mut out.findings);
            }
        }
        if out.findings.len() > first {
            out.frames_differing += 1;
        }
    }
    for tween in tweens.values() {
        settle(&tween.steps, &mut out.findings);
    }
    out
}

/// Whether a quad runs on the scene's picture clock: a picture or movie of the scene's (`data/picture`), or a
/// transition. The message window's art (`data/screen`) and the glyphs run on the page's.
fn scene_clocked(quad: &Quad) -> bool {
    match quad.kind {
        Kind::Transition | Kind::Crossfade => true,
        Kind::Picture | Kind::Movie => quad
            .texture
            .as_deref()
            .is_some_and(|texture| texture.contains(SCENE_DIR)),
        _ => false,
    }
}

/// The directory of the scene's pictures and movies in marie's texture names.
const SCENE_DIR: &str = ":data/picture/";

/// `page`, the record at the frame's anchored time, with its quads on another clock (`clocked`) taken from `pictures`,
/// the record at that clock's time (the PC's picture clock, [`Frame::picture_shift`], or its effect clock,
/// [`Frame::effect_us`]), in their places.
fn on_picture_clock(page: &Frame, pictures: &Frame, clocked: fn(&Quad) -> bool) -> Frame {
    let mut scene = pictures.quads.iter().filter(|quad| clocked(quad));
    let mut quads: Vec<Quad> = page
        .quads
        .iter()
        .filter_map(|quad| {
            if clocked(quad) {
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
    let mut missing = page.missing.clone();
    missing.extend(
        pictures
            .missing
            .iter()
            .filter(|(file, _)| !page.missing.iter().any(|(known, _)| known == file))
            .cloned(),
    );
    Frame {
        us: page.us,
        quads,
        unmerged,
        missing,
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
            forget_stale_masks(&mut marie, &read_marie_changes(trace)?);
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
    let Compared {
        findings,
        mut gaps,
        counts,
        frames_differing,
    } = findings(&pc, &marie, &anchors, &pairs);
    let mut spans: [BTreeMap<String, Vec<Span>>; 3] = Default::default();
    for Finding {
        position,
        us,
        text,
        class,
    } in findings
    {
        let list = spans[class as usize].entry(text).or_default();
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
    let count = write_spans(&mut report, "difference spans", &spans[0], all);
    let within = write_spans(
        &mut report,
        "within the PC clock's 1 ms (the PC's value lies between marie's 1 ms before and 1 ms after)",
        &spans[1],
        all,
    );
    let camera = write_spans(
        &mut report,
        "within the PC camera's window (one time between the PC's previous Present and the frame's tween pass puts every camera-drawn quad on the PC's)",
        &spans[2],
        all,
    );
    print!("{report}");
    if count == 0 && within == 0 && camera == 0 {
        Ok(())
    } else {
        Err(format!(
            "{count} difference spans, {within} within the PC clock's 1 ms, {camera} within the PC camera's window"
        ))
    }
}

/// Lists the difference spans by first time, every one with `all`, else the first [`SHOWN`]; returns how many there are.
fn write_spans(
    report: &mut String,
    heading: &str,
    spans: &BTreeMap<String, Vec<Span>>,
    all: bool,
) -> usize {
    let mut rows: Vec<(&String, &Span)> = spans
        .iter()
        .flat_map(|(finding, list)| list.iter().map(move |span| (finding, span)))
        .collect();
    rows.sort_by_key(|(finding, span)| (span.first_us, (*finding).clone()));
    let _ = writeln!(
        report,
        "{heading} {} (marie ms first..last, frames, finding):",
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
        .flat_map(|&(index, us, _)| {
            [
                picture_us(&pc, &anchors, index, us),
                effect_us(&pc[index], us),
            ]
        })
        .flatten()
        .collect();
    let camera_times: Vec<i64> = aligned
        .iter()
        .filter(|&&(index, ..)| index > 0 && scene_moves(&pc[index - 1], &pc[index]))
        .flat_map(|&(index, us, _)| {
            let window = pc[index].camera_window.unwrap_or(0);
            let picture = picture_us(&pc, &anchors, index, us);
            (1..=window / CLOCK_TICK).flat_map(move |back| {
                std::iter::once(us - back * CLOCK_TICK)
                    .chain(picture.map(|picture| picture - back * CLOCK_TICK))
            })
        })
        .collect();
    let list = paired_times(&pc, &aligned, &picture_times, &camera_times);
    println!("{}", list.join(","));
    Ok(())
}

/// Whether a quad that may be camera-drawn sits elsewhere in `frame` than in `previous`, the PC frame before: only
/// then can the time the PC read its camera at ([`camera_time`]) show. The PC's pictures carry no stable name, so
/// every picture, movie and transition counts.
fn scene_moves(previous: &Frame, frame: &Frame) -> bool {
    let places = |frame: &Frame| -> Vec<Option<Vec<f64>>> {
        frame
            .quads
            .iter()
            .filter(|quad| {
                matches!(
                    quad.kind,
                    Kind::Picture | Kind::Movie | Kind::Transition | Kind::Crossfade
                )
            })
            .map(|quad| values(Field::Dest, quad))
            .collect()
    };
    places(previous) != places(frame)
}

/// Each aligned time once, ascending, as `ms@prev@prevprev` with the PC's two frames before it, fewer where the PC
/// has fewer, then `@reveal`, the frame's reveal clock, when it has both and the trace logs the clock. A frame whose
/// pictures run ahead after a resource cache wait names its picture clock's time ([`picture_us`]) too, and a frame
/// that ticks a scene change its effect clock's time ([`effect_us`]), in `picture_times`, alone: only its scene quads
/// are compared, and a frame's own time wins where the two meet. Each time is named again one PC clock tick before and
/// after, its passes moved with it ([`within_a_tick`]); a frame's own time wins where a tick's lands on it. A picture time only needs marie's scene at that time, which no pass or reveal
/// moves, so a frame's tick wins where it lands on one (window-fade-20: glyphs 56 at 49,424.333 and 25 at 58,107.333
/// were weighed against a bare picture time's record 1 ms before, its page revealed at another time). The whole ms
/// in a moving frame's camera window, `camera_times` ([`camera_time`]), are named bare and give way to every other time.
fn paired_times(
    pc: &[Frame],
    aligned: &[(usize, i64, String)],
    picture_times: &[i64],
    camera_times: &[i64],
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
    let named: Vec<(i64, bool, Vec<i64>)> = frame_times.chain(picture_times).collect();
    let ticked = [-CLOCK_TICK, CLOCK_TICK].into_iter().flat_map(|by| {
        named.iter().map(move |(us, picture, before)| {
            let before = before.iter().map(|us| (us + by).max(0)).collect();
            (us + by, *picture, before)
        })
    });
    let mut list: Vec<(i64, bool, bool, Vec<i64>)> = named
        .iter()
        .map(|(us, picture, before)| (*us, *picture, false, before.clone()))
        .chain(ticked.map(|(us, picture, before)| (us, picture, true, before)))
        .chain(camera_times.iter().map(|&us| (us, true, true, Vec::new())))
        .filter(|(us, ..)| *us >= 0)
        .collect();
    list.sort_unstable();
    list.dedup_by_key(|(us, ..)| *us);
    list.into_iter()
        .map(|(us, _, _, before)| {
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

    /// A glyph 2 px wide (pages-7: `r_1_1_d` message 604) has the next glyph's first edge copy within the spread of
    /// its fill: the fill, red after black copies, still ends its glyph, so both glyphs are counted.
    #[test]
    fn a_thin_glyphs_fill_ends_it_though_the_next_copy_is_near() {
        let quad = |order: usize, x: f64, fill: &str| {
            serde_json::from_str::<Value>(&format!(
                r#"{{"ev":"dl_quad","frame":0,"order":{order},"target":"display","dest":[{x},96,{},106],"src":[0,0,1,1],"texture":"glyph:101","fill":"{fill}","blend":[1,5,6,1]}}"#,
                x + 2.0
            ))
            .unwrap_or_default()
        };
        let events = vec![
            quad(0, 385.0, "0xff000000"),
            quad(1, 387.0, "0xff000000"),
            quad(2, 386.0, "0xffff0000"),
            quad(3, 388.0, "0xff000000"),
            quad(4, 390.0, "0xff000000"),
            quad(5, 389.0, "0xffff0000"),
            serde_json::from_str(r#"{"ev":"dl_frame","frame":0,"ms":0,"quads":6}"#)
                .unwrap_or_default(),
        ];
        assert_eq!(
            page_quads(events).glyphs,
            [[385.0, 95.0, 387.0, 105.0], [388.0, 95.0, 390.0, 105.0]]
        );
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

    /// A backlog entry's glyph: the PC logs its rect in the entry window's units, and the draw's transform (world
    /// 0.8 and the entry's place, 1024x576 logical) puts it on screen (backlog-12, run4 f3112 xform 8650).
    #[test]
    fn glyph_rect_goes_through_its_window_transform() {
        let pc = write(
            "pc-glyph-moved.jsonl",
            &[
                r#"{"ev":"dl_frame","frame":0,"ms":1000,"quads":0}"#,
                r#"{"ev":"dl_transform","frame":1,"xform":8650,"world":[0.8,0,0,0,0,0.8,0,0,0,0,1,0,94.4,71.99997,0,1],"view":[1,0,0,0,0,-1,0,0,0,0,1,0,-512,288,288,1],"proj":[0.001953125,0,0,0,0,0.0034722222,0,0,0,0,0.001001001,0,0,0,-0.001001001,1]}"#,
                r#"{"ev":"dl_quad","frame":1,"order":3,"dest":[1,11,13,27],"src":[0,0,12,16],"texture":"0x1","flags":"0x0","fill":"0xffffffff","fill_2":"0xffffffff","edge":"0xff000000"}"#,
                r#"{"ev":"dl_draw","frame":1,"order":4,"call":"dipup","ret":"0x5172a3","quad":3,"fvf":"0x142","xform":8650,"blend":[1,5,6,1]}"#,
                r#"{"ev":"dl_frame","frame":1,"ms":1100,"quads":1}"#,
            ],
        );
        let marie = write(
            "marie-glyph-moved.jsonl",
            &[
                r#"{"ev":"dl_quad","frame":0,"order":0,"target":"display","dest":[119,101,131,117],"src":[0,0,1,1],"texture":"glyph:77","fill":"0xff000000","blend":[1,5,6,1]}"#,
                r#"{"ev":"dl_quad","frame":0,"order":1,"target":"display","dest":[120,102,132,118],"src":[0,0,1,1],"texture":"glyph:77","fill":"0xffffffff","blend":[1,5,6,1]}"#,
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

    /// An italic glyph: the PC shears its world matrix about the glyph's bottom (`0x513c87`), so its rect's four
    /// corners are projected one by one and compared with marie's leaned corners. An upright glyph of marie's is a
    /// difference.
    #[test]
    fn a_sheared_glyph_compares_by_its_corners() {
        let pc = write(
            "pc-glyph-sheared.jsonl",
            &[
                r#"{"ev":"dl_frame","frame":0,"ms":1000,"quads":0}"#,
                r#"{"ev":"dl_transform","frame":1,"xform":7,"world":[1,0,0,0,-0.2679491924,1,0,0,0,0,1,0,85.7437415,0,0,1],"view":[1,0,0,0,0,-1,0,0,0,0,1,0,-640,360,0,1],"proj":[0.0015625,0,0,0,0,0.0027777777777777779,0,0,0,0,1,0,0,0,0,1]}"#,
                r#"{"ev":"dl_quad","frame":1,"order":3,"dest":[200,300,218,320],"src":[0,0,18,20],"texture":"0x1","flags":"0x0","fill":"0xffffffff","fill_2":"0xffffffff","edge":"0xff000000"}"#,
                r#"{"ev":"dl_draw","frame":1,"order":4,"call":"dipup","ret":"0x5172a3","quad":3,"fvf":"0x142","xform":7,"blend":[1,5,6,1]}"#,
                r#"{"ev":"dl_frame","frame":1,"ms":1100,"quads":1}"#,
            ],
        );
        let lean = 20.0 * 15f64.to_radians().tan();
        let marie = |name: &str, lean: f64| {
            let quad = |order: u32, shift: f64, fill: &str| {
                let (left, top, right, bottom) =
                    (200.0 + shift, 300.0 + shift, 218.0 + shift, 320.0 + shift);
                format!(
                    r#"{{"ev":"dl_quad","frame":0,"order":{order},"target":"display","dest":[{left},{top},{},{bottom}],"corners":[[{},{top}],[{left},{bottom}],[{},{top}],[{right},{bottom}]],"src":[0,0,1,1],"texture":"glyph:77","fill":"{fill}","blend":[1,5,6,1]}}"#,
                    right + lean,
                    left + lean,
                    right + lean,
                )
            };
            write(
                name,
                &[
                    &quad(0, 0.0, "0xff000000"),
                    &quad(1, 1.0, "0xffffffff"),
                    r#"{"ev":"dl_frame","frame":0,"ms":0,"quads":2}"#,
                ],
            )
        };
        let PcRun {
            frames: pc_frames, ..
        } = read_pc(&pc).unwrap_or_default();
        let leaned = read_marie(&marie("marie-glyph-leaned.jsonl", lean)).unwrap_or_default();
        assert_eq!(diff_frame(&pc_frames[1], &leaned[0]), Vec::<String>::new());
        let upright = read_marie(&marie("marie-glyph-upright.jsonl", 0.0)).unwrap_or_default();
        assert_eq!(diff_frame(&pc_frames[1], &upright[0]).len(), 1);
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

    /// A `<cg>` with no mask (`r_6_6_i` at 111,633 ms): `EFFECT_overlap`'s create clears its capture and paints the old
    /// screen into it, then the frame draws the new scene and the capture over it through the sprite path. The capture's
    /// draws are left out, and the capture's quad is a transition, as marie's `capture:0`.
    #[test]
    fn an_unmasked_change_pairs_its_capture_with_marie_s_transition() {
        let pc = write(
            "pc-overlap.jsonl",
            &[
                r#"{"ev":"dl_draw","frame":0,"order":1,"call":"clear","ret":"0x50fa94","stack":["0x546acf"],"rect":null,"color":"0xff000000"}"#,
                r#"{"ev":"dl_draw","frame":0,"order":2,"call":"dpup","ret":"0x510352","class":"Sprite3D","fvf":"0x102","blend":[1,5,6,1],"v":[[0,0,0,0,0],[1280,720,0,1,1]]}"#,
                r#"{"ev":"dl_draw","frame":0,"order":3,"call":"clear","ret":"0x517106","stack":["0x62bb4d"],"rect":null,"color":"0xff000000"}"#,
                r#"{"ev":"dl_draw","frame":0,"order":4,"call":"dpup","ret":"0x510352","class":"EFFECT_overlap","fvf":"0x102","blend":[1,5,6,1],"stage0":[4,2,3,4,2,3],"tfactor":"0xfaffffff","v":[[0,0,0,0,0],[1280,720,0,1,1]]}"#,
                r#"{"ev":"dl_frame","frame":0,"ms":1000}"#,
            ],
        );
        let marie = write(
            "marie-overlap.jsonl",
            &[
                r#"{"ev":"dl_clear","frame":0,"target":"display","color":"0xff000000","rect":null}"#,
                r#"{"ev":"dl_quad","frame":0,"order":0,"target":"display","dest":[0,0,1280,720],"src":[0,0,1,1],"texture":"capture:0","fill":"0xfaffffff","blend":[1,5,6,1]}"#,
                r#"{"ev":"dl_frame","frame":0,"ms":0,"quads":1}"#,
            ],
        );
        let PcRun {
            frames: pc_frames, ..
        } = read_pc(&pc).unwrap_or_default();
        let marie_frames = read_marie(&marie).unwrap_or_default();
        let kinds = |frame: &Frame| frame.quads.iter().map(|quad| quad.kind).collect::<Vec<_>>();
        assert_eq!(kinds(&pc_frames[0]), [Kind::Clear, Kind::Transition]);
        assert_eq!(
            diff_frame(&pc_frames[0], &marie_frames[0]),
            Vec::<String>::new()
        );
    }

    /// A masked change (`r_6_6_i` at 102,200 ms, PC frame 5673): the PC's two `EFFECT_overlap` draws add their
    /// `TFACTOR` byte in texture stage 1 over the mask in stage 0; marie's draws name the sweep in their program, and the
    /// mask its capture pass drew on an earlier frame. Both compare: sweep and mask file.
    #[test]
    fn a_masked_change_compares_its_sweep_and_mask() {
        let pc = write(
            "pc-masked.jsonl",
            &[
                r#"{"ev":"dl_picture","frame":0,"name":"data\\picture\\mask\\mask4.png","tex":"0x7"}"#,
                r#"{"ev":"dl_draw","frame":0,"order":1,"call":"clear","ret":"0x517106","stack":["0x62bb4d"],"rect":null,"color":"0xff000000"}"#,
                r#"{"ev":"dl_draw","frame":0,"order":2,"call":"dpup","ret":"0x513315","class":"EFFECT_overlap","fvf":"0x142","blend":[1,1,4,1],"stages":[{"ops":[10,0,2,4,2,3],"tex":"0x7"},{"ops":[7,1,3,1,2,1],"tex":"0x0"}],"tfactor":"0xfff7f7f7","v":[[0,0,0,"0xffffffff",0,0],[1280,720,0,"0xffffffff",1,1]]}"#,
                r#"{"ev":"dl_draw","frame":0,"order":3,"call":"dpup","ret":"0x513622","class":"EFFECT_overlap","fvf":"0x242","blend":[1,2,2,1],"stages":[{"ops":[10,0,2,4,2,3],"tex":"0x7"},{"ops":[7,1,3,1,2,1],"tex":"0x0"}],"tfactor":"0xfff7f7f7","v":[[0,0,0,"0xffffffff",0,0],[1280,720,0,"0xffffffff",1,1]]}"#,
                r#"{"ev":"dl_frame","frame":0,"ms":1000}"#,
            ],
        );
        let marie = write(
            "marie-masked.jsonl",
            &[
                r#"{"ev":"dl_quad","frame":0,"order":0,"target":"capture:0","dest":[0,0,1280,720],"src":[0,0,1,1],"texture":"mask:data/picture/mask/mask4.png","fill":"0xffffffff","blend":[1,1,2,1],"program":"red_as_alpha"}"#,
                r#"{"ev":"dl_frame","frame":0,"ms":0,"quads":1}"#,
                r#"{"ev":"dl_clear","frame":1,"target":"display","color":"0xff000000","rect":null}"#,
                r#"{"ev":"dl_quad","frame":1,"order":0,"target":"display","dest":[0,0,1280,720],"src":[0,0,1,1],"texture":"capture:0","fill":"0xffffffff","blend":[1,1,4,1],"program":["mask_weight",247]}"#,
                r#"{"ev":"dl_quad","frame":1,"order":1,"target":"display","dest":[0,0,1280,720],"src":[0,0,1,1],"texture":"capture:0","fill":"0xffffffff","blend":[1,2,2,1],"program":["mask",240]}"#,
                r#"{"ev":"dl_frame","frame":1,"ms":16,"quads":2}"#,
            ],
        );
        let PcRun {
            frames: pc_frames, ..
        } = read_pc(&pc).unwrap_or_default();
        let marie_frames = read_marie(&marie).unwrap_or_default();
        let sweeps = |frame: &Frame| -> Vec<Option<MaskSweep>> {
            frame.quads.iter().map(|quad| quad.mask.clone()).collect()
        };
        let mask4 = |sweep, captured| {
            Some(MaskSweep {
                file: Some("data/picture/mask/mask4.png".to_owned()),
                sweep,
                captured,
            })
        };
        assert_eq!(
            sweeps(&pc_frames[0]),
            [None, mask4(247, None), mask4(247, None)]
        );
        assert_eq!(
            sweeps(&marie_frames[1]),
            [None, mask4(247, Some(0)), mask4(240, Some(0))]
        );
        assert_eq!(
            diff_frame(&pc_frames[0], &marie_frames[1]),
            ["transition 1: mask sweep 240 vs PC 247: -7"]
        );
    }

    /// `r_6_6_i`'s change at 126,066 ms (frame 3782) under times that start at 126,302: marie's list holds no capture
    /// of that change, only the one an earlier change took (54,250 ms, `rotate2`). The draw's mask is unknown, not the
    /// earlier change's.
    #[test]
    fn a_change_whose_capture_is_not_recorded_has_an_unknown_mask() {
        let marie = write(
            "marie-stale-mask.jsonl",
            &[
                r#"{"ev":"dl_quad","frame":10,"order":0,"target":"capture:0","dest":[0,0,1280,720],"src":[0,0,1,1],"texture":"mask:data/picture/mask/rotate2.png","fill":"0xffffffff","blend":[1,1,2,1],"program":"red_as_alpha"}"#,
                r#"{"ev":"dl_frame","frame":10,"ms":333,"quads":1}"#,
                r#"{"ev":"dl_quad","frame":11,"order":0,"target":"display","dest":[0,0,1280,720],"src":[0,0,1,1],"texture":"capture:0","fill":"0xffffffff","blend":[1,1,4,1],"program":["mask_weight",200]}"#,
                r#"{"ev":"dl_frame","frame":11,"ms":366,"quads":1}"#,
                r#"{"ev":"dl_quad","frame":40,"order":0,"target":"display","dest":[0,0,1280,720],"src":[0,0,1,1],"texture":"capture:0","fill":"0xffffffff","blend":[1,1,4,1],"program":["mask_weight",100]}"#,
                r#"{"ev":"dl_frame","frame":40,"ms":1333,"quads":1}"#,
            ],
        );
        let mut frames = read_marie(&marie).unwrap_or_default();
        forget_stale_masks(&mut frames, &[10, 30]);
        let files: Vec<_> = frames
            .iter()
            .flat_map(|frame| &frame.quads)
            .filter_map(|quad| quad.mask.as_ref())
            .map(|mask| (mask.file.as_deref(), mask.captured))
            .collect();
        assert_eq!(
            files,
            [
                (Some("data/picture/mask/rotate2.png"), Some(10)),
                (None, None)
            ]
        );
        let pc = MaskSweep {
            file: Some("data/picture/mask/center1.png".to_owned()),
            sweep: 100,
            captured: None,
        };
        let stale = frames[2].quads[0].mask.as_ref();
        assert_eq!(
            compare_masks(Some(&pc), stale),
            [(
                Field::Other,
                "mask unknown vs PC data/picture/mask/center1.png".to_owned()
            )]
        );
    }

    /// A logo at window alpha 0.01 under the PC's later clock, anchored on the script calls both runs made: the
    /// picture's colour comes from its window, and the frames after the dialog's `setFocus`, `showLogo` and
    /// `_ms_clear` keep their distance from those calls, from the exact time of the call's frame (frame 226's
    /// 7,533.333 ms, not the trace's whole 7533). The close's `setFocus NULL` is no anchor.
    #[test]
    fn a_transition_compares_at_its_frame_s_effect_clock() {
        let pc = write(
            "pc-effect-clock.jsonl",
            &[
                r#"{"ev":"mask_tick","frame":0,"ms":1016,"clock":1000,"start":1000,"time":1,"progress":0}"#,
                r#"{"ev":"dl_draw","frame":0,"order":1,"call":"clear","ret":"0x517106","stack":["0x62bb4d"],"rect":null,"color":"0xff000000"}"#,
                r#"{"ev":"dl_draw","frame":0,"order":2,"call":"dpup","ret":"0x510352","class":"EFFECT_overlap","fvf":"0x102","blend":[1,5,6,1],"stage0":[4,2,3,4,2,3],"tfactor":"0xffffffff","v":[[0,0,0,0,0],[1280,720,0,1,1]]}"#,
                r#"{"ev":"dl_frame","frame":0,"ms":1016}"#,
            ],
        );
        let marie = write(
            "marie-effect-clock.jsonl",
            &[
                r#"{"ev":"dl_clear","frame":0,"target":"display","color":"0xff000000","rect":null}"#,
                r#"{"ev":"dl_quad","frame":0,"order":0,"target":"display","dest":[0,0,1280,720],"src":[0,0,1,1],"texture":"capture:0","fill":"0xffffffff","blend":[1,5,6,1]}"#,
                r#"{"ev":"dl_frame","frame":0,"ms":0,"quads":1}"#,
                r#"{"ev":"dl_clear","frame":1,"target":"display","color":"0xff000000","rect":null}"#,
                r#"{"ev":"dl_quad","frame":1,"order":0,"target":"display","dest":[0,0,1280,720],"src":[0,0,1,1],"texture":"capture:0","fill":"0xfbffffff","blend":[1,5,6,1]}"#,
                r#"{"ev":"dl_frame","frame":1,"ms":16,"quads":1}"#,
            ],
        );
        let PcRun {
            frames: pc_frames, ..
        } = read_pc(&pc).unwrap_or_default();
        let marie_frames = read_marie(&marie).unwrap_or_default();
        assert_eq!(pc_frames[0].effect_us, Some(1_000_000));
        let compared = findings(
            &pc_frames,
            &marie_frames,
            &[],
            &[(0, 16_000, String::new())],
        );
        let texts: Vec<&str> = compared
            .findings
            .iter()
            .map(|finding| finding.text.as_str())
            .collect();
        assert_eq!(texts, Vec::<&str>::new());
    }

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

    /// layer-camera-17: a `<cg>`'s PC frames from its apply to its first mask tick are load (the new picture's tiles
    /// decode), but for those after its window hide's tween build, and never pair.
    #[test]
    fn a_cg_s_frames_before_its_first_tick_are_load_but_its_hide() {
        let marie = write(
            "marie-cg-load.jsonl",
            &[
                r#"{"ev":"dl_frame","frame":0,"ms":0,"quads":0}"#,
                r#"{"ev":"dl_frame","frame":1,"ms":1000,"quads":0}"#,
                r#"{"ev":"dl_frame","frame":2,"ms":2000,"quads":0}"#,
            ],
        );
        let trace = write(
            "trace-cg-load.jsonl",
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
                "pc-cg-load.jsonl",
                &[
                    r#"{"ev":"script_call","name":"run"}"#,
                    r#"{"ev":"dl_frame","frame":0,"ms":5000}"#,
                    r#"{"ev":"cg_apply","frame":1,"ms":5010,"point":"enter"}"#,
                    r#"{"ev":"dl_picture","frame":1,"name":"EFFECT$"}"#,
                    r#"{"ev":"tween_build","frame":1,"ms":5020,"target":"0x2","window":"0x1"}"#,
                    r#"{"ev":"dl_frame","frame":1,"ms":5100}"#,
                    r#"{"ev":"dl_picture","frame":2,"name":"data\\picture\\bg\\bg_01.dzi"}"#,
                    r#"{"ev":"dl_frame","frame":2,"ms":5200}"#,
                    r#"{"ev":"mask_tick","frame":3,"ms":5300,"start":5290,"progress":0}"#,
                    r#"{"ev":"dl_frame","frame":3,"ms":5300}"#,
                ]
            ),
            [main(0, 0), main(3, 300_000)]
        );
        assert_eq!(
            pairs(
                "pc-cg-hide.jsonl",
                &[
                    r#"{"ev":"script_call","name":"run"}"#,
                    r#"{"ev":"dl_frame","frame":0,"ms":5000}"#,
                    r#"{"ev":"cg_apply","frame":1,"ms":5010,"point":"enter"}"#,
                    r#"{"ev":"dl_frame","frame":1,"ms":5100}"#,
                    r#"{"ev":"tween_build","frame":2,"ms":5110,"target":"0x1","window":"0x1"}"#,
                    r#"{"ev":"dl_frame","frame":2,"ms":5200}"#,
                    r#"{"ev":"mask_tick","frame":3,"ms":5300,"start":5290,"progress":0}"#,
                    r#"{"ev":"dl_frame","frame":3,"ms":5300}"#,
                ]
            ),
            [main(0, 0), main(2, 200_000), main(3, 300_000)]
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
            shown(&marie_frames, &pc_frames[*index], *us, picture, false)
                .map_or_else(Vec::new, |theirs| diff_frame(&pc_frames[*index], &theirs))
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

    #[test]
    fn picture_findings_compare_the_filter_by_name_and_amount() {
        let pc = write(
            "pc-filter.jsonl",
            &[
                r#"{"ev":"dl_picture","frame":0,"name":"data\\picture\\bg\\a.dzi@inv 100","tex":"0x7"}"#,
                r#"{"ev":"dl_window","frame":0,"window":"0x9","class":"Sprite3D","alpha":1.0,"color":"0xffffffff"}"#,
                r#"{"ev":"dl_draw","frame":0,"order":1,"call":"dpup","ret":"0x510352","window":"0x9","tex":"0x7","fvf":"0x102","blend":[1,5,6,1],"v":[[564,328,0,0,0],[716,392,0,1,1]]}"#,
                r#"{"ev":"dl_frame","frame":0,"ms":0}"#,
            ],
        );
        let marie = |name: &str, program: &str| {
            write(
                name,
                &[
                    &format!(
                        r#"{{"ev":"dl_quad","frame":0,"order":0,"target":"display","dest":[564,328,716,392],"src":[0,0,1,1],"texture":"dzi:a.dzi#0/0","fill":"0xffffffff","blend":[1,5,6,1],"program":{program}}}"#
                    ),
                    r#"{"ev":"dl_frame","frame":0,"ms":0,"quads":1}"#,
                ],
            )
        };
        let findings = |program: &str| {
            let Loaded {
                pc: pc_frames,
                marie: marie_frames,
                ..
            } = load(&pc, &marie("marie-filter.jsonl", program), None, false).unwrap_or_default();
            diff_frame(&pc_frames[0], &marie_frames[0])
        };
        assert_eq!(
            findings(r#"["filtered","inv",255,false]"#),
            Vec::<String>::new()
        );
        assert_eq!(
            findings(r#"["filtered","inv",127,false]"#),
            ["picture 0 (dzi:a.dzi#0): filter inv 50 vs PC inv 100"]
        );
        assert_eq!(
            findings(r#"["filtered","col",51,[127,63,64],false]"#),
            ["picture 0 (dzi:a.dzi#0): filter col darkslategray 20 vs PC inv 100"]
        );
        assert_eq!(
            findings(r#""texture""#),
            ["picture 0 (dzi:a.dzi#0): filter none vs PC inv 100"]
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

    /// A `<layer>` tag anchors its tween at its own time on each side: the PC holds the script 150 ms on the first tag
    /// while it decodes the picture, marie runs both in one frame, and the frames after the second keep their time
    /// since it. The PC's `<layer>` a `<char>` makes pairs with nothing.
    #[test]
    fn layer_tags_anchor_their_tweens() {
        let pc = write(
            "pc-layer.jsonl",
            &[
                r#"{"ev":"script_call","name":"run"}"#,
                r#"{"ev":"dl_frame","frame":0,"ms":5000}"#,
                r#"{"ev":"tag","source":"log","text":"<layer parent='chara' type='char' id='ke' char-src='ke a' wipe-src='' opacity='1'>"}"#,
                r#"{"ev":"tag","source":"native","text":"<layer id='03' scale='5' src='75_d'>"}"#,
                r#"{"ev":"tag","source":"log","text":"<layer id='03' scale='5' src='75_d'>"}"#,
                r#"{"ev":"dl_frame","frame":1,"ms":5100}"#,
                r#"{"ev":"dl_frame","frame":2,"ms":5150}"#,
                r#"{"ev":"tag","source":"log","text":"<layer id='03' scale='1' time='150ms'>"}"#,
                r#"{"ev":"tween_build","ms":5160}"#,
                r#"{"ev":"dl_frame","frame":3,"ms":5160}"#,
                r#"{"ev":"dl_frame","frame":4,"ms":5260}"#,
            ],
        );
        let marie = write(
            "marie-layer.jsonl",
            &[
                r#"{"ev":"dl_frame","frame":0,"ms":0,"quads":0}"#,
                r#"{"ev":"dl_frame","frame":1,"ms":2000,"quads":0}"#,
                r#"{"ev":"dl_frame","frame":2,"ms":2100,"quads":0}"#,
            ],
        );
        let trace = write(
            "trace-layer.jsonl",
            &[
                r#"{"v":1,"producer":"marie","start":"label:main"}"#,
                r#"{"seq":0,"t":0,"f":0,"k":"label","name":"main"}"#,
                r#"{"seq":1,"t":0,"f":0,"k":"call","name":"run"}"#,
                r#"{"seq":2,"t":2000,"f":60,"k":"tag","name":"layer","attrs":{"src":"75_d","id":"03","scale":"5"}}"#,
                r#"{"seq":3,"t":2000,"f":60,"k":"tag","name":"layer","attrs":{"id":"03","time":"150ms","scale":"1"}}"#,
            ],
        );
        let Loaded {
            pc: pc_frames,
            marie: marie_frames,
            anchors,
        } = load(&pc, &marie, Some(&trace), false).unwrap_or_default();
        assert_eq!(
            anchors
                .iter()
                .map(|anchor| (anchor.pc_us, anchor.marie_us))
                .collect::<Vec<_>>(),
            [
                (5_000_000, 0),
                (5_100_000, 2_000_000),
                (5_160_000, 2_000_000)
            ]
        );
        let pairs = aligned(&pc_frames, &marie_frames, &anchors, None).unwrap_or_default();
        assert_eq!(
            pairs,
            [
                (0, 0, "main".to_owned()),
                (3, 2_000_000, "main".to_owned()),
                (4, 2_100_000, "main".to_owned())
            ]
        );
    }

    /// A `<layer>` tween starts at the `now` of the frame presented before its tag, not at that frame's `clock`: behind
    /// a picture load the frame latches `now` 17 ms after `clock`. A `<layer>` tag with no `time` keeps the `clock`.
    #[test]
    fn layer_tweens_start_at_the_last_frames_now() {
        let pc = write(
            "pc-layer-now.jsonl",
            &[
                r#"{"ev":"dl_frame","frame":0,"ms":5000,"clock":4990,"now":3990}"#,
                r#"{"ev":"dl_frame","frame":1,"ms":5020,"clock":5000,"now":4000}"#,
                r#"{"ev":"tag","source":"log","text":"<layer id='03' scale='5' rotate='20'>"}"#,
                r#"{"ev":"dl_frame","frame":2,"ms":5050,"clock":5020,"now":4037}"#,
                r#"{"ev":"tag","source":"log","text":"<layer id='03' rotate='0' scale='1' time='150ms'>"}"#,
                r#"{"ev":"dl_frame","frame":3,"ms":5060,"clock":5050,"now":4050}"#,
                r#"{"ev":"dl_frame","frame":4,"ms":5080,"clock":5060,"now":4060}"#,
            ],
        );
        let PcRun { calls, .. } = read_pc(&pc).unwrap_or_default();
        assert_eq!(
            calls
                .iter()
                .map(|call| (call.name.as_str(), call.us))
                .collect::<Vec<_>>(),
            [
                ("<layer id=03 rotate=20 scale=5>", 5_000_000),
                ("<layer id=03 rotate=0 scale=1 time=150ms>", 5_037_000)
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

    /// marie's tiles of a picture turned 30 degrees, its bottom 100 texel rows transparent (no tile): they join into the
    /// whole picture's corners and pair with the PC's one turned quad; a PC corner 1 px off is a corners finding, and a
    /// tile off the picture's map does not merge.
    #[test]
    fn turned_tiles_join_into_the_whole_picture_and_compare_by_corners() {
        let (sin, cos) = 30f64.to_radians().sin_cos();
        let at = |x: f64, y: f64| {
            [
                0.8f64.mul_add(x.mul_add(cos, -(y * sin)), 300.0),
                0.8f64.mul_add(x.mul_add(sin, y * cos), 100.0),
            ]
        };
        let tile = |[left, top, right, bottom]: [f64; 4], shift: f64| {
            let corners = [
                at(left, top),
                at(left, bottom),
                at(right, top),
                at(right, bottom),
            ]
            .map(|[x, y]| format!("[{},{y}]", x + shift))
            .join(",");
            let [l, t] = at(left, top);
            let [r, b] = at(right, bottom);
            format!(
                r#"{{"ev":"dl_quad","frame":0,"order":0,"target":"display","dest":[{l},{t},{r},{b}],"corners":[{corners}],"picture":{{"texels":[{left},{top},{right},{bottom}],"size":[512,500],"pitch":256,"empty":[]}},"src":[0,0,1,1],"texture":"dzi:a/p.dzi#0/cut-0_0","fill":"0xffffffff","blend":[1,5,6,1]}}"#
            )
        };
        let cells = [
            [0.0, 0.0, 256.0, 256.0],
            [256.0, 0.0, 512.0, 256.0],
            [0.0, 256.0, 256.0, 400.0],
            [256.0, 256.0, 512.0, 400.0],
        ];
        let frame = r#"{"ev":"dl_frame","frame":0,"ms":0,"quads":4}"#.to_owned();
        let mut lines: Vec<String> = cells.iter().map(|cell| tile(*cell, 0.0)).collect();
        lines.push(frame.clone());
        lines.extend(
            cells
                .iter()
                .enumerate()
                .map(|(index, cell)| tile(*cell, if index == 3 { 3.0 } else { 0.0 })),
        );
        lines.push(frame);
        let marie = write(
            "marie-turned.jsonl",
            &lines.iter().map(String::as_str).collect::<Vec<_>>(),
        );
        let pc_draw = |nudge: f64| {
            let [[x0, y0], [x1, y1], [x2, y2], [x3, y3]] = [
                at(0.0, 0.0),
                at(512.0, 0.0),
                at(512.0, 500.0),
                at(0.0, 500.0),
            ];
            let x2 = x2 + nudge;
            format!(
                r#"{{"ev":"dl_draw","frame":0,"order":1,"call":"dpup","ret":"0x510352","fvf":"0x102","blend":[1,5,6,1],"texture":"dzi:a/p.dzi#0","v":[[{x0},{y0},0,0.001,0.001],[{x1},{y1},0,1.001,0.001],[{x2},{y2},0,1.001,1.001],[{x3},{y3},0,0.001,1.001]]}}"#
            )
        };
        let pc = |name: &str, nudge: f64| {
            let lines = [
                pc_draw(nudge),
                r#"{"ev":"dl_frame","frame":0,"ms":1000}"#.to_owned(),
            ];
            let path = write(name, &lines.iter().map(String::as_str).collect::<Vec<_>>());
            read_pc(&path).unwrap_or_default().frames.remove(0)
        };
        let marie_frames = read_marie(&marie).unwrap_or_default();

        assert_eq!(
            diff_frame(&pc("pc-turned.jsonl", 0.0), &marie_frames[0]),
            Vec::<String>::new()
        );
        let nudged = diff_frame(&pc("pc-turned-nudged.jsonl", 1.0), &marie_frames[0]);
        assert_eq!(nudged.len(), 1);
        assert!(
            nudged[0].starts_with("picture 0 (dzi:a/p.dzi#0): corners "),
            "{nudged:?}"
        );
        assert!(nudged[0].contains("up to 1.00"), "{nudged:?}");
        assert_eq!(
            marie_frames[1].unmerged,
            ["dzi:a/p.dzi#0".to_owned()],
            "a tile 3 px off the map stays per tile"
        );
    }

    /// An upright picture whose bottom rows are fully transparent, so marie draws no tile there: the joined quad still
    /// reaches the picture's full height, as the PC's does.
    #[test]
    fn tiles_join_to_the_pictures_full_size() {
        let marie = write(
            "marie-full-size.jsonl",
            &[
                r#"{"ev":"dl_quad","frame":0,"order":0,"target":"display","dest":[0,0,204.8,204.8],"corners":[[0,0],[0,204.8],[204.8,0],[204.8,204.8]],"picture":{"texels":[0,0,256,256],"size":[256,448],"pitch":256,"empty":[1]},"src":[0,0,1,1],"texture":"dzi:a/q.dzi#0/cut-0_0","fill":"0xffffffff","blend":[1,5,6,1]}"#,
                r#"{"ev":"dl_frame","frame":0,"ms":0,"quads":1}"#,
            ],
        );
        let frames = read_marie(&marie).unwrap_or_default();
        let quad = &frames[0].quads[0];
        assert_eq!(quad.texture.as_deref(), Some("dzi:a/q.dzi#0"));
        assert_eq!(quad.dest, Some([0.0, 0.0, 204.800_781_25, 358.398_437_5]));
    }

    /// A 2x2-cell picture whose bottom-right cell is empty in the source: marie drawing the other three cells matches the
    /// PC's one quad; marie leaving out the bottom-left cell too, which is not empty, is a finding though the joined
    /// quad still spans the whole picture. Moved down so that cell lies below the display, marie culls it: no finding.
    #[test]
    fn a_missing_cell_that_is_not_empty_is_a_finding() {
        let tile_at = |column: u32, row: u32, down: u32| {
            let [left, top] = [column, row].map(|at| at * 256);
            let [right, bottom] = [left + 256, top + 256];
            let [y0, y1] = [top + down, bottom + down];
            format!(
                r#"{{"ev":"dl_quad","frame":0,"order":0,"target":"display","dest":[{left},{y0},{right},{y1}],"corners":[[{left},{y0}],[{left},{y1}],[{right},{y0}],[{right},{y1}]],"picture":{{"texels":[{left},{top},{right},{bottom}],"size":[512,512],"pitch":256,"empty":[3]}},"src":[0,0,1,1],"texture":"dzi:a/h.dzi#0/cut-{column}_{row}","fill":"0xffffffff","blend":[1,5,6,1]}}"#
            )
        };
        let tile = |column: u32, row: u32| tile_at(column, row, 0);
        let frame =
            |quads: usize| format!(r#"{{"ev":"dl_frame","frame":0,"ms":0,"quads":{quads}}}"#);
        let lines = [
            tile(0, 0),
            tile(1, 0),
            tile(0, 1),
            frame(3),
            tile(0, 0),
            tile(1, 0),
            frame(2),
            tile_at(0, 0, 500),
            tile_at(1, 0, 500),
            frame(2),
        ];
        let marie = write(
            "marie-hole.jsonl",
            &lines.iter().map(String::as_str).collect::<Vec<_>>(),
        );
        let pc = write(
            "pc-hole.jsonl",
            &[
                r#"{"ev":"dl_draw","frame":0,"order":1,"call":"dpup","ret":"0x510352","fvf":"0x102","blend":[1,5,6,1],"texture":"dzi:a/h.dzi#0","v":[[0,0,0,0.001,0.001],[512,0,0,1.001,0.001],[512,512,0,1.001,1.001],[0,512,0,0.001,1.001]]}"#,
                r#"{"ev":"dl_frame","frame":0,"ms":1000}"#,
            ],
        );
        let pc = read_pc(&pc).unwrap_or_default().frames.remove(0);
        let marie = read_marie(&marie).unwrap_or_default();

        assert_eq!(diff_frame(&pc, &marie[0]), Vec::<String>::new());
        assert_eq!(
            diff_frame(&pc, &marie[1]),
            [
                "picture: dzi:a/h.dzi#0 draws no tile for cells [2], which are not empty in the source"
            ]
        );
        assert_eq!(marie[2].missing, []);
    }

    /// A character's base and expression tiles with its transparent cells missing, then one file's two pictures
    /// drawn back to back: each merges into its picture's quad. An expression tile shifted 3 px off the grid does not.
    #[test]
    fn dzi_pictures_with_missing_cells_merge_and_a_shifted_tile_does_not() {
        let tile = |name: &str, dest: [f64; 4]| {
            format!(
                r#"{{"ev":"dl_quad","frame":0,"order":0,"target":"display","dest":{dest:?},"src":[0,0,1,1],"texture":"dzi:a/{name}","fill":"0xffffffff","blend":[1,5,6,1]}}"#
            )
        };
        let cell = |column: f64, row: f64, width: f64| {
            let (x, y) = (
                column.mul_add(204.8, 236.800_02),
                row.mul_add(204.8, -24.000_015),
            );
            [x, y, x + width, y + 204.8]
        };
        let character = |shift: f64| {
            vec![
                tile("chara.dzi#0/face-1", cell(1.0, 0.0, 204.8)),
                tile("chara.dzi#0/face-2", cell(2.0, 0.0, 204.8)),
                tile("chara.dzi#0/body-5", cell(1.0, 1.0, 204.8)),
                tile("chara.dzi#0/face-6", {
                    let [l, t, r, b] = cell(2.0, 1.0, 204.8);
                    [l + shift, t, r + shift, b]
                }),
                tile("chara.dzi#0/body-8", cell(0.0, 2.0, 204.8)),
                tile("chara.dzi#0/body-9", cell(1.0, 2.0, 204.8)),
                tile("chara.dzi#0/body-10", cell(2.0, 2.0, 204.8)),
                tile("chara.dzi#0/body-11", cell(3.0, 2.0, 167.2)),
            ]
        };
        let option = |top: f64| {
            (0..4).map(move |column| {
                let left = f64::from(column).mul_add(256.0, 171.25);
                let right = if column == 3 { 1107.25 } else { left + 256.0 };
                tile(
                    &format!("select.dzi#0/normal-{column}"),
                    [left, top, right, top + 72.0],
                )
            })
        };
        let marie = |shift: f64, name: &str| {
            let mut lines = character(shift);
            lines.extend(option(363.0));
            lines.extend(option(435.5));
            lines.push(r#"{"ev":"dl_frame","frame":0,"ms":0,"quads":16}"#.to_owned());
            let path = write(name, &lines.iter().map(String::as_str).collect::<Vec<_>>());
            read_marie(&path).unwrap_or_default().swap_remove(0)
        };

        let merged = marie(0.0, "marie-cells.jsonl");
        let quads: Vec<(Option<&str>, Option<[f64; 4]>)> = merged
            .quads
            .iter()
            .map(|quad| (quad.texture.as_deref(), quad.dest))
            .collect();
        assert_eq!(
            quads,
            [
                (
                    Some("dzi:a/chara.dzi#0"),
                    Some([236.800_781_25, -24.0, 1_018.398_437_5, 590.398_437_5])
                ),
                (
                    Some("dzi:a/select.dzi#0"),
                    Some([171.25, 363.0, 1107.25, 435.0])
                ),
                (
                    Some("dzi:a/select.dzi#0"),
                    Some([171.25, 435.5, 1107.25, 507.5])
                ),
            ]
        );
        assert_eq!(merged.unmerged, Vec::<String>::new());

        let shifted = marie(3.0, "marie-shifted.jsonl");
        assert_eq!(shifted.unmerged, ["dzi:a/chara.dzi#0"]);
        assert_eq!(shifted.quads.len(), 8 + 2);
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
            paired_times(&frames, &aligned, &[], &[]),
            [
                "4", "5", "6", "15@4", "16@5", "17@6", "34@15@4", "35@16@5", "36@17@6"
            ],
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

    /// cut01's fade after the PC's tween passes stop logging (window-fade-17, frame 1695: `clock` 127291333, Present
    /// 127291353, alpha fits the clock plus the pass lag): a frame with no tween pass is at its clock plus the lag
    /// (3 ms, from frame 1), not its Present ms.
    #[test]
    fn frames_without_a_tween_pass_take_their_clock() {
        let pc = write(
            "pc-clock-frames.jsonl",
            &[
                r#"{"ev":"tween_tick","frame":1,"ms":1003,"base":1000,"now":3}"#,
                r#"{"ev":"dl_frame","frame":1,"ms":1005,"clock":1000,"now":100}"#,
                r#"{"ev":"dl_frame","frame":2,"ms":1040,"clock":1020,"now":120}"#,
            ],
        );
        let PcRun { frames, .. } = read_pc(&pc).unwrap_or_default();
        let times: Vec<i64> = frames.iter().map(|frame| frame.us).collect();
        assert_eq!(times, [1_003_000, 1_023_000]);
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
    /// frame 1). Each frame's reveal time is its `now` on the median origin around it, the lag added: frame 3's `now`
    /// latched 2 ms off its clock, and `--times` names it as the fourth value. Frames 2 and 3 have no tween pass, so
    /// each is at its clock plus the lag.
    #[test]
    fn calls_after_a_present_take_the_last_frames_clock() {
        let pc = write(
            "pc-stale-clock.jsonl",
            &[
                r#"{"ev":"tween_tick","frame":1,"ms":1003,"base":1000,"now":3}"#,
                r#"{"ev":"dl_frame","frame":1,"ms":1005,"clock":1000,"now":100}"#,
                r#"{"ev":"dl_frame","frame":2,"ms":1025,"clock":1020,"now":122}"#,
                r#"{"ev":"script_call","name":"_ms_out"}"#,
                r#"{"ev":"dl_frame","frame":3,"ms":1125,"clock":1120,"now":218}"#,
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
        let times: Vec<i64> = frames.iter().map(|frame| frame.us).collect();
        assert_eq!(times, [1_003_000, 1_023_000, 1_123_000]);
        let reveals: Vec<Option<i64>> = frames.iter().map(|frame| frame.reveal_us).collect();
        assert_eq!(reveals, [Some(1_003_000), Some(1_025_000), Some(1_121_000)]);

        let aligned = [
            (0, 5_000, String::new()),
            (1, 25_000, String::new()),
            (2, 125_000, String::new()),
        ];
        assert_eq!(
            paired_times(&frames, &aligned, &[], &[]),
            [
                "4",
                "5",
                "6",
                "24@4",
                "25@5",
                "26@6",
                "124@24@4@122",
                "125@25@5@123",
                "126@26@6@124"
            ],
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

    /// A window show's fade end starts only the segment after it (page-reveal-3, choice-4 run 1 frames 4062-4064,
    /// clock scale 4): page 531 latched its start on frame 4063, whose pass was past a show fade that ended 307 s
    /// before, and frame 4062 had no pass, so the stale end started the segment there; marie's records drew none of
    /// pages 527 and 531 (`r_1_1_b`: 364 glyph lines only on the PC). The segment starts at its `_ms_out`, and a marie
    /// page a glyph behind there is still reported.
    #[test]
    fn a_window_shows_fade_end_starts_only_the_next_segment() {
        let pc = write(
            "pc-stale-fade-end.jsonl",
            &[
                r#"{"ev":"tween_build","frame":1,"ms":3035485,"target":"0x4133358","start":0,"end":300,"window":"0x4133358"}"#,
                r#"{"ev":"tween_tick","frame":1,"ms":3035486,"base":3035485,"now":1}"#,
                r#"{"ev":"dl_frame","frame":1,"ms":3035490,"clock":3035485,"now":436000}"#,
                r#"{"ev":"tween_tick","frame":2,"ms":3035790,"base":3035485,"now":305}"#,
                r#"{"ev":"dl_frame","frame":2,"ms":3035795,"clock":3035788,"now":436303}"#,
                r#"{"ev":"text_speed","frame":3,"ms":3035800,"now":436310,"start":436303}"#,
                r#"{"ev":"dl_frame","frame":3,"ms":3035810,"clock":3035800,"now":436310}"#,
                r#"{"ev":"dl_frame","frame":4062,"ms":3343161,"clock":3343049,"now":750064}"#,
                r#"{"ev":"tween_build","frame":4063,"ms":3343161,"target":"0x1ddf7b8","start":0,"end":1000,"window":"0x41329c0"}"#,
                r#"{"ev":"tween_tick","frame":4063,"ms":3343165,"base":3343161,"now":4}"#,
                r#"{"ev":"dl_frame","frame":4063,"ms":3343293,"clock":3343161,"now":750176}"#,
                r#"{"ev":"script_call","name":"_ms_out"}"#,
                r#"{"ev":"text_speed","frame":4064,"ms":3343421,"now":750432,"start":750176}"#,
                r#"{"ev":"tween_tick","frame":4064,"ms":3343421,"base":3343161,"now":260}"#,
                r#"{"ev":"dl_frame","frame":4064,"ms":3343449,"clock":3343293,"now":750432}"#,
            ],
        );
        let PcRun { frames, calls, .. } = read_pc(&pc).unwrap_or_default();
        let out = calls.iter().find(|call| call.name == "_ms_out");
        assert_eq!(out.map(|call| call.us), Some(3_343_165_000));
        let reveals: Vec<Option<i64>> = frames.iter().map(|frame| frame.reveal_us).collect();
        assert_eq!(
            reveals[4..],
            [Some(3_343_165_000), Some(3_343_421_000)],
            "the page reveals from its call, not from the old show's end"
        );

        let pc_frame = Frame {
            us: 3_343_421_000,
            quads: vec![glyph(0xff)],
            ..Frame::default()
        };
        let behind = [frame(3_343_421_000, glyph(0x00))];
        let (_, ordinary) = within_and_ordinary(std::slice::from_ref(&pc_frame), &behind);
        assert_eq!(ordinary.len(), 1, "{ordinary:?}");
    }

    /// The page at 57.33 s (window-fade-20, window-fade-11 run 1 frames 2055-2059): frame 2057 is inside the window
    /// show fade (pass `now` 299 of 300) and draws no glyph, its `now` 79932 7 ms before the segment's start 79939,
    /// which frame 2058 latches. Its reveal is the fade's end less those 7 ms, before marie's page starts, not the
    /// median origin's 1 ms into the page. A glyph marie draws there is still reported.
    #[test]
    fn frames_in_a_window_show_reveal_before_the_segment() {
        let pc = write(
            "pc-show-frames.jsonl",
            &[
                r#"{"ev":"tween_build","frame":2055,"ms":127302730,"target":"0x4133358","start":1,"end":300,"window":"0x4133358"}"#,
                r#"{"ev":"tween_tick","frame":2055,"ms":127302731,"base":127302729,"now":2}"#,
                r#"{"ev":"dl_frame","frame":2055,"ms":127302735,"clock":127302728,"now":79631}"#,
                r#"{"ev":"tween_tick","frame":2057,"ms":127303029,"base":127302729,"now":299}"#,
                r#"{"ev":"dl_frame","frame":2057,"ms":127303035,"clock":127303026,"now":79932}"#,
                r#"{"ev":"tween_tick","frame":2058,"ms":127303042,"base":127302729,"now":313}"#,
                r#"{"ev":"dl_frame","frame":2058,"ms":127303047,"clock":127303039,"now":79939}"#,
                r#"{"ev":"text_speed","frame":2059,"ms":127303050,"now":79950,"start":79939}"#,
                r#"{"ev":"tween_tick","frame":2059,"ms":127303053,"base":127302729,"now":324}"#,
                r#"{"ev":"dl_frame","frame":2059,"ms":127303058,"clock":127303050,"now":79950}"#,
            ],
        );
        let PcRun { frames, .. } = read_pc(&pc).unwrap_or_default();
        let reveals: Vec<Option<i64>> = frames.iter().map(|frame| frame.reveal_us).collect();
        assert_eq!(
            reveals,
            [
                Some(127_302_721_000),
                Some(127_303_022_000),
                Some(127_303_029_000),
                Some(127_303_040_000)
            ]
        );

        let show = &frames[1];
        let marie = [frame(show.us, glyph(0x20))];
        let (_, ordinary) = within_and_ordinary(std::slice::from_ref(show), &marie);
        assert_eq!(ordinary.len(), 1, "{ordinary:?}");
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

    /// A page with a speaker (page-reveal, choice-4 run 1 frames 3993-3996, clock scale 4): frame 3994 latches `now`
    /// 736556, the segment's start; `_ms_message` and `_ms_out` run after its Present, and the name plate's fade
    /// builds a fresh tweener at 3329577, 36 ms after that frame's clock, which times both calls there. Frame 3995's
    /// reveal is that call plus `now - start`, 36 ms, where marie, anchored on the call, is 36 ms into her page; on
    /// frame 3994's clock it was 33 ms early, and marie read a glyph behind (`r_1_1_b`: 416 glyph lines). A marie page
    /// truly a glyph behind at that reveal is still reported.
    #[test]
    fn a_segment_whose_call_a_tween_build_times_reveals_from_that_call() {
        let pc = write(
            "pc-plate-build.jsonl",
            &[
                r#"{"ev":"dl_frame","frame":3993,"ms":3329541,"clock":3329505,"now":736524}"#,
                r#"{"ev":"dl_frame","frame":3994,"ms":3329561,"clock":3329541,"now":736556}"#,
                r#"{"ev":"script_call","name":"_ms_message"}"#,
                r#"{"ev":"script_call","name":"_ms_out"}"#,
                r#"{"ev":"tween_build","frame":3995,"ms":3329577,"target":"0x41329e0","start":0,"end":300,"window":"0x41329c0"}"#,
                r#"{"ev":"text_speed","frame":3995,"ms":3329581,"now":736592,"start":736556}"#,
                r#"{"ev":"tween_tick","frame":3995,"ms":3329581,"base":3329577,"now":4}"#,
                r#"{"ev":"dl_frame","frame":3995,"ms":3329597,"clock":3329561,"now":736592}"#,
                r#"{"ev":"tween_tick","frame":3996,"ms":3329601,"base":3329577,"now":24}"#,
                r#"{"ev":"dl_frame","frame":3996,"ms":3329637,"clock":3329597,"now":736612}"#,
            ],
        );
        let PcRun { frames, calls, .. } = read_pc(&pc).unwrap_or_default();
        let out = calls.iter().find(|call| call.name == "_ms_out");
        assert_eq!(out.map(|call| call.us), Some(3_329_577_000));
        let reveals: Vec<Option<i64>> = frames.iter().map(|frame| frame.reveal_us).collect();
        assert_eq!(
            reveals[1..],
            [
                Some(3_329_577_000),
                Some(3_329_613_000),
                Some(3_329_633_000)
            ]
        );

        let pc_frame = Frame {
            us: 3_329_613_000,
            quads: vec![glyph(0x80)],
            ..Frame::default()
        };
        let late = [frame(3_329_613_000, glyph(0x00))];
        let (_, ordinary) = within_and_ordinary(std::slice::from_ref(&pc_frame), &late);
        assert_eq!(ordinary.len(), 1, "{ordinary:?}");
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

    /// One PC frame of a character's change: old drawn onto the screen, new into `OL3D_0$`, the slot's quad at p 0x7a;
    /// `old` None leaves the old out (a leave of `new` None, an entrance of `old` None).
    fn pc_crossfade(name: &str, old: bool, new: bool) -> Frame {
        let mut lines = vec![
            r#"{"ev":"dl_picture","frame":0,"tex":"0x1","name":"data\\picture\\chara\\a.dzi"}"#,
            r#"{"ev":"dl_picture","frame":0,"tex":"0x2","name":"data\\picture\\chara\\b.dzi"}"#,
            r#"{"ev":"dl_picture","frame":0,"tex":"0x3","name":"OL3D_0$"}"#,
        ];
        if old {
            lines.push(r#"{"ev":"dl_draw","frame":0,"order":1,"call":"dpup","ret":"0x510352","class":"Sprite3D","tex":"0x1","stack":["0x62cfd1","0x76f4f0d2","0x621155","0x51d25b","0x51eada"],"fvf":"0x102","blend":[1,5,6,1],"v":[[100,0,0,0,0],[500,720,0,1,1]]}"#);
        }
        if new {
            lines.push(r#"{"ev":"dl_draw","frame":0,"order":2,"call":"dpup","ret":"0x510352","class":"Sprite3D","tex":"0x2","stack":["0x62cfd1","0x76f4f0d2","0x621155","0x51d25b","0x51eb81"],"fvf":"0x102","blend":[1,5,6,1],"v":[[200,0,0,0,0],[600,720,0,1,1]]}"#);
        }
        lines.extend([
            r#"{"ev":"dl_draw","frame":0,"order":3,"call":"dpup","ret":"0x510352","class":"OL3D","tex":"0x3","stack":["0x51ed88"],"fvf":"0x102","blend":[1,5,6,1],"stage0":[4,2,3,4,2,3],"tfactor":"0x7affffff","v":[[100,0,0,0,0],[600,720,0,1,1]]}"#,
            r#"{"ev":"dl_frame","frame":0,"ms":1000}"#,
        ]);
        let PcRun { mut frames, .. } = read_pc(&write(name, &lines)).unwrap_or_default();
        frames.remove(0)
    }

    /// Marie's frame of the change: slot 2 filled with `old` then `new` (each `None` to leave it out), slot 2's quad
    /// over the display at `area`.
    fn marie_crossfade_frame(
        name: &str,
        old: Option<&str>,
        new: Option<&str>,
        area: &str,
    ) -> Frame {
        let old = old.map(|fill| format!(r#"{{"ev":"dl_quad","frame":0,"order":0,"target":"capture:2","dest":[100,0,500,720],"src":[0,0,1,1],"texture":"dzi:data/picture/chara/a.dzi#0/0","fill":"{fill}","blend":[1,2,2,1]}}"#));
        let new = new.map(|fill| format!(r#"{{"ev":"dl_quad","frame":0,"order":1,"target":"capture:2","dest":[200,0,600,720],"src":[0,0,1,1],"texture":"dzi:data/picture/chara/b.dzi#0/0","fill":"{fill}","blend":[1,2,2,1]}}"#));
        let slot = format!(
            r#"{{"ev":"dl_quad","frame":0,"order":2,"target":"display","dest":{area},"src":[0,0,1,1],"texture":"capture:2","fill":"0xffffffff","blend":[1,2,6,1]}}"#
        );
        let lines: Vec<String> = old
            .into_iter()
            .chain(new)
            .chain([
                slot,
                r#"{"ev":"dl_frame","frame":0,"ms":0,"quads":3}"#.to_owned(),
            ])
            .collect();
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        read_marie(&write(name, &lines))
            .unwrap_or_default()
            .remove(0)
    }

    /// The PC's `OL3D` change reads as one crossfade of its old and new pictures at p over its area, as marie's slot 2
    /// does; a wrong p, a missing old picture and a wrong place are each reported.
    #[test]
    fn crossfades_compare_p_pictures_and_area() {
        let pc = pc_crossfade("pc-crossfade.jsonl", true, true);
        assert_eq!(pc.quads.len(), 1);
        assert_eq!(pc.quads[0].kind, Kind::Crossfade);
        let area = "[100,0,600,720]";
        let same = marie_crossfade_frame(
            "marie-crossfade.jsonl",
            Some("0x85ffffff"),
            Some("0x7affffff"),
            area,
        );
        assert_eq!(diff_frame(&pc, &same), Vec::<String>::new());
        let late = marie_crossfade_frame(
            "marie-late.jsonl",
            Some("0x8fffffff"),
            Some("0x70ffffff"),
            area,
        );
        assert_eq!(
            diff_frame(&pc, &late),
            ["crossfade 0: fill 0x70ffffff vs PC 0x7affffff: a-10 r+0 g+0 b+0"]
        );
        let no_old = marie_crossfade_frame("marie-no-old.jsonl", None, Some("0x7affffff"), area);
        assert_eq!(
            diff_frame(&pc, &no_old),
            [
                "picture: only in marie, dzi:data/picture/chara/b.dzi#0/0 at [200.0, 0.0, 600.0, 720.0]",
                "crossfade 0: only on the PC, old data/picture/chara/a.dzi new data/picture/chara/b.dzi at [100.0, 0.0, 600.0, 720.0]",
            ]
        );
        let moved = marie_crossfade_frame(
            "marie-moved.jsonl",
            Some("0x85ffffff"),
            Some("0x7affffff"),
            "[200,0,600,720]",
        );
        assert_eq!(
            diff_frame(&pc, &moved),
            [
                "crossfade 0: dest [200.0, 0.0, 600.0, 720.0] vs PC [100.0, 0.0, 600.0, 720.0]: l+100 t+0 r+0 b+0 px"
            ]
        );
        let old_only =
            marie_crossfade_frame("marie-old-only.jsonl", Some("0x85ffffff"), None, area);
        assert_eq!(old_only.quads[0].kind, Kind::Picture);
    }

    /// A change with one side is that picture at its weight on both sides: the PC's leave shows the old at 1 - p, its
    /// entrance the new at p.
    #[test]
    fn a_one_sided_crossfade_is_its_picture_at_its_weight() {
        let leave = pc_crossfade("pc-leave.jsonl", true, false);
        assert_eq!(leave.quads[0].kind, Kind::Picture);
        assert_eq!(leave.quads[0].fill, Some(0x85ff_ffff));
        assert_eq!(leave.quads[0].dest, Some([100.0, 0.0, 500.0, 720.0]));
        let entrance = pc_crossfade("pc-entrance.jsonl", false, true);
        assert_eq!(entrance.quads[0].fill, Some(0x7aff_ffff));
        let marie = marie_crossfade_frame(
            "marie-leave.jsonl",
            Some("0x85ffffff"),
            None,
            "[100,0,600,720]",
        );
        assert_eq!(diff_frame(&leave, &marie), Vec::<String>::new());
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
            filter: None,
            corners: None,
            cell: None,
            texels: None,
            mask: None,
        };
        assert_eq!(
            compare(&quad(-0.0), &quad(0.0)),
            Vec::<(Field, String)>::new()
        );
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
            filter: None,
            corners: None,
            cell: None,
            texels: None,
            mask: None,
        };
        let pc = quad(-8.906_25);
        assert_eq!(
            compare(&pc, &quad(-8.906_006)),
            Vec::<(Field, String)>::new()
        );
        assert_eq!(
            compare(&pc, &quad(-8.906_25 + 1.0 / 256.0)),
            Vec::<(Field, String)>::new()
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
            filter: None,
            corners: None,
            cell: None,
            texels: None,
            mask: None,
        };
        let pc = quad([0.0, -120.0, 1280.0, 840.0]);
        assert_eq!(
            compare(&pc, &quad([0.0, -2.667, 1280.0, 722.667])),
            Vec::<(Field, String)>::new()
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

    /// marie's VM runs on past `<msgframe visibility=false>` in the hide's frame; the calls after the tag take effect,
    /// and anchor, where the hide's fade ends, as the PC's script resumes there. A call before the tag and one in a later
    /// frame keep their times.
    #[test]
    fn calls_held_through_a_window_hide_anchor_where_they_apply() {
        let marie = write(
            "held-marie.jsonl",
            &[
                r#"{"v":1,"producer":"marie","start":"label:main"}"#,
                r#"{"seq":0,"t":100,"f":3,"k":"label","name":"scene"}"#,
                r#"{"seq":1,"t":100,"f":3,"k":"call","name":"_ms_clear"}"#,
                r#"{"seq":2,"t":100,"f":3,"k":"tag","name":"msgframe","attrs":{"visibility":"false"}}"#,
                r#"{"seq":3,"t":100,"f":3,"k":"tag","name":"ef","attrs":{"src":"shake"}}"#,
                r#"{"seq":4,"t":100,"f":3,"k":"call","name":"MALIE_WAIT"}"#,
                r#"{"seq":5,"t":100,"f":3,"k":"window","start_us":100000,"shown":false}"#,
                r#"{"seq":6,"t":1400,"f":42,"k":"call","name":"_ms_page"}"#,
            ],
        );
        let calls = read_marie_calls(&marie).unwrap_or_default().1;
        assert_eq!(
            calls
                .iter()
                .map(|(name, us, _)| (name.as_str(), *us))
                .collect::<Vec<_>>(),
            [
                ("_ms_clear", 100_000),
                (WINDOW, 100_000),
                ("<ef shake>", 400_000),
                ("MALIE_WAIT", 400_000),
                ("_ms_page", 1_400_000),
            ]
        );
    }

    /// A 0 ms `<cg>` and the masked one after it (layer-camera-20, `r_6_6_i` at 53,900): the PC logs the first's sweep
    /// before its frame's `_ms_clear`, timed at the pass after the tick, and marie after it. Each PC sweep pairs with
    /// marie's in order, the masked change's with marie's masked one.
    #[test]
    fn two_sweeps_in_a_row_pair_in_order() {
        let pc = write(
            "two-sweeps-pc.jsonl",
            &[
                r#"{"ev":"script_call","name":"_ms_out"}"#,
                r#"{"ev":"dl_frame","frame":1,"ms":1000}"#,
                r#"{"ev":"script_call","name":"_ms_clear"}"#,
                r#"{"ev":"mask_tick","frame":2,"ms":1030,"clock":1020,"start":1020,"progress":0}"#,
                r#"{"ev":"tween_tick","frame":2,"ms":1030,"base":1010,"now":5}"#,
                r#"{"ev":"dl_frame","frame":2,"ms":1033}"#,
                r#"{"ev":"tween_build","frame":3,"ms":1050,"target":"0x4","start":0,"end":300,"window":"0x4"}"#,
                r#"{"ev":"dl_frame","frame":3,"ms":1050}"#,
                r#"{"ev":"mask_tick","frame":4,"ms":1370,"clock":1367,"start":1367,"progress":0}"#,
                r#"{"ev":"dl_frame","frame":4,"ms":1370}"#,
                r#"{"ev":"mask_tick","frame":5,"ms":1387,"clock":1384,"start":1367,"progress":0.06}"#,
                r#"{"ev":"dl_frame","frame":5,"ms":1387}"#,
                r#"{"ev":"script_call","name":"MALIE_WAIT"}"#,
                r#"{"ev":"dl_frame","frame":6,"ms":1700}"#,
            ],
        );
        let marie = write(
            "two-sweeps-marie.jsonl",
            &[
                r#"{"v":1,"producer":"marie","start":"label:main"}"#,
                r#"{"seq":0,"t":0,"f":0,"k":"label","name":"scene"}"#,
                r#"{"seq":1,"t":0,"f":0,"k":"call","name":"_ms_out"}"#,
                r#"{"seq":2,"t":33,"f":1,"k":"call","name":"_ms_clear"}"#,
                r#"{"seq":3,"t":33,"f":1,"k":"sweep","start_us":33333}"#,
                r#"{"seq":4,"t":66,"f":2,"k":"window","start_us":66666,"shown":false}"#,
                r#"{"seq":5,"t":66,"f":2,"k":"sweep","start_us":383333}"#,
                r#"{"seq":6,"t":700,"f":21,"k":"call","name":"MALIE_WAIT"}"#,
            ],
        );
        let PcRun {
            calls: pc_calls, ..
        } = read_pc(&pc).unwrap_or_default();
        let found = anchors(&pc_calls, &read_marie_calls(&marie).unwrap_or_default().1);
        let sweeps: Vec<(i64, i64)> = found
            .iter()
            .filter(|anchor| [1_020_000, 1_367_000].contains(&anchor.pc_us))
            .map(|anchor| (anchor.pc_us, anchor.marie_us))
            .collect();
        assert_eq!(sweeps, [(1_020_000, 33_333), (1_367_000, 383_333)]);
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

    /// A call marie delays to its next frame (logo-fix-14: `showLogo` on the PC step at 1,016.7 ms, drawn on frame 31)
    /// carries that step as `start_us`, and anchors there, not at its frame.
    #[test]
    fn call_anchors_on_its_step() {
        let marie = write(
            "step-marie.jsonl",
            &[
                r#"{"v":1,"producer":"marie","start":"label:main"}"#,
                r#"{"seq":0,"t":0,"f":0,"k":"label","name":"main"}"#,
                r#"{"seq":1,"t":0,"f":0,"k":"dialog_call","name":"setFocus"}"#,
                r#"{"seq":2,"t":1033,"f":31,"k":"dialog_call","name":"showLogo","start_us":1016666}"#,
                r#"{"seq":3,"t":7566,"f":227,"k":"call","name":"_ms_clear","start_us":7550000}"#,
            ],
        );
        let calls = read_marie_calls(&marie).unwrap_or_default().1;
        assert_eq!(
            calls.iter().map(|call| call.1).collect::<Vec<_>>(),
            [0, 1_016_666, 7_550_000]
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

    /// A glyph whose fill alpha is `alpha`, for the clock tick tests.
    fn glyph(alpha: u32) -> Quad {
        Quad {
            kind: Kind::Glyph,
            dest: Some([10.0, 20.0, 28.0, 39.0]),
            fill: Some(alpha << 24 | 0x00ff_ffff),
            edge: None,
            blend: None,
            texture: None,
            filter: None,
            corners: None,
            cell: None,
            texels: None,
            mask: None,
        }
    }

    fn frame(us: i64, quad: Quad) -> Frame {
        Frame {
            us,
            quads: vec![quad],
            ..Frame::default()
        }
    }

    /// Marie's records one tick before, at and after each time, a glyph fading in by 2 alpha per ms from 0x10 at
    /// 100 ms, with a record at 102 ms too.
    fn fading(times: &[i64]) -> Vec<Frame> {
        let mut records: Vec<i64> = times
            .iter()
            .flat_map(|&us| [us - CLOCK_TICK, us, us + CLOCK_TICK, us + 2 * CLOCK_TICK])
            .collect();
        records.sort_unstable();
        records.dedup();
        let alpha = |us: i64| u32::try_from(0x10 + 2 * (us - 100_000) / 1000).unwrap_or(0);
        records
            .into_iter()
            .map(|us| frame(us, glyph(alpha(us))))
            .collect()
    }

    fn within_and_ordinary(pc: &[Frame], marie: &[Frame]) -> (Vec<String>, Vec<String>) {
        let pairs: Vec<(usize, i64, String)> = pc
            .iter()
            .enumerate()
            .map(|(index, frame)| (index, frame.us, String::new()))
            .collect();
        let Compared { findings, .. } = findings(pc, marie, &[], &pairs);
        let (within, ordinary): (Vec<Finding>, Vec<Finding>) = findings
            .into_iter()
            .partition(|finding| finding.class == Class::Tick);
        let texts = |list: Vec<Finding>| list.into_iter().map(|finding| finding.text).collect();
        (texts(within), texts(ordinary))
    }

    /// The PC's clock reads whole ms: a fade's value between marie's 1 ms before and 1 ms after is its own class, a
    /// value 2 ms on is an ordinary difference.
    #[test]
    fn a_value_within_the_pcs_clock_tick_is_its_own_class() {
        let marie = fading(&[100_000]);
        let one_ms_on = [frame(100_000, glyph(0x12))];
        assert_eq!(
            within_and_ordinary(&one_ms_on, &marie),
            (
                vec!["glyph 0: fill 0x10ffffff vs PC 0x12ffffff: a-2 r+0 g+0 b+0".to_owned()],
                Vec::new()
            )
        );
        let two_ms_on = [frame(100_000, glyph(0x14))];
        assert_eq!(
            within_and_ordinary(&two_ms_on, &marie),
            (
                Vec::new(),
                vec!["glyph 0: fill 0x10ffffff vs PC 0x14ffffff: a-4 r+0 g+0 b+0".to_owned()]
            )
        );
    }

    /// An alpha that rounds one step off while marie's value holds still is no clock reading: ordinary.
    #[test]
    fn a_rounding_error_no_tick_explains_is_ordinary() {
        let marie = [99_000, 100_000, 101_000].map(|us| frame(us, glyph(0xff)));
        let pc = [frame(100_000, glyph(0xfe))];
        assert_eq!(
            within_and_ordinary(&pc, &marie),
            (
                Vec::new(),
                vec!["glyph 0: fill 0xffffffff vs PC 0xfeffffff: a+1 r+0 g+0 b+0".to_owned()]
            )
        );
    }

    /// A PC 1 ms ahead on every frame of a tween is a steady lead, not its clock: ordinary. One frame of the tween on
    /// marie's value keeps the others in the class.
    #[test]
    fn a_steady_lead_across_a_tween_is_ordinary() {
        let times = [100_000, 133_000, 166_000];
        let marie = fading(&times);
        let alpha = |us: i64| u32::try_from(0x10 + 2 * (us - 100_000) / 1000).unwrap_or(0);
        let ahead: Vec<Frame> = times
            .iter()
            .map(|&us| frame(us, glyph(alpha(us + CLOCK_TICK))))
            .collect();
        let (within, ordinary) = within_and_ordinary(&ahead, &marie);
        assert_eq!((within.len(), ordinary.len()), (0, 3));

        let mut one_on_time = ahead;
        one_on_time[1] = frame(133_000, glyph(alpha(133_000)));
        let (within, ordinary) = within_and_ordinary(&one_on_time, &marie);
        assert_eq!((within.len(), ordinary.len()), (2, 0));
    }

    /// A tick's time that lands on a frame's own time gives way to it.
    #[test]
    fn a_frames_own_time_wins_over_a_tick() {
        let frames = [0, 1_000].map(|us| Frame {
            us,
            ..Frame::default()
        });
        let aligned = [(0, 5_000, String::new()), (1, 6_000, String::new())];
        assert_eq!(
            paired_times(&frames, &aligned, &[], &[]),
            ["4", "5", "6@5", "7@6"]
        );
    }

    /// A picture time needs only marie's scene, so a frame's tick that lands on it keeps its passes and reveal
    /// (window-fade-20, glyph 56 at 49,424.333: the bare picture time 49,423.333 took the place of its tick before).
    #[test]
    fn a_frames_tick_wins_over_a_picture_time() {
        let frames = [0, 1_000, 2_000].map(|us| Frame {
            us,
            reveal_us: Some(us - 500),
            ..Frame::default()
        });
        let aligned = [
            (0, 5_000, String::new()),
            (1, 6_000, String::new()),
            (2, 7_000, String::new()),
        ];
        assert_eq!(
            paired_times(&frames, &aligned, &[8_000], &[]),
            ["4", "5", "6@5", "7@6@5@6.500", "8@7@6@7.500", "9"]
        );
    }

    /// The title's focus glow: the PC's screen (`INVDESTCOLOR`, `ONE`) and marie's (`ONE`, `INVSRCCOLOR`) are one blend;
    /// marie's alpha blend in its place is a finding.
    #[test]
    fn the_two_screen_blends_compare_equal() {
        let pc = write(
            "screen-pc.jsonl",
            &[
                r#"{"ev":"dl_frame","frame":0,"ms":1000,"quads":0}"#,
                r#"{"ev":"dl_draw","frame":1,"order":1,"call":"dpup","ret":"0x510352","fvf":"0x102","blend":[1,10,2,1],"v":[[524,408,0,0,0],[756,408,0,1,0],[756,452,0,1,1],[524,452,0,0,1]]}"#,
                r#"{"ev":"dl_frame","frame":1,"ms":1100,"quads":0}"#,
            ],
        );
        let marie_with = |blend: &str| {
            let quad = format!(
                r#"{{"ev":"dl_quad","frame":0,"order":0,"target":"display","dest":[524,408,756,452],"src":[0,0,1,1],"texture":"dzi:end_o.dzi#0/0","blend":{blend}}}"#
            );
            write(
                &format!("screen-marie-{blend}.jsonl"),
                &[&quad, r#"{"ev":"dl_frame","frame":0,"ms":0,"quads":1}"#],
            )
        };
        let PcRun {
            frames: pc_frames, ..
        } = read_pc(&pc).unwrap_or_default();
        let screen = read_marie(&marie_with("[1,2,4,1]")).unwrap_or_default();
        let alpha = read_marie(&marie_with("[1,5,6,1]")).unwrap_or_default();
        assert_eq!(diff_frame(&pc_frames[1], &screen[0]), Vec::<String>::new());
        assert_eq!(
            diff_frame(&pc_frames[1], &alpha[0]),
            ["picture 0 (dzi:end_o.dzi#0): blend [1, 5, 6, 1] vs PC [1, 10, 2, 1]"]
        );
    }

    /// A scene picture panned by the camera 1 px right per ms from x 0 at 90 ms, `width` wide.
    fn panned(name: &str, at_ms: f64, width: f64) -> Quad {
        let x = at_ms - 90.0;
        Quad {
            kind: Kind::Picture,
            dest: Some([x, 0.0, x + width, 100.0]),
            fill: Some(0xffff_ffff),
            edge: None,
            blend: None,
            texture: Some(format!("dzi:data/picture/{name}.dzi#0")),
            filter: None,
            corners: None,
            cell: None,
            texels: None,
            mask: None,
        }
    }

    /// Marie's records on every whole ms from 90 to 101 ms: two pictures on one camera.
    fn panning() -> Vec<Frame> {
        (90..=101)
            .map(|ms: i32| Frame {
                us: i64::from(ms) * 1000,
                quads: vec![
                    panned("a", f64::from(ms), 50.0),
                    panned("b", f64::from(ms), 80.0),
                ],
                ..Frame::default()
            })
            .collect()
    }

    /// The classes of the findings for a PC frame at 100 ms whose previous `Present` was 5 ms before, the camera moving
    /// since the PC's frame before.
    fn camera_classes(a_ms: f64, b_ms: f64) -> Vec<Class> {
        let at = |a_ms: f64, b_ms: f64| vec![panned("a", a_ms, 50.0), panned("b", b_ms, 80.0)];
        let pc = [
            Frame {
                us: 95_000,
                quads: at(91.0, 91.0),
                ..Frame::default()
            },
            Frame {
                us: 100_000,
                quads: at(a_ms, b_ms),
                camera_window: Some(5_000),
                ..Frame::default()
            },
        ];
        let pairs = [(1, 100_000, String::new())];
        let Compared { findings, .. } = findings(&pc, &panning(), &[], &pairs);
        findings.into_iter().map(|finding| finding.class).collect()
    }

    /// The PC reads its camera's clock between its previous `Present` and its tween pass (layer-camera-9): a quad the
    /// PC drew 3 ms behind, with the rest of its camera, is in the camera's window. A value between two whole ms (a
    /// wrong curve, though inside the window's size), two quads needing two times, or a lag past the window stay
    /// ordinary.
    #[test]
    fn one_time_in_the_cameras_window_must_place_every_camera_quad() {
        assert_eq!(camera_classes(97.0, 97.0), [Class::Camera, Class::Camera]);
        assert_eq!(
            camera_classes(97.5, 97.5),
            [Class::Ordinary, Class::Ordinary]
        );
        assert_eq!(
            camera_classes(97.0, 98.0),
            [Class::Ordinary, Class::Ordinary]
        );
        assert_eq!(
            camera_classes(94.0, 94.0),
            [Class::Ordinary, Class::Ordinary]
        );
    }

    /// `--times` names the whole ms of a moving frame's camera window, after every other time there.
    #[test]
    fn a_moving_frames_camera_window_is_named() {
        let frames = [0, 1_000].map(|us| Frame {
            us,
            ..Frame::default()
        });
        let aligned = [(0, 5_000, String::new()), (1, 9_000, String::new())];
        assert_eq!(
            paired_times(&frames, &aligned, &[], &[7_000, 6_000]),
            ["4", "5", "6", "7", "8@7", "9@8", "10@9"]
        );
    }
}
