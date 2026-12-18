//! The reference exe's window and Direct3D 9 device setup. Startup ignores the result of its Direct3D init
//! (`0x517600`, called at `0x63b5ff`): when `IDirect3D9::CreateDevice` fails for all eight device-type and
//! vertex-processing pairs (`0x517160`, table `0x7afa98`), the device pointer `0x9142f4` stays 0 and the first clear
//! (`0x50fa70`, vtable `+0xac`) reads address 0. These events show which step fails:
//!
//! - `desktop`: on the first `CreateWindowExW`, the process's session, the active console session, and the names of
//!   its window station and desktop. Only `WinSta0` in the console session can show a window or drive the GPU.
//! - `window`: each `CreateWindowExW` class (name or atom), style, size, parent, result and last error.
//! - `d3d_create`: the `Direct3DCreate9` SDK version and whether it returned an object.
//! - `d3d_device`: each `IDirect3D9::CreateDevice` attempt with its arguments, the present parameters, whether the
//!   focus window is a live window, and the HRESULT.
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
use windows_sys::Win32::UI::WindowsAndMessaging::IsWindow;

use crate::{lookups, trace};

/// `IDirect3D9` has 17 methods; `CreateDevice` is the last.
const D3D9_METHODS: usize = 17;
const CREATE_DEVICE_SLOT: usize = 16;
/// `D3DPRESENT_PARAMETERS` is 14 dwords on 32-bit Windows.
const PRESENT_DWORDS: usize = 14;
/// A class argument below this is an atom, not a string pointer.
const ATOM_LIMIT: usize = 0x1_0000;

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
type Direct3DCreate9 = extern "system" fn(u32) -> *mut *const usize;
type CreateDevice = extern "system" fn(
    *mut c_void,
    u32,
    u32,
    isize,
    u32,
    *mut [u32; PRESENT_DWORDS],
    *mut *mut c_void,
) -> i32;

static CREATE_WINDOW: OnceLock<CreateWindowExW> = OnceLock::new();
static D3D_CREATE: OnceLock<Direct3DCreate9> = OnceLock::new();
static CREATE_DEVICE: OnceLock<CreateDevice> = OnceLock::new();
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
    let create = direct3d_create_hook as Direct3DCreate9 as usize;
    if let Some(previous) = lookups::patch(c"d3d9.dll", c"Direct3DCreate9", create) {
        // SAFETY: see above.
        let original = unsafe { core::mem::transmute::<usize, Direct3DCreate9>(previous) };
        D3D_CREATE.get_or_init(|| original);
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

extern "system" fn direct3d_create_hook(sdk: u32) -> *mut *const usize {
    let original = D3D_CREATE
        .get()
        .expect("the original is stored in DllMain, before the host makes its first call");
    let object = original(sdk);
    let wrapped = !object.is_null() && wrap_create_device(object);
    trace::event(&format!(
        "\"ev\":\"d3d_create\",\"sdk\":{sdk},\"ok\":{},\"create_device_hooked\":{wrapped}",
        !object.is_null()
    ));
    object
}

/// Points the object at a copy of its vtable whose `CreateDevice` slot is the hook. d3d9.dll's own vtable is
/// read-only and shared; the copy touches only this object.
fn wrap_create_device(object: *mut *const usize) -> bool {
    // SAFETY: a COM object starts with its vtable pointer; IDirect3D9's vtable has `D3D9_METHODS` entries.
    let methods = unsafe { object.read().cast::<[usize; D3D9_METHODS]>().read() };
    // SAFETY: the slot holds d3d9.dll's CreateDevice, whose signature `CreateDevice` names.
    let original =
        unsafe { core::mem::transmute::<usize, CreateDevice>(methods[CREATE_DEVICE_SLOT]) };
    CREATE_DEVICE.get_or_init(|| original);
    let mut copy = Box::new(methods);
    copy[CREATE_DEVICE_SLOT] = create_device_hook as CreateDevice as usize;
    // The object may outlive any owner here, so the copy lives for the process.
    let table: &'static [usize; D3D9_METHODS] = Box::leak(copy);
    // SAFETY: the object is the host's own, freshly created; its first field is the vtable pointer.
    unsafe { object.write(table.as_ptr()) };
    true
}

extern "system" fn create_device_hook(
    this: *mut c_void,
    adapter: u32,
    device_type: u32,
    focus: isize,
    flags: u32,
    present: *mut [u32; PRESENT_DWORDS],
    device: *mut *mut c_void,
) -> i32 {
    let original = CREATE_DEVICE
        .get()
        .expect("the original is stored before the vtable copy is installed");
    // SAFETY: CreateDevice's contract: `present` points at the caller's D3DPRESENT_PARAMETERS.
    let before = unsafe { present.as_ref() }.copied();
    // SAFETY: IsWindow accepts any value and reports whether it names a live window.
    let focus_live = unsafe { IsWindow(focus as _) } != 0;
    let result = original(this, adapter, device_type, focus, flags, present, device);
    // SAFETY: CreateDevice's contract: `device` points at the out pointer it fills on success.
    let created = unsafe { device.as_ref() }.is_some_and(|device| !device.is_null());
    let fields = before.map_or_else(
        || "null".to_owned(),
        |[width, height, format, count, multisample, quality, swap, window, windowed, depth, depth_format, present_flags, refresh, interval]| {
            format!(
                "{{\"width\":{width},\"height\":{height},\"format\":{format},\"count\":{count},\"multisample\":{multisample},\"quality\":{quality},\"swap\":{swap},\"window\":\"{window:#x}\",\"windowed\":{windowed},\"depth\":{depth},\"depth_format\":{depth_format},\"flags\":\"{present_flags:#x}\",\"refresh\":{refresh},\"interval\":\"{interval:#x}\"}}"
            )
        },
    );
    trace::event(&format!(
        "\"ev\":\"d3d_device\",\"adapter\":{adapter},\"type\":{device_type},\"focus\":\"{focus:#x}\",\"focus_live\":{focus_live},\"flags\":\"{flags:#x}\",\"present\":{fields},\"hr\":\"{:#010x}\",\"ok\":{created}",
        result.cast_unsigned()
    ));
    result
}
