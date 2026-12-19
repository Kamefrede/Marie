//! What colour a `<message color=...>` tag applies, so the engine's message colour rests on the exe's own state.
//!
//! Static reading (`objdump` on the reference exe): the tag table sends `message` (`0x71ea48`, compared at `0x64bec2`)
//! to `0x64c9d0(tag)`. It reads `color` (`0x71b1a8`). Empty: nothing changes. `user` (`0x71bab0`): `0x65fec0(1)` sets
//! `[0x8912c4]` = 1, the player's own colour. Anything else: `0x65f050` parses it, `0x660020` stores it in
//! `[0x7bd634]`, and `0x65fec0(0)` clears `[0x8912c4]`.
//!
//! The detour logs `message_color` after the handler returns: the stored colour and the use-the-player's-colour flag,
//! with the engine clock.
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

/// Adds the handler's detour to `reference::install`'s transaction. `at` maps a VA to its address.
///
/// # Safety
/// `at` must map into the allow-listed exe, whose function sits at this VA with this signature.
pub unsafe fn enable(
    at: fn(usize) -> usize,
    transaction: &mut Transaction<'static>,
) -> Result<(), detour::Error> {
    AT.get_or_init(|| at);
    // SAFETY: cdecl with a `push ebp; mov ebp,esp; push ecx; push esi` prologue; `0x64bed4` pushes the tag.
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
