//! Which of the shake effect's arguments is the amplitude and which the time.
//!
//! Static reading (`objdump` on the reference exe): the `shake` tag hands `src` to `0x61ffa0`, then the effect parser
//! `0x55cfd0`, which for the effect names at `0x721728`, `0x721758` and `0x72176c` calls the builder `0x5605c0(a, b,
//! flag, flag)` with two floats read from the query. The detour logs `shake_build` with the arguments, the object it
//! returns and the engine clock. The per-frame offset is not hooked yet.
#![allow(unsafe_code)]

use std::sync::OnceLock;

use detour::{Transaction, TypedDetour};

use crate::{clock, input, reveal, trace};

const BUILD: usize = 0x0056_05c0;

type Build = extern "C" fn(f32, f32, i32, i32) -> usize;

static BUILD_DETOUR: OnceLock<TypedDetour<Build>> = OnceLock::new();

/// Adds the builder's detour to `reference::install`'s transaction. `at` maps a VA to its address.
///
/// # Safety
/// `at` must map into the allow-listed exe, whose function sits at this VA with this signature.
pub unsafe fn enable(
    at: fn(usize) -> usize,
    transaction: &mut Transaction<'static>,
) -> Result<(), detour::Error> {
    // SAFETY: cdecl with a `push ebp; mov ebp,esp` prologue; `0x55d230` pushes two floats and two ints.
    let target = unsafe { core::mem::transmute::<usize, Build>(at(BUILD)) };
    // SAFETY: target and hook share the signature.
    let detour = unsafe { TypedDetour::new(target, build_hook as Build) }?;
    transaction.enable(BUILD_DETOUR.get_or_init(|| detour));
    Ok(())
}

extern "C" fn build_hook(first: f32, second: f32, third: i32, fourth: i32) -> usize {
    let effect = BUILD_DETOUR
        .get()
        .expect("the detour is stored before it is enabled")
        .original()
        .call(first, second, third, fourth);
    trace::event(&format!(
        "\"ev\":\"shake_build\",\"frame\":{},\"ms\":{},\"first\":{first},\"second\":{second},\"third\":{third},\"fourth\":{fourth},\"effect\":\"{effect:#x}\"",
        reveal::frames(),
        clock::engine_ms()
    ));
    input::on_hook("shake_build");
    effect
}
