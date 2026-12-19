//! The message window's visibility flag and the frame's fade tweens, so the engine's show/hide rests on the exe's
//! own numbers.
//!
//! Static reading (`objdump` on the reference exe): the `msgframe` tag (`0x71c2f8`, compared at `0x64bca2`) goes to
//! `0x64cb00`, which for `visibility` (`0x71f138`) calls `0x65fed0(0)` or `0x65fed0(1)`: the setter stores the flag in
//! `[0x7bd63c]`, which `0x650810` reads (`0x65fd70`) to decide whether the window shows. The message frame's handler
//! `0x650290` and 21 other call sites fade frame elements with `0x6473b0(element, time)` (to alpha 1) and
//! `0x646f30(element, time)` (to alpha 0), `easeOutCubic` (research/system-screens.md).
//!
//! `0x650bb0` (a page's text going out) sets the flag to 1, then `0x662600` calls `0x661df0(0x650810())`: the window's
//! show/hide. It returns at once when the state `[0x8912fc]` already equals the argument. Otherwise, unless
//! `0x5096f0()` is set, `0x629650()` is 0 or `[0x891308]` is 0, it builds a tween on `0x88f39c`: `alpha` 1 (show) or
//! 0 (hide), `time` 0.3, `transition` `easeOutSine`, `onComplete` `0x662640`; those other cases take the instant path.
//!
//! `msgframe_visible` logs each setter call. `msgframe_show` logs each `0x661df0` call whose argument differs from the
//! state, with `[0x891308]`. `msgframe_fade` logs each fade build: the direction, the element and the
//! time argument, with the frame and the engine clock. `0x650790(window, alpha)` is not hooked: its callers are the
//! text reveal (`0x650150`) and the page clear, so it is the text's alpha, which `text_fade` already logs.
#![allow(unsafe_code)]

use std::sync::OnceLock;

use detour::{Transaction, TypedDetour};

use crate::{clock, input, reveal, trace};

const SET_VISIBLE: usize = 0x0065_fed0;
const SHOW: usize = 0x0066_1df0;
const SHOW_STATE: usize = 0x0089_12fc;
const TWEEN_ENABLED: usize = 0x0089_1308;
const FADE_IN: usize = 0x0064_73b0;
const FADE_OUT: usize = 0x0064_6f30;

type SetVisible = extern "C" fn(i32);
type Show = extern "C" fn(i32);
type Fade = extern "C" fn(usize, f32) -> usize;

static VISIBLE_DETOUR: OnceLock<TypedDetour<SetVisible>> = OnceLock::new();
static SHOW_DETOUR: OnceLock<TypedDetour<Show>> = OnceLock::new();
static AT: OnceLock<fn(usize) -> usize> = OnceLock::new();
static FADE_IN_DETOUR: OnceLock<TypedDetour<Fade>> = OnceLock::new();
static FADE_OUT_DETOUR: OnceLock<TypedDetour<Fade>> = OnceLock::new();

/// Adds the four detours to `reference::install`'s transaction. `at` maps a VA to its address.
///
/// # Safety
/// `at` must map into the allow-listed exe, whose functions sit at these VAs with these signatures.
pub unsafe fn enable(
    at: fn(usize) -> usize,
    transaction: &mut Transaction<'static>,
) -> Result<(), detour::Error> {
    // SAFETY: cdecl with a `push ebp; mov ebp,esp` prologue; `0x64ccdb` and `0x64ccf1` push one int.
    let visible = unsafe { core::mem::transmute::<usize, SetVisible>(at(SET_VISIBLE)) };
    AT.get_or_init(|| at);
    // SAFETY: cdecl with a `push ebp; mov ebp,esp; sub esp,0x80` prologue; `0x662605` pushes one int.
    let show = unsafe { core::mem::transmute::<usize, Show>(at(SHOW)) };
    // SAFETY: cdecl with a `push ebp; mov ebp,esp; sub esp,0xc8` prologue; `0x651c4c` pushes a float, then the element.
    let fade_in = unsafe { core::mem::transmute::<usize, Fade>(at(FADE_IN)) };
    // SAFETY: as above.
    let fade_out = unsafe { core::mem::transmute::<usize, Fade>(at(FADE_OUT)) };
    // SAFETY: each target and hook share the signature.
    let visible = unsafe { TypedDetour::new(visible, visible_hook as SetVisible) }?;
    // SAFETY: as above.
    let show = unsafe { TypedDetour::new(show, show_hook as Show) }?;
    // SAFETY: as above.
    let fade_in = unsafe { TypedDetour::new(fade_in, fade_in_hook as Fade) }?;
    // SAFETY: as above.
    let fade_out = unsafe { TypedDetour::new(fade_out, fade_out_hook as Fade) }?;
    transaction
        .enable(VISIBLE_DETOUR.get_or_init(|| visible))
        .enable(SHOW_DETOUR.get_or_init(|| show))
        .enable(FADE_IN_DETOUR.get_or_init(|| fade_in))
        .enable(FADE_OUT_DETOUR.get_or_init(|| fade_out));
    Ok(())
}

extern "C" fn visible_hook(visible: i32) {
    VISIBLE_DETOUR
        .get()
        .expect("the detour is stored before it is enabled")
        .original()
        .call(visible);
    trace::event(&format!(
        "\"ev\":\"msgframe_visible\",\"frame\":{},\"ms\":{},\"visible\":{visible}",
        reveal::frames(),
        clock::engine_ms()
    ));
    input::on_hook("msgframe_visible");
}

fn global(va: usize) -> u32 {
    let at = AT.get().expect("enable sets AT before any hook runs");
    // SAFETY: a static in the allow-listed exe's image, read as the exe reads it.
    unsafe { core::ptr::with_exposed_provenance::<u32>(at(va)).read_unaligned() }
}

extern "C" fn show_hook(show: i32) {
    let before = global(SHOW_STATE);
    let tween_enabled = global(TWEEN_ENABLED);
    SHOW_DETOUR
        .get()
        .expect("the detour is stored before it is enabled")
        .original()
        .call(show);
    if before == show.cast_unsigned() {
        return;
    }
    trace::event(&format!(
        "\"ev\":\"msgframe_show\",\"frame\":{},\"ms\":{},\"show\":{show},\"before\":{before},\"tween_enabled\":{tween_enabled}",
        reveal::frames(),
        clock::engine_ms()
    ));
    input::on_hook("msgframe_show");
}

extern "C" fn fade_in_hook(element: usize, time: f32) -> usize {
    let original = FADE_IN_DETOUR
        .get()
        .expect("the detour is stored before it is enabled");
    fade("in", element, time);
    original.original().call(element, time)
}

extern "C" fn fade_out_hook(element: usize, time: f32) -> usize {
    let original = FADE_OUT_DETOUR
        .get()
        .expect("the detour is stored before it is enabled");
    fade("out", element, time);
    original.original().call(element, time)
}

fn fade(direction: &str, element: usize, time: f32) {
    trace::event(&format!(
        "\"ev\":\"msgframe_fade\",\"frame\":{},\"ms\":{},\"direction\":\"{direction}\",\"element\":\"{element:#x}\",\"time\":{time}",
        reveal::frames(),
        clock::engine_ms()
    ));
}
