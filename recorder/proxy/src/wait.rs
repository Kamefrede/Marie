//! When a `<wait>` tag's wait ends, and what ends it, so the engine's `Wait::Time` rests on the exe's own clock.
//!
//! Static reading (`objdump` on the reference exe):
//!
//! - `0x64bbaf` (the `wait` tag) calls `0x50ed50(ms)`, which calls `0x50ef80(ms / 1000.0)`. That sets the end time
//!   `[0x7e5730]` = now + ms and, unless the skip check `0x5096f0` passes at once, the wait flag `[0x7e5708]` = 1, its
//!   start `[0x7e5728]` = now and its seconds `[0x7e572c]`. It returns at once: the wait is a state, not a loop.
//! - `0x50edb0` (each frame) clears the flag once (now - start) / 1000 reaches the seconds, or the skip check passes.
//! - `0x50ed80` clears the flag early and, when now is before the end, calls `0x50eee0(end)`. Its callers are the
//!   advance handlers `0x53c5f0` and `0x53d560` (when `0x61ebf0` allows it) and `0x6279d5`.
//!
//! The detours log `wait_start` (the ms argument and the state it set), `wait_cancel` (`0x50ed80` with a wait
//! active) and `wait_end` (`0x50edb0` clearing the flag), each with the engine clock.
#![allow(unsafe_code)]

use std::sync::OnceLock;

use detour::{Transaction, TypedDetour};

use crate::{clock, input, reveal, trace};

const START: usize = 0x0050_ed50;
const CANCEL: usize = 0x0050_ed80;
const POLL: usize = 0x0050_edb0;
const CLOCK: usize = 0x007e_56fc;
const ACTIVE: usize = 0x007e_5708;
const STARTED: usize = 0x007e_5728;
const SECONDS: usize = 0x007e_572c;
const END: usize = 0x007e_5730;

type Start = extern "C" fn(i32);
type Plain = extern "C" fn();

static START_DETOUR: OnceLock<TypedDetour<Start>> = OnceLock::new();
static CANCEL_DETOUR: OnceLock<TypedDetour<Plain>> = OnceLock::new();
static POLL_DETOUR: OnceLock<TypedDetour<Plain>> = OnceLock::new();
static AT: OnceLock<fn(usize) -> usize> = OnceLock::new();

/// Reads a `T` at the exe VA `va`.
fn global<T: Copy>(va: usize) -> T {
    let at = AT.get().expect("enable sets AT before any hook runs");
    // SAFETY: a static in the allow-listed exe's image, read as the exe reads it.
    unsafe { core::ptr::with_exposed_provenance::<T>(at(va)).read_unaligned() }
}

/// The wait state's fields, as JSON members.
fn state() -> String {
    format!(
        "\"now\":{},\"active\":{},\"started\":{},\"seconds\":{},\"end\":{}",
        global::<u32>(CLOCK),
        global::<u32>(ACTIVE),
        global::<u32>(STARTED),
        global::<f32>(SECONDS),
        global::<u32>(END)
    )
}

fn log(kind: &str, extra: &str) {
    trace::event(&format!(
        "\"ev\":\"{kind}\",\"frame\":{},\"ms\":{},{extra}{}",
        reveal::frames(),
        clock::engine_ms(),
        state()
    ));
    input::on_hook(kind);
}

/// Adds the three wait detours to `reference::install`'s transaction. `at` maps a VA to its address.
///
/// # Safety
/// `at` must map into the allow-listed exe, whose functions sit at these VAs with these signatures.
pub unsafe fn enable(
    at: fn(usize) -> usize,
    transaction: &mut Transaction<'static>,
) -> Result<(), detour::Error> {
    AT.get_or_init(|| at);
    // SAFETY: cdecl `(ms)` with a `push ebp; mov ebp,esp` prologue; the callers push one int.
    let start = unsafe { core::mem::transmute::<usize, Start>(at(START)) };
    // SAFETY: both take no arguments and start with a relocatable `cmp dword [abs], 0`.
    let (cancel, poll) = unsafe {
        (
            core::mem::transmute::<usize, Plain>(at(CANCEL)),
            core::mem::transmute::<usize, Plain>(at(POLL)),
        )
    };
    // SAFETY: each target and hook share the signature.
    let start = unsafe { TypedDetour::new(start, start_hook as Start) }?;
    // SAFETY: as above.
    let cancel = unsafe { TypedDetour::new(cancel, cancel_hook as Plain) }?;
    // SAFETY: as above.
    let poll = unsafe { TypedDetour::new(poll, poll_hook as Plain) }?;
    transaction
        .enable(START_DETOUR.get_or_init(|| start))
        .enable(CANCEL_DETOUR.get_or_init(|| cancel))
        .enable(POLL_DETOUR.get_or_init(|| poll));
    Ok(())
}

extern "C" fn start_hook(ms: i32) {
    START_DETOUR
        .get()
        .expect("the detour is stored before it is enabled")
        .original()
        .call(ms);
    log("wait_start", &format!("\"arg_ms\":{ms},"));
}

extern "C" fn cancel_hook() {
    let active: u32 = global(ACTIVE);
    if active != 0 {
        log("wait_cancel", "");
    }
    CANCEL_DETOUR
        .get()
        .expect("the detour is stored before it is enabled")
        .original()
        .call();
}

extern "C" fn poll_hook() {
    let before: u32 = global(ACTIVE);
    POLL_DETOUR
        .get()
        .expect("the detour is stored before it is enabled")
        .original()
        .call();
    if before != 0 && global::<u32>(ACTIVE) == 0 {
        log("wait_end", "");
    }
}
