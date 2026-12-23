//! The animators' clock under skip, behind `MARIE_RECORDER_ANIMATORS=1` (moving-4).
//!
//! Static reading (`objdump` on the reference exe): `0x6568b0(animator, now, out x, out y, out z)` hands its animator's
//! curve `[animator+0x24]` to `0x6568d0(animator, curve, now, out x, out y, out z)` (cdecl). The animator holds running
//! `+0`, start `+4`, from `+8..+0x10`, to `+0x14..+0x1c` and duration `+0x20`. While it has no start, `0x633930`
//! (`[0x88c294]` > 0) holds it at its from (to when its duration is 0); otherwise its start becomes the clock
//! `0x657330()`, which is `[0x7e56fc]`. The camera's view `0x656ca0(camera, now, ...)` reads its pan, rotation and zoom
//! animators at `camera+0x34`, `+0x5c` and `+0x84`.
//!
//! `anim_read` logs each animator read that is running or was before it, with its fields before the read, its curve
//! and the point it wrote, the start after, the `now` it is handed, the clock, `[0x88c294]` and the skip check
//! `0x5096f0`. `camera_view` logs each view.
//!
//! An SVG reads another clock (moving-5): `0x62f790(svg, seconds)` sets an SVG document's time, which the story
//! layer's caller `0x62f3f0` takes from `0x6492d0()` = `[0x88f6a0]`. `0x649370` sets that from `[0x88f6b4]`, which
//! `0x517d06` fills with `timeGetTime() - [0x88f6ac]` (the time `0x649310` paused, around loads) each frame, plus 66 ms
//! under skip while `[0x88c01c]` or `[0x88f9a0]` is set. `svg_time` logs each set with those words.
//!
//! A `<shake>`'s tweens (`0x5605c0`: `time`, `delay`, `transition`) run on a third clock: the frame loop's
//! `0x642440` -> `0x641630` sets `[0x88f384]` = `timeGetTime() - [0x88f388]` while `[0x88f380]` holds, then steps
//! the tweens (`0x642390`). `tweener` logs each step that runs, with that time after it.
#![allow(unsafe_code)]

use std::sync::OnceLock;

use detour::{Transaction, TypedDetour};

use crate::{clock, reveal, trace};

const READ: usize = 0x0065_68d0;
const VIEW: usize = 0x0065_6ca0;
const CLOCK: usize = 0x007e_56fc;
const HOLD: usize = 0x0088_c294;
const SKIP_CHECK: usize = 0x0050_96f0;
const SVG_TIME: usize = 0x0062_f790;
const SVG_CLOCK: usize = 0x0088_f6a0;
const SVG_PAUSED: usize = 0x0088_f6ac;
const SVG_PAUSING: usize = 0x0088_f6a4;
const SVG_LEAD: [usize; 2] = [0x0088_c01c, 0x0088_f9a0];
const TWEENER: usize = 0x0064_1630;
const TWEENER_ON: usize = 0x0088_f380;
const TWEENER_TIME: usize = 0x0088_f384;

type Read = extern "C" fn(usize, usize, i32, usize, usize, usize) -> u32;
type View = extern "C" fn(usize, i32, usize, usize, usize, usize, usize, usize) -> u32;
type SvgTime = extern "C" fn(usize, f32) -> u32;
type Tweener = extern "C" fn() -> u32;

static AT: OnceLock<fn(usize) -> usize> = OnceLock::new();
static READ_DETOUR: OnceLock<TypedDetour<Read>> = OnceLock::new();
static VIEW_DETOUR: OnceLock<TypedDetour<View>> = OnceLock::new();
static SVG_TIME_DETOUR: OnceLock<TypedDetour<SvgTime>> = OnceLock::new();
static TWEENER_DETOUR: OnceLock<TypedDetour<Tweener>> = OnceLock::new();

pub fn enabled() -> bool {
    std::env::var("MARIE_RECORDER_ANIMATORS").is_ok_and(|value| value == "1")
}

/// Adds the four detours to `reference::install`'s transaction. `at` maps a VA to its address.
///
/// # Safety
/// `at` must map into the allow-listed exe, whose functions sit at these VAs with these signatures.
pub unsafe fn enable(
    at: fn(usize) -> usize,
    transaction: &mut Transaction<'static>,
) -> Result<(), detour::Error> {
    AT.get_or_init(|| at);
    // SAFETY: cdecl, six stack arguments, `ret`; `push ebp; mov ebp,esp; push esi; mov esi,[ebp+8]` relocates.
    let read = unsafe { core::mem::transmute::<usize, Read>(at(READ)) };
    // SAFETY: cdecl (its callers pop); the hook passes on the eight argument slots it reads, `0x8`-`0x24`, and the
    // prologue `push ebp; mov ebp,esp; sub esp,0x194` relocates.
    let view = unsafe { core::mem::transmute::<usize, View>(at(VIEW)) };
    // SAFETY: cdecl (its callers pop eight bytes), no return value read; `push ebp; mov ebp,esp; sub esp,0xc;
    // push esi` relocates.
    let svg_time = unsafe { core::mem::transmute::<usize, SvgTime>(at(SVG_TIME)) };
    // SAFETY: no arguments, no return value read; `cmp byte [0x88f380],0` relocates.
    let tweener = unsafe { core::mem::transmute::<usize, Tweener>(at(TWEENER)) };
    // SAFETY: each target and hook share the signature.
    let read = unsafe { TypedDetour::new(read, read_hook as Read) }?;
    // SAFETY: as above.
    let view = unsafe { TypedDetour::new(view, view_hook as View) }?;
    // SAFETY: as above.
    let svg_time = unsafe { TypedDetour::new(svg_time, svg_time_hook as SvgTime) }?;
    // SAFETY: as above.
    let tweener = unsafe { TypedDetour::new(tweener, tweener_hook as Tweener) }?;
    transaction
        .enable(READ_DETOUR.get_or_init(|| read))
        .enable(VIEW_DETOUR.get_or_init(|| view))
        .enable(SVG_TIME_DETOUR.get_or_init(|| svg_time))
        .enable(TWEENER_DETOUR.get_or_init(|| tweener));
    Ok(())
}

fn at(va: usize) -> usize {
    AT.get().expect("enable sets AT before any hook runs")(va)
}

const fn word(address: usize) -> u32 {
    // SAFETY: an animator field or a static the exe itself reads on this thread.
    unsafe { core::ptr::with_exposed_provenance::<u32>(address).read_unaligned() }
}

const fn float(address: usize) -> f32 {
    f32::from_bits(word(address))
}

fn state() -> String {
    // SAFETY: a cdecl function of no arguments that reads input state and globals; the exe calls it each frame.
    let skip_check =
        unsafe { core::mem::transmute::<usize, extern "C" fn() -> i32>(at(SKIP_CHECK)) };
    format!(
        "\"frame\":{},\"ms\":{},\"clock\":{},\"hold\":{},\"skip\":{}",
        reveal::frames(),
        clock::engine_ms(),
        word(at(CLOCK)),
        word(at(HOLD)).cast_signed(),
        skip_check()
    )
}

extern "C" fn read_hook(
    animator: usize,
    curve: usize,
    now: i32,
    x: usize,
    y: usize,
    z: usize,
) -> u32 {
    let running = word(animator);
    let start = word(animator + 4);
    let fields = format!(
        "\"from\":[{},{},{}],\"to\":[{},{},{}],\"duration\":{}",
        float(animator + 8),
        float(animator + 0xc),
        float(animator + 0x10),
        float(animator + 0x14),
        float(animator + 0x18),
        float(animator + 0x1c),
        float(animator + 0x20)
    );
    let before = state();
    let result = READ_DETOUR
        .get()
        .expect("the detour is stored before it is enabled")
        .original()
        .call(animator, curve, now, x, y, z);
    if running != 0 || word(animator) != 0 {
        trace::event(&format!(
            "\"ev\":\"anim_read\",\"anim\":\"{animator:#x}\",\"running\":{running},\"start\":{start},\"start_after\":{},\"running_after\":{},\"now\":{now},\"curve\":{curve},\"out\":[{},{},{}],{fields},{before}",
            word(animator + 4),
            word(animator),
            float(x),
            float(y),
            float(z)
        ));
    }
    result
}

extern "C" fn view_hook(
    camera: usize,
    now: i32,
    third: usize,
    fourth: usize,
    fifth: usize,
    sixth: usize,
    seventh: usize,
    eighth: usize,
) -> u32 {
    trace::event(&format!(
        "\"ev\":\"camera_view\",\"camera\":\"{camera:#x}\",\"now\":{now},{}",
        state()
    ));
    VIEW_DETOUR
        .get()
        .expect("the detour is stored before it is enabled")
        .original()
        .call(camera, now, third, fourth, fifth, sixth, seventh, eighth)
}

extern "C" fn svg_time_hook(svg: usize, seconds: f32) -> u32 {
    trace::event(&format!(
        "\"ev\":\"svg_time\",\"svg\":\"{svg:#x}\",\"seconds\":{seconds},\"svg_clock\":{},\"paused\":{},\"pausing\":{},\"lead\":[{},{}],{}",
        word(at(SVG_CLOCK)),
        word(at(SVG_PAUSED)),
        word(at(SVG_PAUSING)),
        word(at(SVG_LEAD[0])),
        word(at(SVG_LEAD[1])),
        state()
    ));
    SVG_TIME_DETOUR
        .get()
        .expect("the detour is stored before it is enabled")
        .original()
        .call(svg, seconds)
}

extern "C" fn tweener_hook() -> u32 {
    let on = word(at(TWEENER_ON)) & 0xff;
    let result = TWEENER_DETOUR
        .get()
        .expect("the detour is stored before it is enabled")
        .original()
        .call();
    if on != 0 {
        trace::event(&format!(
            "\"ev\":\"tweener\",\"time\":{},\"on_after\":{},{}",
            float(at(TWEENER_TIME)),
            word(at(TWEENER_ON)) & 0xff,
            state()
        ));
    }
    result
}
