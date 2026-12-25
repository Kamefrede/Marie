//! Logs the progress of the mask transitions on the engine's own clock.
#![allow(unsafe_code)]

use std::sync::OnceLock;

use detour::{Transaction, TypedDetour};

use crate::{clock, grab, reveal, trace};

const UPDATE: usize = 0x0054_6b30;
const ENGINE_CLOCK: usize = 0x0088_f6a0;
const REVEAL_CLOCK: usize = 0x007e_56fc;
const TWEEN_TIME: usize = 0x0088_f384;

type Update = extern "C" fn(usize, usize) -> u32;

static AT: OnceLock<fn(usize) -> usize> = OnceLock::new();
static UPDATE_DETOUR: OnceLock<TypedDetour<Update>> = OnceLock::new();

/// # Safety
/// `at` must map into the allow-listed exe, whose function sits at this VA with this signature.
pub unsafe fn enable(
    at: fn(usize) -> usize,
    transaction: &mut Transaction<'static>,
) -> Result<(), detour::Error> {
    AT.get_or_init(|| at);
    // SAFETY: the function there is cdecl `(effect, task)`, and its prologue relocates.
    let target = unsafe { core::mem::transmute::<usize, Update>(at(UPDATE)) };
    // SAFETY: target and hook share the signature.
    let detour = unsafe { TypedDetour::new(target, update_hook as Update) }?;
    transaction.enable(UPDATE_DETOUR.get_or_init(|| detour));
    Ok(())
}

/// Milliseconds, 0 before `enable`.
pub fn engine_clock() -> u32 {
    AT.get().map_or(0, |_| read(ENGINE_CLOCK))
}

/// The clock a frame's text reveal reads. A script call after the `Present` still sees the last frame's value.
pub fn reveal_clock() -> u32 {
    AT.get().map_or(0, |_| read(REVEAL_CLOCK))
}

/// 0 before `enable`.
pub fn tween_time() -> f32 {
    AT.get().map_or(0.0, |_| f32::from_bits(read(TWEEN_TIME)))
}

const fn read(address: usize) -> u32 {
    // SAFETY: an aligned u32 the exe itself reads at this address: a static, or a field of a live effect or task.
    unsafe { core::ptr::with_exposed_provenance::<u32>(address).read_unaligned() }
}

fn global(va: usize) -> u32 {
    read(AT.get().expect("enable sets AT before any hook runs")(va))
}

extern "C" fn update_hook(effect: usize, task: usize) -> u32 {
    let result = UPDATE_DETOUR
        .get()
        .expect("the detour is stored before it is enabled")
        .original()
        .call(effect, task);
    grab::mask_ticked();
    let data = read(effect + 0x1c) as usize;
    trace::event(&format!(
        "\"ev\":\"mask_tick\",\"frame\":{},\"ms\":{},\"clock\":{},\"effect\":\"{effect:#x}\",\"start\":{},\"state\":{},\"time\":{},\"progress\":{}",
        reveal::frames(),
        clock::engine_ms(),
        global(ENGINE_CLOCK),
        read(task + 0x10),
        read(task + 4),
        f32::from_bits(read(data + 8)),
        f32::from_bits(read(data + 0xc))
    ));
    result
}
