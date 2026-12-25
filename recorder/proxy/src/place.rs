//! Logs where the line placer puts a page's text block in its container.
//!
//! The low nibble of the flags picks x and the high nibble y: 0x00 top, 0x10 centred, 0x20 bottom.
#![allow(unsafe_code)]

use std::sync::{Mutex, OnceLock, PoisonError};

use detour::{Transaction, TypedDetour};

use crate::{clock, reveal, trace};

const PLACE: usize = 0x0067_0be0;

/// Left, top, right, bottom.
type Rect = [i32; 4];
type Place = extern "C" fn(*const Rect, *mut Rect, u32);

static PLACE_DETOUR: OnceLock<TypedDetour<Place>> = OnceLock::new();
static LAST: Mutex<Option<(Rect, Rect, u32)>> = Mutex::new(None);

/// # Safety
/// `at` must map into the allow-listed exe, whose function sits at this VA with this signature.
pub unsafe fn enable(
    at: fn(usize) -> usize,
    transaction: &mut Transaction<'static>,
) -> Result<(), detour::Error> {
    // SAFETY: the function there is cdecl and takes (container, block, flags).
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
