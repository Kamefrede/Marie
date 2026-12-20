//! Starts the story at any label: with `MARIE_RECORDER_LABEL=<name>`, the first `playLabel("maliescenario")` plays
//! `<name>` instead.
//!
//! Static reading (`objdump` on the reference exe): the Squirrel native table at `0x7bd6c8` binds `playLabel` to
//! `0x67bfd0`, which calls `0x63b520(name)`. That function looks the label up by name (`0x63b4a0` → `0x6811a0`), sets
//! the scenario VM's IP to it, then runs the same restart steps the title's New Game runs (`0x61fee0(1)`, `0x627130`,
//! `0x53def0(0)`). `title.nut` reaches it with `maliescenario` after the logo and from New Game; nothing else calls it.
//! So the swap enters the story through the game's own entry, only at another label.
//!
//! Each call logs `play_label` with the name asked for, the name played and the function's result; input plans can
//! wait for it with `on-hook play_label`.
#![allow(unsafe_code)]

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use detour::{Transaction, TypedDetour};

use crate::{clock, input, reveal, trace};

const PLAY_LABEL: usize = 0x0063_b520;
const STORY_START: &str = "maliescenario";

type PlayLabel = extern "C" fn(*const u16) -> u32;

static DETOUR: OnceLock<TypedDetour<PlayLabel>> = OnceLock::new();
/// The target label, NUL-terminated UTF-16, kept for the exe to read for the rest of the run.
static TARGET: OnceLock<Vec<u16>> = OnceLock::new();
static SWAPPED: AtomicBool = AtomicBool::new(false);

/// Adds the detour to `reference::install`'s transaction when `MARIE_RECORDER_LABEL` is set. `at` maps a VA to its
/// address.
///
/// # Safety
/// `at` must map into the allow-listed exe, whose `0x63b520` is cdecl `(const wchar_t*) -> int`.
pub unsafe fn enable(
    at: fn(usize) -> usize,
    transaction: &mut Transaction<'static>,
) -> Result<(), detour::Error> {
    let Ok(label) = std::env::var("MARIE_RECORDER_LABEL") else {
        return Ok(());
    };
    TARGET.get_or_init(|| label.encode_utf16().chain([0]).collect());
    // SAFETY: cdecl with a `push ebp; mov ebp,esp` prologue; `0x67bfe5` pushes the name and cleans the stack.
    let target = unsafe { core::mem::transmute::<usize, PlayLabel>(at(PLAY_LABEL)) };
    // SAFETY: target and hook share the signature.
    let detour = unsafe { TypedDetour::new(target, play_label_hook as PlayLabel) }?;
    transaction.enable(DETOUR.get_or_init(|| detour));
    trace::event(&format!(
        "\"ev\":\"label_jump\",\"label\":{}",
        trace::string(&label)
    ));
    Ok(())
}

/// Reads a NUL-terminated UTF-16 string the exe passed.
fn wide(name: *const u16) -> String {
    if name.is_null() {
        return String::new();
    }
    // SAFETY: the Squirrel native passes the string object's NUL-terminated buffer.
    let units = unsafe {
        let mut len = 0;
        while *name.add(len) != 0 {
            len += 1;
        }
        core::slice::from_raw_parts(name, len)
    };
    String::from_utf16_lossy(units)
}

extern "C" fn play_label_hook(name: *const u16) -> u32 {
    let asked = wide(name);
    let target = TARGET.get().expect("enable sets TARGET before the detour");
    let swap = asked == STORY_START && !SWAPPED.swap(true, Ordering::Relaxed);
    let played = if swap { target.as_ptr() } else { name };
    let result = DETOUR
        .get()
        .expect("the detour is stored before it is enabled")
        .original()
        .call(played);
    trace::event(&format!(
        "\"ev\":\"play_label\",\"frame\":{},\"ms\":{},\"asked\":{},\"played\":{},\"result\":{result}",
        reveal::frames(),
        clock::engine_ms(),
        trace::string(&asked),
        trace::string(&wide(played))
    ));
    input::on_hook("play_label");
    result
}
