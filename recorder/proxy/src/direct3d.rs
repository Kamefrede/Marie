//! The reference exe's Direct3D 9 setup. Startup ignores the result of its Direct3D init (`0x517600`, called at
//! `0x63b5ff`): when `IDirect3D9::CreateDevice` fails for all eight device-type and vertex-processing pairs
//! (`0x517160`, table `0x7afa98`), the device pointer `0x9142f4` stays 0 and the first clear (`0x50fa70`, vtable
//! `+0xac`) reads address 0. A plain D3D9 program launched the same way gets a HAL device; these events find what
//! differs in this process:
//!
//! - `d3d_create`: the `Direct3DCreate9` SDK version and whether it returned an object.
//! - `d3d_call`: each adapter query the game makes on the object (`GetAdapterCount`, `GetAdapterIdentifier`,
//!   `GetAdapterDisplayMode`, `CheckDeviceType`, `CheckDeviceFormat`, `GetDeviceCaps`) with its result.
//! - `d3d_device`: each `CreateDevice` attempt with its arguments, the present parameters, whether the focus window
//!   is a live window, and the HRESULT.
//! - At the first attempt, `modules::snapshot` and `modules::watch`: the loaded modules and every DLL loaded during
//!   the attempts.
//! - After all eight attempts fail: a second snapshot, `driver_load` (the adapter's driver DLL loaded by the proxy,
//!   with the last error), and `d3d_probe`: `CreateDevice` with the control program's parameters on the game's object
//!   and on a fresh one. The proxy releases every probe device; none reaches the game.
#![allow(unsafe_code)]

use core::ffi::{CStr, c_void};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use windows_sys::Win32::Foundation::{FreeLibrary, GetLastError};
use windows_sys::Win32::System::LibraryLoader::LoadLibraryA;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, IsWindow, WS_CHILD, WS_CLIPSIBLINGS, WS_OVERLAPPEDWINDOW,
    WS_VISIBLE,
};

use detour::TypedDetour;

use crate::{drawlist, grab, lookups, modules, reveal, trace};

/// `IDirect3D9` has 17 methods; `CreateDevice` is the last.
const D3D9_METHODS: usize = 17;
const RELEASE_SLOT: usize = 2;
const GET_ADAPTER_COUNT_SLOT: usize = 4;
const GET_ADAPTER_IDENTIFIER_SLOT: usize = 5;
const GET_ADAPTER_DISPLAY_MODE_SLOT: usize = 8;
const CHECK_DEVICE_TYPE_SLOT: usize = 9;
const CHECK_DEVICE_FORMAT_SLOT: usize = 10;
const GET_DEVICE_CAPS_SLOT: usize = 14;
const CREATE_DEVICE_SLOT: usize = 16;
/// `IDirect3DDevice9::Present`'s vtable slot.
const PRESENT_SLOT: usize = 17;
/// `D3DPRESENT_PARAMETERS` is 14 dwords on 32-bit Windows.
const PRESENT_DWORDS: usize = 14;
/// `D3DADAPTER_IDENTIFIER9`: `Driver[512]`, `Description[512]`, `DeviceName[32]`, then the version and ids.
const IDENTIFIER_BYTES: usize = 1100;
const IDENTIFIER_TEXT: usize = 512;
const DEVICE_NAME_AT: usize = 1024;
const DEVICE_NAME_BYTES: usize = 32;
/// The game's eight `CreateDevice` pairs at `0x7afa98`.
const GAME_ATTEMPTS: u32 = 8;
const SDK_VERSION: u32 = 32;
const D3DDEVTYPE_HAL: u32 = 1;
const D3DFMT_X8R8G8B8: u32 = 22;
const D3DSWAPEFFECT_DISCARD: u32 = 1;
/// `D3DPRESENTFLAG_LOCKABLE_BACKBUFFER | D3DPRESENTFLAG_VIDEO`, as the game and the control program pass.
const PRESENT_FLAGS: u32 = 0x11;
const HARDWARE_VERTEX_PROCESSING: u32 = 0x40;
const HARDWARE_MULTITHREADED: u32 = 0x44;
const CONTROL_WIDTH: u32 = 1280;
const CONTROL_HEIGHT: u32 = 720;
const CHILD_WIDTH: i32 = 1024;
const CHILD_HEIGHT: i32 = 600;

type Direct3DCreate9 = extern "system" fn(u32) -> *mut *const usize;
type Release = extern "system" fn(*mut c_void) -> u32;
type GetAdapterCount = extern "system" fn(*mut c_void) -> u32;
type GetAdapterIdentifier = extern "system" fn(*mut c_void, u32, u32, *mut u8) -> i32;
type GetAdapterDisplayMode = extern "system" fn(*mut c_void, u32, *mut [u32; 4]) -> i32;
type CheckDeviceType = extern "system" fn(*mut c_void, u32, u32, u32, u32, i32) -> i32;
type CheckDeviceFormat = extern "system" fn(*mut c_void, u32, u32, u32, u32, u32, u32) -> i32;
type GetDeviceCaps = extern "system" fn(*mut c_void, u32, u32, *mut c_void) -> i32;
type CreateDevice = extern "system" fn(
    *mut c_void,
    u32,
    u32,
    isize,
    u32,
    *mut [u32; PRESENT_DWORDS],
    *mut *mut c_void,
) -> i32;

type Present =
    extern "system" fn(*mut c_void, *const c_void, *const c_void, isize, *const c_void) -> i32;

static D3D_CREATE: OnceLock<Direct3DCreate9> = OnceLock::new();
/// The detour on d3d9.dll's `IDirect3DDevice9::Present` code, set for the first device only.
static PRESENT: OnceLock<TypedDetour<Present>> = OnceLock::new();
/// d3d9.dll's own `IDirect3D9` vtable, saved before the object is pointed at the copy.
static METHODS: OnceLock<[usize; D3D9_METHODS]> = OnceLock::new();
static ATTEMPTS: AtomicU32 = AtomicU32::new(0);
static CREATED: AtomicBool = AtomicBool::new(false);

/// Runs in `DllMain`. The transmute turns the slot's old value, the loader-bound address of `Direct3DCreate9`, back
/// into its signature.
pub fn attach() {
    let create = direct3d_create_hook as Direct3DCreate9 as usize;
    if let Some(previous) = lookups::patch(c"d3d9.dll", c"Direct3DCreate9", create) {
        // SAFETY: see above.
        let original = unsafe { core::mem::transmute::<usize, Direct3DCreate9>(previous) };
        D3D_CREATE.get_or_init(|| original);
    }
}

/// d3d9.dll's method at `slot`, typed as `F`.
///
/// # Safety
/// `F` must be the signature of `IDirect3D9` method `slot`, and `wrap` must have saved the vtable.
unsafe fn method<F: Copy>(slot: usize) -> F {
    let methods = METHODS
        .get()
        .expect("the vtable is saved before any hook is installed");
    // SAFETY: the caller's contract; F is a function pointer, the size of usize.
    unsafe { core::mem::transmute_copy::<usize, F>(&methods[slot]) }
}

extern "system" fn direct3d_create_hook(sdk: u32) -> *mut *const usize {
    let original = D3D_CREATE
        .get()
        .expect("the original is stored in DllMain, before the host makes its first call");
    let object = original(sdk);
    let wrapped = !object.is_null() && wrap(object);
    trace::event(&format!(
        "\"ev\":\"d3d_create\",\"sdk\":{sdk},\"ok\":{},\"create_device_hooked\":{wrapped}",
        !object.is_null()
    ));
    object
}

/// Points the object at a copy of its vtable whose query and `CreateDevice` slots are the hooks. d3d9.dll's own
/// vtable is read-only and shared; the copy touches only this object.
fn wrap(object: *mut *const usize) -> bool {
    // SAFETY: a COM object starts with its vtable pointer; IDirect3D9's vtable has `D3D9_METHODS` entries.
    let methods = unsafe { object.read().cast::<[usize; D3D9_METHODS]>().read() };
    METHODS.get_or_init(|| methods);
    let mut copy = Box::new(methods);
    copy[GET_ADAPTER_COUNT_SLOT] = adapter_count_hook as GetAdapterCount as usize;
    copy[GET_ADAPTER_IDENTIFIER_SLOT] = adapter_identifier_hook as GetAdapterIdentifier as usize;
    copy[GET_ADAPTER_DISPLAY_MODE_SLOT] = display_mode_hook as GetAdapterDisplayMode as usize;
    copy[CHECK_DEVICE_TYPE_SLOT] = check_type_hook as CheckDeviceType as usize;
    copy[CHECK_DEVICE_FORMAT_SLOT] = check_format_hook as CheckDeviceFormat as usize;
    copy[GET_DEVICE_CAPS_SLOT] = device_caps_hook as GetDeviceCaps as usize;
    copy[CREATE_DEVICE_SLOT] = create_device_hook as CreateDevice as usize;
    // The object may outlive any owner here, so the copy lives for the process.
    let table: &'static [usize; D3D9_METHODS] = Box::leak(copy);
    // SAFETY: the object is the host's own, freshly created; its first field is the vtable pointer.
    unsafe { object.write(table.as_ptr()) };
    true
}

fn hresult(result: i32) -> String {
    format!("\"{:#010x}\"", result.cast_unsigned())
}

extern "system" fn adapter_count_hook(this: *mut c_void) -> u32 {
    // SAFETY: slot 4 is GetAdapterCount.
    let count = unsafe { method::<GetAdapterCount>(GET_ADAPTER_COUNT_SLOT) }(this);
    trace::event(&format!(
        "\"ev\":\"d3d_call\",\"fn\":\"GetAdapterCount\",\"result\":{count}"
    ));
    count
}

/// A NUL-padded ANSI field of the identifier.
fn identifier_text(bytes: &[u8]) -> String {
    let text = CStr::from_bytes_until_nul(bytes).map_or_else(
        |_| String::from_utf8_lossy(bytes).into_owned(),
        |text| text.to_string_lossy().into_owned(),
    );
    trace::string(&text)
}

/// The adapter's driver file name, description and device name.
fn identifier_fields(identifier: &[u8; IDENTIFIER_BYTES]) -> String {
    format!(
        "\"driver\":{},\"description\":{},\"device\":{}",
        identifier_text(&identifier[..IDENTIFIER_TEXT]),
        identifier_text(&identifier[IDENTIFIER_TEXT..DEVICE_NAME_AT]),
        identifier_text(&identifier[DEVICE_NAME_AT..DEVICE_NAME_AT + DEVICE_NAME_BYTES])
    )
}

extern "system" fn adapter_identifier_hook(
    this: *mut c_void,
    adapter: u32,
    flags: u32,
    identifier: *mut u8,
) -> i32 {
    // SAFETY: slot 5 is GetAdapterIdentifier.
    let result = unsafe { method::<GetAdapterIdentifier>(GET_ADAPTER_IDENTIFIER_SLOT) }(
        this, adapter, flags, identifier,
    );
    // SAFETY: GetAdapterIdentifier's contract: `identifier` points at a D3DADAPTER_IDENTIFIER9.
    let fields = unsafe { identifier.cast::<[u8; IDENTIFIER_BYTES]>().as_ref() }
        .filter(|_| result >= 0)
        .map_or_else(|| "\"identifier\":null".to_owned(), identifier_fields);
    trace::event(&format!(
        "\"ev\":\"d3d_call\",\"fn\":\"GetAdapterIdentifier\",\"adapter\":{adapter},\"flags\":\"{flags:#x}\",{fields},\"hr\":{}",
        hresult(result)
    ));
    result
}

extern "system" fn display_mode_hook(this: *mut c_void, adapter: u32, mode: *mut [u32; 4]) -> i32 {
    // SAFETY: slot 8 is GetAdapterDisplayMode.
    let result = unsafe { method::<GetAdapterDisplayMode>(GET_ADAPTER_DISPLAY_MODE_SLOT) }(
        this, adapter, mode,
    );
    // SAFETY: GetAdapterDisplayMode's contract: `mode` points at a D3DDISPLAYMODE.
    let fields = unsafe { mode.as_ref() }.copied().map_or_else(
        || "null".to_owned(),
        |[width, height, refresh, format]| {
            format!("{{\"width\":{width},\"height\":{height},\"refresh\":{refresh},\"format\":{format}}}")
        },
    );
    trace::event(&format!(
        "\"ev\":\"d3d_call\",\"fn\":\"GetAdapterDisplayMode\",\"adapter\":{adapter},\"mode\":{fields},\"hr\":{}",
        hresult(result)
    ));
    result
}

extern "system" fn check_type_hook(
    this: *mut c_void,
    adapter: u32,
    device_type: u32,
    display_format: u32,
    back_format: u32,
    windowed: i32,
) -> i32 {
    // SAFETY: slot 9 is CheckDeviceType.
    let result = unsafe { method::<CheckDeviceType>(CHECK_DEVICE_TYPE_SLOT) }(
        this,
        adapter,
        device_type,
        display_format,
        back_format,
        windowed,
    );
    trace::event(&format!(
        "\"ev\":\"d3d_call\",\"fn\":\"CheckDeviceType\",\"adapter\":{adapter},\"type\":{device_type},\"display_format\":{display_format},\"back_format\":{back_format},\"windowed\":{windowed},\"hr\":{}",
        hresult(result)
    ));
    result
}

extern "system" fn check_format_hook(
    this: *mut c_void,
    adapter: u32,
    device_type: u32,
    display_format: u32,
    usage: u32,
    resource_type: u32,
    format: u32,
) -> i32 {
    // SAFETY: slot 10 is CheckDeviceFormat.
    let result = unsafe { method::<CheckDeviceFormat>(CHECK_DEVICE_FORMAT_SLOT) }(
        this,
        adapter,
        device_type,
        display_format,
        usage,
        resource_type,
        format,
    );
    trace::event(&format!(
        "\"ev\":\"d3d_call\",\"fn\":\"CheckDeviceFormat\",\"adapter\":{adapter},\"type\":{device_type},\"display_format\":{display_format},\"usage\":\"{usage:#x}\",\"resource\":{resource_type},\"format\":{format},\"hr\":{}",
        hresult(result)
    ));
    result
}

extern "system" fn device_caps_hook(
    this: *mut c_void,
    adapter: u32,
    device_type: u32,
    caps: *mut c_void,
) -> i32 {
    // SAFETY: slot 14 is GetDeviceCaps.
    let result =
        unsafe { method::<GetDeviceCaps>(GET_DEVICE_CAPS_SLOT) }(this, adapter, device_type, caps);
    trace::event(&format!(
        "\"ev\":\"d3d_call\",\"fn\":\"GetDeviceCaps\",\"adapter\":{adapter},\"type\":{device_type},\"hr\":{}",
        hresult(result)
    ));
    result
}

fn present_fields(present: Option<[u32; PRESENT_DWORDS]>) -> String {
    present.map_or_else(
        || "null".to_owned(),
        |[width, height, format, count, multisample, quality, swap, window, windowed, depth, depth_format, present_flags, refresh, interval]| {
            format!(
                "{{\"width\":{width},\"height\":{height},\"format\":{format},\"count\":{count},\"multisample\":{multisample},\"quality\":{quality},\"swap\":{swap},\"window\":\"{window:#x}\",\"windowed\":{windowed},\"depth\":{depth},\"depth_format\":{depth_format},\"flags\":\"{present_flags:#x}\",\"refresh\":{refresh},\"interval\":\"{interval:#x}\"}}"
            )
        },
    )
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
    let attempt = ATTEMPTS.fetch_add(1, Ordering::Relaxed) + 1;
    if attempt == 1 {
        modules::snapshot("first_create_device");
        modules::watch();
    }
    // SAFETY: CreateDevice's contract: `present` points at the caller's D3DPRESENT_PARAMETERS.
    let before = unsafe { present.as_ref() }.copied();
    // SAFETY: IsWindow accepts any value and reports whether it names a live window.
    let focus_live = unsafe { IsWindow(focus as _) } != 0;
    // SAFETY: slot 16 is CreateDevice.
    let result = unsafe { method::<CreateDevice>(CREATE_DEVICE_SLOT) }(
        this,
        adapter,
        device_type,
        focus,
        flags,
        present,
        device,
    );
    // SAFETY: CreateDevice's contract: `device` points at the out pointer it fills on success.
    let created = unsafe { device.as_ref() }.is_some_and(|device| !device.is_null());
    trace::event(&format!(
        "\"ev\":\"d3d_device\",\"adapter\":{adapter},\"type\":{device_type},\"focus\":\"{focus:#x}\",\"focus_live\":{focus_live},\"flags\":\"{flags:#x}\",\"present\":{},\"hr\":{},\"ok\":{created}",
        present_fields(before),
        hresult(result)
    ));
    if created {
        CREATED.store(true, Ordering::Relaxed);
        if reveal::timing().frame || drawlist::enabled() {
            // SAFETY: CreateDevice succeeded on this thread, so `*device` is a live IDirect3DDevice9 that has not
            // presented.
            let hooked = unsafe { hook_present(device.read().cast()) };
            let error = hooked
                .err()
                .map_or_else(|| "null".to_owned(), |error| trace::string(&error));
            trace::event(&format!("\"ev\":\"d3d_present_hook\",\"error\":{error}"));
        }
        if drawlist::enabled() {
            // SAFETY: as above; the device has not drawn either.
            let hooked = unsafe { drawlist::hook(device.read()) };
            let error = hooked
                .err()
                .map_or_else(|| "null".to_owned(), |error| trace::string(&error));
            trace::event(&format!("\"ev\":\"dl_hook\",\"error\":{error}"));
        }
        modules::stop_watching();
    } else if attempt == GAME_ATTEMPTS && !CREATED.load(Ordering::Relaxed) {
        modules::snapshot("after_failures");
        driver_load(this);
        probe(this, focus);
        modules::stop_watching();
    }
    result
}

/// Detours the code the device's `Present` slot points at, so each frame reaches `reveal`. The device's vtable is left
/// alone. Recorder 17 pointed the device at a copy of the public 119 slots, and the engine's first `Clear` (`0x50fa70`,
/// returning to `0x63b61d`) faulted inside d3d9 calling through a heap value: d3d9's own vtable is longer than the
/// public interface and its methods call through the entries the copy lacked. Fails for a second device or a prologue
/// that cannot be relocated.
///
/// # Safety
/// `device` must be a live `IDirect3DDevice9`, created on this thread, and no device has presented yet.
unsafe fn hook_present(device: *const *const usize) -> Result<(), String> {
    // SAFETY: the caller's contract; a COM object starts with its vtable pointer, whose slot 17 is `Present`.
    let target = unsafe { device.read().add(PRESENT_SLOT).read() };
    // SAFETY: slot 17's value is d3d9.dll's `Present`, of this signature.
    let target = unsafe { core::mem::transmute::<usize, Present>(target) };
    if PRESENT.get().is_some() {
        return Err("second device".to_owned());
    }
    // SAFETY: target and hook share the signature, and every caller passes all arguments.
    let detour = unsafe { TypedDetour::new(target, present_hook as Present) }
        .map_err(|error| error.to_string())?;
    let detour = PRESENT.get_or_init(|| detour);
    // SAFETY: the device was just created on this thread and has not presented, so no thread runs `Present`'s prologue.
    unsafe { detour.enable() }.map_err(|error| error.to_string())
}

extern "system" fn present_hook(
    this: *mut c_void,
    source: *const c_void,
    dest: *const c_void,
    window: isize,
    dirty: *const c_void,
) -> i32 {
    let detour = PRESENT
        .get()
        .expect("the detour is stored before it is enabled");
    grab::before_present(this);
    let result = detour.original().call(this, source, dest, window, dirty);
    if drawlist::enabled() {
        drawlist::frame_end();
    }
    reveal::frame_end(result);
    result
}

/// Loads the adapter's driver DLL by the name `GetAdapterIdentifier` reports and logs the last error: 126 is a
/// missing file, 127 a missing import such as a function the proxy does not forward.
fn driver_load(object: *mut c_void) {
    let mut identifier = [0_u8; IDENTIFIER_BYTES];
    // SAFETY: slot 5 is GetAdapterIdentifier; the buffer is a whole D3DADAPTER_IDENTIFIER9.
    let result = unsafe { method::<GetAdapterIdentifier>(GET_ADAPTER_IDENTIFIER_SLOT) }(
        object,
        0,
        0,
        identifier.as_mut_ptr(),
    );
    if result < 0 {
        trace::event(&format!(
            "\"ev\":\"driver_load\",\"identifier_hr\":{}",
            hresult(result)
        ));
        return;
    }
    let mut name = identifier[..IDENTIFIER_TEXT].to_vec();
    if let Some(end) = name.iter().position(|&byte| byte == 0) {
        name.truncate(end);
    }
    name.push(0);
    // SAFETY: a NUL-terminated ANSI file name.
    let module = unsafe { LoadLibraryA(name.as_ptr()) };
    let error = if module.is_null() {
        // SAFETY: reads the calling thread's last-error value.
        unsafe { GetLastError() }
    } else {
        0
    };
    trace::event(&format!(
        "\"ev\":\"driver_load\",\"driver\":{},\"module\":\"{:#x}\",\"ok\":{},\"error\":{error}",
        identifier_text(&name),
        module.expose_provenance(),
        !module.is_null()
    ));
    if !module.is_null() {
        // SAFETY: the reference taken by LoadLibraryA above.
        unsafe { FreeLibrary(module) };
    }
}

/// The control program's windows: a visible top-level window and a visible child, both of the system class
/// `STATIC`. Destroying the parent destroys the child.
fn control_windows() -> (isize, isize) {
    let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
    let width = i32::try_from(CONTROL_WIDTH).unwrap_or(i32::MAX);
    let height = i32::try_from(CONTROL_HEIGHT).unwrap_or(i32::MAX);
    // SAFETY: a system class name and no create parameter; the handles are checked by the caller.
    unsafe {
        let parent = CreateWindowExW(
            0,
            class.as_ptr(),
            class.as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            0,
            0,
            width,
            height,
            core::ptr::null_mut(),
            core::ptr::null_mut(),
            core::ptr::null_mut(),
            core::ptr::null(),
        );
        let child = CreateWindowExW(
            0,
            class.as_ptr(),
            class.as_ptr(),
            WS_CHILD | WS_CLIPSIBLINGS | WS_VISIBLE,
            0,
            0,
            CHILD_WIDTH,
            CHILD_HEIGHT,
            parent,
            core::ptr::null_mut(),
            core::ptr::null_mut(),
            core::ptr::null(),
        );
        (parent as isize, child as isize)
    }
}

/// Releases a COM object through its vtable slot 2.
///
/// # Safety
/// `object` must be a live COM object the caller owns a reference to.
unsafe fn release(object: *mut c_void) {
    // SAFETY: the caller's contract; every COM vtable has Release at slot 2.
    unsafe {
        let table = object.cast::<*const usize>().read();
        let release = core::mem::transmute::<usize, Release>(table.add(RELEASE_SLOT).read());
        release(object);
    }
}

/// `CreateDevice` on `object` with the control program's parameters; any device is released at once.
fn probe_once(
    object: *mut c_void,
    object_label: &str,
    window_label: &str,
    window: isize,
    flags: u32,
) {
    let hwnd = u32::try_from(window).unwrap_or(0);
    let mut present: [u32; PRESENT_DWORDS] = [
        CONTROL_WIDTH,
        CONTROL_HEIGHT,
        D3DFMT_X8R8G8B8,
        1,
        0,
        0,
        D3DSWAPEFFECT_DISCARD,
        hwnd,
        1,
        0,
        0,
        PRESENT_FLAGS,
        0,
        1,
    ];
    let mut device = core::ptr::null_mut();
    // SAFETY: slot 16 is CreateDevice; `present` and `device` are live locals.
    let result = unsafe { method::<CreateDevice>(CREATE_DEVICE_SLOT) }(
        object,
        0,
        D3DDEVTYPE_HAL,
        window,
        flags,
        &raw mut present,
        &raw mut device,
    );
    let created = !device.is_null();
    trace::event(&format!(
        "\"ev\":\"d3d_probe\",\"object\":{},\"window\":{},\"hwnd\":\"{window:#x}\",\"flags\":\"{flags:#x}\",\"hr\":{},\"ok\":{created}",
        trace::string(object_label),
        trace::string(window_label),
        hresult(result)
    ));
    if created {
        // SAFETY: the device CreateDevice just returned; the proxy owns its only reference.
        unsafe { release(device) };
    }
}

/// Splits "the game's object or windows" from "this process": the control parameters on the game's object, on a
/// fresh object, with the proxy's visible windows and with the game's focus window.
fn probe(object: *mut c_void, game_focus: isize) {
    let (parent, child) = control_windows();
    trace::event(&format!(
        "\"ev\":\"probe_windows\",\"parent\":\"{parent:#x}\",\"child\":\"{child:#x}\""
    ));
    probe_once(
        object,
        "game",
        "control_child",
        child,
        HARDWARE_MULTITHREADED,
    );
    probe_once(
        object,
        "game",
        "control_child",
        child,
        HARDWARE_VERTEX_PROCESSING,
    );
    let original = D3D_CREATE
        .get()
        .expect("the original is stored in DllMain, before the host makes its first call");
    let fresh = original(SDK_VERSION);
    trace::event(&format!(
        "\"ev\":\"probe_create\",\"sdk\":{SDK_VERSION},\"ok\":{}",
        !fresh.is_null()
    ));
    if !fresh.is_null() {
        let fresh = fresh.cast::<c_void>();
        probe_once(
            fresh,
            "fresh",
            "control_child",
            child,
            HARDWARE_MULTITHREADED,
        );
        probe_once(
            fresh,
            "fresh",
            "control_child",
            child,
            HARDWARE_VERTEX_PROCESSING,
        );
        probe_once(
            fresh,
            "fresh",
            "game_focus",
            game_focus,
            HARDWARE_MULTITHREADED,
        );
        // SAFETY: the object Direct3DCreate9 just returned; the proxy owns its only reference.
        unsafe { release(fresh) };
    }
    if parent != 0 {
        // SAFETY: the proxy's own window, created above on this thread.
        unsafe { DestroyWindow(parent as _) };
    }
}
