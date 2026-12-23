//! Text layout and glyph draws, so two runs at different back buffers can be compared (`tools text-diff`).
//!
//! Static reading in `~/.cache/marie/evidence/text-size/report.md`; every hooked function is cdecl with an
//! `push ebp; mov ebp,esp` prologue, and each call site cleans its own arguments.
//!
//! - `0x62dd30` (`RichString_Format`, one argument: the widget) lays a page out. After it returns, the widget's text
//!   object (`[widget+0x1c]`) holds the rect at `+0x64`, `count` 0x38-byte records at `+0x84`, count at `+0x88`. A
//!   `text_page` event lists every record: code point, pen box, ink box, unscaled size. It is logged once per widget
//!   until the records change, so a page re-formatted with the same layout logs once.
//!   In skip mode the engine re-formats the page every frame. So the `text_font`, `text_wrap` and `text_tex` events of a
//!   format are held until it returns and dropped when the page is unchanged; the next `text_page` of that object counts the
//!   dropped formats in `reformats`.
//! - `0x671290` (wrap, `(text, ?, width)`) runs inside a format: `text_wrap` gives the width it breaks at.
//! - `0x671030` (layout font, `(?, size)`) creates the font at `trunc(size × [0x7bd678])`: `text_font` on every call inside a
//!   format, outside one on each change.
//! - `0x533c00` (`TextTex` factory, `(code point*, size, font, flags)`): `text_tex` with the bitmap size, tagged with the
//!   page when a format is running; outside a format, once per code point and size.
//! - `0x62eb80` (one glyph draw, `(record*, texture, …)`) sets the record for `0x515720` (quad draw, `(dest*, src*,
//!   texture, flags)`), whose only caller it is. `dest` is the ink box as floats, `src` is `0, 0, texture w, texture
//!   h`. Text is drawn every frame, so `text_quad` is logged once per record address until its quad, texture size or
//!   world matrix changes. The view, projection and viewport go in a `text_camera` event when they change.
//! - `0x515720` hands `0x513c20` the colours `[0x7e59b4]` and `[0x7e59b8]` (both set by `0x5157e0`: the fill) and
//!   `[0x7e59bc]` (set by `0x515800`: the edge), with the flags whose low nibble picks the edge copies
//!   (research/system-screens.md, "Text edge"). `text_color` logs them per page whenever they change, with the frame
//!   and the engine clock, so a fade carried in the colour's alpha shows frame by frame.
#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::sync::{Mutex, OnceLock, PoisonError};

use detour::TypedDetour;

use crate::{drawlist, reveal, trace};

const FORMAT: usize = 0x0062_dd30;
const WRAP: usize = 0x0067_1290;
const LAYOUT_FONT: usize = 0x0067_1030;
const TEXT_TEX: usize = 0x0053_3c00;
const GLYPH_DRAW: usize = 0x0062_eb80;
const QUAD_DRAW: usize = 0x0051_5720;
const FILL_COLOR: usize = 0x007e_59b4;
const FILL_COLOR_2: usize = 0x007e_59b8;
const EDGE_COLOR: usize = 0x007e_59bc;
/// The layout scale `0x6710b0` writes before a format; the layout font is `trunc(size × scale)`.
const LAYOUT_SCALE: usize = 0x007b_d678;
/// The `IDirect3DDevice9` the display setup stores.
const DEVICE: usize = 0x0091_42f4;
const RECORD_SIZE: usize = 0x38;
/// A page longer than this is logged truncated; message pages hold a few hundred records.
const MAX_RECORDS: usize = 4096;
/// `IDirect3DDevice9` vtable byte offsets: `GetTransform` (slot 45), `GetViewport` (slot 48).
const GET_TRANSFORM: usize = 0xb4;
const GET_VIEWPORT: usize = 0xc0;
const D3DTS_VIEW: u32 = 2;
const D3DTS_PROJECTION: u32 = 3;
const D3DTS_WORLD: u32 = 0x100;

type Format = extern "C" fn(usize);
type Wrap = extern "C" fn(usize, usize, i32);
type LayoutFont = extern "C" fn(usize, i32);
type TextTex = extern "C" fn(*const u16, i32, usize, usize) -> usize;
type GlyphDraw = extern "C" fn(usize, usize, usize, usize, u32);
type QuadDraw = extern "C" fn(*const f32, *const f32, usize, u32);
type GetTransformFn = extern "system" fn(usize, u32, *mut f32) -> i32;
type GetViewportFn = extern "system" fn(usize, *mut u32) -> i32;

static FORMAT_DETOUR: OnceLock<TypedDetour<Format>> = OnceLock::new();
static WRAP_DETOUR: OnceLock<TypedDetour<Wrap>> = OnceLock::new();
static LAYOUT_FONT_DETOUR: OnceLock<TypedDetour<LayoutFont>> = OnceLock::new();
static TEXT_TEX_DETOUR: OnceLock<TypedDetour<TextTex>> = OnceLock::new();
static GLYPH_DRAW_DETOUR: OnceLock<TypedDetour<GlyphDraw>> = OnceLock::new();
static QUAD_DRAW_DETOUR: OnceLock<TypedDetour<QuadDraw>> = OnceLock::new();
static AT: OnceLock<fn(usize) -> usize> = OnceLock::new();

#[derive(Default)]
struct State {
    pages: u32,
    /// Per text object, the signature of the records last logged and the formats dropped since.
    page_of_object: HashMap<usize, (u64, u32)>,
    /// Per record address, its page and index, so a draw names the glyph it draws.
    record_page: HashMap<usize, (u32, usize, u16)>,
    /// Per record address, the signature of the quad last logged.
    quad_of_record: HashMap<usize, u64>,
    /// Per page, the fill colours, edge colour and flags last logged.
    color_of_page: HashMap<u32, [u32; 4]>,
    font: Option<(i32, u32)>,
    /// `(code point, size)` pairs made outside a format, logged once each: those callers' rate is unknown.
    loose_textures: HashSet<(u16, i32)>,
    camera: u64,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

thread_local! {
    /// The page a running format will get, or 0 outside a format.
    static FORMATTING: Cell<u32> = const { Cell::new(0) };
    static DRAWING: Cell<usize> = const { Cell::new(0) };
    /// The running format's `text_font`, `text_wrap` and `text_tex` events, logged only when its page is new.
    static HELD: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Logs an event, or holds it while a format runs.
fn event_in_format(page: u32, fields: String) {
    if page == 0 {
        trace::event(&fields);
    } else {
        HELD.with_borrow_mut(|held| held.push(fields));
    }
}

fn release_held(log: bool) {
    for fields in HELD.take() {
        if log {
            trace::event(&fields);
        }
    }
}

fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut guard = STATE.lock().unwrap_or_else(PoisonError::into_inner);
    f(guard.get_or_insert_with(State::default))
}

/// Reads a `T` at `address`.
///
/// # Safety
/// The bytes there must be a live, readable `T`.
const unsafe fn read<T: Copy>(address: usize) -> T {
    // SAFETY: the caller's contract.
    unsafe { core::ptr::with_exposed_provenance::<T>(address).read_unaligned() }
}

fn at(va: usize) -> usize {
    AT.get().expect("detours stores the mapping")(va)
}

/// FNV-1a over 32-bit words: a change signature, not a security hash.
fn signature(words: impl IntoIterator<Item = u32>) -> u64 {
    words.into_iter().fold(0xcbf2_9ce4_8422_2325, |hash, word| {
        (hash ^ u64::from(word)).wrapping_mul(0x0100_0000_01b3)
    })
}

type Detours = (
    &'static TypedDetour<Format>,
    &'static TypedDetour<Wrap>,
    &'static TypedDetour<LayoutFont>,
    &'static TypedDetour<TextTex>,
    &'static TypedDetour<GlyphDraw>,
    &'static TypedDetour<QuadDraw>,
);

/// The six detours, for `reference::install` to enable in its transaction. `at` maps a VA to its address.
///
/// # Safety
/// `at` must map into the allow-listed exe, whose functions sit at these VAs with these signatures.
pub unsafe fn detours(at_va: fn(usize) -> usize) -> Result<Detours, detour::Error> {
    AT.get_or_init(|| at_va);
    // SAFETY: each VA is the entry of a cdecl function taking these arguments (call sites `0x62e5be`, `0x670e42`,
    // `0x670e4d`, `0x62df77`, `0x62e423`, `0x62ec60` push them); each prologue is `push ebp; mov ebp,esp`.
    let targets = unsafe {
        (
            core::mem::transmute::<usize, Format>(at_va(FORMAT)),
            core::mem::transmute::<usize, Wrap>(at_va(WRAP)),
            core::mem::transmute::<usize, LayoutFont>(at_va(LAYOUT_FONT)),
            core::mem::transmute::<usize, TextTex>(at_va(TEXT_TEX)),
            core::mem::transmute::<usize, GlyphDraw>(at_va(GLYPH_DRAW)),
            core::mem::transmute::<usize, QuadDraw>(at_va(QUAD_DRAW)),
        )
    };
    // SAFETY: target and hook share each signature, and every caller passes all arguments.
    let format = unsafe { TypedDetour::new(targets.0, format_hook as Format) }?;
    // SAFETY: as above.
    let wrap = unsafe { TypedDetour::new(targets.1, wrap_hook as Wrap) }?;
    // SAFETY: as above.
    let font = unsafe { TypedDetour::new(targets.2, font_hook as LayoutFont) }?;
    // SAFETY: as above.
    let tex = unsafe { TypedDetour::new(targets.3, text_tex_hook as TextTex) }?;
    // SAFETY: as above.
    let glyph = unsafe { TypedDetour::new(targets.4, glyph_draw_hook as GlyphDraw) }?;
    // SAFETY: as above.
    let quad = unsafe { TypedDetour::new(targets.5, quad_draw_hook as QuadDraw) }?;
    Ok((
        FORMAT_DETOUR.get_or_init(|| format),
        WRAP_DETOUR.get_or_init(|| wrap),
        LAYOUT_FONT_DETOUR.get_or_init(|| font),
        TEXT_TEX_DETOUR.get_or_init(|| tex),
        GLYPH_DRAW_DETOUR.get_or_init(|| glyph),
        QUAD_DRAW_DETOUR.get_or_init(|| quad),
    ))
}

extern "C" fn format_hook(widget: usize) {
    let detour = FORMAT_DETOUR
        .get()
        .expect("the detour is stored before it is enabled");
    let page = with_state(|state| {
        state.pages += 1;
        state.pages
    });
    FORMATTING.with(|formatting| formatting.set(page));
    detour.original().call(widget);
    FORMATTING.with(|formatting| formatting.set(0));
    let logged = log_page(widget, page);
    release_held(logged);
}

/// Logs the page a format produced unless its object already shows the same records; returns whether the format's
/// held events are logged too.
fn log_page(widget: usize, page: u32) -> bool {
    if widget == 0 {
        return true;
    }
    // SAFETY: the widget the engine just formatted; `+0x1c` is its text object.
    let object: usize = unsafe { read(widget + 0x1c) };
    if object == 0 {
        return true;
    }
    // SAFETY: the text object's rect at `+0x64` (RECT), records at `+0x84`, count at `+0x88`, as `0x62dd30` writes them.
    let (rect, records, count) = unsafe {
        (
            [0, 4, 8, 12].map(|offset| read::<i32>(object + 0x64 + offset)),
            read::<usize>(object + 0x84),
            read::<i32>(object + 0x88),
        )
    };
    let count = usize::try_from(count).unwrap_or(0).min(MAX_RECORDS);
    if records == 0 {
        return true;
    }
    let glyphs: Vec<[i32; 10]> = (0..count)
        .map(|index| {
            let record = records + index * RECORD_SIZE;
            // SAFETY: `count` records of 0x38 bytes: code point u16 +0, pen box +4..+0x10, ink box +0x14..+0x20,
            // unscaled size i16 +0x2a.
            unsafe {
                [
                    i32::from(read::<u16>(record)),
                    read(record + 4),
                    read(record + 8),
                    read(record + 0xc),
                    read(record + 0x10),
                    read(record + 0x14),
                    read(record + 0x18),
                    read(record + 0x1c),
                    read(record + 0x20),
                    i32::from(read::<i16>(record + 0x2a)),
                ]
            }
        })
        .collect();
    let words = rect
        .iter()
        .chain(glyphs.iter().flatten())
        .map(|&value| value.cast_unsigned());
    let sig = signature(words);
    let reformats = with_state(|state| {
        for (index, glyph) in glyphs.iter().enumerate() {
            let code = u16::try_from(glyph[0]).unwrap_or(0);
            state
                .record_page
                .insert(records + index * RECORD_SIZE, (page, index, code));
        }
        changed_page(&mut state.page_of_object, object, sig)
    });
    let Some(reformats) = reformats else {
        reveal::reformatted(object, records);
        return false;
    };
    reveal::page(object, page, records, count);
    let mut list = String::new();
    for glyph in &glyphs {
        if !list.is_empty() {
            list.push(',');
        }
        let _ = write!(list, "[{}]", glyph.map(|value| value.to_string()).join(","));
    }
    trace::event(&format!(
        "\"ev\":\"text_page\",\"page\":{page},\"object\":\"{object:#x}\",\"rect\":[{},{},{},{}],\"count\":{count},\"reformats\":{reformats},\"glyphs\":[{list}]",
        rect[0], rect[1], rect[2], rect[3]
    ));
    true
}

/// `None` when `sig` repeats the object's last logged page, counting the repeat; else records `sig` as logged and
/// returns the repeats dropped since the last one.
fn changed_page(pages: &mut HashMap<usize, (u64, u32)>, object: usize, sig: u64) -> Option<u32> {
    match pages.get_mut(&object) {
        Some((logged, reformats)) if *logged == sig => {
            *reformats += 1;
            None
        }
        last => {
            let reformats = last.map_or(0, |(_, reformats)| *reformats);
            pages.insert(object, (sig, 0));
            Some(reformats)
        }
    }
}

extern "C" fn wrap_hook(text: usize, second: usize, width: i32) {
    let detour = WRAP_DETOUR
        .get()
        .expect("the detour is stored before it is enabled");
    let page = FORMATTING.with(Cell::get);
    event_in_format(
        page,
        format!("\"ev\":\"text_wrap\",\"page\":{page},\"width\":{width}"),
    );
    detour.original().call(text, second, width);
}

extern "C" fn font_hook(first: usize, size: i32) {
    let detour = LAYOUT_FONT_DETOUR
        .get()
        .expect("the detour is stored before it is enabled");
    // SAFETY: the layout scale, an f32 in `.data`.
    let scale: f32 = unsafe { read(at(LAYOUT_SCALE)) };
    let key = (size, scale.to_bits());
    let page = FORMATTING.with(Cell::get);
    if page != 0 || with_state(|state| state.font.replace(key) != Some(key)) {
        #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
        let pixels = (size as f32 * scale) as i32;
        event_in_format(
            page,
            format!(
                "\"ev\":\"text_font\",\"page\":{page},\"size\":{size},\"scale\":{scale},\"pixels\":{pixels}"
            ),
        );
    }
    detour.original().call(first, size);
}

extern "C" fn text_tex_hook(text: *const u16, size: i32, font: usize, flags: usize) -> usize {
    let detour = TEXT_TEX_DETOUR
        .get()
        .expect("the detour is stored before it is enabled");
    let code = if text.is_null() {
        0
    } else {
        // SAFETY: the factory itself reads the first unit (`cmp word [eax],0`).
        unsafe { text.read_unaligned() }
    };
    let texture = detour.original().call(text, size, font, flags);
    if drawlist::enabled() && !drawlist::pages_only() {
        trace::event(&format!(
            "\"ev\":\"dl_glyph\",\"frame\":{},\"texture\":\"{texture:#x}\",\"code_point\":{code},\"size\":{size},\"font\":\"{font:#x}\",\"flags\":\"{flags:#x}\"",
            reveal::frames()
        ));
    }
    let page = FORMATTING.with(Cell::get);
    if page == 0 && !with_state(|state| state.loose_textures.insert((code, size))) {
        return texture;
    }
    event_in_format(
        page,
        format!(
            "\"ev\":\"text_tex\",\"page\":{page},\"code_point\":{code},\"size\":{size},\"texture\":\"{texture:#x}\"",
        ),
    );
    texture
}

extern "C" fn glyph_draw_hook(
    record: usize,
    texture: usize,
    third: usize,
    fourth: usize,
    flags: u32,
) {
    let detour = GLYPH_DRAW_DETOUR
        .get()
        .expect("the detour is stored before it is enabled");
    DRAWING.with(|drawing| drawing.set(record));
    reveal::drawn(record);
    detour
        .original()
        .call(record, texture, third, fourth, flags);
    DRAWING.with(|drawing| drawing.set(0));
}

/// The device's matrix for `state`, or `None` without a device or on failure.
fn transform(device: usize, state: u32) -> Option<[f32; 16]> {
    let mut matrix = [0f32; 16];
    // SAFETY: a COM object's first word is its vtable; slot 45 is `GetTransform(this, state, D3DMATRIX*)`.
    let function = unsafe {
        core::mem::transmute::<usize, GetTransformFn>(read::<usize>(
            read::<usize>(device) + GET_TRANSFORM,
        ))
    };
    (function(device, state, matrix.as_mut_ptr()) == 0).then_some(matrix)
}

fn viewport(device: usize) -> Option<[u32; 6]> {
    let mut viewport = [0u32; 6];
    // SAFETY: slot 48 is `GetViewport(this, D3DVIEWPORT9*)`: x, y, width, height, then min and max z as floats.
    let function = unsafe {
        core::mem::transmute::<usize, GetViewportFn>(read::<usize>(
            read::<usize>(device) + GET_VIEWPORT,
        ))
    };
    (function(device, viewport.as_mut_ptr()) == 0).then_some(viewport)
}

fn floats(values: &[f32]) -> String {
    values
        .iter()
        .map(f32::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

extern "C" fn quad_draw_hook(dest: *const f32, src: *const f32, texture: usize, flags: u32) {
    let detour = QUAD_DRAW_DETOUR
        .get()
        .expect("the detour is stored before it is enabled");
    let record = DRAWING.with(Cell::get);
    if record != 0 && !dest.is_null() && !src.is_null() {
        log_quad(record, dest, src);
        log_color(record, flags);
    }
    if !drawlist::enabled() {
        detour.original().call(dest, src, texture, flags);
        return;
    }
    drawlist::quad_begin(dest, src, texture, flags, colors());
    detour.original().call(dest, src, texture, flags);
    drawlist::quad_end();
}

/// The fill, second fill and edge colours `0x515720` hands on.
fn colors() -> [u32; 3] {
    // SAFETY: three colour words in the exe's `.data`, read on the drawing thread as `0x515720` reads them.
    unsafe { [FILL_COLOR, FILL_COLOR_2, EDGE_COLOR].map(|va| read(at(va))) }
}

fn log_color(record: usize, flags: u32) {
    let [fill, fill_2, edge] = colors();
    let current = [fill, fill_2, edge, flags];
    let changed_page = with_state(|state| {
        let page = state.record_page.get(&record).map_or(0, |place| place.0);
        (state.color_of_page.insert(page, current) != Some(current)).then_some(page)
    });
    let Some(page) = changed_page else {
        return;
    };
    trace::event(&format!(
        "\"ev\":\"text_color\",\"page\":{page},\"frame\":{},\"ms\":{},\"fill\":\"{fill:#010x}\",\"fill_2\":\"{fill_2:#010x}\",\"edge\":\"{edge:#010x}\",\"flags\":\"{flags:#x}\",\"mode\":{}",
        reveal::frames(),
        crate::clock::engine_ms(),
        flags & 0xf
    ));
}

fn log_quad(record: usize, dest: *const f32, src: *const f32) {
    // SAFETY: `0x62eb80` passes two four-float rects on its stack.
    let (dest, src) = unsafe {
        (
            core::slice::from_raw_parts(dest, 4).to_vec(),
            core::slice::from_raw_parts(src, 4).to_vec(),
        )
    };
    // SAFETY: the device pointer in `.data`; 0 until the display setup succeeds.
    let device: usize = unsafe { read(at(DEVICE)) };
    if device == 0 {
        return;
    }
    let world = transform(device, D3DTS_WORLD).unwrap_or_default();
    let quad_sig = signature(
        dest.iter()
            .chain(&src)
            .chain(&world)
            .map(|value| value.to_bits()),
    );
    let view = transform(device, D3DTS_VIEW).unwrap_or_default();
    let projection = transform(device, D3DTS_PROJECTION).unwrap_or_default();
    let port = viewport(device).unwrap_or_default();
    let camera_sig = signature(
        view.iter()
            .chain(&projection)
            .map(|value| value.to_bits())
            .chain(port),
    );
    let (new_quad, new_camera, place) = with_state(|state| {
        let new_quad = state.quad_of_record.insert(record, quad_sig) != Some(quad_sig);
        let new_camera = core::mem::replace(&mut state.camera, camera_sig) != camera_sig;
        (
            new_quad,
            new_camera,
            state.record_page.get(&record).copied(),
        )
    });
    if new_camera {
        trace::event(&format!(
            "\"ev\":\"text_camera\",\"view\":[{}],\"projection\":[{}],\"viewport\":[{},{},{},{}]",
            floats(&view),
            floats(&projection),
            port[0],
            port[1],
            port[2],
            port[3]
        ));
    }
    if !new_quad {
        return;
    }
    let (page, index, code) = place.unwrap_or((0, 0, 0));
    trace::event(&format!(
        "\"ev\":\"text_quad\",\"page\":{page},\"index\":{index},\"code_point\":{code},\"dest\":[{}],\"texture_size\":[{},{}],\"world\":[{}]",
        floats(&dest),
        src[2],
        src[3],
        floats(&world)
    ));
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::changed_page;

    #[test]
    fn skip_mode_reformats_log_once_and_are_counted_on_the_next_page() {
        let mut pages = HashMap::new();
        let logged: Vec<(usize, u64, u32)> = [
            (1, 7),
            (1, 7),
            (2, 7),
            (1, 7),
            (1, 7),
            (1, 9),
            (1, 9),
            (1, 7),
        ]
        .into_iter()
        .filter_map(|(object, sig)| {
            changed_page(&mut pages, object, sig).map(|reformats| (object, sig, reformats))
        })
        .collect();
        assert_eq!(logged, [(1, 7, 0), (2, 7, 0), (1, 9, 3), (1, 7, 1)]);
    }
}
