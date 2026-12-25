//! Which window each draw belongs to. The call of each window's draw callback in the engine's dispatcher becomes a
//! call to a thunk that marks the callback's start and end. Callbacks may nest, so the open windows form a stack.
#![allow(unsafe_code)]

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::fmt::Write as _;

use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
use windows_sys::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, VirtualProtect};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

use crate::{reveal, trace};

const CALL_SITE: usize = 0x0062_21f4;
/// `mov eax,[eax+0x54]; call eax`.
const CALL_BYTES: [u8; 5] = [0x8b, 0x40, 0x54, 0xff, 0xd0];
const CALL_RETURN: usize = 0x0062_21f9;
const CLASS_NAME_UNITS: usize = 32;
const SPRITE_CLASS: &str = "Sprite3D";

#[derive(Default)]
struct Windows {
    classes: HashMap<usize, String>,
    logged: HashMap<usize, String>,
}

thread_local! {
    static WINDOWS: RefCell<Windows> = RefCell::new(Windows::default());
    static OPEN: RefCell<Vec<(usize, usize)>> = const { RefCell::new(Vec::new()) };
}

/// Replaces the dispatcher's callback call with a call to `thunk`.
///
/// # Safety
/// The exe must be mapped and no thread may be running the dispatcher.
pub unsafe fn hook() -> Result<(), String> {
    let site = core::ptr::with_exposed_provenance_mut::<u8>(CALL_SITE);
    // SAFETY: the exe's code section is mapped and readable.
    let found = unsafe { site.cast::<[u8; 5]>().read() };
    if found != CALL_BYTES {
        return Err(format!("unexpected bytes at {CALL_SITE:#x}: {found:02x?}"));
    }
    let target = (thunk as *const ()).expose_provenance();
    let offset = target.wrapping_sub(CALL_RETURN).to_le_bytes();
    let patch = [0xe8, offset[0], offset[1], offset[2], offset[3]];
    let mut old_protect = 0;
    // SAFETY: the five bytes lie in the mapped code section; only their page's protection changes.
    if unsafe {
        VirtualProtect(
            site.cast::<c_void>(),
            patch.len(),
            PAGE_EXECUTE_READWRITE,
            &raw mut old_protect,
        )
    } == 0
    {
        return Err("VirtualProtect failed".to_owned());
    }
    // SAFETY: now writable, and the caller guarantees no thread executes these bytes.
    unsafe {
        core::ptr::copy_nonoverlapping(patch.as_ptr(), site, patch.len());
        VirtualProtect(
            site.cast::<c_void>(),
            patch.len(),
            old_protect,
            &raw mut old_protect,
        );
        FlushInstructionCache(GetCurrentProcess(), site.cast::<c_void>(), patch.len());
    }
    Ok(())
}

/// Entered with `eax` = class table, `[esp+4]` = window, `[esp+8]` = draw state.
#[unsafe(naked)]
extern "C" fn thunk() {
    core::arch::naked_asm!(
        "push eax",
        "push ecx",
        "push edx",
        "push dword ptr [esp+20]",
        "push dword ptr [esp+20]",
        "push eax",
        "call {begin}",
        "add esp, 12",
        "pop edx",
        "pop ecx",
        "pop eax",
        "push dword ptr [esp+8]",
        "push dword ptr [esp+8]",
        "call dword ptr [eax+0x54]",
        "add esp, 8",
        "call {end}",
        "ret",
        begin = sym begin,
        end = sym end,
    )
}

/// # Safety
/// `address` must be mapped and hold a `T`.
const unsafe fn read<T: Copy>(address: usize) -> T {
    // SAFETY: the caller's contract.
    unsafe { core::ptr::with_exposed_provenance::<T>(address).read_unaligned() }
}

fn class_name(table: usize) -> String {
    let units: Vec<u16> = (0..CLASS_NAME_UNITS)
        // SAFETY: the registration copy is 0x7c bytes; the name fills at most its first 0x40.
        .map(|index| unsafe { read::<u16>(table + index * 2) })
        .take_while(|&unit| unit != 0)
        .collect();
    String::from_utf16_lossy(&units)
}

fn floats(address: usize, count: usize) -> String {
    let values: Vec<String> = (0..count)
        // SAFETY: the callers pass engine structures at least `count` floats long.
        .map(|index| unsafe { read::<f32>(address + index * 4) }.to_string())
        .collect();
    format!("[{}]", values.join(","))
}

extern "C" fn begin(table: usize, window: usize, state: usize) {
    OPEN.with_borrow_mut(|open| open.push((window, table)));
    WINDOWS.with_borrow_mut(|windows| {
        let class = windows
            .classes
            .entry(table)
            .or_insert_with(|| class_name(table))
            .clone();
        // SAFETY: the dispatcher reads `[window+0x2c]` of every window it calls.
        let group: usize = unsafe { read(window + 0x2c) };
        let mut identity = format!(
            "\"class\":{},\"group\":\"{group:#x}\",\"matrix\":{},\"alpha\":{}",
            trace::string(&class),
            floats(state, 16),
            // SAFETY: the draw state is 0x54 bytes; the alpha is at `+0x40`.
            unsafe { read::<f32>(state + 0x40) }
        );
        if class == SPRITE_CLASS {
            // SAFETY: the Sprite3D draw reads its node at `[window+0x1c]` and these fields of it.
            let (node, picture, color, mask) = unsafe {
                let node: usize = read(window + 0x1c);
                (node, read::<usize>(node), read::<u32>(node + 4), read::<usize>(node + 0x84))
            };
            let _ = write!(
                identity,
                ",\"node\":\"{node:#x}\",\"picture\":\"{picture:#x}\",\"color\":\"{color:#010x}\",\"rect\":{},\"mask\":\"{mask:#x}\"",
                floats(node + 8, 4)
            );
        }
        if windows.logged.get(&window) != Some(&identity) {
            trace::event(&format!(
                "\"ev\":\"dl_window\",\"frame\":{},\"window\":\"{window:#x}\",{identity}",
                reveal::frames()
            ));
            windows.logged.insert(window, identity);
        }
    });
}

extern "C" fn end() {
    OPEN.with_borrow_mut(Vec::pop);
}

pub fn owner() -> String {
    let current = OPEN.with_borrow(|open| open.last().copied());
    match current {
        Some((window, table)) => {
            let class = WINDOWS
                .with_borrow(|windows| windows.classes.get(&table).cloned().unwrap_or_default());
            format!(
                "\"window\":\"{window:#x}\",\"class\":{}",
                trace::string(&class)
            )
        }
        _ => "\"window\":null,\"class\":null".to_owned(),
    }
}
