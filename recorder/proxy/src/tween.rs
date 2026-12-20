//! The tween system's 0.3 s tweens and their easing, so the name plate's fade curve rests on the exe's own values.
//!
//! Static reading (`objdump` on the reference exe): `0x63d070(target, params)` builds every script tween. It reads
//! `time` and `delay`, then looks the lower-cased `transition` up in the curve map `[0x88f360]`; an absent key finds no
//! curve, and the builder falls back to `easeoutexpo` (`0x7683f0`). It then constructs the tween with
//! `0x63c650` (thiscall `(tween, target, start ms, end ms, curve)`, `ret 0x10`): start = now + delay * 1000 / `[0x7bd3c8]`
//! (1.0), end = start + time * 1000 / the same. The curves are cdecl `(t, b, c, d) -> float` in Caurina's form, registered
//! by name around `0x640e00`-`0x641100`: `easeoutexpo` is `0x63f860` (`t == d ? b + c : c * 1.001 * (1 - 2^(-10 t / d)) + b`)
//! and `easeoutsine` is `0x640080`.
//!
//! `tween_build` logs each construction whose length is near 0.3 s, with the target, the curve, and the window's and the
//! plate's targets (`[0x891308]`, `[0x89130c]`) at that point. `tween_ease` logs each call of the two curves with a `d`
//! near 300 ms: `t`, `b`, `c`, `d` and the result, with the frame and the engine clock.
//!
//! Where the two alphas land: the window's per-frame update `0x6505c0` reads the window's alpha `0x661a10()` (W) and the
//! plate's `0x661920()` (P, the `alpha` slot of the table `[0x89130c]`), then sets frame elements through
//! `0x637a20(frame, element, alpha)`: 4 gets W times `0x6201c0()`, 5 gets W, 6 and 7 get P (not multiplied by W).
//! `frame_alpha` logs each `0x637a20` call to elements 4-7 whose alpha differs from that element's last one.
//!
//! The tween clock: the main loop runs the tween tick `0x641630` once per pass. It sets now = `timeGetTime()` - base
//! (`[0x88f384]` float ms, base `[0x88f388]`, pass count `[0x88f38c]`; the base is taken when the first tween starts and
//! all three go back to 0 once no tween is left), then `0x642390` evaluates every tween at that now. In draw-list runs,
//! `tween_tick` logs each `0x642390` call with the base and now, so base + now is the update time on the same scaled
//! clock as `dl_frame`'s `ms`, and `tween_build` logs every tween, not only the 0.3 s ones.
#![allow(unsafe_code)]

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};

use detour::{Transaction, TypedDetour};

use crate::{clock, drawlist, reveal, trace};

const IMAGE_BASE: usize = 0x0040_0000;
const BUILD: usize = 0x0063_c650;
const EASE_OUT_EXPO: usize = 0x0063_f860;
const EASE_OUT_SINE: usize = 0x0064_0080;
const SET_ELEMENT_ALPHA: usize = 0x0063_7a20;
const WINDOW_TARGET: usize = 0x0089_1308;
const PLATE_TARGET: usize = 0x0089_130c;
const RUN_TWEENS: usize = 0x0064_2390;
const TWEEN_NOW: usize = 0x0088_f384;
const TWEEN_BASE: usize = 0x0088_f388;
const TWEEN_PASS: usize = 0x0088_f38c;

type Build = extern "thiscall" fn(usize, usize, f32, f32, usize) -> usize;
type Ease = extern "C" fn(f32, f32, f32, f32) -> f32;
type SetElementAlpha = extern "C" fn(usize, i32, f32);
type RunTweens = extern "C" fn() -> u8;

static AT: OnceLock<fn(usize) -> usize> = OnceLock::new();
static BUILD_DETOUR: OnceLock<TypedDetour<Build>> = OnceLock::new();
static EXPO_DETOUR: OnceLock<TypedDetour<Ease>> = OnceLock::new();
static SINE_DETOUR: OnceLock<TypedDetour<Ease>> = OnceLock::new();
static ELEMENT_DETOUR: OnceLock<TypedDetour<SetElementAlpha>> = OnceLock::new();
static RUN_DETOUR: OnceLock<TypedDetour<RunTweens>> = OnceLock::new();
/// The last alpha bits logged for elements 4-7; `u32::MAX` is no float `0x637a20` is handed.
static LAST_ALPHA: [AtomicU32; 4] = [const { AtomicU32::new(u32::MAX) }; 4];

/// Adds the four detours (five in draw-list runs) to `reference::install`'s transaction. `at` maps a VA to its address.
///
/// # Safety
/// `at` must map into the allow-listed exe, whose functions sit at these VAs with these signatures.
pub unsafe fn enable(
    at: fn(usize) -> usize,
    transaction: &mut Transaction<'static>,
) -> Result<(), detour::Error> {
    AT.get_or_init(|| at);
    // SAFETY: thiscall with four stack arguments (`ret 0x10`); the prologue `push ebp; mov ebp,esp; push -1` relocates.
    let build = unsafe { core::mem::transmute::<usize, Build>(at(BUILD)) };
    // SAFETY: cdecl leaf functions of four floats returning in st0; `push ebp; mov ebp,esp; movss xmm,[ebp+8]` relocates.
    let expo = unsafe { core::mem::transmute::<usize, Ease>(at(EASE_OUT_EXPO)) };
    // SAFETY: as above.
    let sine = unsafe { core::mem::transmute::<usize, Ease>(at(EASE_OUT_SINE)) };
    // SAFETY: cdecl `(frame, element, alpha)` with no return its callers read; `push ebp; mov ebp,esp; mov eax,[ebp+8]`
    // relocates.
    let element = unsafe { core::mem::transmute::<usize, SetElementAlpha>(at(SET_ELEMENT_ALPHA)) };
    // SAFETY: each target and hook share the signature.
    let build = unsafe { TypedDetour::new(build, build_hook as Build) }?;
    // SAFETY: as above.
    let expo = unsafe { TypedDetour::new(expo, expo_hook as Ease) }?;
    // SAFETY: as above.
    let sine = unsafe { TypedDetour::new(sine, sine_hook as Ease) }?;
    // SAFETY: as above.
    let element = unsafe { TypedDetour::new(element, element_hook as SetElementAlpha) }?;
    transaction
        .enable(ELEMENT_DETOUR.get_or_init(|| element))
        .enable(BUILD_DETOUR.get_or_init(|| build))
        .enable(EXPO_DETOUR.get_or_init(|| expo))
        .enable(SINE_DETOUR.get_or_init(|| sine));
    if drawlist::enabled() {
        // SAFETY: cdecl, no arguments, returns in al; `push edi; mov edi,[abs]` relocates.
        let run = unsafe { core::mem::transmute::<usize, RunTweens>(at(RUN_TWEENS)) };
        // SAFETY: target and hook share the signature.
        let run = unsafe { TypedDetour::new(run, run_hook as RunTweens) }?;
        transaction.enable(RUN_DETOUR.get_or_init(|| run));
    }
    Ok(())
}

fn global(va: usize) -> u32 {
    let at = AT.get().expect("enable sets AT before any hook runs");
    // SAFETY: a static in the allow-listed exe's image, read as the exe reads it.
    unsafe { core::ptr::with_exposed_provenance::<u32>(at(va)).read_unaligned() }
}

fn near_300(length: f32) -> bool {
    (250.0..=350.0).contains(&length)
}

extern "thiscall" fn build_hook(
    tween: usize,
    target: usize,
    start: f32,
    end: f32,
    curve: usize,
) -> usize {
    let result = BUILD_DETOUR
        .get()
        .expect("the detour is stored before it is enabled")
        .original()
        .call(tween, target, start, end, curve);
    if near_300(end - start) || drawlist::enabled() {
        let image = AT.get().expect("enable sets AT before any hook runs")(IMAGE_BASE);
        let curve_va = curve.wrapping_sub(image) + IMAGE_BASE;
        trace::event(&format!(
            "\"ev\":\"tween_build\",\"frame\":{},\"ms\":{},\"tween\":\"{tween:#x}\",\"target\":\"{target:#x}\",\"start\":{start},\"end\":{end},\"curve\":\"{curve_va:#x}\",\"window\":\"{:#x}\",\"plate\":\"{:#x}\"",
            reveal::frames(),
            clock::engine_ms(),
            global(WINDOW_TARGET),
            global(PLATE_TARGET)
        ));
    }
    result
}

extern "C" fn run_hook() -> u8 {
    let now = f32::from_bits(global(TWEEN_NOW));
    trace::event(&format!(
        "\"ev\":\"tween_tick\",\"frame\":{},\"ms\":{},\"base\":{},\"now\":{now},\"pass\":{}",
        reveal::frames(),
        clock::engine_ms(),
        global(TWEEN_BASE),
        global(TWEEN_PASS)
    ));
    RUN_DETOUR
        .get()
        .expect("the detour is stored before it is enabled")
        .original()
        .call()
}

extern "C" fn expo_hook(t: f32, b: f32, c: f32, d: f32) -> f32 {
    let value = EXPO_DETOUR
        .get()
        .expect("the detour is stored before it is enabled")
        .original()
        .call(t, b, c, d);
    ease("expo", t, b, c, d, value);
    value
}

extern "C" fn sine_hook(t: f32, b: f32, c: f32, d: f32) -> f32 {
    let value = SINE_DETOUR
        .get()
        .expect("the detour is stored before it is enabled")
        .original()
        .call(t, b, c, d);
    ease("sine", t, b, c, d, value);
    value
}

fn ease(curve: &str, t: f32, b: f32, c: f32, d: f32, value: f32) {
    if !near_300(d) {
        return;
    }
    trace::event(&format!(
        "\"ev\":\"tween_ease\",\"frame\":{},\"ms\":{},\"curve\":\"{curve}\",\"t\":{t},\"b\":{b},\"c\":{c},\"d\":{d},\"value\":{value}",
        reveal::frames(),
        clock::engine_ms()
    ));
}

extern "C" fn element_hook(frame: usize, element: i32, alpha: f32) {
    ELEMENT_DETOUR
        .get()
        .expect("the detour is stored before it is enabled")
        .original()
        .call(frame, element, alpha);
    let Some(last) = usize::try_from(element - 4)
        .ok()
        .and_then(|slot| LAST_ALPHA.get(slot))
    else {
        return;
    };
    if last.swap(alpha.to_bits(), Ordering::Relaxed) == alpha.to_bits() {
        return;
    }
    trace::event(&format!(
        "\"ev\":\"frame_alpha\",\"frame\":{},\"ms\":{},\"object\":\"{frame:#x}\",\"element\":{element},\"alpha\":{alpha}",
        reveal::frames(),
        clock::engine_ms()
    ));
}
