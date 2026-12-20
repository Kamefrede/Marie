//! Which file each picture texture holds (research/drawlist.md): the picture resource's load callback `0x537550`
//! (`cdecl (key*)`, called through the resource type's `+0x60` at `0x5353e8`) reads the UTF-16 name at `[key]`. A name
//! with `$` is a blank texture of the size it spells (`%d,%d,%d`, the capture path); any other is loaded as a `DIB`
//! and turned into a whole-picture texture by `0x537b80`. It returns a 0x10-byte record with the texture at `+8`.
//! `dl_picture` pairs the name with that texture, so a draw's stage-0 texture names its file.
//!
//! Movie: the `MOVIE3D` draw calls `0x577480` (`cdecl (player, ...)`) for each movie frame it draws. The player opens
//! its file through `0x575ec0`, which passes the player itself to the stream open `0x699620` as the UTF-16 path: the
//! name sits at `[player+0]`. `[player+0x398]` counts the frames decoded so far. `dl_movie` names the draw that follows.
#![allow(unsafe_code)]

use std::fmt::Write as _;
use std::sync::OnceLock;

use detour::{Transaction, TypedDetour};

use crate::{reference, reveal, trace};

const LOAD: usize = 0x0053_7550;
const RECORD_TEXTURE: usize = 8;

const MOVIE_DRAW: usize = 0x0057_7480;
const PLAYER_DECODED: usize = 0x398;

type Load = extern "C" fn(*const *const u16) -> usize;
type MovieDraw = extern "C" fn(*const u16, usize, usize) -> usize;

static LOAD_DETOUR: OnceLock<TypedDetour<Load>> = OnceLock::new();
static MOVIE_DRAW_DETOUR: OnceLock<TypedDetour<MovieDraw>> = OnceLock::new();

/// Adds the loader's and the movie draw's detours to `reference::install`'s transaction. `at` maps a VA to its address.
///
/// # Safety
/// `at` must map into the allow-listed exe, whose function sits at this VA with this signature.
pub unsafe fn enable(
    at: fn(usize) -> usize,
    transaction: &mut Transaction<'static>,
) -> Result<(), detour::Error> {
    // SAFETY: cdecl with a `push ebp; mov ebp,esp` prologue; `0x5353e2` pushes one pointer and cleans it.
    let target = unsafe { core::mem::transmute::<usize, Load>(at(LOAD)) };
    // SAFETY: target and hook share the signature.
    let detour = unsafe { TypedDetour::new(target, load_hook as Load) }?;
    transaction.enable(LOAD_DETOUR.get_or_init(|| detour));
    // SAFETY: cdecl with a `push ebp; mov ebp,esp` prologue; `0x51a040` `0x51a218` and `0x51a279` push three
    // arguments and clean them.
    let target = unsafe { core::mem::transmute::<usize, MovieDraw>(at(MOVIE_DRAW)) };
    // SAFETY: target and hook share the signature.
    let detour = unsafe { TypedDetour::new(target, movie_draw_hook as MovieDraw) }?;
    transaction.enable(MOVIE_DRAW_DETOUR.get_or_init(|| detour));
    Ok(())
}

/// `text` as the inside of a JSON string.
fn json_escaped(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '"' => escaped.push_str("\\\""),
            '\\' => escaped.push_str("\\\\"),
            control if control.is_control() => {
                let _ = write!(escaped, "\\u{:04x}", u32::from(control));
            }
            other => escaped.push(other),
        }
    }
    escaped
}

extern "C" fn load_hook(key: *const *const u16) -> usize {
    let detour = LOAD_DETOUR
        .get()
        .expect("the detour is stored before it is enabled");
    // SAFETY: the loader itself reads `[key]` as a NUL-terminated UTF-16 name (`push [edi]; call wcschr`).
    let name = unsafe { reference::wide(key.read()) };
    let record = detour.original().call(key);
    let texture = if record == 0 {
        0
    } else {
        // SAFETY: a non-null result is the 0x10-byte record the loader allocated and filled.
        unsafe { core::ptr::with_exposed_provenance::<usize>(record + RECORD_TEXTURE).read() }
    };
    trace::event(&format!(
        "\"ev\":\"dl_picture\",\"frame\":{},\"name\":\"{}\",\"record\":\"{record:#x}\",\"tex\":\"{texture:#x}\"",
        reveal::frames(),
        json_escaped(&name)
    ));
    record
}

extern "C" fn movie_draw_hook(player: *const u16, node_data: usize, local: usize) -> usize {
    let detour = MOVIE_DRAW_DETOUR
        .get()
        .expect("the detour is stored before it is enabled");
    let address = player.expose_provenance();
    // SAFETY: the player opened its file with this NUL-terminated UTF-16 path (`0x575ec0`).
    let name = unsafe { reference::wide(player) };
    // SAFETY: the draw itself reads this u32 counter (`cmp dword [esi+0x398],0`).
    let decoded = unsafe { core::ptr::with_exposed_provenance::<u32>(address + PLAYER_DECODED).read() };
    trace::event(&format!(
        "\"ev\":\"dl_movie\",\"frame\":{},\"player\":\"{:#x}\",\"file\":\"{}\",\"decoded\":{decoded}",
        reveal::frames(),
        address,
        json_escaped(&name)
    ));
    detour.original().call(player, node_data, local)
}
