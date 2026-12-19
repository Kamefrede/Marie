//! Where the line placer puts a page's text block in its container, so message 173's placement rule rests on the
//! exe's own rectangles.
//!
//! Static reading (`objdump` on the reference exe): `0x672430` (the line placer) calls `0x670be0(container, block,
//! [0x89279c] | 0xf)` at `0x672cd6`, its only caller. `0x670be0` (cdecl, `(*const RECT, *mut RECT, flags)`) moves
//! `block` inside `container` by the flags: the low nibble picks x, the high nibble y (0x00 top, 0x10 centred, 0x20
//! bottom), and it writes the result back into `block` with `SetRect`.
//!
//! The detour logs one `text_place` event per call whose container, block and flags differ from the previous call's,
//! so a page re-formatted every frame logs once: the three inputs and the rectangle written.
#![allow(unsafe_code)]

use std::sync::{Mutex, OnceLock, PoisonError};

use detour::{Transaction, TypedDetour};

use crate::{clock, reveal, trace};

const PLACE: usize = 0x0067_0be0;

/// A Win32 `RECT`: left, top, right, bottom.
type Rect = [i32; 4];
type Place = extern "C" fn(*const Rect, *mut Rect, u32);

static PLACE_DETOUR: OnceLock<TypedDetour<Place>> = OnceLock::new();
static LAST: Mutex<Option<(Rect, Rect, u32)>> = Mutex::new(None);

/// Adds the placer's detour to `reference::install`'s transaction. `at` maps a VA to its address.
///
/// # Safety
/// `at` must map into the allow-listed exe, whose function sits at this VA with this signature.
pub unsafe fn enable(
    at: fn(usize) -> usize,
    transaction: &mut Transaction<'static>,
) -> Result<(), detour::Error> {
    // SAFETY: cdecl with a `push ebp; mov ebp,esp` prologue; `0x672cd6` pushes (container, block, flags).
    let target = unsafe { core::mem::transmute::<usize, Place>(at(PLACE)) };
    // SAFETY: target and hook share the signature, and the one caller passes all three arguments.
    let detour = unsafe { TypedDetour::new(target, place_hook as Place) }?;
    transaction.enable(PLACE_DETOUR.get_or_init(|| detour));
    Ok(())
}

fn rect_json(rect: &Rect) -> String {
    format!("[{},{},{},{}]", rect[0], rect[1], rect[2], rect[3])
}

extern "C" fn place_hook(container: *const Rect, block: *mut Rect, flags: u32) {
    // SAFETY: the caller passes two live RECTs on its stack, which the original reads the same way.
    let inputs = unsafe { (container.read_unaligned(), block.read_unaligned()) };
    let detour = PLACE_DETOUR
        .get()
        .expect("the detour is stored before it is enabled");
    detour.original().call(container, block, flags);
    let key = (inputs.0, inputs.1, flags);
    let fresh = LAST
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .replace(key)
        != Some(key);
    if !fresh {
        return;
    }
    // SAFETY: as above; the original has written its result.
    let placed = unsafe { block.read_unaligned() };
    trace::event(&format!(
        "\"ev\":\"text_place\",\"frame\":{},\"ms\":{},\"container\":{},\"block\":{},\"flags\":\"{flags:#x}\",\"placed\":{}",
        reveal::frames(),
        clock::engine_ms(),
        rect_json(&inputs.0),
        rect_json(&inputs.1),
        rect_json(&placed)
    ));
}
