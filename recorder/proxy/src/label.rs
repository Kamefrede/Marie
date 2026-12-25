//! With `MARIE_RECORDER_LABEL=<name>`, the first `playLabel("maliescenario")` plays `<name>` instead.
#![allow(unsafe_code)]

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use detour::{Transaction, TypedDetour};

use crate::{clock, input, reveal, trace};

const PLAY_LABEL: usize = 0x0063_b520;
const STORY_START: &str = "maliescenario";

type PlayLabel = extern "C" fn(*const u16) -> u32;

static DETOUR: OnceLock<TypedDetour<PlayLabel>> = OnceLock::new();
static TARGET: OnceLock<Vec<u16>> = OnceLock::new();
static SWAPPED: AtomicBool = AtomicBool::new(false);

/// # Safety
/// `at` must map into the allow-listed exe, whose function at this VA is cdecl `(const wchar_t*) -> int`.
pub unsafe fn enable(
    at: fn(usize) -> usize,
    transaction: &mut Transaction<'static>,
) -> Result<(), detour::Error> {
    let Ok(label) = std::env::var("MARIE_RECORDER_LABEL") else {
        return Ok(());
    };
    TARGET.get_or_init(|| label.encode_utf16().chain([0]).collect());
    // SAFETY: the function there is cdecl with this signature.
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
