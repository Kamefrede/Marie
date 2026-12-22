//! Import address table patching on the host exe: walk its PE import directory, find `dll!function`, swap the slot.
#![allow(unsafe_code)]
#![expect(
    clippy::cast_ptr_alignment,
    reason = "PE structures are read with read_unaligned, and the slot is checked with is_aligned before the write"
)]

use core::ffi::{CStr, c_void};
use windows_sys::Win32::System::Diagnostics::Debug::{
    IMAGE_DIRECTORY_ENTRY_IMPORT, IMAGE_NT_HEADERS32,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::{PAGE_READWRITE, VirtualProtect};
use windows_sys::Win32::System::SystemServices::{
    IMAGE_DOS_HEADER, IMAGE_IMPORT_DESCRIPTOR, IMAGE_ORDINAL_FLAG32,
};

fn host_module() -> *const u8 {
    // SAFETY: a null name asks for the exe's own module handle, which stays mapped for the process lifetime.
    unsafe { GetModuleHandleW(core::ptr::null()) }
        .cast_const()
        .cast()
}

pub fn host_base() -> usize {
    host_module().expose_provenance()
}

pub type TimeFn = extern "system" fn() -> u32;
pub type DebugStringFn = extern "system" fn(*const u16);

/// Points the host's import of `dll!function` at `replacement` and returns what the slot held before.
pub fn patch_time_import(dll: &CStr, function: &CStr, replacement: TimeFn) -> Option<TimeFn> {
    // SAFETY: the host module is a loaded 32-bit PE image whose imports the loader has already bound.
    let previous = unsafe { patch_import(host_module(), dll, function, replacement as usize) }?;
    // SAFETY: the slot held the loader-bound address of `dll!function`, whose signature the caller names.
    unsafe { core::mem::transmute::<usize, Option<TimeFn>>(previous) }
}

/// As `patch_time_import`, for an `OutputDebugStringW`-shaped import.
pub fn patch_debug_string_import(
    dll: &CStr,
    function: &CStr,
    replacement: DebugStringFn,
) -> Option<DebugStringFn> {
    // SAFETY: as in `patch_time_import`.
    let previous = unsafe { patch_import(host_module(), dll, function, replacement as usize) }?;
    // SAFETY: as in `patch_time_import`.
    unsafe { core::mem::transmute::<usize, Option<DebugStringFn>>(previous) }
}

/// Points the host's import of `dll!function` at the function address `replacement` and returns the slot's old
/// address. The caller transmutes that back to the import's own signature.
pub fn patch_address(dll: &CStr, function: &CStr, replacement: usize) -> Option<usize> {
    // SAFETY: as in `patch_time_import`.
    unsafe { patch_import(host_module(), dll, function, replacement) }
}

/// Points the host's import slot at `rva` (an ordinal-only import has no name to look up) at `replacement` and
/// returns the slot's old address.
pub fn patch_slot(rva: usize, replacement: usize) -> Option<usize> {
    // SAFETY: the caller names a slot of the host's import address table, mapped with the image.
    unsafe { swap_slot(host_module().add(rva).cast_mut(), replacement) }
}

/// # Safety
/// `module` must be the base of a loaded 32-bit PE image. No other thread may call through the slot while it is
/// swapped (a 4-byte aligned store is atomic on x86).
unsafe fn patch_import(
    module: *const u8,
    dll: &CStr,
    function: &CStr,
    replacement: usize,
) -> Option<usize> {
    // SAFETY: every offset below comes from the image's own headers, which the loader validated when mapping it.
    // Headers are read unaligned: the PE format does not promise their alignment.
    unsafe {
        let dos = module.cast::<IMAGE_DOS_HEADER>().read_unaligned();
        let nt = module
            .add(dos.e_lfanew.unsigned_abs() as usize)
            .cast::<IMAGE_NT_HEADERS32>()
            .read_unaligned();
        let directory = nt.OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_IMPORT as usize];
        let mut descriptor = module
            .add(directory.VirtualAddress as usize)
            .cast::<IMAGE_IMPORT_DESCRIPTOR>();
        loop {
            let entry = descriptor.read_unaligned();
            if entry.Name == 0 {
                return None;
            }
            let name = CStr::from_ptr(module.add(entry.Name as usize).cast());
            if name.to_bytes().eq_ignore_ascii_case(dll.to_bytes()) {
                let mut names = module
                    .add(entry.Anonymous.OriginalFirstThunk as usize)
                    .cast::<u32>();
                let mut slot = module.add(entry.FirstThunk as usize).cast_mut();
                loop {
                    let thunk = names.read_unaligned();
                    if thunk == 0 {
                        break;
                    }
                    // A by-name thunk points at IMAGE_IMPORT_BY_NAME: a u16 hint, then the NUL-terminated name.
                    if thunk & IMAGE_ORDINAL_FLAG32 == 0
                        && CStr::from_ptr(module.add(thunk as usize + size_of::<u16>()).cast())
                            == function
                    {
                        return swap_slot(slot, replacement);
                    }
                    names = names.add(1);
                    slot = slot.add(size_of::<usize>());
                }
            }
            descriptor = descriptor.add(1);
        }
    }
}

/// # Safety
/// `slot` must point to a mapped, pointer-sized slot.
unsafe fn swap_slot(slot: *mut u8, value: usize) -> Option<usize> {
    // An aligned 4-byte store is atomic on x86, so a racing call sees the old or the new pointer, never half of each.
    if !slot.cast::<usize>().is_aligned() {
        return None;
    }
    let slot = slot.cast::<usize>();
    let size = size_of::<usize>();
    let mut old_protect = 0;
    // SAFETY: the caller guarantees `slot` is mapped; VirtualProtect only changes that page's protection.
    let unprotected = unsafe {
        VirtualProtect(
            slot.cast::<c_void>(),
            size,
            PAGE_READWRITE,
            &raw mut old_protect,
        )
    };
    if unprotected == 0 {
        return None;
    }
    // SAFETY: the slot is mapped, aligned and now writable.
    let previous = unsafe { slot.replace(value) };
    // SAFETY: restores the protection read above on the same range.
    unsafe {
        VirtualProtect(
            slot.cast::<c_void>(),
            size,
            old_protect,
            &raw mut old_protect,
        )
    };
    Some(previous)
}
