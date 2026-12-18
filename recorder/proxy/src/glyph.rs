//! Glyph capture for the font decision: every glyph bitmap the engine renders, dumped the first time it appears.
//!
//! `FreeType` is linked into the exe (`research/pc-reference-hooks.md`, "Glyph rendering"). The engine's text draw
//! (`0x50cf..`, one call per character) runs `FT_Get_Char_Index`, `FT_Load_Glyph` (flags `0x2` or, vertical, `0x12`),
//! `FT_Get_Glyph`, `FT_Glyph_Copy`, `FT_Glyph_Transform`, then `FT_Glyph_To_Bitmap(.., FT_RENDER_MODE_NORMAL, 0, 1)`.
//! The hooks remember the last character, load and transform per thread; the `FT_Glyph_To_Bitmap` hook writes the
//! bitmap it returns to `glyphs/<n>.pgm` next to the exe and logs a `glyph` event. Once per face, a `glyph_face` event
//! gives its driver and, for `cff`, the hinting engine and `no_stem_darkening` as the driver holds them.
//! Glyph bitmaps are font data: they stay in the game folder, out of git.
#![allow(unsafe_code)]

use core::ffi::{CStr, c_char};
use std::cell::Cell;
use std::collections::HashSet;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock, PoisonError};

use detour::TypedDetour;

use crate::trace;

const GET_CHAR_INDEX: usize = 0x005c_9d90;
const LOAD_GLYPH: usize = 0x005c_a5b0;
const GLYPH_TRANSFORM: usize = 0x005d_03a0;
const GLYPH_TO_BITMAP: usize = 0x005d_01d0;
/// A run renders a few thousand distinct glyphs; the cap bounds the folder if a key never repeats.
const MAX_GLYPHS: usize = 20_000;

type GetCharIndex = extern "C" fn(usize, u32) -> u32;
type LoadGlyph = extern "C" fn(usize, u32, i32) -> i32;
type GlyphTransform = extern "C" fn(usize, *const i32, *const i32) -> i32;
type GlyphToBitmap = extern "C" fn(*mut usize, u32, *const i32, u8) -> i32;

static GET_CHAR_INDEX_DETOUR: OnceLock<TypedDetour<GetCharIndex>> = OnceLock::new();
static LOAD_GLYPH_DETOUR: OnceLock<TypedDetour<LoadGlyph>> = OnceLock::new();
static GLYPH_TRANSFORM_DETOUR: OnceLock<TypedDetour<GlyphTransform>> = OnceLock::new();
static GLYPH_TO_BITMAP_DETOUR: OnceLock<TypedDetour<GlyphToBitmap>> = OnceLock::new();
static FOLDER: OnceLock<PathBuf> = OnceLock::new();

struct Seen {
    keys: HashSet<String>,
    faces: HashSet<usize>,
}

static SEEN: Mutex<Option<Seen>> = Mutex::new(None);

#[derive(Clone, Copy, Default)]
struct Load {
    face: usize,
    charcode: u32,
    index: u32,
    flags: i32,
    /// `FT_Matrix` xx, xy, yx, yy (16.16) of the last transform; identity until one runs.
    matrix: [i32; 4],
}

thread_local! {
    static LAST: Cell<Load> = const { Cell::new(Load { face: 0, charcode: 0, index: 0, flags: 0, matrix: [0x1_0000, 0, 0, 0x1_0000] }) };
}

/// Runs in `DllMain`: creates `glyphs/` next to the exe.
pub fn attach(exe: &std::path::Path) {
    let folder = exe.with_file_name("glyphs");
    let ok = std::fs::create_dir_all(&folder).is_ok();
    trace::event(&format!("\"ev\":\"glyph_capture\",\"ok\":{ok}"));
    if ok {
        FOLDER.get_or_init(|| folder);
    }
}

/// `FT_Get_Char_Index`, `FT_Load_Glyph`, `FT_Glyph_Transform` and `FT_Glyph_To_Bitmap`.
type Detours = (
    &'static TypedDetour<GetCharIndex>,
    &'static TypedDetour<LoadGlyph>,
    &'static TypedDetour<GlyphTransform>,
    &'static TypedDetour<GlyphToBitmap>,
);

/// The four detours, for `reference::install` to enable in its transaction. `at` maps a VA to its address.
///
/// # Safety
/// `at` must map into the allow-listed exe, whose `FreeType` functions sit at these VAs.
pub unsafe fn detours(at: impl Fn(usize) -> usize) -> Result<Detours, detour::Error> {
    // SAFETY: each VA is the entry of that `FreeType` function, cdecl with these arguments; the prologues relocate:
    // `mov eax,[esp+4]; test eax,eax`, `sub esp,8`, `push esi; mov esi,[esp+8]`, `sub esp,0xd8`.
    let (char_index, load, transform, to_bitmap) = unsafe {
        (
            core::mem::transmute::<usize, GetCharIndex>(at(GET_CHAR_INDEX)),
            core::mem::transmute::<usize, LoadGlyph>(at(LOAD_GLYPH)),
            core::mem::transmute::<usize, GlyphTransform>(at(GLYPH_TRANSFORM)),
            core::mem::transmute::<usize, GlyphToBitmap>(at(GLYPH_TO_BITMAP)),
        )
    };
    // SAFETY: target and hook share each signature, and every caller passes all arguments.
    let char_index = unsafe { TypedDetour::new(char_index, char_index_hook as GetCharIndex) }?;
    // SAFETY: as above.
    let load = unsafe { TypedDetour::new(load, load_hook as LoadGlyph) }?;
    // SAFETY: as above.
    let transform = unsafe { TypedDetour::new(transform, transform_hook as GlyphTransform) }?;
    // SAFETY: as above.
    let to_bitmap = unsafe { TypedDetour::new(to_bitmap, to_bitmap_hook as GlyphToBitmap) }?;
    Ok((
        GET_CHAR_INDEX_DETOUR.get_or_init(|| char_index),
        LOAD_GLYPH_DETOUR.get_or_init(|| load),
        GLYPH_TRANSFORM_DETOUR.get_or_init(|| transform),
        GLYPH_TO_BITMAP_DETOUR.get_or_init(|| to_bitmap),
    ))
}

extern "C" fn char_index_hook(face: usize, charcode: u32) -> u32 {
    let detour = GET_CHAR_INDEX_DETOUR
        .get()
        .expect("the detour is stored before it is enabled");
    LAST.with(|last| {
        last.set(Load {
            face,
            charcode,
            ..last.get()
        });
    });
    detour.original().call(face, charcode)
}

extern "C" fn load_hook(face: usize, index: u32, flags: i32) -> i32 {
    let detour = LOAD_GLYPH_DETOUR
        .get()
        .expect("the detour is stored before it is enabled");
    LAST.with(|last| {
        last.set(Load {
            face,
            index,
            flags,
            matrix: [0x1_0000, 0, 0, 0x1_0000],
            ..last.get()
        });
    });
    detour.original().call(face, index, flags)
}

extern "C" fn transform_hook(glyph: usize, matrix: *const i32, delta: *const i32) -> i32 {
    let detour = GLYPH_TRANSFORM_DETOUR
        .get()
        .expect("the detour is stored before it is enabled");
    if !matrix.is_null() {
        // SAFETY: FT_Glyph_Transform's contract: a non-null matrix points at an `FT_Matrix`, four `FT_Fixed`.
        let values = unsafe { core::slice::from_raw_parts(matrix, 4) };
        LAST.with(|last| {
            last.set(Load {
                matrix: [values[0], values[1], values[2], values[3]],
                ..last.get()
            });
        });
    }
    detour.original().call(glyph, matrix, delta)
}

extern "C" fn to_bitmap_hook(glyph: *mut usize, mode: u32, origin: *const i32, destroy: u8) -> i32 {
    let detour = GLYPH_TO_BITMAP_DETOUR
        .get()
        .expect("the detour is stored before it is enabled");
    let error = detour.original().call(glyph, mode, origin, destroy);
    if error == 0 && !glyph.is_null() {
        // SAFETY: on success FT_Glyph_To_Bitmap stores an `FT_BitmapGlyph` through the non-null pointer.
        let bitmap = unsafe { glyph.read() };
        if bitmap != 0 {
            capture(LAST.with(Cell::get), bitmap, mode);
        }
    }
    error
}

/// Reads a `T` at `address + offset`.
///
/// # Safety
/// The bytes there must be a live, readable `T`.
const unsafe fn field<T: Copy>(address: usize, offset: usize) -> T {
    // SAFETY: the caller's contract.
    unsafe { core::ptr::with_exposed_provenance::<T>(address + offset).read_unaligned() }
}

/// A NUL-terminated C string at `pointer`, or an empty one for null.
///
/// # Safety
/// A non-null `pointer` must address a NUL-terminated string.
unsafe fn c_string(pointer: usize) -> String {
    if pointer == 0 {
        return String::new();
    }
    // SAFETY: the caller's contract.
    unsafe { CStr::from_ptr(core::ptr::with_exposed_provenance::<c_char>(pointer)) }
        .to_string_lossy()
        .into_owned()
}

fn capture(load: Load, bitmap: usize, mode: u32) {
    let face = load.face;
    if face == 0 {
        return;
    }
    // SAFETY: `FT_FaceRec` (`FreeType` 2.x, 32-bit): family_name +0x14, style_name +0x18, size +0x58. `face` is the
    // handle the engine just loaded a glyph from, so the face is live.
    let (family, style, size) = unsafe {
        (
            c_string(field(face, 0x14)),
            c_string(field(face, 0x18)),
            field::<usize>(face, 0x58),
        )
    };
    // SAFETY: `FT_SizeRec.metrics`: x_ppem +0xc, y_ppem +0xe; the face's active size is live with the face.
    let (x_ppem, y_ppem) = if size == 0 {
        (0, 0)
    } else {
        // SAFETY: as above.
        unsafe { (field::<u16>(size, 0xc), field::<u16>(size, 0xe)) }
    };
    // SAFETY: `FT_BitmapGlyphRec`: root.advance +0xc/+0x10 (16.16), left +0x14, top +0x18, bitmap +0x1c: rows, width,
    // pitch, buffer +0x28, num_grays +0x2c, pixel_mode +0x2e. FT_Glyph_To_Bitmap has just returned it.
    let (advance_x, advance_y, left, top, rows, width, pitch, buffer, grays, pixel_mode) = unsafe {
        (
            field::<i32>(bitmap, 0xc),
            field::<i32>(bitmap, 0x10),
            field::<i32>(bitmap, 0x14),
            field::<i32>(bitmap, 0x18),
            field::<u32>(bitmap, 0x1c),
            field::<u32>(bitmap, 0x20),
            field::<i32>(bitmap, 0x24),
            field::<usize>(bitmap, 0x28),
            field::<u16>(bitmap, 0x2c),
            field::<u8>(bitmap, 0x2e),
        )
    };
    let [xx, xy, yx, yy] = load.matrix;
    let key = format!(
        "{family}|{style}|{x_ppem}|{y_ppem}|{}|{}|{}|{mode}|{xx},{xy},{yx},{yy}",
        load.charcode, load.index, load.flags
    );
    let (number, new_face) = {
        let mut guard = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
        let seen = guard.get_or_insert_with(|| Seen {
            keys: HashSet::new(),
            faces: HashSet::new(),
        });
        let new_face = seen.faces.insert(face);
        if seen.keys.len() >= MAX_GLYPHS || !seen.keys.insert(key) {
            drop(guard);
            if new_face {
                log_face(face, &family, &style);
            }
            return;
        }
        let number = seen.keys.len();
        drop(guard);
        (number, new_face)
    };
    if new_face {
        log_face(face, &family, &style);
    }
    let file = format!("{number:05}.pgm");
    let written = write_pgm(&file, rows, width, pitch, buffer, pixel_mode);
    trace::event(&format!(
        "\"ev\":\"glyph\",\"file\":\"{file}\",\"written\":{written},\"family\":{},\"style\":{},\"code_point\":{},\"index\":{},\"x_ppem\":{x_ppem},\"y_ppem\":{y_ppem},\"load_flags\":{},\"render_mode\":{mode},\"matrix\":[{xx},{xy},{yx},{yy}],\"left\":{left},\"top\":{top},\"width\":{width},\"rows\":{rows},\"pitch\":{pitch},\"pixel_mode\":{pixel_mode},\"num_grays\":{grays},\"advance_x\":{advance_x},\"advance_y\":{advance_y}",
        trace::string(&family),
        trace::string(&style),
        load.charcode,
        load.index,
        load.flags
    ));
}

/// The face's driver, and for `cff` the hinting engine (1 Adobe, 0 `FreeType`) and `no_stem_darkening` as the driver
/// object holds them: its init (`0x5e7d20`) stores 1 and 0, and the exe never calls `FT_Property_Set` (the property
/// names are referenced only inside the driver's own property functions).
fn log_face(face: usize, family: &str, style: &str) {
    // SAFETY: `FT_FaceRec.driver` +0x60; `FT_ModuleRec.clazz` +0; `FT_Module_Class.module_name` +8.
    let driver = unsafe { field::<usize>(face, 0x60) };
    let name = if driver == 0 {
        String::new()
    } else {
        // SAFETY: as above; a live face's driver and its class are static for the library's lifetime.
        unsafe { c_string(field(field::<usize>(driver, 0), 8)) }
    };
    let mut fields = format!(
        "\"ev\":\"glyph_face\",\"face\":\"{face:#x}\",\"family\":{},\"style\":{},\"driver\":{}",
        trace::string(family),
        trace::string(style),
        trace::string(&name)
    );
    if name == "cff" {
        // SAFETY: `CFF_DriverRec`: hinting_engine +0x1c (u32), no_stem_darkening +0x20 (u8), darken_params +0x24,
        // as the driver init `0x5e7d20` writes them.
        let (engine, no_darkening, params) = unsafe {
            (
                field::<u32>(driver, 0x1c),
                field::<u8>(driver, 0x20),
                (0..8)
                    .map(|i| field::<i32>(driver, 0x24 + 4 * i))
                    .collect::<Vec<_>>(),
            )
        };
        let params = params.iter().fold(String::new(), |mut list, value| {
            if !list.is_empty() {
                list.push(',');
            }
            let _ = write!(list, "{value}");
            list
        });
        let _ = write!(
            fields,
            ",\"hinting_engine\":{engine},\"no_stem_darkening\":{no_darkening},\"darkening_parameters\":[{params}]"
        );
    }
    trace::event(&fields);
}

/// Writes the bitmap as a binary PGM, 8-bit grey: `FT_PIXEL_MODE_GRAY` (2) as is, `MONO` (1) as 0 or 255.
fn write_pgm(file: &str, rows: u32, width: u32, pitch: i32, buffer: usize, pixel_mode: u8) -> bool {
    let Some(folder) = FOLDER.get() else {
        return false;
    };
    let (Ok(rows), Ok(width)) = (usize::try_from(rows), usize::try_from(width)) else {
        return false;
    };
    let stride = pitch.unsigned_abs() as usize;
    let mut pixels = format!("P5\n{width} {rows}\n255\n").into_bytes();
    if buffer != 0 && rows > 0 && width > 0 {
        for row in 0..rows {
            // A negative pitch stores the rows bottom-up from `buffer`.
            let start = if pitch < 0 {
                buffer + (rows - 1 - row) * stride
            } else {
                buffer + row * stride
            };
            // SAFETY: `FreeType`'s bitmap holds `rows` rows of `|pitch|` bytes at `buffer`.
            let line = unsafe {
                core::slice::from_raw_parts(core::ptr::with_exposed_provenance::<u8>(start), stride)
            };
            match pixel_mode {
                1 => pixels.extend((0..width).map(|x| {
                    if line[x / 8] & (0x80 >> (x % 8)) != 0 {
                        255
                    } else {
                        0
                    }
                })),
                _ => pixels.extend_from_slice(&line[..width.min(stride)]),
            }
        }
    }
    std::fs::write(folder.join(file), pixels).is_ok()
}
