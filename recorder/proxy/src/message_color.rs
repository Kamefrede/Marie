//! Logs the colour each `<message color=...>` tag applies.
#![allow(unsafe_code)]

use std::sync::OnceLock;

use detour::{Transaction, TypedDetour};

use crate::{clock, input, reveal, trace};

const HANDLER: usize = 0x0064_c9d0;
const COLOR: usize = 0x007b_d634;
const USE_PLAYER_COLOR: usize = 0x0089_12c4;

type Handler = extern "C" fn(usize);

static DETOUR: OnceLock<TypedDetour<Handler>> = OnceLock::new();
static AT: OnceLock<fn(usize) -> usize> = OnceLock::new();

fn global(va: usize) -> u32 {
    let at = AT.get().expect("enable sets AT before any hook runs");
    // SAFETY: a static in the allow-listed exe's image, read as the exe reads it.
    unsafe { core::ptr::with_exposed_provenance::<u32>(at(va)).read_unaligned() }
}

/// # Safety
/// `at` must map into the allow-listed exe, whose function sits at this VA with this signature.
pub unsafe fn enable(
    at: fn(usize) -> usize,
    transaction: &mut Transaction<'static>,
) -> Result<(), detour::Error> {
    AT.get_or_init(|| at);
    // SAFETY: the function there is cdecl and takes the tag.
    let target = unsafe { core::mem::transmute::<usize, Handler>(at(HANDLER)) };
    // SAFETY: target and hook share the signature.
    let detour = unsafe { TypedDetour::new(target, handler_hook as Handler) }?;
    transaction.enable(DETOUR.get_or_init(|| detour));
    Ok(())
}

extern "C" fn handler_hook(tag: usize) {
    DETOUR
        .get()
        .expect("the detour is stored before it is enabled")
        .original()
        .call(tag);
    trace::event(&format!(
        "\"ev\":\"message_color\",\"frame\":{},\"ms\":{},\"color\":\"{:#010x}\",\"use_player_color\":{}",
        reveal::frames(),
        clock::engine_ms(),
        global(COLOR),
        global(USE_PLAYER_COLOR)
    ));
    input::on_hook("message_color");
}
