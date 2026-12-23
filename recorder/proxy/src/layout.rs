//! With `MARIE_RECORDER_LAYOUT=1`, the text layout's own records at the entry of its justify pass `0x672430` (reader-6, row 21).
//!
//! Static reading (`objdump` on the reference exe): `0x670e72` calls `0x672430(text, 0, box_width, a4, a5)`, cdecl. It walks
//! `[0x8a76c4]` lines of 0x20 bytes from `0x8a76c8` (`+0` the line's item end, `+4` the mode, `& 0xf`); items are 24 bytes from
//! `0x8a0ab8` (`+0` and `+4` the glyph range); glyph records are 28 bytes from `0x892ab0` (`+0` the code). Every dword is logged
//! raw; `layout_dump` lines carry no text beyond the codes, which stay in the trace and never leave it.
#![allow(unsafe_code)]

use std::fmt::Write as _;
use std::sync::OnceLock;

use detour::{Transaction, TypedDetour};

use crate::{clock, reveal, trace};

const JUSTIFY: usize = 0x0067_2430;
const LINE_COUNT: usize = 0x008a_76c4;
const LINES: usize = 0x008a_76c8;
const ITEMS: usize = 0x008a_0ab8;
const GLYPHS: usize = 0x0089_2ab0;
const MAX_LINES: usize = 64;
const MAX_ITEMS: usize = 2048;
const MAX_GLYPHS: usize = 4096;

type Justify = extern "C" fn(u32, u32, i32, u32, u32) -> u32;

static DETOUR: OnceLock<TypedDetour<Justify>> = OnceLock::new();
static AT: OnceLock<fn(usize) -> usize> = OnceLock::new();

pub fn enabled() -> bool {
    std::env::var("MARIE_RECORDER_LAYOUT").is_ok_and(|value| value == "1")
}

fn dword(va: usize) -> i32 {
    let at = AT.get().expect("enable sets AT before any hook runs");
    // SAFETY: a static in the allow-listed exe's image, read as the exe reads it.
    unsafe { core::ptr::with_exposed_provenance::<i32>(at(va)).read_unaligned() }
}

fn records(out: &mut String, name: &str, base: usize, size: usize, count: usize) {
    let _ = write!(out, ",\"{name}\":[");
    for index in 0..count {
        out.push_str(if index == 0 { "[" } else { ",[" });
        for word in 0..size / 4 {
            let separator = if word == 0 { "" } else { "," };
            let _ = write!(out, "{separator}{}", dword(base + index * size + word * 4));
        }
        out.push(']');
    }
    out.push(']');
}

/// Adds the detour to `reference::install`'s transaction. `at` maps a VA to its address.
///
/// # Safety
/// `at` must map into the allow-listed exe, whose `0x672430` is cdecl with five dword arguments.
pub unsafe fn enable(
    at: fn(usize) -> usize,
    transaction: &mut Transaction<'static>,
) -> Result<(), detour::Error> {
    AT.get_or_init(|| at);
    // SAFETY: cdecl with a `push ebp; mov ebp,esp` prologue; `0x670e72` pushes five dwords and `0x670e7d` cleans them.
    let target = unsafe { core::mem::transmute::<usize, Justify>(at(JUSTIFY)) };
    // SAFETY: target and hook share the signature.
    let detour = unsafe { TypedDetour::new(target, justify_hook as Justify) }?;
    transaction.enable(DETOUR.get_or_init(|| detour));
    Ok(())
}

extern "C" fn justify_hook(text: u32, zero: u32, box_width: i32, a4: u32, a5: u32) -> u32 {
    let lines = usize::try_from(dword(LINE_COUNT))
        .unwrap_or(0)
        .min(MAX_LINES);
    let items = (0..lines)
        .map(|line| usize::try_from(dword(LINES + line * 0x20)).unwrap_or(0))
        .max()
        .unwrap_or(0)
        .min(MAX_ITEMS);
    let glyphs = (0..items)
        .map(|item| usize::try_from(dword(ITEMS + item * 24 + 4)).unwrap_or(0))
        .max()
        .unwrap_or(0)
        .min(MAX_GLYPHS);
    let mut out = format!(
        "\"ev\":\"layout_dump\",\"frame\":{},\"ms\":{},\"text\":\"{text:#x}\",\"arg2\":{zero},\"box_width\":{box_width},\"a4\":{a4},\"a5\":{a5}",
        reveal::frames(),
        clock::engine_ms()
    );
    records(&mut out, "lines", LINES, 0x20, lines);
    records(&mut out, "items", ITEMS, 24, items);
    records(&mut out, "glyphs", GLYPHS, 28, glyphs);
    trace::event(&out);
    DETOUR
        .get()
        .expect("the detour is stored before it is enabled")
        .original()
        .call(text, zero, box_width, a4, a5)
}
