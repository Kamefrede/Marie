//! Logs when a `<wait>` tag's wait starts and what ends it.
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

fn global<T: Copy>(va: usize) -> T {
    let at = AT.get().expect("enable sets AT before any hook runs");
    // SAFETY: a static in the allow-listed exe's image, read as the exe reads it.
    unsafe { core::ptr::with_exposed_provenance::<T>(at(va)).read_unaligned() }
}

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

/// # Safety
/// `at` must map into the allow-listed exe, whose functions sit at these VAs with these signatures.
pub unsafe fn enable(
    at: fn(usize) -> usize,
    transaction: &mut Transaction<'static>,
) -> Result<(), detour::Error> {
    AT.get_or_init(|| at);
    // SAFETY: the function there is cdecl and takes one int.
    let start = unsafe { core::mem::transmute::<usize, Start>(at(START)) };
    // SAFETY: both take no arguments, and their prologues relocate.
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
