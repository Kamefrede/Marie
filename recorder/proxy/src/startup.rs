//! Startup diagnostics for the reference `malie_fabula.exe`, which exits before its window opens. Every file open,
//! the route-clear gate's result, how the process ends and any fault become trace events:
//!
//! - `open`: each `CreateFileW` / `CreateFileA` path, requested access and disposition, result and last error.
//! - `semaphore`: each `CreateSemaphoreW` name and last error. `WinMain` (`0x53f01e` calls `0x509420`) creates
//!   `LIGHT_TAP` as a single-instance lock; on `ERROR_ALREADY_EXISTS` (183) it skips startup and shuts down.
//! - `gate`: the return value of the route-clear gate (`0x53f1e0`); 0 sends startup straight to shutdown.
//! - `exit`: the code passed to `ExitProcess` or `TerminateProcess`.
//! - `fault`: a first-chance access violation, illegal instruction or stack overflow, with its address.
#![allow(unsafe_code)]

use core::ffi::c_void;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};

use detour::TypedDetour;
use windows_sys::Win32::Foundation::{GetLastError, SetLastError};
use windows_sys::Win32::System::Diagnostics::Debug::{
    AddVectoredExceptionHandler, EXCEPTION_POINTERS,
};

use crate::{iat, trace};

/// `research/pc-data.md` "Route-clear gate": reads `%APPDATA%\<BRAND>\<TITLE>\save\global.dat` and returns `g_ex`.
const ROUTE_GATE: usize = 0x0053_f1e0;
const INVALID_HANDLE: isize = -1;
/// `EXCEPTION_CONTINUE_SEARCH`: the fault handler only watches.
const CONTINUE_SEARCH: i32 = 0;
const FATAL_CODES: [u32; 3] = [0xC000_0005, 0xC000_001D, 0xC000_00FD];
/// First-chance faults the engine may handle itself; past this many the handler stops logging.
const MAX_FAULTS: u32 = 16;

type CreateFileW =
    extern "system" fn(*const u16, u32, u32, *const c_void, u32, u32, isize) -> isize;
type CreateFileA = extern "system" fn(*const u8, u32, u32, *const c_void, u32, u32, isize) -> isize;
type CreateSemaphoreW = extern "system" fn(*const c_void, i32, i32, *const u16) -> isize;
type ExitProcess = extern "system" fn(u32);
type TerminateProcess = extern "system" fn(isize, u32) -> i32;
type Gate = extern "C" fn() -> u32;

static CREATE_FILE_W: OnceLock<CreateFileW> = OnceLock::new();
static CREATE_FILE_A: OnceLock<CreateFileA> = OnceLock::new();
static CREATE_SEMAPHORE_W: OnceLock<CreateSemaphoreW> = OnceLock::new();
static EXIT_PROCESS: OnceLock<ExitProcess> = OnceLock::new();
static TERMINATE_PROCESS: OnceLock<TerminateProcess> = OnceLock::new();
static GATE: OnceLock<TypedDetour<Gate>> = OnceLock::new();
static FAULTS: AtomicU32 = AtomicU32::new(0);

/// Runs in `DllMain`: patches the five imports and adds the fault handler. Logs one `iat` event per import.
pub fn attach() {
    let patch = |function: &core::ffi::CStr, replacement: usize| {
        let previous = iat::patch_address(c"KERNEL32.dll", function, replacement);
        trace::event(&format!(
            "\"ev\":\"iat\",\"import\":{},\"ok\":{}",
            trace::string(&format!("KERNEL32.dll!{}", function.to_string_lossy())),
            previous.is_some()
        ));
        previous
    };
    // Each transmute below turns the slot's old value, the loader-bound address of that import, back into the
    // import's own signature.
    if let Some(previous) = patch(c"CreateFileW", create_file_w_hook as CreateFileW as usize) {
        // SAFETY: see above.
        let original = unsafe { core::mem::transmute::<usize, CreateFileW>(previous) };
        CREATE_FILE_W.get_or_init(|| original);
    }
    if let Some(previous) = patch(c"CreateFileA", create_file_a_hook as CreateFileA as usize) {
        // SAFETY: see above.
        let original = unsafe { core::mem::transmute::<usize, CreateFileA>(previous) };
        CREATE_FILE_A.get_or_init(|| original);
    }
    let semaphore = create_semaphore_w_hook as CreateSemaphoreW as usize;
    if let Some(previous) = patch(c"CreateSemaphoreW", semaphore) {
        // SAFETY: see above.
        let original = unsafe { core::mem::transmute::<usize, CreateSemaphoreW>(previous) };
        CREATE_SEMAPHORE_W.get_or_init(|| original);
    }
    if let Some(previous) = patch(c"ExitProcess", exit_process_hook as ExitProcess as usize) {
        // SAFETY: see above.
        let original = unsafe { core::mem::transmute::<usize, ExitProcess>(previous) };
        EXIT_PROCESS.get_or_init(|| original);
    }
    let terminate = terminate_process_hook as TerminateProcess as usize;
    if let Some(previous) = patch(c"TerminateProcess", terminate) {
        // SAFETY: see above.
        let original = unsafe { core::mem::transmute::<usize, TerminateProcess>(previous) };
        TERMINATE_PROCESS.get_or_init(|| original);
    }
    // SAFETY: the handler is a plain function that lives as long as the DLL, which is never unloaded.
    let handler = unsafe { AddVectoredExceptionHandler(1, Some(fault_handler)) };
    trace::event(&format!(
        "\"ev\":\"fault_handler\",\"ok\":{}",
        !handler.is_null()
    ));
}

/// The gate detour, built on the hooks thread and enabled in the same transaction as the other inline hooks.
///
/// # Safety
/// `base` must be the allow-listed exe's load address.
pub unsafe fn gate_detour(base: usize) -> Result<&'static TypedDetour<Gate>, detour::Error> {
    // SAFETY: the gate is a cdecl function with no arguments that returns the flag in eax; its prologue
    // `push ebp; mov ebp,esp; sub esp,0x498` relocates.
    let target = unsafe {
        core::mem::transmute::<usize, Gate>(base + (ROUTE_GATE - crate::reference::IMAGE_BASE))
    };
    // SAFETY: target and hook share the signature.
    let detour = unsafe { TypedDetour::new(target, gate_hook as Gate) }?;
    Ok(GATE.get_or_init(|| detour))
}

extern "C" fn gate_hook() -> u32 {
    let detour = GATE
        .get()
        .expect("the detour is stored before it is enabled");
    let flag = detour.original().call();
    trace::event(&format!("\"ev\":\"gate\",\"result\":{flag}"));
    flag
}

/// Logs one open and keeps the host's last error, which the trace write may overwrite.
fn log_open(api: &str, path: &str, access: u32, disposition: u32, handle: isize) {
    // SAFETY: reads the calling thread's last-error value.
    let error = unsafe { GetLastError() };
    let ok = handle != INVALID_HANDLE;
    let error_field = if ok { 0 } else { error };
    trace::event(&format!(
        "\"ev\":\"open\",\"api\":\"{api}\",\"path\":{},\"access\":{access},\"disposition\":{disposition},\"ok\":{ok},\"error\":{error_field}",
        trace::string(path)
    ));
    // SAFETY: restores the value read above.
    unsafe { SetLastError(error) };
}

extern "system" fn create_file_w_hook(
    path: *const u16,
    access: u32,
    share: u32,
    security: *const c_void,
    disposition: u32,
    flags: u32,
    template: isize,
) -> isize {
    let original = CREATE_FILE_W
        .get()
        .expect("the original is stored in DllMain, before the host makes its first call");
    let handle = original(path, access, share, security, disposition, flags, template);
    // SAFETY: CreateFileW's contract: a NUL-terminated UTF-16 path.
    let text = unsafe { crate::reference::wide(path) };
    log_open("W", &text, access, disposition, handle);
    handle
}

extern "system" fn create_file_a_hook(
    path: *const u8,
    access: u32,
    share: u32,
    security: *const c_void,
    disposition: u32,
    flags: u32,
    template: isize,
) -> isize {
    let original = CREATE_FILE_A
        .get()
        .expect("the original is stored in DllMain, before the host makes its first call");
    let handle = original(path, access, share, security, disposition, flags, template);
    let text = if path.is_null() {
        String::new()
    } else {
        // SAFETY: CreateFileA's contract: a NUL-terminated byte path in the ANSI code page. Bytes outside ASCII
        // show as U+FFFD; the paths that matter here are ASCII.
        String::from_utf8_lossy(unsafe { core::ffi::CStr::from_ptr(path.cast()) }.to_bytes())
            .into_owned()
    };
    log_open("A", &text, access, disposition, handle);
    handle
}

extern "system" fn create_semaphore_w_hook(
    security: *const c_void,
    initial: i32,
    maximum: i32,
    name: *const u16,
) -> isize {
    let original = CREATE_SEMAPHORE_W
        .get()
        .expect("the original is stored in DllMain, before the host makes its first call");
    let handle = original(security, initial, maximum, name);
    // SAFETY: reads the calling thread's last-error value, which the engine checks next.
    let error = unsafe { GetLastError() };
    // SAFETY: CreateSemaphoreW's contract: null or a NUL-terminated UTF-16 name.
    let text = unsafe { crate::reference::wide(name) };
    trace::event(&format!(
        "\"ev\":\"semaphore\",\"name\":{},\"ok\":{},\"error\":{error}",
        trace::string(&text),
        handle != 0
    ));
    // SAFETY: restores the value read above.
    unsafe { SetLastError(error) };
    handle
}

extern "system" fn exit_process_hook(code: u32) {
    trace::event(&format!(
        "\"ev\":\"exit\",\"api\":\"ExitProcess\",\"code\":{code}"
    ));
    if let Some(original) = EXIT_PROCESS.get() {
        original(code);
    }
}

extern "system" fn terminate_process_hook(process: isize, code: u32) -> i32 {
    trace::event(&format!(
        "\"ev\":\"exit\",\"api\":\"TerminateProcess\",\"process\":{process},\"code\":{code}"
    ));
    TERMINATE_PROCESS
        .get()
        .map_or(0, |original| original(process, code))
}

unsafe extern "system" fn fault_handler(pointers: *mut EXCEPTION_POINTERS) -> i32 {
    // SAFETY: the system passes valid exception pointers to a vectored handler.
    let record = unsafe { pointers.as_ref() }.and_then(|pointers| {
        // SAFETY: as above.
        unsafe { pointers.ExceptionRecord.as_ref() }
    });
    let Some(record) = record else {
        return CONTINUE_SEARCH;
    };
    let code = record.ExceptionCode.cast_unsigned();
    if !FATAL_CODES.contains(&code) || FAULTS.fetch_add(1, Ordering::Relaxed) >= MAX_FAULTS {
        return CONTINUE_SEARCH;
    }
    let detail = record.ExceptionInformation;
    trace::event(&format!(
        "\"ev\":\"fault\",\"code\":\"{code:#010x}\",\"address\":\"{:#010x}\",\"info\":[{},\"{:#010x}\"]",
        record.ExceptionAddress.expose_provenance(),
        detail[0],
        detail[1]
    ));
    CONTINUE_SEARCH
}
