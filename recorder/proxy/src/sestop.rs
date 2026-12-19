//! What a `<sestop>` tag stops, so the engine's `Audio::SeStop` rests on the exe's own calls.
//!
//! Static reading (`objdump` on the reference exe): the tag handler `0x64d000` reads `time` in seconds, times 1000,
//! and calls `0x626d80(ms)`, `0x658850(.., 0xb, ..)` and `0x64ac50(1, ms)`. No call to the wait `0x50ed50`.
//!
//! - `0x626d80(ms)` clears `[0x88bc10]` and calls `0x627850(1, ms)`: slot 1's sound `[0x88bba8 + 0x5c]` fades out
//!   over ms (`0x64a9f0`), or stops at once when ms <= 0 (`0x64abe0`), and the slot is emptied.
//! - `0x64ac50(kind, ms)` walks the whole play list `[0x88f708]` under its lock and fades out every sound whose
//!   `[+0x24]` is kind.
//!
//! The detours log `sestop_slot` (slot 1's sound before the call) and `sestop_kind` (the kind, ms and how many
//! listed sounds it matched), each with the engine clock.
#![allow(unsafe_code)]

use std::sync::OnceLock;

use detour::{Transaction, TypedDetour};

use crate::{clock, input, reveal, trace};

const SLOT_STOP: usize = 0x0062_6d80;
const KIND_STOP: usize = 0x0064_ac50;
/// Slot 1's sound: `0x88bba8 + 1 × 0x5c`.
const SLOT_1_SOUND: usize = 0x0088_bc04;
const PLAY_LIST: usize = 0x0088_f708;
const LIST_LEN: usize = 0x0069_9160;
const LIST_AT: usize = 0x0069_91e0;

type SlotStop = extern "C" fn(i32);
type KindStop = extern "C" fn(i32, i32);
type ListLen = extern "C" fn(usize) -> i32;
type ListAt = extern "C" fn(usize, i32) -> usize;

static SLOT_DETOUR: OnceLock<TypedDetour<SlotStop>> = OnceLock::new();
static KIND_DETOUR: OnceLock<TypedDetour<KindStop>> = OnceLock::new();
static AT: OnceLock<fn(usize) -> usize> = OnceLock::new();

fn global<T: Copy>(va: usize) -> T {
    let at = AT.get().expect("enable sets AT before any hook runs");
    // SAFETY: a static in the allow-listed exe's image, read as the exe reads it.
    unsafe { core::ptr::with_exposed_provenance::<T>(at(va)).read_unaligned() }
}

/// Adds both detours to `reference::install`'s transaction. `at` maps a VA to its address.
///
/// # Safety
/// `at` must map into the allow-listed exe, whose functions sit at these VAs with these signatures.
pub unsafe fn enable(
    at: fn(usize) -> usize,
    transaction: &mut Transaction<'static>,
) -> Result<(), detour::Error> {
    AT.get_or_init(|| at);
    // SAFETY: cdecl with `push ebp; mov ebp,esp` prologues; `0x64d030` pushes (ms), `0x64d064` (kind, ms).
    let (slot, kind) = unsafe {
        (
            core::mem::transmute::<usize, SlotStop>(at(SLOT_STOP)),
            core::mem::transmute::<usize, KindStop>(at(KIND_STOP)),
        )
    };
    // SAFETY: each target and hook share the signature.
    let slot = unsafe { TypedDetour::new(slot, slot_hook as SlotStop) }?;
    // SAFETY: as above.
    let kind = unsafe { TypedDetour::new(kind, kind_hook as KindStop) }?;
    transaction
        .enable(SLOT_DETOUR.get_or_init(|| slot))
        .enable(KIND_DETOUR.get_or_init(|| kind));
    Ok(())
}

extern "C" fn slot_hook(ms: i32) {
    let sound: usize = global(SLOT_1_SOUND);
    trace::event(&format!(
        "\"ev\":\"sestop_slot\",\"frame\":{},\"ms\":{},\"arg_ms\":{ms},\"slot_sound\":\"{sound:#x}\"",
        reveal::frames(),
        clock::engine_ms()
    ));
    input::on_hook("sestop_slot");
    SLOT_DETOUR
        .get()
        .expect("the detour is stored before it is enabled")
        .original()
        .call(ms);
}

/// Listed sounds, and how many have `[+0x24]` = kind. Read without the list's lock, as a snapshot for the log.
fn census(kind: i32) -> (i32, i32) {
    let at = AT.get().expect("enable sets AT before any hook runs");
    // SAFETY: the exe's own list helpers, cdecl `(list) -> len` and `(list, index) -> entry`, as `0x64ac65` calls them.
    let (len, entry) = unsafe {
        (
            core::mem::transmute::<usize, ListLen>(at(LIST_LEN)),
            core::mem::transmute::<usize, ListAt>(at(LIST_AT)),
        )
    };
    let list: usize = global(PLAY_LIST);
    let total = len(list);
    let matched = (0..total)
        .map(|index| entry(list, index))
        .filter(|&address| address != 0)
        .filter(|&address| {
            // SAFETY: a live list entry, read at `[+0x24]` as `0x64ac8f` does.
            let entry_kind = unsafe {
                core::ptr::with_exposed_provenance::<i32>(address + 0x24).read_unaligned()
            };
            entry_kind == kind
        })
        .count();
    (total, i32::try_from(matched).unwrap_or(i32::MAX))
}

extern "C" fn kind_hook(kind: i32, ms: i32) {
    let (listed, matched) = census(kind);
    trace::event(&format!(
        "\"ev\":\"sestop_kind\",\"frame\":{},\"ms\":{},\"kind\":{kind},\"arg_ms\":{ms},\"listed\":{listed},\"matched\":{matched}",
        reveal::frames(),
        clock::engine_ms()
    ));
    input::on_hook("sestop_kind");
    KIND_DETOUR
        .get()
        .expect("the detour is stored before it is enabled")
        .original()
        .call(kind, ms);
}
