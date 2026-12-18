//! Startup diagnostics for the reference `malie_fabula.exe`, which exits before its window opens. Every file open,
//! the route-clear gate's result, how the process ends and any fault become trace events:
//!
//! - `open`: each `CreateFileW` / `CreateFileA` path, requested access and disposition, result and last error.
//! - `semaphore`: each `CreateSemaphoreW` name and last error. `WinMain` (`0x53f01e` calls `0x509420`) creates
//!   `LIGHT_TAP` as a single-instance lock; on `ERROR_ALREADY_EXISTS` (183) it skips startup and shuts down.
//! - `gate`: the return value of the route-clear gate (`0x53f1e0`); 0 sends startup straight to shutdown.
//! - `exit`: the code passed to `ExitProcess` or `TerminateProcess`.
//! - `io`: `ReadFile`, `SetFilePointer`, `SetFilePointerEx` and `CloseHandle` on an archive handle (a `dataN.dat`
//!   open), first `MAX_IO_EVENTS` only, then one `io_cap` event. The mount phase, up to the route-clear gate, only
//!   counts: `io_mount` gives its calls per API and bytes read when the gate runs (run 9: 5,361 events).
//! - `thread`: each `CreateThread` start address, flags and result.
//! - `cs_init`: each `InitializeCriticalSection*` address and caller, first `MAX_CS_EVENTS` only.
//! - `cs_enter_bad`: an `EnterCriticalSection` on a null pointer or a section whose `DebugInfo` is 0, which an
//!   initialised section never has. Entering such a zeroed section makes ntdll write to `DebugInfo + 0x14`.
//! - `fault`: see `fault.rs`.
#![allow(unsafe_code)]

use core::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

use detour::TypedDetour;
use windows_sys::Win32::Foundation::{GetLastError, SetLastError};
use windows_sys::Win32::Storage::FileSystem::{FILE_CURRENT, SetFilePointerEx};

use crate::{fault, iat, trace};

/// `research/pc-data.md` "Route-clear gate": reads `%APPDATA%\<BRAND>\<TITLE>\save\global.dat` and returns `g_ex`.
const ROUTE_GATE: usize = 0x0053_f1e0;
const INVALID_HANDLE: isize = -1;
/// Run 8's archive mount alone filled a 4,096-event cap by 0.7 s; this leaves room for a 90 s run's scene reads.
const MAX_IO_EVENTS: u32 = 32_768;
const MAX_CS_EVENTS: u32 = 512;
const IO_APIS: [&str; 4] = [
    "ReadFile",
    "SetFilePointer",
    "SetFilePointerEx",
    "CloseHandle",
];
const MAX_BAD_CS_EVENTS: u32 = 16;
/// Return addresses into the exe logged with a critical-section event: the first is the caller.
const CALLER_DEPTH: usize = 4;
/// Below this an address is in the null page range, which Windows never maps.
const LOWEST_VALID: usize = 0x1_0000;

type CreateFileW =
    extern "system" fn(*const u16, u32, u32, *const c_void, u32, u32, isize) -> isize;
type CreateFileA = extern "system" fn(*const u8, u32, u32, *const c_void, u32, u32, isize) -> isize;
type CreateSemaphoreW = extern "system" fn(*const c_void, i32, i32, *const u16) -> isize;
type ExitProcess = extern "system" fn(u32);
type TerminateProcess = extern "system" fn(isize, u32) -> i32;
type Gate = extern "C" fn() -> u32;
type ReadFile = extern "system" fn(isize, *mut c_void, u32, *mut u32, *mut c_void) -> i32;
type SetFilePointer = extern "system" fn(isize, i32, *mut i32, u32) -> u32;
type SetFilePointerExFn = extern "system" fn(isize, i64, *mut i64, u32) -> i32;
type CloseHandle = extern "system" fn(isize) -> i32;
type CreateThread =
    extern "system" fn(*const c_void, usize, usize, *const c_void, u32, *mut u32) -> isize;
type CriticalSectionFn = extern "system" fn(*mut c_void);
type InitializeWithSpin = extern "system" fn(*mut c_void, u32) -> i32;

static CREATE_FILE_W: OnceLock<CreateFileW> = OnceLock::new();
static CREATE_FILE_A: OnceLock<CreateFileA> = OnceLock::new();
static CREATE_SEMAPHORE_W: OnceLock<CreateSemaphoreW> = OnceLock::new();
static EXIT_PROCESS: OnceLock<ExitProcess> = OnceLock::new();
static TERMINATE_PROCESS: OnceLock<TerminateProcess> = OnceLock::new();
static GATE: OnceLock<TypedDetour<Gate>> = OnceLock::new();
static READ_FILE: OnceLock<ReadFile> = OnceLock::new();
static SET_FILE_POINTER: OnceLock<SetFilePointer> = OnceLock::new();
static SET_FILE_POINTER_EX: OnceLock<SetFilePointerExFn> = OnceLock::new();
static CLOSE_HANDLE: OnceLock<CloseHandle> = OnceLock::new();
static CREATE_THREAD: OnceLock<CreateThread> = OnceLock::new();
static INITIALIZE_CS: OnceLock<CriticalSectionFn> = OnceLock::new();
static INITIALIZE_CS_SPIN: OnceLock<InitializeWithSpin> = OnceLock::new();
static ENTER_CS: OnceLock<CriticalSectionFn> = OnceLock::new();
/// Open archive handles; the engine keeps at most a few per archive.
static ARCHIVES: Mutex<Vec<isize>> = Mutex::new(Vec::new());
static IO_EVENTS: AtomicU32 = AtomicU32::new(0);
/// Archive io before the route-clear gate is the mount: counted, not logged.
static MOUNTING: AtomicBool = AtomicBool::new(true);
static MOUNT_CALLS: [AtomicU32; IO_APIS.len()] = [const { AtomicU32::new(0) }; IO_APIS.len()];
static MOUNT_BYTES: AtomicU64 = AtomicU64::new(0);
static CS_EVENTS: AtomicU32 = AtomicU32::new(0);
static BAD_CS_EVENTS: AtomicU32 = AtomicU32::new(0);

/// Runs in `DllMain`: patches the imports and adds the fault handler. Logs one `iat` event per import.
pub fn attach() {
    fault::mark_main_thread();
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
    if let Some(previous) = patch(c"ReadFile", read_file_hook as ReadFile as usize) {
        // SAFETY: see above.
        let original = unsafe { core::mem::transmute::<usize, ReadFile>(previous) };
        READ_FILE.get_or_init(|| original);
    }
    let seek = set_file_pointer_hook as SetFilePointer as usize;
    if let Some(previous) = patch(c"SetFilePointer", seek) {
        // SAFETY: see above.
        let original = unsafe { core::mem::transmute::<usize, SetFilePointer>(previous) };
        SET_FILE_POINTER.get_or_init(|| original);
    }
    let seek_ex = set_file_pointer_ex_hook as SetFilePointerExFn as usize;
    if let Some(previous) = patch(c"SetFilePointerEx", seek_ex) {
        // SAFETY: see above.
        let original = unsafe { core::mem::transmute::<usize, SetFilePointerExFn>(previous) };
        SET_FILE_POINTER_EX.get_or_init(|| original);
    }
    if let Some(previous) = patch(c"CloseHandle", close_handle_hook as CloseHandle as usize) {
        // SAFETY: see above.
        let original = unsafe { core::mem::transmute::<usize, CloseHandle>(previous) };
        CLOSE_HANDLE.get_or_init(|| original);
    }
    if let Some(previous) = patch(c"CreateThread", create_thread_hook as CreateThread as usize) {
        // SAFETY: see above.
        let original = unsafe { core::mem::transmute::<usize, CreateThread>(previous) };
        CREATE_THREAD.get_or_init(|| original);
    }
    let initialize = initialize_cs_hook as CriticalSectionFn as usize;
    if let Some(previous) = patch(c"InitializeCriticalSection", initialize) {
        // SAFETY: see above.
        let original = unsafe { core::mem::transmute::<usize, CriticalSectionFn>(previous) };
        INITIALIZE_CS.get_or_init(|| original);
    }
    let initialize_spin = initialize_cs_spin_hook as InitializeWithSpin as usize;
    if let Some(previous) = patch(c"InitializeCriticalSectionAndSpinCount", initialize_spin) {
        // SAFETY: see above.
        let original = unsafe { core::mem::transmute::<usize, InitializeWithSpin>(previous) };
        INITIALIZE_CS_SPIN.get_or_init(|| original);
    }
    let enter = enter_cs_hook as CriticalSectionFn as usize;
    if let Some(previous) = patch(c"EnterCriticalSection", enter) {
        // SAFETY: see above.
        let original = unsafe { core::mem::transmute::<usize, CriticalSectionFn>(previous) };
        ENTER_CS.get_or_init(|| original);
    }
    trace::event(&format!(
        "\"ev\":\"fault_handler\",\"ok\":{}",
        fault::install()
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
    end_mount("gate");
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
    if handle != INVALID_HANDLE && is_archive(&text) {
        ARCHIVES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(handle);
    }
    handle
}

/// `dataN.dat` in any folder, any case: the archives the mount loop (`0x69c050`) opens.
fn is_archive(path: &str) -> bool {
    let name = path
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    name.strip_prefix("data")
        .and_then(|rest| rest.strip_suffix(".dat"))
        .is_some_and(|digits| {
            !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
        })
}

fn is_archive_handle(handle: isize) -> bool {
    ARCHIVES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .contains(&handle)
}

/// Ends the mount phase once and logs its `io_mount` summary. `reason` says what ended it.
pub fn end_mount(reason: &str) {
    if !MOUNTING.swap(false, Ordering::Relaxed) {
        return;
    }
    let calls = IO_APIS
        .iter()
        .zip(&MOUNT_CALLS)
        .map(|(api, count)| format!("\"{api}\":{}", count.load(Ordering::Relaxed)))
        .collect::<Vec<_>>()
        .join(",");
    trace::event(&format!(
        "\"ev\":\"io_mount\",\"ended_by\":{},\"calls\":{{{calls}}},\"bytes_read\":{}",
        trace::string(reason),
        MOUNT_BYTES.load(Ordering::Relaxed)
    ));
}

/// Counts one archive io call during the mount, or logs it as an `io` event while under the cap, keeping the
/// host's last error. `api` indexes `IO_APIS`; `fields` is only formatted when the event is written.
fn log_io(api: usize, bytes_read: u32, fields: impl FnOnce() -> String) {
    if MOUNTING.load(Ordering::Relaxed) {
        MOUNT_CALLS[api].fetch_add(1, Ordering::Relaxed);
        MOUNT_BYTES.fetch_add(u64::from(bytes_read), Ordering::Relaxed);
        return;
    }
    let logged = IO_EVENTS.fetch_add(1, Ordering::Relaxed);
    if logged > MAX_IO_EVENTS {
        return;
    }
    // SAFETY: reads the calling thread's last-error value.
    let error = unsafe { GetLastError() };
    if logged == MAX_IO_EVENTS {
        trace::event(&format!("\"ev\":\"io_cap\",\"max\":{MAX_IO_EVENTS}"));
    } else {
        trace::event(&format!("\"ev\":\"io\",{},\"error\":{error}", fields()));
    }
    // SAFETY: restores the value read above.
    unsafe { SetLastError(error) };
}

fn file_position(handle: isize) -> i64 {
    let mut position = -1;
    // SAFETY: a zero move from the current position only reports it; this DLL's own import, not the host's slot.
    unsafe { SetFilePointerEx(handle as _, 0, &raw mut position, FILE_CURRENT) };
    position
}

extern "system" fn read_file_hook(
    handle: isize,
    buffer: *mut c_void,
    size: u32,
    read: *mut u32,
    overlapped: *mut c_void,
) -> i32 {
    let original = READ_FILE
        .get()
        .expect("the original is stored in DllMain, before the host makes its first call");
    if !is_archive_handle(handle) {
        return original(handle, buffer, size, read, overlapped);
    }
    // SAFETY: GetLastError and SetLastError only touch the calling thread's value.
    let saved = unsafe { GetLastError() };
    let offset = file_position(handle);
    // SAFETY: as above.
    unsafe { SetLastError(saved) };
    let ok = original(handle, buffer, size, read, overlapped);
    // SAFETY: ReadFile's contract: `read` is null or points at a u32 it has written.
    let count = unsafe { read.as_ref() }.copied();
    log_io(0, count.unwrap_or(0), || {
        format!(
            "\"api\":\"ReadFile\",\"handle\":{handle},\"offset\":{offset},\"size\":{size},\"read\":{},\"overlapped\":{},\"ok\":{}",
            count.map_or_else(|| "null".to_owned(), |count| count.to_string()),
            !overlapped.is_null(),
            ok != 0
        )
    });
    ok
}

extern "system" fn set_file_pointer_hook(
    handle: isize,
    low: i32,
    high: *mut i32,
    method: u32,
) -> u32 {
    let original = SET_FILE_POINTER
        .get()
        .expect("the original is stored in DllMain, before the host makes its first call");
    // SAFETY: SetFilePointer's contract: `high` is null or points at the high half of the distance.
    let high_in = unsafe { high.as_ref() }.copied();
    let result = original(handle, low, high, method);
    if is_archive_handle(handle) {
        // SAFETY: as above; on return it holds the new position's high half.
        let high_out = unsafe { high.as_ref() }.copied();
        log_io(1, 0, || {
            format!(
                "\"api\":\"SetFilePointer\",\"handle\":{handle},\"low\":{low},\"high\":{},\"method\":{method},\"result\":{result},\"high_out\":{}",
                high_in.map_or_else(|| "null".to_owned(), |high| high.to_string()),
                high_out.map_or_else(|| "null".to_owned(), |high| high.to_string())
            )
        });
    }
    result
}

extern "system" fn set_file_pointer_ex_hook(
    handle: isize,
    distance: i64,
    position: *mut i64,
    method: u32,
) -> i32 {
    let original = SET_FILE_POINTER_EX
        .get()
        .expect("the original is stored in DllMain, before the host makes its first call");
    let ok = original(handle, distance, position, method);
    if is_archive_handle(handle) {
        // SAFETY: SetFilePointerEx's contract: `position` is null or receives the new position.
        let reached = unsafe { position.as_ref() }.copied();
        log_io(2, 0, || {
            format!(
                "\"api\":\"SetFilePointerEx\",\"handle\":{handle},\"distance\":{distance},\"method\":{method},\"position\":{},\"ok\":{}",
                reached.map_or_else(|| "null".to_owned(), |reached| reached.to_string()),
                ok != 0
            )
        });
    }
    ok
}

extern "system" fn close_handle_hook(handle: isize) -> i32 {
    let original = CLOSE_HANDLE
        .get()
        .expect("the original is stored in DllMain, before the host makes its first call");
    let was_archive = {
        let mut archives = ARCHIVES.lock().unwrap_or_else(PoisonError::into_inner);
        let index = archives.iter().position(|&open| open == handle);
        let removed = index.map(|index| archives.swap_remove(index));
        drop(archives);
        removed.is_some()
    };
    let ok = original(handle);
    if was_archive {
        log_io(3, 0, || {
            format!(
                "\"api\":\"CloseHandle\",\"handle\":{handle},\"ok\":{}",
                ok != 0
            )
        });
    }
    ok
}

extern "system" fn create_thread_hook(
    security: *const c_void,
    stack: usize,
    start: usize,
    parameter: *const c_void,
    flags: u32,
    id: *mut u32,
) -> isize {
    let original = CREATE_THREAD
        .get()
        .expect("the original is stored in DllMain, before the host makes its first call");
    let handle = original(security, stack, start, parameter, flags, id);
    // SAFETY: reads the calling thread's last-error value.
    let error = unsafe { GetLastError() };
    // SAFETY: CreateThread's contract: `id` is null or receives the new thread's id.
    let new_id = unsafe { id.as_ref() }.copied().unwrap_or(0);
    trace::event(&format!(
        "\"ev\":\"thread\",\"start\":\"{start:#010x}\",{},\"flags\":{flags},\"new_tid\":{new_id},\"ok\":{},\"error\":{error},{}",
        fault::module_fields(start),
        handle != 0,
        fault::thread_fields()
    ));
    // SAFETY: restores the value read above.
    unsafe { SetLastError(error) };
    handle
}

/// Return addresses into the exe above the calling hook's frame; the first is the hook's caller.
fn callers() -> String {
    // SAFETY: the scan starts at this thread's own stack pointer.
    let returns = unsafe { fault::exe_returns(fault::stack_pointer(), CALLER_DEPTH) };
    fault::hex_list(&returns)
}

fn log_cs_init(api: &str, section: *mut c_void) {
    if CS_EVENTS.fetch_add(1, Ordering::Relaxed) >= MAX_CS_EVENTS {
        return;
    }
    // SAFETY: reads the calling thread's last-error value.
    let error = unsafe { GetLastError() };
    trace::event(&format!(
        "\"ev\":\"cs_init\",\"api\":\"{api}\",\"cs\":\"{:#010x}\",\"callers\":[{}],{}",
        section.expose_provenance(),
        callers(),
        fault::thread_fields()
    ));
    // SAFETY: restores the value read above.
    unsafe { SetLastError(error) };
}

extern "system" fn initialize_cs_hook(section: *mut c_void) {
    let original = INITIALIZE_CS
        .get()
        .expect("the original is stored in DllMain, before the host makes its first call");
    original(section);
    log_cs_init("InitializeCriticalSection", section);
}

extern "system" fn initialize_cs_spin_hook(section: *mut c_void, spin: u32) -> i32 {
    let original = INITIALIZE_CS_SPIN
        .get()
        .expect("the original is stored in DllMain, before the host makes its first call");
    let ok = original(section, spin);
    log_cs_init("InitializeCriticalSectionAndSpinCount", section);
    ok
}

extern "system" fn enter_cs_hook(section: *mut c_void) {
    let original = ENTER_CS
        .get()
        .expect("the original is stored in DllMain, before the host makes its first call");
    let address = section.expose_provenance();
    // RTL_CRITICAL_SECTION starts with DebugInfo, then LockCount. Initialisation sets DebugInfo to a pointer or to
    // -1, so 0 means the section was never initialised (or was zeroed after).
    let fields = (address >= LOWEST_VALID).then(|| {
        // SAFETY: the engine passes its own section; the address is past the null range, so a bad one faults here
        // just as it would in ntdll, and the fault handler logs it either way.
        unsafe { section.cast::<[u32; 2]>().read_unaligned() }
    });
    let bad = fields.is_none_or(|[debug_info, _]| debug_info == 0);
    if bad && BAD_CS_EVENTS.fetch_add(1, Ordering::Relaxed) < MAX_BAD_CS_EVENTS {
        let [debug_info, lock_count] = fields.unwrap_or_default();
        trace::event(&format!(
            "\"ev\":\"cs_enter_bad\",\"cs\":\"{address:#010x}\",\"debug_info\":\"{debug_info:#010x}\",\"lock_count\":\"{lock_count:#010x}\",{},\"callers\":[{}],{}",
            fault::module_fields(address),
            callers(),
            fault::thread_fields()
        ));
    }
    original(section);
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
