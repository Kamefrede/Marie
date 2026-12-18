//! Which DLLs the process holds and what they want from `VERSION.dll`. The proxy is the process's `version.dll`: any
//! DLL loaded later that imports a `VERSION.dll` function binds to the proxy, and a function the proxy does not
//! forward fails that DLL's load. A Direct3D 9 user-mode driver loaded inside `CreateDevice` is such a DLL.
//!
//! - `module`: one line per loaded module with its path, base and size, tagged with the moment of the snapshot.
//! - `version_imports`: for a module that imports from `VERSION.dll` (directly or delay-loaded), each function and
//!   whether the proxy exports it.
//! - `dll_load`: while watching, each DLL the loader maps or unmaps, with its `version_imports`.
#![allow(unsafe_code)]
#![expect(
    clippy::cast_ptr_alignment,
    reason = "PE structures are read with read_unaligned"
)]

use core::ffi::{CStr, c_void};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::Debug::{
    IMAGE_DIRECTORY_ENTRY_DELAY_IMPORT, IMAGE_DIRECTORY_ENTRY_EXPORT, IMAGE_DIRECTORY_ENTRY_IMPORT,
    IMAGE_NT_HEADERS32,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, MODULEENTRY32W, Module32FirstW, Module32NextW, TH32CS_SNAPMODULE,
    TH32CS_SNAPMODULE32,
};
use windows_sys::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
    GetModuleHandleExW, GetModuleHandleW, GetProcAddress,
};
use windows_sys::Win32::System::SystemServices::{
    IMAGE_DOS_HEADER, IMAGE_EXPORT_DIRECTORY, IMAGE_IMPORT_DESCRIPTOR, IMAGE_ORDINAL_FLAG32,
};
use windows_sys::Win32::System::Threading::GetCurrentProcessId;

use crate::trace;

const LDR_DLL_NOTIFICATION_REASON_LOADED: u32 = 1;
/// `IMAGE_DELAYLOAD_DESCRIPTOR`: attributes, name, module handle, IAT, INT, bound IAT, unload IAT, time stamp.
const DELAY_DESCRIPTOR_DWORDS: usize = 8;
/// Bit 0 of a delay descriptor's attributes: its fields are RVAs. Old-style descriptors hold VAs and are skipped.
const DELAY_RVA_BASED: u32 = 1;
/// Stops a walk over a damaged table.
const MAX_ENTRIES: usize = 4096;

#[repr(C)]
struct UnicodeString {
    length: u16,
    maximum_length: u16,
    buffer: *const u16,
}

/// `LDR_DLL_NOTIFICATION_DATA`: the loaded and unloaded variants share this layout.
#[repr(C)]
struct DllNotification {
    flags: u32,
    full_name: *const UnicodeString,
    base_name: *const UnicodeString,
    base: *const u8,
    size: u32,
}

type NotificationCallback = extern "system" fn(u32, *const DllNotification, *mut c_void);
type RegisterNotification =
    extern "system" fn(u32, NotificationCallback, *mut c_void, *mut *mut c_void) -> i32;
type UnregisterNotification = extern "system" fn(*mut c_void) -> i32;

static COOKIE: AtomicUsize = AtomicUsize::new(0);
static PROXY_EXPORTS: OnceLock<Vec<String>> = OnceLock::new();

fn proxy_module() -> *mut c_void {
    let mut module = core::ptr::null_mut();
    let address = proxy_module as fn() -> *mut c_void as usize;
    // SAFETY: FROM_ADDRESS takes any address inside a loaded module, here one of this DLL's functions.
    unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            core::ptr::with_exposed_provenance(address),
            &raw mut module,
        )
    };
    module
}

/// The proxy's export names, read from its own export table: `GetProcAddress` on a forwarder can load the target
/// DLL, which the loader callback must not do. Filled outside the callback by `snapshot` and `watch`.
fn proxy_exports() -> &'static [String] {
    PROXY_EXPORTS.get_or_init(|| {
        let base = proxy_module().cast_const().cast::<u8>();
        let mut names = Vec::new();
        if base.is_null() {
            return names;
        }
        // SAFETY: the proxy is a mapped image; every offset comes from its own headers.
        unsafe {
            let dos = base.cast::<IMAGE_DOS_HEADER>().read_unaligned();
            let nt = base
                .add(dos.e_lfanew.unsigned_abs() as usize)
                .cast::<IMAGE_NT_HEADERS32>()
                .read_unaligned();
            let directory = nt.OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_EXPORT as usize];
            if directory.VirtualAddress == 0 {
                return names;
            }
            let exports = base
                .add(directory.VirtualAddress as usize)
                .cast::<IMAGE_EXPORT_DIRECTORY>()
                .read_unaligned();
            let table = base.add(exports.AddressOfNames as usize).cast::<u32>();
            for index in 0..exports.NumberOfNames as usize {
                let name = table.add(index).read_unaligned();
                let name = CStr::from_ptr(base.add(name as usize).cast());
                names.push(name.to_string_lossy().into_owned());
            }
        }
        names
    })
}

/// Logs whether the name `version.dll` resolves to the proxy, then every loaded module, tagged `when`.
pub fn snapshot(when: &str) {
    let name: Vec<u16> = "version.dll\0".encode_utf16().collect();
    // SAFETY: a NUL-terminated name; the handle is only compared.
    let by_name = unsafe { GetModuleHandleW(name.as_ptr()) };
    trace::event(&format!(
        "\"ev\":\"version_dll\",\"when\":{},\"by_name\":\"{:#x}\",\"proxy\":\"{:#x}\"",
        trace::string(when),
        by_name.expose_provenance(),
        proxy_module().expose_provenance()
    ));
    // SAFETY: a module snapshot of this process; closed below.
    let snapshot = unsafe {
        CreateToolhelp32Snapshot(
            TH32CS_SNAPMODULE | TH32CS_SNAPMODULE32,
            GetCurrentProcessId(),
        )
    };
    if snapshot == INVALID_HANDLE_VALUE {
        trace::event("\"ev\":\"error\",\"what\":\"module snapshot failed\"");
        return;
    }
    let mut entry = MODULEENTRY32W {
        dwSize: u32::try_from(size_of::<MODULEENTRY32W>()).unwrap_or(u32::MAX),
        ..Default::default()
    };
    // SAFETY: `entry.dwSize` is set as the API requires.
    let mut more = unsafe { Module32FirstW(snapshot, &raw mut entry) } != 0;
    while more {
        let length = entry
            .szExePath
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(entry.szExePath.len());
        let path = String::from_utf16_lossy(&entry.szExePath[..length]);
        trace::event(&format!(
            "\"ev\":\"module\",\"when\":{},\"path\":{},\"base\":\"{:#x}\",\"size\":{}",
            trace::string(when),
            trace::string(&path),
            entry.modBaseAddr.expose_provenance(),
            entry.modBaseSize
        ));
        log_version_imports(&path, entry.modBaseAddr);
        // SAFETY: as above.
        more = unsafe { Module32NextW(snapshot, &raw mut entry) } != 0;
    }
    // SAFETY: the snapshot handle opened above.
    unsafe { CloseHandle(snapshot) };
}

/// Logs one `version_imports` line when the mapped image at `base` imports from `VERSION.dll`.
pub fn log_version_imports(path: &str, base: *const u8) {
    if base.is_null() {
        return;
    }
    // SAFETY: `base` is a module the loader mapped as an image, so its headers and RVAs are readable.
    let functions = unsafe { version_imports(base) };
    if functions.is_empty() {
        return;
    }
    let exports = proxy_exports();
    let listed = functions
        .iter()
        .map(|(function, delayed)| {
            let exported = exports.contains(function);
            format!(
                "{{\"fn\":{},\"delay\":{delayed},\"proxy_exports\":{exported}}}",
                trace::string(function)
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    trace::event(&format!(
        "\"ev\":\"version_imports\",\"module\":{},\"functions\":[{listed}]",
        trace::string(path)
    ));
}

/// Each function the image imports from `VERSION.dll` by name, and whether the import is delay-loaded.
///
/// # Safety
/// `base` must be a mapped 32-bit PE image.
unsafe fn version_imports(base: *const u8) -> Vec<(String, bool)> {
    let mut functions = Vec::new();
    // SAFETY: every offset comes from the image's own headers.
    unsafe {
        let dos = base.cast::<IMAGE_DOS_HEADER>().read_unaligned();
        let nt = base
            .add(dos.e_lfanew.unsigned_abs() as usize)
            .cast::<IMAGE_NT_HEADERS32>()
            .read_unaligned();
        let directories = nt.OptionalHeader.DataDirectory;
        let imports = directories[IMAGE_DIRECTORY_ENTRY_IMPORT as usize];
        if imports.VirtualAddress != 0 {
            let mut descriptor = base
                .add(imports.VirtualAddress as usize)
                .cast::<IMAGE_IMPORT_DESCRIPTOR>();
            for _ in 0..MAX_ENTRIES {
                let entry = descriptor.read_unaligned();
                if entry.Name == 0 {
                    break;
                }
                if is_version_dll(base, entry.Name) {
                    let names = match entry.Anonymous.OriginalFirstThunk {
                        0 => entry.FirstThunk,
                        rva => rva,
                    };
                    functions.extend(thunk_names(base, names).into_iter().map(|f| (f, false)));
                }
                descriptor = descriptor.add(1);
            }
        }
        let delayed = directories[IMAGE_DIRECTORY_ENTRY_DELAY_IMPORT as usize];
        if delayed.VirtualAddress != 0 {
            let mut descriptor = base
                .add(delayed.VirtualAddress as usize)
                .cast::<[u32; DELAY_DESCRIPTOR_DWORDS]>();
            for _ in 0..MAX_ENTRIES {
                let [attributes, name, _, _, names, ..] = descriptor.read_unaligned();
                if name == 0 {
                    break;
                }
                if attributes & DELAY_RVA_BASED != 0 && is_version_dll(base, name) {
                    functions.extend(thunk_names(base, names).into_iter().map(|f| (f, true)));
                }
                descriptor = descriptor.add(1);
            }
        }
    }
    functions
}

/// # Safety
/// `name` must be the RVA of a NUL-terminated string in the image at `base`.
const unsafe fn is_version_dll(base: *const u8, name: u32) -> bool {
    // SAFETY: the caller's contract.
    let name = unsafe { CStr::from_ptr(base.add(name as usize).cast()) };
    name.to_bytes().eq_ignore_ascii_case(b"version.dll")
}

/// # Safety
/// `names` must be the RVA of a zero-terminated name table in the image at `base`.
unsafe fn thunk_names(base: *const u8, names: u32) -> Vec<String> {
    let mut found = Vec::new();
    // SAFETY: the caller's contract; a by-name thunk points at a u16 hint and the NUL-terminated name.
    unsafe {
        let mut thunk = base.add(names as usize).cast::<u32>();
        for _ in 0..MAX_ENTRIES {
            let value = thunk.read_unaligned();
            if value == 0 {
                break;
            }
            if value & IMAGE_ORDINAL_FLAG32 == 0 {
                let name = CStr::from_ptr(base.add(value as usize + size_of::<u16>()).cast());
                found.push(name.to_string_lossy().into_owned());
            } else {
                found.push(format!("#{}", value & 0xffff));
            }
            thunk = thunk.add(1);
        }
    }
    found
}

fn ntdll_function(name: &CStr) -> Option<usize> {
    let ntdll: Vec<u16> = "ntdll.dll\0".encode_utf16().collect();
    // SAFETY: ntdll is mapped in every process; both names are NUL-terminated.
    let function =
        unsafe { GetProcAddress(GetModuleHandleW(ntdll.as_ptr()), name.as_ptr().cast()) }?;
    Some(function as usize)
}

/// Logs every DLL the loader maps or unmaps until `stop_watching`. The callback runs under the loader lock: it only
/// reads the new image and writes trace lines.
pub fn watch() {
    proxy_exports();
    let Some(register) = ntdll_function(c"LdrRegisterDllNotification") else {
        trace::event("\"ev\":\"error\",\"what\":\"no LdrRegisterDllNotification\"");
        return;
    };
    // SAFETY: ntdll's exported LdrRegisterDllNotification has this signature.
    let register = unsafe { core::mem::transmute::<usize, RegisterNotification>(register) };
    let mut cookie = core::ptr::null_mut();
    let status = register(0, on_dll, core::ptr::null_mut(), &raw mut cookie);
    trace::event(&format!(
        "\"ev\":\"dll_watch\",\"on\":true,\"status\":\"{:#010x}\"",
        status.cast_unsigned()
    ));
    COOKIE.store(cookie.expose_provenance(), Ordering::Relaxed);
}

pub fn stop_watching() {
    let cookie = COOKIE.swap(0, Ordering::Relaxed);
    if cookie == 0 {
        return;
    }
    let Some(unregister) = ntdll_function(c"LdrUnregisterDllNotification") else {
        return;
    };
    // SAFETY: ntdll's exported LdrUnregisterDllNotification has this signature.
    let unregister = unsafe { core::mem::transmute::<usize, UnregisterNotification>(unregister) };
    unregister(core::ptr::with_exposed_provenance_mut(cookie));
    trace::event("\"ev\":\"dll_watch\",\"on\":false");
}

/// # Safety
/// `text` must be null or a valid `UNICODE_STRING`.
unsafe fn unicode(text: *const UnicodeString) -> String {
    // SAFETY: the caller's contract; `length` counts bytes.
    unsafe {
        let Some(text) = text.as_ref() else {
            return String::new();
        };
        if text.buffer.is_null() {
            return String::new();
        }
        let units = core::slice::from_raw_parts(text.buffer, usize::from(text.length) / 2);
        String::from_utf16_lossy(units)
    }
}

extern "system" fn on_dll(reason: u32, data: *const DllNotification, _context: *mut c_void) {
    // SAFETY: the loader passes a valid notification for the duration of the call.
    let Some(data) = (unsafe { data.as_ref() }) else {
        return;
    };
    // SAFETY: the loader's notification strings.
    let path = unsafe { unicode(data.full_name) };
    let loaded = reason == LDR_DLL_NOTIFICATION_REASON_LOADED;
    trace::event(&format!(
        "\"ev\":\"dll_load\",\"loaded\":{loaded},\"path\":{},\"base\":\"{:#x}\",\"size\":{}",
        trace::string(&path),
        data.base.expose_provenance(),
        data.size
    ));
    if loaded {
        log_version_imports(&path, data.base);
    }
}
