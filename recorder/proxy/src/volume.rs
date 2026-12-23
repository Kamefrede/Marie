//! The volume each sound is played at, so marie's mixer rests on the exe's own numbers.
//!
//! Static reading (`objdump` on the reference exe):
//! - `0x64a970(res, kind, a3, volume, a5, a6)` starts a sound; `0x64aab0` passes volume 100.
//! - Each tick `0x64a7d0(entry)` moves the play volume `[+0xc]` from `[+0x14]` to `[+0x18]` over `[+0x20]` ms, then
//!   calls `0x535a40(sound, play volume × kind volume / 100)`; the kind volume is the callback `[0x88f6e4](kind)`,
//!   the kind `[+0x24]`.
//! - `0x535a40(sound, v)` passes 10000 - (100 - v)² to `0x696c50`, which calls `IDirectSoundBuffer::SetVolume`.
//!   `0x632b30` calls `0x535a40` too, with config volumes.
//!
//! The detours log `sound_play` (every start), `sound_tick` (an entry's fields, when they change) and
//! `sound_volume` (v, the caller's entry or none, and what `GetVolume` reads back after the call, in hundredths of a
//! dB; logged when v changes for that sound).
#![allow(unsafe_code)]

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock, PoisonError};

use detour::{Transaction, TypedDetour};

use crate::{clock, reveal, trace};

/// A voice's kind, its low half; the high half is the character (script-fixes-34 `voice.py`).
const VOICE_KIND: i32 = 9;
const PLAY: usize = 0x0064_a970;
const TICK: usize = 0x0064_a7d0;
const SET: usize = 0x0053_5a40;
const KIND_VOLUME: usize = 0x0088_f6e4;
/// `0x629770(i)`: config int `i`, as `0x626ac0` reads the kind volumes' factors.
const CONFIG: usize = 0x0062_9770;

type Play = extern "C" fn(usize, i32, i32, i32, i32, i32) -> usize;
type Tick = extern "C" fn(usize) -> i32;
type Set = extern "C" fn(usize, i32);
type KindVolume = extern "C" fn(i32) -> i32;
type Config = extern "C" fn(i32) -> i32;
/// `IDirectSoundBuffer::GetVolume`, vtable slot 6.
type GetVolume = extern "system" fn(usize, *mut i32) -> i32;

static PLAY_DETOUR: OnceLock<TypedDetour<Play>> = OnceLock::new();
static TICK_DETOUR: OnceLock<TypedDetour<Tick>> = OnceLock::new();
static SET_DETOUR: OnceLock<TypedDetour<Set>> = OnceLock::new();
static AT: OnceLock<fn(usize) -> usize> = OnceLock::new();
static LAST_TICK: Mutex<Option<HashMap<usize, [i32; 6]>>> = Mutex::new(None);
static CONFIG_LOGGED: std::sync::Once = std::sync::Once::new();
static LAST_SET: Mutex<Option<HashMap<usize, i32>>> = Mutex::new(None);

thread_local! {
    static TICKING: Cell<usize> = const { Cell::new(0) };
}

/// # Safety
/// `address` must be readable as a `T`.
const unsafe fn read<T: Copy>(address: usize) -> T {
    // SAFETY: the caller's contract.
    unsafe { core::ptr::with_exposed_provenance::<T>(address).read_unaligned() }
}

/// Adds the three detours to `reference::install`'s transaction. `at` maps a VA to its address.
///
/// # Safety
/// `at` must map into the allow-listed exe, whose functions sit at these VAs with these signatures.
pub unsafe fn enable(
    at: fn(usize) -> usize,
    transaction: &mut Transaction<'static>,
) -> Result<(), detour::Error> {
    AT.get_or_init(|| at);
    // SAFETY: cdecl with `push ebp; mov ebp,esp` prologues, the argument counts their callers push.
    let (play, tick, set) = unsafe {
        (
            core::mem::transmute::<usize, Play>(at(PLAY)),
            core::mem::transmute::<usize, Tick>(at(TICK)),
            core::mem::transmute::<usize, Set>(at(SET)),
        )
    };
    // SAFETY: each target and hook share the signature.
    let play = unsafe { TypedDetour::new(play, play_hook as Play) }?;
    // SAFETY: as above.
    let tick = unsafe { TypedDetour::new(tick, tick_hook as Tick) }?;
    // SAFETY: as above.
    let set = unsafe { TypedDetour::new(set, set_hook as Set) }?;
    transaction
        .enable(PLAY_DETOUR.get_or_init(|| play))
        .enable(TICK_DETOUR.get_or_init(|| tick))
        .enable(SET_DETOUR.get_or_init(|| set));
    Ok(())
}

fn stamp() -> String {
    format!(
        "\"frame\":{},\"ms\":{}",
        reveal::frames(),
        clock::engine_ms()
    )
}

extern "C" fn play_hook(res: usize, kind: i32, a3: i32, volume: i32, a5: i32, a6: i32) -> usize {
    let entry = PLAY_DETOUR
        .get()
        .expect("the detour is stored before it is enabled")
        .original()
        .call(res, kind, a3, volume, a5, a6);
    trace::event(&format!(
        "\"ev\":\"sound_play\",{},\"res\":\"{res:#x}\",\"kind\":{kind},\"a3\":{a3},\"volume\":{volume},\"a5\":{a5},\"a6\":{a6},\"entry\":\"{entry:#x}\"",
        stamp()
    ));
    if kind & 0xffff == VOICE_KIND {
        crate::input::on_hook("voice_play");
    }
    entry
}

fn kind_volume(kind: i32) -> i32 {
    let at = AT.get().expect("enable sets AT before any hook runs");
    // SAFETY: the exe's static callback pointer, set before any sound plays, cdecl `(kind) -> volume` as `0x64a854` calls it.
    let callback: KindVolume = unsafe { core::mem::transmute(read::<usize>(at(KIND_VOLUME))) };
    callback(kind)
}

extern "C" fn tick_hook(entry: usize) -> i32 {
    TICKING.with(|ticking| ticking.set(entry));
    let result = TICK_DETOUR
        .get()
        .expect("the detour is stored before it is enabled")
        .original()
        .call(entry);
    TICKING.with(|ticking| ticking.set(0));
    if entry == 0 {
        return result;
    }
    CONFIG_LOGGED.call_once(log_config);
    // SAFETY: a live play-list entry, read at the offsets `0x64a7d0` reads.
    let fields: [i32; 6] =
        unsafe { [0x0c, 0x10, 0x14, 0x18, 0x20, 0x24].map(|offset| read::<i32>(entry + offset)) };
    let mut last = LAST_TICK.lock().unwrap_or_else(PoisonError::into_inner);
    let seen = last.get_or_insert_with(HashMap::new).insert(entry, fields);
    drop(last);
    if seen == Some(fields) {
        return result;
    }
    let [play, state, from, to, duration, kind] = fields;
    trace::event(&format!(
        "\"ev\":\"sound_tick\",{},\"entry\":\"{entry:#x}\",\"play\":{play},\"state\":{state},\"from\":{from},\"to\":{to},\"duration\":{duration},\"kind\":{kind},\"kind_volume\":{}",
        stamp(),
        kind_volume(kind)
    ));
    result
}

/// Config ints 0..=16 once, from the first tick: the values behind the kind volumes (cfg 2 voice, 6, 8 master).
fn log_config() {
    let at = AT.get().expect("enable sets AT before any hook runs");
    // SAFETY: cdecl `(i) -> int`, as `0x626ac0` calls it; the config table is loaded before any sound plays.
    let config: Config = unsafe { core::mem::transmute(at(CONFIG)) };
    let values: Vec<String> = (0..=16).map(|i| config(i).to_string()).collect();
    trace::event(&format!(
        "\"ev\":\"sound_config\",{},\"values\":[{}]",
        stamp(),
        values.join(",")
    ));
}

/// What dsound holds for the sound's buffer, read back as `0x535a40` -> `0x696c50` reach it.
fn buffer_volume(sound: usize) -> Option<i32> {
    if sound == 0 {
        return None;
    }
    // SAFETY: `0x535a6e` reads `[[sound + 0x14]]`; `0x696c8c` reads `[that + 0xb0]`, a COM object.
    unsafe {
        let holder = read::<usize>(read::<usize>(sound + 0x14));
        if holder == 0 {
            return None;
        }
        let buffer = read::<usize>(holder + 0xb0);
        if buffer == 0 {
            return None;
        }
        let get: GetVolume = core::mem::transmute(read::<usize>(read::<usize>(buffer) + 6 * 4));
        let mut volume = 0;
        (get(buffer, &raw mut volume) >= 0).then_some(volume)
    }
}

extern "C" fn set_hook(sound: usize, v: i32) {
    SET_DETOUR
        .get()
        .expect("the detour is stored before it is enabled")
        .original()
        .call(sound, v);
    let mut last = LAST_SET.lock().unwrap_or_else(PoisonError::into_inner);
    let seen = last.get_or_insert_with(HashMap::new).insert(sound, v);
    drop(last);
    if seen == Some(v) {
        return;
    }
    let entry = TICKING.with(Cell::get);
    let db = buffer_volume(sound).map_or_else(|| "null".to_owned(), |db| db.to_string());
    trace::event(&format!(
        "\"ev\":\"sound_volume\",{},\"sound\":\"{sound:#x}\",\"v\":{v},\"entry\":\"{entry:#x}\",\"set_volume\":{db}",
        stamp()
    ));
}
