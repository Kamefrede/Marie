//! Which file each picture texture holds (research/drawlist.md): the picture resource's load callback `0x537550`
//! (`cdecl (key*)`, called through the resource type's `+0x60` at `0x5353e8`) reads the UTF-16 name at `[key]`. A name
//! with `$` is a blank texture of the size it spells (`%d,%d,%d`, the capture path); any other is loaded as a `DIB`
//! and turned into a whole-picture texture by `0x537b80`. It returns a 0x10-byte record with the texture at `+8`.
//! `dl_picture` pairs the name with that texture, so a draw's stage-0 texture names its file.
//!
//! Movie: the `MOVIE3D` draw calls `0x577480` (`cdecl (player, ...)`) for each movie frame it draws. The player opens
//! its file through `0x575ec0`, which passes the player itself to the stream open `0x699620` as the UTF-16 path: the
//! name sits at `[player+0]`. `[player+0x398]` counts the frames uploaded so far. `dl_movie` names the draw that follows.
//!
//! Upload: the decode thread stores each packet's timestamp (ns, u64) at `[player+0x390]`, then calls `0x576870`
//! (thiscall `(player, data, size)`, `ret 8`): it decodes the packet, drops the frame when it is over 330 ms late
//! (`0x5762b0`), else fills the Y, U and V plane textures (`0x575d10`) and counts it in `[player+0x398]`; then the
//! thread sleeps until that timestamp (`0x576310`). `dl_movie_upload` logs each upload; `dl_movie.shown_ns` is the
//! timestamp of the upload whose count `decoded` reads at the draw. The hook stores the timestamp before the upload
//! runs, keyed by the count the upload would reach, so the draw never sees a count without its timestamp.
//! `dl_movie_upload.clock_ms` is `[player+0x39c]`, the decoder's clock zero (the first upload's time, which `0x5762b0`
//! subtracts from now), read after the upload; `ms` beside it and on `dl_movie` is the engine's `timeGetTime`. The zero
//! is not on `timeGetTime`'s base: it equals the first upload's `ms` minus a base fixed for the whole run (movie-final:
//! exact on all 7 players of two traces). So a draw's movie clock is its `ms` minus its player's first upload `ms`.
#![allow(unsafe_code)]

use std::fmt::Write as _;
use std::sync::{Mutex, OnceLock, PoisonError};

use detour::{Transaction, TypedDetour};

use crate::{clock, reference, reveal, trace};

const LOAD: usize = 0x0053_7550;
const RECORD_TEXTURE: usize = 8;

const MOVIE_DRAW: usize = 0x0057_7480;
const PLAYER_DECODED: usize = 0x398;
const MOVIE_UPLOAD: usize = 0x0057_6870;
const PLAYER_PACKET_NS: usize = 0x390;
const PLAYER_CLOCK_MS: usize = 0x39c;

type Load = extern "C" fn(*const *const u16) -> usize;
type MovieDraw = extern "C" fn(*const u16, usize, usize) -> usize;
type MovieUpload = extern "thiscall" fn(usize, usize, usize);

static LOAD_DETOUR: OnceLock<TypedDetour<Load>> = OnceLock::new();
static MOVIE_DRAW_DETOUR: OnceLock<TypedDetour<MovieDraw>> = OnceLock::new();
static MOVIE_UPLOAD_DETOUR: OnceLock<TypedDetour<MovieUpload>> = OnceLock::new();
/// Per player, the upload count and timestamp (ns) of its last upload and of the one running now.
static UPLOADS: Mutex<Vec<PlayerUploads>> = Mutex::new(Vec::new());

struct PlayerUploads {
    player: usize,
    last: Option<(u32, u64)>,
    running: (u32, u64),
}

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
    // SAFETY: thiscall with two stack arguments (`ret 8`); the prologue `push ebp; mov ebp,esp; push ebx; push esi`
    // relocates.
    let target = unsafe { core::mem::transmute::<usize, MovieUpload>(at(MOVIE_UPLOAD)) };
    // SAFETY: target and hook share the signature.
    let detour = unsafe { TypedDetour::new(target, movie_upload_hook as MovieUpload) }?;
    transaction.enable(MOVIE_UPLOAD_DETOUR.get_or_init(|| detour));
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
    super::page::named(texture, &name);
    if name.contains(".dzi@") {
        crate::grab::filtered_loaded(reveal::frames());
    }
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
    let decoded =
        unsafe { core::ptr::with_exposed_provenance::<u32>(address + PLAYER_DECODED).read() };
    let shown = UPLOADS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .find(|uploads| uploads.player == address)
        .and_then(|uploads| {
            [Some(uploads.running), uploads.last]
                .into_iter()
                .flatten()
                .find(|(count, _)| *count == decoded)
        })
        .map_or_else(|| "null".to_owned(), |(_, ns)| ns.to_string());
    // SAFETY: the draw hands both to the vertex fill `0x508db0`, which reads four floats from each: the quad's
    // left, top, right, bottom in the window's units, then its texel rect (u = (texel + 0.5) / plane width).
    let [dest, src] = [node_data, local].map(|rect| unsafe {
        core::ptr::with_exposed_provenance::<[f32; 4]>(rect).read_unaligned()
    });
    trace::event(&format!(
        "\"ev\":\"dl_movie\",\"frame\":{},\"player\":\"{:#x}\",\"file\":\"{}\",\"decoded\":{decoded},\"shown_ns\":{shown},\"ms\":{},\"dest\":{dest:?},\"src\":{src:?}",
        reveal::frames(),
        address,
        json_escaped(&name),
        clock::engine_ms()
    ));
    crate::input::on_hook("dl_movie");
    detour.original().call(player, node_data, local)
}

extern "thiscall" fn movie_upload_hook(player: usize, data: usize, size: usize) {
    let detour = MOVIE_UPLOAD_DETOUR
        .get()
        .expect("the detour is stored before it is enabled");
    let decoded_at = core::ptr::with_exposed_provenance::<u32>(player + PLAYER_DECODED);
    // SAFETY: the decode thread wrote this packet's u64 timestamp before the call (`0x5764fd`), and only it writes it.
    let packet_ns = unsafe {
        core::ptr::with_exposed_provenance::<u64>(player + PLAYER_PACKET_NS).read_unaligned()
    };
    // SAFETY: the upload itself increments this u32 counter (`inc dword [ebx+0x398]`); only this thread writes it.
    let before = unsafe { decoded_at.read() };
    let running = (before + 1, packet_ns);
    {
        let mut uploads = UPLOADS.lock().unwrap_or_else(PoisonError::into_inner);
        match uploads.iter_mut().find(|uploads| uploads.player == player) {
            Some(known) => known.running = running,
            None => uploads.push(PlayerUploads {
                player,
                last: None,
                running,
            }),
        }
    }
    detour.original().call(player, data, size);
    // SAFETY: as above.
    let after = unsafe { decoded_at.read() };
    if after == before {
        return;
    }
    // SAFETY: a u32 of the player the decode thread owns; the upload path writes it once, before this read.
    let clock_ms =
        unsafe { core::ptr::with_exposed_provenance::<u32>(player + PLAYER_CLOCK_MS).read() };
    if let Some(known) = UPLOADS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter_mut()
        .find(|uploads| uploads.player == player)
    {
        known.last = Some(running);
    }
    trace::event(&format!(
        "\"ev\":\"dl_movie_upload\",\"frame\":{},\"player\":\"{player:#x}\",\"decoded\":{after},\"ns\":{packet_ns},\"clock_ms\":{clock_ms},\"ms\":{}",
        reveal::frames(),
        clock::engine_ms()
    ));
}
