//! The mask transitions' progress, so a fit of the sweep rests on the exe's own clock and start.
//!
//! Static reading (`objdump` on the reference exe): `EFFECT_overlap` and `EFFECT_wipe` share the update `0x546b30`
//! (cdecl `(effect, task)`, returns 0). It takes t = (clock - `task[+0x10]`) / 1000, where clock is `0x6492d0` =
//! `[0x88f6a0]`, the engine's millisecond clock; it caps t at the effect's `time` (`[effect[+0x1c]]+8`, seconds) or on
//! skip, and stores the progress t / time at `[effect[+0x1c]]+0xc`. `mask_tick` logs each call: the clock, the task's
//! start and state (`task[+4]`, 1 = running), the time and the progress the call stored.
//! `engine_clock` hands `[0x88f6a0]` to `dl_frame`, so every frame carries the clock the progress was taken on.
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

/// Adds the update's detour to `reference::install`'s transaction. `at` maps a VA to its address.
///
/// # Safety
/// `at` must map into the allow-listed exe, whose function sits at this VA with this signature.
pub unsafe fn enable(
    at: fn(usize) -> usize,
    transaction: &mut Transaction<'static>,
) -> Result<(), detour::Error> {
    AT.get_or_init(|| at);
    // SAFETY: cdecl `(effect, task)` returning in eax; the prologue `push ebp; mov ebp,esp; push edi; call rel32`
    // relocates (the call is re-encoded for the trampoline).
    let target = unsafe { core::mem::transmute::<usize, Update>(at(UPDATE)) };
    // SAFETY: target and hook share the signature.
    let detour = unsafe { TypedDetour::new(target, update_hook as Update) }?;
    transaction.enable(UPDATE_DETOUR.get_or_init(|| detour));
    Ok(())
}

/// `[0x88f6a0]` now; 0 before `enable`.
pub fn engine_clock() -> u32 {
    AT.get().map_or(0, |_| read(ENGINE_CLOCK))
}

/// `[0x7e56fc]` now, the clock a frame's text reveal reads (`0x650150`) and a script call after the `Present` still
/// sees (window-fade-10: a segment's start is the frame before's value); 0 before `enable`.
pub fn reveal_clock() -> u32 {
    AT.get().map_or(0, |_| read(REVEAL_CLOCK))
}

/// `[0x88f384]` now, the time the frame loop's tween pass (`0x641630`) last stepped the tweens on; 0 before `enable`.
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
