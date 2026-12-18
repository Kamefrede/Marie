//! The reference exe's windows and display mode. These events show which step of the display setup fails before the
//! Direct3D init (`direct3d.rs`):
//!
//! - `desktop`: on the first `CreateWindowExW`, the process's session, the active console session, and the names of
//!   its window station and desktop. Only `WinSta0` in the console session can show a window or drive the GPU.
//! - `window`: each `CreateWindowExW` class (name or atom), style, size, parent, result and last error.
//! - `display_settings`: each `ChangeDisplaySettingsW` / `ChangeDisplaySettingsExW` call (static callers `0x50685a`,
//!   `0x5071fe`, `0x507239`) with the requested mode and the result.
#![allow(unsafe_code)]

use core::ffi::c_void;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use windows_sys::Win32::Foundation::{GetLastError, SetLastError};
use windows_sys::Win32::System::RemoteDesktop::{
    ProcessIdToSessionId, WTSGetActiveConsoleSessionId,
};
use windows_sys::Win32::System::StationsAndDesktops::{
    GetProcessWindowStation, GetThreadDesktop, GetUserObjectInformationW, UOI_NAME,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcessId, GetCurrentThreadId};

use crate::{lookups, trace};

/// A class argument below this is an atom, not a string pointer.
const ATOM_LIMIT: usize = 0x1_0000;
/// `DEVMODEW` field offsets: `dmFields`, `dmBitsPerPel`, `dmPelsWidth`, `dmPelsHeight`, `dmDisplayFrequency`.
const DEVMODE_FIELDS: usize = 72;
const DEVMODE_BITS: usize = 168;
const DEVMODE_WIDTH: usize = 172;
const DEVMODE_HEIGHT: usize = 176;
const DEVMODE_FREQUENCY: usize = 184;

type CreateWindowExW = extern "system" fn(
    u32,
    *const u16,
    *const u16,
    u32,
    i32,
    i32,
    i32,
    i32,
    isize,
    isize,
    isize,
    *const c_void,
) -> isize;
type ChangeDisplaySettingsW = extern "system" fn(*const u8, u32) -> i32;
type ChangeDisplaySettingsExW =
    extern "system" fn(*const u16, *const u8, isize, u32, *const c_void) -> i32;

static CREATE_WINDOW: OnceLock<CreateWindowExW> = OnceLock::new();
static CHANGE_SETTINGS: OnceLock<ChangeDisplaySettingsW> = OnceLock::new();
static CHANGE_SETTINGS_EX: OnceLock<ChangeDisplaySettingsExW> = OnceLock::new();
static DESKTOP_LOGGED: AtomicBool = AtomicBool::new(false);

/// Runs in `DllMain`. Each transmute turns the slot's old value, the loader-bound address of that import, back into
/// the import's own signature.
pub fn attach() {
    let window = create_window_hook as CreateWindowExW as usize;
    if let Some(previous) = lookups::patch(c"USER32.dll", c"CreateWindowExW", window) {
        // SAFETY: see above.
        let original = unsafe { core::mem::transmute::<usize, CreateWindowExW>(previous) };
        CREATE_WINDOW.get_or_init(|| original);
    }
    let change = change_settings_hook as ChangeDisplaySettingsW as usize;
    if let Some(previous) = lookups::patch(c"USER32.dll", c"ChangeDisplaySettingsW", change) {
        // SAFETY: see above.
        let original = unsafe { core::mem::transmute::<usize, ChangeDisplaySettingsW>(previous) };
        CHANGE_SETTINGS.get_or_init(|| original);
    }
    let change_ex = change_settings_ex_hook as ChangeDisplaySettingsExW as usize;
    if let Some(previous) = lookups::patch(c"USER32.dll", c"ChangeDisplaySettingsExW", change_ex) {
        // SAFETY: see above.
        let original = unsafe { core::mem::transmute::<usize, ChangeDisplaySettingsExW>(previous) };
        CHANGE_SETTINGS_EX.get_or_init(|| original);
    }
}

/// The name of a window station or desktop handle.
fn object_name(handle: *mut c_void) -> String {
    if handle.is_null() {
        return "null".to_owned();
    }
    let mut name = [0_u16; 256];
    let mut needed = 0;
    // SAFETY: the buffer and its byte size match; `needed` receives the full size.
    let ok = unsafe {
        GetUserObjectInformationW(
            handle,
            UOI_NAME,
            name.as_mut_ptr().cast(),
            u32::try_from(size_of_val(&name)).unwrap_or(u32::MAX),
            &raw mut needed,
        )
    };
    if ok == 0 {
        return "null".to_owned();
    }
    let length = name
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(name.len());
    trace::string(&String::from_utf16_lossy(&name[..length]))
}

/// Runs on the host's first window: by then the process is fully started and out of the loader lock.
fn log_desktop() {
    if DESKTOP_LOGGED.swap(true, Ordering::Relaxed) {
        return;
    }
    let mut session = u32::MAX;
    // SAFETY: plain queries about this process and thread; `session` receives the id.
    let (station, desktop, console) = unsafe {
        ProcessIdToSessionId(GetCurrentProcessId(), &raw mut session);
        (
            GetProcessWindowStation(),
            GetThreadDesktop(GetCurrentThreadId()),
            WTSGetActiveConsoleSessionId(),
        )
    };
    trace::event(&format!(
        "\"ev\":\"desktop\",\"session\":{session},\"console_session\":{console},\"station\":{},\"desktop\":{}",
        object_name(station),
        object_name(desktop)
    ));
}

fn class_field(class: *const u16) -> String {
    let address = class.expose_provenance();
    if address < ATOM_LIMIT {
        return format!("\"atom:{address:#06x}\"");
    }
    // SAFETY: CreateWindowExW's contract: an atom (handled above) or a NUL-terminated UTF-16 class name.
    trace::string(&unsafe { crate::reference::wide(class) })
}

extern "system" fn create_window_hook(
    ex_style: u32,
    class: *const u16,
    title: *const u16,
    style: u32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    parent: isize,
    menu: isize,
    instance: isize,
    parameter: *const c_void,
) -> isize {
    let original = CREATE_WINDOW
        .get()
        .expect("the original is stored in DllMain, before the host makes its first call");
    log_desktop();
    let window = original(
        ex_style, class, title, style, x, y, width, height, parent, menu, instance, parameter,
    );
    // SAFETY: reads the calling thread's last-error value.
    let error = unsafe { GetLastError() };
    // The title is game text and stays out of the trace.
    trace::event(&format!(
        "\"ev\":\"window\",\"class\":{},\"ex_style\":\"{ex_style:#x}\",\"style\":\"{style:#x}\",\"x\":{x},\"y\":{y},\"width\":{width},\"height\":{height},\"parent\":\"{parent:#x}\",\"hwnd\":\"{window:#x}\",\"ok\":{},\"error\":{}",
        class_field(class),
        window != 0,
        if window == 0 { error } else { 0 }
    ));
    // SAFETY: restores the value read above.
    unsafe { SetLastError(error) };
    window
}

/// The requested mode from a `DEVMODEW`: fields mask, bits per pixel, size and frequency.
fn mode_fields(mode: *const u8) -> String {
    if mode.is_null() {
        return "null".to_owned();
    }
    // SAFETY: ChangeDisplaySettings' contract: a non-null mode points at a whole DEVMODEW, which is longer than
    // every offset read here.
    let read = |offset: usize| unsafe { mode.add(offset).cast::<u32>().read_unaligned() };
    format!(
        "{{\"fields\":\"{:#x}\",\"bits\":{},\"width\":{},\"height\":{},\"frequency\":{}}}",
        read(DEVMODE_FIELDS),
        read(DEVMODE_BITS),
        read(DEVMODE_WIDTH),
        read(DEVMODE_HEIGHT),
        read(DEVMODE_FREQUENCY)
    )
}

extern "system" fn change_settings_hook(mode: *const u8, flags: u32) -> i32 {
    let original = CHANGE_SETTINGS
        .get()
        .expect("the original is stored in DllMain, before the host makes its first call");
    let result = original(mode, flags);
    trace::event(&format!(
        "\"ev\":\"display_settings\",\"api\":\"ChangeDisplaySettingsW\",\"mode\":{},\"flags\":\"{flags:#x}\",\"result\":{result}",
        mode_fields(mode)
    ));
    result
}

extern "system" fn change_settings_ex_hook(
    device: *const u16,
    mode: *const u8,
    window: isize,
    flags: u32,
    parameter: *const c_void,
) -> i32 {
    let original = CHANGE_SETTINGS_EX
        .get()
        .expect("the original is stored in DllMain, before the host makes its first call");
    let result = original(device, mode, window, flags, parameter);
    // SAFETY: a null or NUL-terminated device name, as the API takes.
    let device_name = unsafe { crate::reference::wide(device) };
    trace::event(&format!(
        "\"ev\":\"display_settings\",\"api\":\"ChangeDisplaySettingsExW\",\"device\":{},\"mode\":{},\"flags\":\"{flags:#x}\",\"result\":{result}",
        trace::string(&device_name),
        mode_fields(mode)
    ));
    result
}
