//! Logs the arguments the shake effect is built with.
#![allow(unsafe_code)]

use std::sync::OnceLock;

use detour::{Transaction, TypedDetour};

use crate::{clock, input, reveal, trace};

const BUILD: usize = 0x0056_05c0;

type Build = extern "C" fn(f32, f32, i32, i32) -> usize;

static BUILD_DETOUR: OnceLock<TypedDetour<Build>> = OnceLock::new();

/// # Safety
/// `at` must map into the allow-listed exe, whose function sits at this VA with this signature.
pub unsafe fn enable(
    at: fn(usize) -> usize,
    transaction: &mut Transaction<'static>,
) -> Result<(), detour::Error> {
    // SAFETY: the function there is cdecl and takes two floats and two ints.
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
