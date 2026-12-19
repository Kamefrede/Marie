//! The text speed the exe reveals a segment at, so the engine's ms per glyph rests on the exe's own numbers.
//!
//! Static reading (`objdump` on the reference exe):
//!
//! - `0x65f8a0` returns `[0x8912a0]` when the flag `[0x89129c]` is set; otherwise `0x629570` returns
//!   `[0x7bd39c + 4 × [0x88bfc8]]`: the speed table indexed by the config's `MessageSpeed`.
//! - `0x650150` (cdecl `(widget, timer) -> 0`, reached from the timer dispatch `0x650120` for timer 0xe) is a revealing
//!   segment's frame update: elapsed = `[0x7e56fc]` (the clock `0x50ee10` returns) minus `[timer+0x10]`; n =
//!   `[obj+0x274] - [obj+0x270]` with obj = `[widget+0x1c]`; softness s = `[0x8912bc]` when `[0x8912a8]` is set, else
//!   0.5 (`0x6600e0`); duration = trunc(speed × (1 + (1 - s) × (n - 1))) in f32; progress = elapsed / duration, or 1
//!   when speed is 0. It passes progress on to `0x650790`. The look-alike `0x5221c0` (speed × n) never ran in a Wine
//!   run on page 2-40.
//!
//! At the first `_ms_out` script call, `text_speed_config` logs the index, the flag, the override and the table. The
//! detour on `0x650150` logs `text_speed` for the first few frames of each segment (a segment is a widget and timer
//! start), and for its first frame whose progress reaches 1: the inputs it reads and the duration and progress it
//! computes from them.
#![allow(unsafe_code)]

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

use detour::{Transaction, TypedDetour};

use crate::{clock, reveal, trace};

const UPDATE: usize = 0x0065_0150;
const CLOCK: usize = 0x007e_56fc;
const SPEED_INDEX: usize = 0x0088_bfc8;
const SPEED_TABLE: usize = 0x007b_d39c;
const SPEED_TABLE_LEN: usize = 10;
const OVERRIDE_ON: usize = 0x0089_129c;
const OVERRIDE: usize = 0x0089_12a0;
const SOFTNESS_ON: usize = 0x0089_12a8;
const SOFTNESS: usize = 0x0089_12bc;
const DEFAULT_SOFTNESS: f32 = 0.5;
/// Frames logged from each segment's start.
const FRAMES_PER_SEGMENT: u32 = 3;

type Update = extern "C" fn(usize, usize) -> i32;

static UPDATE_DETOUR: OnceLock<TypedDetour<Update>> = OnceLock::new();
static AT: OnceLock<fn(usize) -> usize> = OnceLock::new();
static CONFIG_LOGGED: AtomicBool = AtomicBool::new(false);

/// A segment: its widget and its timer's start.
type Segment = (usize, u32);

/// Per segment: frames logged, and whether the frame reaching 1 was logged.
static SEGMENTS: Mutex<Option<HashMap<Segment, (u32, bool)>>> = Mutex::new(None);

/// Reads a `T` at the exe VA `va`.
fn global<T: Copy>(va: usize) -> T {
    let at = AT.get().expect("enable sets AT before any hook runs");
    // SAFETY: a static in the allow-listed exe's image, read as the exe reads it.
    unsafe { core::ptr::with_exposed_provenance::<T>(at(va)).read_unaligned() }
}

/// Reads a `T` at `address`.
///
/// # Safety
/// The bytes there must be a live, readable `T`.
const unsafe fn read<T: Copy>(address: usize) -> T {
    // SAFETY: the caller's contract.
    unsafe { core::ptr::with_exposed_provenance::<T>(address).read_unaligned() }
}

/// What `0x65f8a0` would return now, and the index and flag it decided by.
struct Speed {
    index: u32,
    table_ms: u32,
    override_on: u32,
    override_ms: u32,
    ms: u32,
}

fn speed() -> Speed {
    let index: u32 = global(SPEED_INDEX);
    let table_ms = usize::try_from(index)
        .ok()
        .filter(|&index| index < SPEED_TABLE_LEN)
        .map_or(u32::MAX, |index| global(SPEED_TABLE + 4 * index));
    let override_on: u32 = global(OVERRIDE_ON);
    let override_ms: u32 = global(OVERRIDE);
    let ms = if override_on != 0 {
        override_ms
    } else {
        table_ms
    };
    Speed {
        index,
        table_ms,
        override_on,
        override_ms,
        ms,
    }
}

fn speed_fields(speed: &Speed) -> String {
    format!(
        "\"index\":{},\"table_ms\":{},\"override_on\":{},\"override_ms\":{},\"speed_ms\":{}",
        speed.index, speed.table_ms, speed.override_on, speed.override_ms, speed.ms
    )
}

/// Adds the frame update's detour to `reference::install`'s transaction. `at` maps a VA to its address.
///
/// # Safety
/// `at` must map into the allow-listed exe, whose function sits at this VA with this signature.
pub unsafe fn enable(
    at: fn(usize) -> usize,
    transaction: &mut Transaction<'static>,
) -> Result<(), detour::Error> {
    AT.get_or_init(|| at);
    // SAFETY: cdecl with a `push ebp; mov ebp,esp; mov eax,[ebp+8]` prologue; `0x650120` tail-jumps in with (widget, timer).
    let target = unsafe { core::mem::transmute::<usize, Update>(at(UPDATE)) };
    // SAFETY: target and hook share the signature, and its one entry passes both arguments.
    let detour = unsafe { TypedDetour::new(target, update_hook as Update) }?;
    transaction.enable(UPDATE_DETOUR.get_or_init(|| detour));
    Ok(())
}

/// A script call ran: at the first `_ms_out`, logs the speed setting.
pub fn on_call(name: &str) {
    if name != "_ms_out" || AT.get().is_none() || CONFIG_LOGGED.swap(true, Ordering::Relaxed) {
        return;
    }
    let table: Vec<String> = (0..SPEED_TABLE_LEN)
        .map(|index| global::<u32>(SPEED_TABLE + 4 * index).to_string())
        .collect();
    trace::event(&format!(
        "\"ev\":\"text_speed_config\",\"frame\":{},\"ms\":{},{},\"table\":[{}]",
        reveal::frames(),
        clock::engine_ms(),
        speed_fields(&speed()),
        table.join(",")
    ));
}

/// Counts a frame of the segment `key`: whether it is one of its first frames or its first at progress 1.
fn worth_logging(key: Segment, progress: f64) -> bool {
    let mut guard = SEGMENTS.lock().unwrap_or_else(PoisonError::into_inner);
    let (frames, ended) = guard
        .get_or_insert_with(HashMap::new)
        .entry(key)
        .or_insert((0, false));
    let early = *frames < FRAMES_PER_SEGMENT;
    *frames = frames.saturating_add(1);
    let end = progress >= 1.0 && !*ended;
    *ended |= end;
    drop(guard);
    early || end
}

extern "C" fn update_hook(widget: usize, timer: usize) -> i32 {
    let now: u32 = global(CLOCK);
    let object: usize = if widget == 0 {
        0
    } else {
        // SAFETY: a live widget; `+0x1c` is its text object, as `0x650159` reads it.
        unsafe { read(widget + 0x1c) }
    };
    // SAFETY: the exe reads `[timer+0x10]`, `[object+0x270]` and `[object+0x274]` the same way in this call.
    let (start, from, to) = unsafe {
        (
            if timer == 0 {
                0
            } else {
                read::<u32>(timer + 0x10)
            },
            if object == 0 {
                0
            } else {
                read::<i32>(object + 0x270)
            },
            if object == 0 {
                0
            } else {
                read::<i32>(object + 0x274)
            },
        )
    };
    let speed = speed();
    let softness_on: u32 = global(SOFTNESS_ON);
    let softness = if softness_on == 0 {
        DEFAULT_SOFTNESS
    } else {
        global(SOFTNESS)
    };
    let elapsed = now.wrapping_sub(start).cast_signed();
    let n = to.wrapping_sub(from);
    let duration = (f64::from(speed.ms.cast_signed())
        * (1.0 - f64::from(softness)).mul_add(f64::from(n.wrapping_sub(1)), 1.0))
    .trunc();
    let progress = if speed.ms == 0 {
        1.0
    } else {
        f64::from(elapsed) / duration
    };
    if worth_logging((widget, start), progress) {
        trace::event(&format!(
            "\"ev\":\"text_speed\",\"frame\":{},\"ms\":{},\"widget\":\"{widget:#x}\",\"object\":\"{object:#x}\",\"now\":{now},\"start\":{start},\"elapsed\":{elapsed},{},\"from\":{from},\"to\":{to},\"n\":{n},\"softness_on\":{softness_on},\"softness\":{softness},\"duration\":{duration},\"progress\":{progress}",
            reveal::frames(),
            clock::engine_ms(),
            speed_fields(&speed)
        ));
    }
    let detour = UPDATE_DETOUR
        .get()
        .expect("the detour is stored before it is enabled");
    detour.original().call(widget, timer)
}
