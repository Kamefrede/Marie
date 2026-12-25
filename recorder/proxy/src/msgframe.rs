//! Logs when the message window, its name plate and its frame show, hide and fade.
#![allow(unsafe_code)]

use std::sync::OnceLock;

use detour::{Transaction, TypedDetour};

use crate::{clock, input, reveal, trace};

const SET_VISIBLE: usize = 0x0065_fed0;
const SHOW: usize = 0x0066_1df0;
const SHOW_STATE: usize = 0x0089_12fc;
const TWEEN_ENABLED: usize = 0x0089_1308;
const NAME_SHOW: usize = 0x0066_2330;
const NAME_STATE: usize = 0x0089_1300;
const NAME_TWEEN_ENABLED: usize = 0x0089_130c;
const SKIP_CHECK: usize = 0x0050_96f0;
const SHOW_ANIMATION: usize = 0x0088_bfe8;
const CG: usize = 0x0064_c390;
const FADE_IN: usize = 0x0064_73b0;
const FADE_OUT: usize = 0x0064_6f30;

type SetVisible = extern "C" fn(i32);
type Show = extern "C" fn(i32);
type Cg = extern "C" fn(usize);
type Fade = extern "C" fn(usize, f32) -> usize;

static VISIBLE_DETOUR: OnceLock<TypedDetour<SetVisible>> = OnceLock::new();
static SHOW_DETOUR: OnceLock<TypedDetour<Show>> = OnceLock::new();
static NAME_DETOUR: OnceLock<TypedDetour<Show>> = OnceLock::new();
static CG_DETOUR: OnceLock<TypedDetour<Cg>> = OnceLock::new();
static AT: OnceLock<fn(usize) -> usize> = OnceLock::new();
static FADE_IN_DETOUR: OnceLock<TypedDetour<Fade>> = OnceLock::new();
static FADE_OUT_DETOUR: OnceLock<TypedDetour<Fade>> = OnceLock::new();

/// # Safety
/// `at` must map into the allow-listed exe, whose functions sit at these VAs with these signatures.
pub unsafe fn enable(
    at: fn(usize) -> usize,
    transaction: &mut Transaction<'static>,
) -> Result<(), detour::Error> {
    // SAFETY: the function there is cdecl and takes one int.
    let visible = unsafe { core::mem::transmute::<usize, SetVisible>(at(SET_VISIBLE)) };
    AT.get_or_init(|| at);
    // SAFETY: the function there is cdecl and takes one int.
    let show = unsafe { core::mem::transmute::<usize, Show>(at(SHOW)) };
    // SAFETY: the function there is cdecl and takes one int.
    let name = unsafe { core::mem::transmute::<usize, Show>(at(NAME_SHOW)) };
    // SAFETY: the function there is cdecl and takes the tag. No caller reads its return.
    let cg = unsafe { core::mem::transmute::<usize, Cg>(at(CG)) };
    // SAFETY: the function there is cdecl and takes the element, then a float.
    let fade_in = unsafe { core::mem::transmute::<usize, Fade>(at(FADE_IN)) };
    // SAFETY: as above.
    let fade_out = unsafe { core::mem::transmute::<usize, Fade>(at(FADE_OUT)) };
    // SAFETY: each target and hook share the signature.
    let visible = unsafe { TypedDetour::new(visible, visible_hook as SetVisible) }?;
    // SAFETY: as above.
    let show = unsafe { TypedDetour::new(show, show_hook as Show) }?;
    // SAFETY: as above.
    let name = unsafe { TypedDetour::new(name, name_hook as Show) }?;
    // SAFETY: as above.
    let cg = unsafe { TypedDetour::new(cg, cg_hook as Cg) }?;
    // SAFETY: as above.
    let fade_in = unsafe { TypedDetour::new(fade_in, fade_in_hook as Fade) }?;
    // SAFETY: as above.
    let fade_out = unsafe { TypedDetour::new(fade_out, fade_out_hook as Fade) }?;
    transaction
        .enable(VISIBLE_DETOUR.get_or_init(|| visible))
        .enable(SHOW_DETOUR.get_or_init(|| show))
        .enable(NAME_DETOUR.get_or_init(|| name))
        .enable(CG_DETOUR.get_or_init(|| cg))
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
    let instant = instant_conditions(TWEEN_ENABLED);
    SHOW_DETOUR
        .get()
        .expect("the detour is stored before it is enabled")
        .original()
        .call(show);
    if before == show.cast_unsigned() {
        return;
    }
    trace::event(&format!(
        "\"ev\":\"msgframe_show\",\"frame\":{},\"ms\":{},\"show\":{show},\"before\":{before},{instant}",
        reveal::frames(),
        clock::engine_ms()
    ));
    input::on_hook("msgframe_show");
}

extern "C" fn name_hook(show: i32) {
    let before = global(NAME_STATE);
    let instant = instant_conditions(NAME_TWEEN_ENABLED);
    NAME_DETOUR
        .get()
        .expect("the detour is stored before it is enabled")
        .original()
        .call(show);
    if before == show.cast_unsigned() {
        return;
    }
    trace::event(&format!(
        "\"ev\":\"name_show\",\"frame\":{},\"ms\":{},\"show\":{show},\"before\":{before},{instant}",
        reveal::frames(),
        clock::engine_ms()
    ));
    input::on_hook("name_show");
}

extern "C" fn cg_hook(tag: usize) {
    cg_apply("enter");
    CG_DETOUR
        .get()
        .expect("the detour is stored before it is enabled")
        .original()
        .call(tag);
    cg_apply("exit");
}

fn cg_apply(point: &str) {
    trace::event(&format!(
        "\"ev\":\"cg_apply\",\"frame\":{},\"ms\":{},\"point\":\"{point}\"",
        reveal::frames(),
        clock::engine_ms()
    ));
}

/// The window skips its tween when `skip` is set or either of the other values is 0.
fn instant_conditions(tween_enabled: usize) -> String {
    let at = AT.get().expect("enable sets AT before any hook runs");
    // SAFETY: a cdecl function of no arguments in the allow-listed exe that only reads input state and globals; the
    // hooked function calls it itself on the same thread.
    let skip_check =
        unsafe { core::mem::transmute::<usize, extern "C" fn() -> i32>(at(SKIP_CHECK)) };
    let skip = skip_check();
    let show_animation = global(SHOW_ANIMATION);
    let tween_enabled = global(tween_enabled);
    let instant = skip != 0 || show_animation == 0 || tween_enabled == 0;
    format!(
        "\"skip\":{skip},\"show_animation\":{show_animation},\"tween_enabled\":{tween_enabled},\"instant\":{instant}"
    )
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
