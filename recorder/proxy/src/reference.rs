//! Hooks for the reference `malie_fabula.exe` (SHA-256 `7f8dd402…32cf1`). Every address below is a VA at the exe's
//! image base; `research/pc-reference-hooks.md` gives each one's string anchor so the next build can re-find it.
//!
//! - Both engine logs are switched on (unless `MARIE_RECORDER_ENGINE_LOG=0`), and their `OutputDebugStringW` lines
//!   become events through `engine_log.rs`.
//! - The native dispatcher logs each native's id, name and argument words, and for `tag` the formatted tag string;
//!   after the native returns, its return value (`System_GetResult`'s is the choice picked).
//! - The VM step logs each opcode `0x2D` script-function call by index and name.
#![allow(unsafe_code)]

use std::sync::OnceLock;

use detour::{Threads, Transaction, TypedDetour};
use windows_sys::Win32::System::Threading::{CRITICAL_SECTION, InitializeCriticalSection};

use crate::{
    animator, drawlist, engine_log, glyph, iat, input, label, layout, mask, message_color,
    msgframe, place, reveal, sestop, shake, speed, startup, text, trace, tween, volume, wait,
};

pub const IMAGE_BASE: usize = 0x0040_0000;
/// The exe's `.text` section (`objdump -h`): RVA and virtual size.
pub const TEXT_RVA: usize = 0x1000;
pub const TEXT_SIZE: usize = 0x0031_6b32;
/// The debug log's on flag. Nothing in the exe writes it, so it is always off in retail.
const DEBUG_LOG_ON: usize = 0x007c_3b64;
/// The `CRITICAL_SECTION` the debug log enters and leaves around each line (`0x500969`, `0x500b6b`). Those are its only
/// two references in the exe: retail never turns the log on, so it ships no code that initialises the lock.
const DEBUG_LOG_LOCK: usize = 0x007c_3b7c;
/// The second log's on flag: 1 in `.data`, cleared once by startup through `SECOND_LOG_SET`.
const SECOND_LOG_ON: usize = 0x007b_e13c;
const SECOND_LOG_SET: usize = 0x0069_92c0;
const NATIVE_DISPATCH: usize = 0x0068_52e0;
const FUNCTION_LOOKUP: usize = 0x0069_91e0;
const VM_STEP: usize = 0x0068_43a0;
/// The VM's state flags. The step runs an opcode only when bit 0 is set and bit 1 is clear; otherwise it returns 0
/// without reading `code[ip]`, which may then be stale.
const VM_STATE: usize = 0x008a_f97c;
const VM_STATE_RUNNING: u32 = 1;
const VM_STATE_HALTED: u32 = 2;
const VM_IP: usize = 0x008a_f974;
const VM_CODE: usize = 0x008a_f984;
const VM_FUNCTIONS: usize = 0x008a_f998;
/// The CRT's `_vsnwprintf(buffer, count, format, args)`, the formatter `tag` itself uses.
const FORMAT: usize = 0x006a_b6fa;
const TAG_NATIVE: usize = 0x0064_e060;
const SEND_MESSAGE: &str = "FrameLayer_SendMessage";
/// `FrameLayer_SendMessage`'s code from `_ms_message`; its fourth word is the message index.
const MESSAGE_START: u32 = 224;

const OPCODE_CALL: u8 = 0x2d;
const ENTRY_NAME_WORD: usize = 2;
/// `tag` formats into 0x200 UTF-16 units, the same as the engine.
const TAG_TEXT_UNITS: usize = 0x200;
/// Longest name or log line read from engine memory, in UTF-16 units: the debug log's own buffer size.
const MAX_TEXT_UNITS: usize = 0x400;

type SetFlag = extern "C" fn(u32) -> u32;
type Dispatch = extern "C" fn(u32, u32, *const u32, u32) -> u32;
type Step = extern "C" fn() -> u32;
type Lookup = extern "C" fn(u32, u32) -> *const u32;
type Format = extern "C" fn(*mut u16, usize, *const u16, *const u32) -> i32;

static SET_SECOND_LOG: OnceLock<TypedDetour<SetFlag>> = OnceLock::new();
static DISPATCH: OnceLock<TypedDetour<Dispatch>> = OnceLock::new();
static STEP: OnceLock<TypedDetour<Step>> = OnceLock::new();
static DEBUG_STRING: OnceLock<iat::DebugStringFn> = OnceLock::new();
static BASE: OnceLock<usize> = OnceLock::new();

fn at(va: usize) -> usize {
    BASE.get().expect("BASE is set before any hook is enabled") + (va - IMAGE_BASE)
}

/// Runs in `DllMain`: when `engine_log` is set, switches the debug log on; either way routes `OutputDebugStringW` to the
/// trace. Returns whether the import patch went in.
pub fn attach(base: usize, engine_log: bool) -> bool {
    BASE.get_or_init(|| base);
    if engine_log {
        // SAFETY: the allow-listed exe maps `.data` (VA 0x7ae000, virtual size 0x168aa8) read-write. The lock and the
        // flag lie in its zero-filled tail, and no host code runs yet, so nothing can enter the lock before it is set up.
        unsafe {
            InitializeCriticalSection(core::ptr::with_exposed_provenance_mut::<CRITICAL_SECTION>(
                at(DEBUG_LOG_LOCK),
            ));
            core::ptr::with_exposed_provenance_mut::<u32>(at(DEBUG_LOG_ON)).write(1);
        }
    }
    trace::event(&format!("\"ev\":\"engine_log\",\"on\":{engine_log}"));
    let Some(original) =
        iat::patch_debug_string_import(c"KERNEL32.dll", c"OutputDebugStringW", debug_string_hook)
    else {
        return false;
    };
    DEBUG_STRING.get_or_init(|| original);
    true
}

/// Reads a NUL-terminated UTF-16 string from engine memory, at most `MAX_TEXT_UNITS` long.
///
/// # Safety
/// `text` must be null or point to a readable NUL-terminated UTF-16 string.
pub unsafe fn wide(text: *const u16) -> String {
    if text.is_null() {
        return String::new();
    }
    let mut units = Vec::new();
    for offset in 0..MAX_TEXT_UNITS {
        // SAFETY: the caller promises the string is readable up to its NUL, which ends the loop.
        let unit = unsafe { text.add(offset).read_unaligned() };
        if unit == 0 {
            break;
        }
        units.push(unit);
    }
    String::from_utf16_lossy(&units)
}

extern "system" fn debug_string_hook(text: *const u16) {
    // SAFETY: OutputDebugStringW's contract: a NUL-terminated string.
    let line = unsafe { wide(text) };
    engine_log::line(line.trim_end_matches(['\r', '\n']));
    if let Some(original) = DEBUG_STRING.get() {
        original(text);
    }
}

extern "C" fn set_second_log_hook(_on: u32) -> u32 {
    let detour = SET_SECOND_LOG
        .get()
        .expect("the detour is stored before it is enabled");
    detour.original().call(1)
}

/// A function-table entry, built at `0x6851e0`: `[0]` its own table index, `[4]` the kind (1 cdecl native, 2 stdcall
/// native), `[8]` the UTF-16 name, `[0xc]` the native's address or the script function's code offset.
fn entry_name(entry: *const u32) -> String {
    if entry.is_null() {
        return String::new();
    }
    // SAFETY: a non-null entry from the engine's own lookup; its third word is the name pointer.
    let name = unsafe { entry.add(ENTRY_NAME_WORD).read() };
    // SAFETY: the engine stores a NUL-terminated UTF-16 name there.
    unsafe { wide(core::ptr::with_exposed_provenance::<u16>(name as usize)) }
}

fn lookup(functions: u32, index: u32) -> *const u32 {
    // SAFETY: `FUNCTION_LOOKUP` is the engine's cdecl (table, index) -> entry or null.
    let lookup = unsafe { core::mem::transmute::<usize, Lookup>(at(FUNCTION_LOOKUP)) };
    // SAFETY: `functions` points at the engine's function manager, whose second word is its table.
    let table = unsafe {
        core::ptr::with_exposed_provenance::<u32>(functions as usize)
            .add(1)
            .read()
    };
    lookup(table, index)
}

fn tag_text(args: *const u32, count: u32) -> String {
    if count == 0 {
        return String::new();
    }
    // SAFETY: `FORMAT` is the CRT's cdecl `_vsnwprintf`; on x86 a va_list is a pointer to the argument words.
    let format = unsafe { core::mem::transmute::<usize, Format>(at(FORMAT)) };
    let mut buffer = [0u16; TAG_TEXT_UNITS];
    // SAFETY: `args` holds `count` words; the first is the tag's format string, as `tag` itself reads it.
    let (pattern, rest) = unsafe { (args.read(), args.add(1)) };
    format(
        buffer.as_mut_ptr(),
        TAG_TEXT_UNITS - 1,
        core::ptr::with_exposed_provenance(pattern as usize),
        rest,
    );
    let end = buffer
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(TAG_TEXT_UNITS);
    String::from_utf16_lossy(&buffer[..end])
}

extern "C" fn dispatch_hook(functions: u32, id: u32, args: *const u32, count: u32) -> u32 {
    let entry = lookup(functions, id);
    let name = entry_name(entry);
    // SAFETY: the VM passes `count` argument words at `args`.
    let words = unsafe { core::slice::from_raw_parts(args, count as usize) };
    let list = words
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(",");
    trace::event(&format!(
        "\"ev\":\"native\",\"id\":{id},\"name\":{},\"args\":[{list}]",
        trace::string(&name)
    ));
    // SAFETY: a non-null entry's fourth word is the native's address.
    if !entry.is_null() && unsafe { entry.add(3).read() } as usize == at(TAG_NATIVE) {
        let text = tag_text(args, count);
        crate::grab::tag_ran(&text, crate::reveal::frames());
        trace::event(&format!(
            "\"ev\":\"tag\",\"source\":\"native\",\"text\":{}",
            trace::string(&text)
        ));
    }
    if name == SEND_MESSAGE
        && let Some(&code) = words.get(1)
    {
        input::on_message(code);
        if code == MESSAGE_START
            && crate::drawlist::enabled()
            && let Some(&index) = words.get(3)
        {
            crate::drawlist::page_message(index);
        }
    }
    let detour = DISPATCH
        .get()
        .expect("the detour is stored before it is enabled");
    // `0x685150` returns the native's own `eax` for both calling conventions.
    let value = detour.original().call(functions, id, args, count);
    trace::event(&format!(
        "\"ev\":\"native_ret\",\"id\":{id},\"value\":{value}"
    ));
    value
}

fn read_global(va: usize) -> u32 {
    // SAFETY: a VM global in the exe's `.data`, an aligned u32.
    unsafe { core::ptr::with_exposed_provenance::<u32>(at(va)).read() }
}

extern "C" fn step_hook() -> u32 {
    let state = read_global(VM_STATE);
    let runs = state & VM_STATE_RUNNING != 0 && state & VM_STATE_HALTED == 0;
    let ip = read_global(VM_IP) as usize;
    let code = read_global(VM_CODE) as usize;
    if runs && code != 0 {
        // SAFETY: the VM is about to read this opcode byte itself.
        let opcode = unsafe { core::ptr::with_exposed_provenance::<u8>(code + ip).read() };
        if opcode == OPCODE_CALL {
            // SAFETY: opcode 0x2D carries a u32 function index right after the opcode byte.
            let index = unsafe {
                core::ptr::with_exposed_provenance::<u32>(code + ip + 1).read_unaligned()
            };
            let name = entry_name(lookup(read_global(VM_FUNCTIONS), index));
            trace::event(&format!(
                "\"ev\":\"script_call\",\"index\":{index},\"name\":{}",
                trace::string(&name)
            ));
            input::on_call(&name);
            speed::on_call(&name);
            if crate::drawlist::enabled() {
                match name.as_str() {
                    "_ms_page" => crate::drawlist::page_call("_ms_page"),
                    "_ms_pause" => crate::drawlist::page_call("_ms_pause"),
                    _ => {}
                }
            }
        }
    }
    let detour = STEP
        .get()
        .expect("the detour is stored before it is enabled");
    detour.original().call()
}

/// Runs on the recorder's own thread: installs the inline hooks, then turns the second log back on in case startup
/// cleared it before the setter hook went in.
pub fn install() -> Result<(), detour::Error> {
    // SAFETY: each address is the entry of a non-inlined function with this signature in the allow-listed exe;
    // the prologues were read: `push ebp; mov ebp,esp` (setter, dispatcher) and `mov eax,[abs]` (step) relocate.
    let (set_target, dispatch_target, step_target) = unsafe {
        (
            core::mem::transmute::<usize, SetFlag>(at(SECOND_LOG_SET)),
            core::mem::transmute::<usize, Dispatch>(at(NATIVE_DISPATCH)),
            core::mem::transmute::<usize, Step>(at(VM_STEP)),
        )
    };
    // SAFETY: target and hook share each signature, and every caller passes all arguments.
    let set = unsafe { TypedDetour::new(set_target, set_second_log_hook as SetFlag) }?;
    // SAFETY: as above.
    let dispatch = unsafe { TypedDetour::new(dispatch_target, dispatch_hook as Dispatch) }?;
    // SAFETY: as above.
    let step = unsafe { TypedDetour::new(step_target, step_hook as Step) }?;
    // SAFETY: `BASE` is the allow-listed exe's load address.
    let gate = unsafe { startup::gate_detour(*BASE.get().expect("attach sets BASE")) }?;
    // SAFETY: `at` maps into the allow-listed exe.
    let (char_index, load, transform, to_bitmap, ink_box) = unsafe { glyph::detours(at) }?;
    // SAFETY: as above.
    let (format, wrap, font, text_tex, glyph_draw, quad_draw) = unsafe { text::detours(at) }?;
    let mut transaction = Transaction::new();
    transaction
        .enable(SET_SECOND_LOG.get_or_init(|| set))
        .enable(DISPATCH.get_or_init(|| dispatch))
        .enable(STEP.get_or_init(|| step))
        .enable(gate)
        .enable(char_index)
        .enable(load)
        .enable(transform)
        .enable(to_bitmap)
        .enable(ink_box)
        .enable(format)
        .enable(wrap)
        .enable(font)
        .enable(text_tex)
        .enable(glyph_draw)
        .enable(quad_draw);
    // SAFETY: `at` maps into the allow-listed exe.
    unsafe { reveal::enable(at, &mut transaction) }?;
    // SAFETY: as above.
    unsafe { speed::enable(at, &mut transaction) }?;
    // SAFETY: as above.
    unsafe { place::enable(at, &mut transaction) }?;
    // SAFETY: as above.
    unsafe { wait::enable(at, &mut transaction) }?;
    // SAFETY: as above.
    unsafe { sestop::enable(at, &mut transaction) }?;
    // SAFETY: as above.
    unsafe { shake::enable(at, &mut transaction) }?;
    // SAFETY: as above.
    unsafe { message_color::enable(at, &mut transaction) }?;
    // SAFETY: as above.
    unsafe { msgframe::enable(at, &mut transaction) }?;
    // SAFETY: as above.
    unsafe { tween::enable(at, &mut transaction) }?;
    // SAFETY: as above.
    unsafe { volume::enable(at, &mut transaction) }?;
    if drawlist::enabled() {
        // SAFETY: as above.
        unsafe { drawlist::enable_texture_names(at, &mut transaction) }?;
        // SAFETY: as above.
        unsafe { mask::enable(at, &mut transaction) }?;
    }
    if layout::enabled() {
        // SAFETY: as above.
        unsafe { layout::enable(at, &mut transaction) }?;
    }
    if animator::enabled() {
        // SAFETY: as above.
        unsafe { animator::enable(at, &mut transaction) }?;
    }
    // SAFETY: as above.
    unsafe { label::enable(at, &mut transaction) }?;
    trace::event("\"ev\":\"hooks_commit\"");
    // SAFETY: the transaction suspends every other thread and moves any instruction pointer out of patched bytes.
    unsafe { transaction.commit(Threads::All) }?;
    // SAFETY: the second log's flag is an aligned u32 in `.data`; the engine only stores 0 or 1 there.
    unsafe { core::ptr::with_exposed_provenance_mut::<u32>(at(SECOND_LOG_ON)).write(1) };
    Ok(())
}
