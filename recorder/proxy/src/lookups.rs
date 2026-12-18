//! The reference exe's file, profile and registry lookups, so a run shows where it searched for fonts and settings:
//!
//! - `find`: each `FindFirstFileW` pattern and each `FindFirstFileW` / `FindNextFileW` result name and last error.
//! - `profile`: each `GetPrivateProfileStringW` / `GetPrivateProfileIntW` section, key and file, with the returned
//!   length (strings) or value (ints). String values stay out: a malie.ini value can be game text.
//! - `registry`: each `RegQueryValueExW` / `RegQueryValueExA` key handle, value name, status, type and size. The
//!   data stays out.
//!
//! Each kind stops at `MAX_EVENTS` lines.
#![allow(unsafe_code)]

use core::ffi::CStr;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};

use windows_sys::Win32::Foundation::{GetLastError, SetLastError};
use windows_sys::Win32::Storage::FileSystem::WIN32_FIND_DATAW;

use crate::{iat, reference, trace};

const MAX_EVENTS: u32 = 512;
const INVALID_HANDLE: isize = -1;

type FindFirstFileW = extern "system" fn(*const u16, *mut WIN32_FIND_DATAW) -> isize;
type FindNextFileW = extern "system" fn(isize, *mut WIN32_FIND_DATAW) -> i32;
type ProfileString =
    extern "system" fn(*const u16, *const u16, *const u16, *mut u16, u32, *const u16) -> u32;
type ProfileInt = extern "system" fn(*const u16, *const u16, i32, *const u16) -> u32;
type QueryValueW =
    extern "system" fn(isize, *const u16, *const u32, *mut u32, *mut u8, *mut u32) -> i32;
type QueryValueA =
    extern "system" fn(isize, *const u8, *const u32, *mut u32, *mut u8, *mut u32) -> i32;

static FIND_FIRST: OnceLock<FindFirstFileW> = OnceLock::new();
static FIND_NEXT: OnceLock<FindNextFileW> = OnceLock::new();
static PROFILE_STRING: OnceLock<ProfileString> = OnceLock::new();
static PROFILE_INT: OnceLock<ProfileInt> = OnceLock::new();
static QUERY_VALUE_W: OnceLock<QueryValueW> = OnceLock::new();
static QUERY_VALUE_A: OnceLock<QueryValueA> = OnceLock::new();
static FIND_EVENTS: AtomicU32 = AtomicU32::new(0);
static PROFILE_EVENTS: AtomicU32 = AtomicU32::new(0);
static REGISTRY_EVENTS: AtomicU32 = AtomicU32::new(0);

/// Points the host's import of `dll!function` at `replacement`, logs one `iat` event and returns the old address.
pub fn patch(dll: &CStr, function: &CStr, replacement: usize) -> Option<usize> {
    let previous = iat::patch_address(dll, function, replacement);
    trace::event(&format!(
        "\"ev\":\"iat\",\"import\":{},\"ok\":{}",
        trace::string(&format!(
            "{}!{}",
            dll.to_string_lossy(),
            function.to_string_lossy()
        )),
        previous.is_some()
    ));
    previous
}

/// Runs in `DllMain`, before the host makes any of these calls. Each transmute turns the slot's old value, the
/// loader-bound address of that import, back into the import's own signature.
pub fn attach() {
    let find_first = find_first_hook as FindFirstFileW as usize;
    if let Some(previous) = patch(c"KERNEL32.dll", c"FindFirstFileW", find_first) {
        // SAFETY: see above.
        let original = unsafe { core::mem::transmute::<usize, FindFirstFileW>(previous) };
        FIND_FIRST.get_or_init(|| original);
    }
    let find_next = find_next_hook as FindNextFileW as usize;
    if let Some(previous) = patch(c"KERNEL32.dll", c"FindNextFileW", find_next) {
        // SAFETY: see above.
        let original = unsafe { core::mem::transmute::<usize, FindNextFileW>(previous) };
        FIND_NEXT.get_or_init(|| original);
    }
    let profile_string = profile_string_hook as ProfileString as usize;
    if let Some(previous) = patch(c"KERNEL32.dll", c"GetPrivateProfileStringW", profile_string) {
        // SAFETY: see above.
        let original = unsafe { core::mem::transmute::<usize, ProfileString>(previous) };
        PROFILE_STRING.get_or_init(|| original);
    }
    let profile_int = profile_int_hook as ProfileInt as usize;
    if let Some(previous) = patch(c"KERNEL32.dll", c"GetPrivateProfileIntW", profile_int) {
        // SAFETY: see above.
        let original = unsafe { core::mem::transmute::<usize, ProfileInt>(previous) };
        PROFILE_INT.get_or_init(|| original);
    }
    let query_w = query_value_w_hook as QueryValueW as usize;
    if let Some(previous) = patch(c"ADVAPI32.dll", c"RegQueryValueExW", query_w) {
        // SAFETY: see above.
        let original = unsafe { core::mem::transmute::<usize, QueryValueW>(previous) };
        QUERY_VALUE_W.get_or_init(|| original);
    }
    let query_a = query_value_a_hook as QueryValueA as usize;
    if let Some(previous) = patch(c"ADVAPI32.dll", c"RegQueryValueExA", query_a) {
        // SAFETY: see above.
        let original = unsafe { core::mem::transmute::<usize, QueryValueA>(previous) };
        QUERY_VALUE_A.get_or_init(|| original);
    }
}

/// Logs one event of a capped kind, keeping the host's last error, which the trace write may overwrite.
fn log_capped(counter: &AtomicU32, fields: &str) {
    if counter.fetch_add(1, Ordering::Relaxed) >= MAX_EVENTS {
        return;
    }
    // SAFETY: reads the calling thread's last-error value.
    let error = unsafe { GetLastError() };
    trace::event(fields);
    // SAFETY: restores the value read above.
    unsafe { SetLastError(error) };
}

/// A NUL-terminated UTF-16 argument as a JSON string, or `null` for a null pointer.
fn wide_or_null(text: *const u16) -> String {
    if text.is_null() {
        return "null".to_owned();
    }
    // SAFETY: the Win32 contracts hooked here pass null or a NUL-terminated UTF-16 string.
    trace::string(&unsafe { reference::wide(text) })
}

fn found_name(data: *const WIN32_FIND_DATAW) -> String {
    // SAFETY: on success the API filled `data`, whose `cFileName` is NUL-terminated.
    let Some(data) = (unsafe { data.as_ref() }) else {
        return "null".to_owned();
    };
    let length = data
        .cFileName
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(data.cFileName.len());
    trace::string(&String::from_utf16_lossy(&data.cFileName[..length]))
}

extern "system" fn find_first_hook(pattern: *const u16, data: *mut WIN32_FIND_DATAW) -> isize {
    let original = FIND_FIRST
        .get()
        .expect("the original is stored in DllMain, before the host makes its first call");
    let handle = original(pattern, data);
    // SAFETY: reads the calling thread's last-error value.
    let error = unsafe { GetLastError() };
    let ok = handle != INVALID_HANDLE;
    let name = if ok {
        found_name(data)
    } else {
        "null".to_owned()
    };
    log_capped(
        &FIND_EVENTS,
        &format!(
            "\"ev\":\"find\",\"api\":\"FindFirstFileW\",\"pattern\":{},\"handle\":{handle},\"ok\":{ok},\"name\":{name},\"error\":{}",
            wide_or_null(pattern),
            if ok { 0 } else { error }
        ),
    );
    handle
}

extern "system" fn find_next_hook(handle: isize, data: *mut WIN32_FIND_DATAW) -> i32 {
    let original = FIND_NEXT
        .get()
        .expect("the original is stored in DllMain, before the host makes its first call");
    let found = original(handle, data);
    // SAFETY: reads the calling thread's last-error value.
    let error = unsafe { GetLastError() };
    let ok = found != 0;
    let name = if ok {
        found_name(data)
    } else {
        "null".to_owned()
    };
    log_capped(
        &FIND_EVENTS,
        &format!(
            "\"ev\":\"find\",\"api\":\"FindNextFileW\",\"handle\":{handle},\"ok\":{ok},\"name\":{name},\"error\":{}",
            if ok { 0 } else { error }
        ),
    );
    found
}

extern "system" fn profile_string_hook(
    section: *const u16,
    key: *const u16,
    default: *const u16,
    buffer: *mut u16,
    size: u32,
    file: *const u16,
) -> u32 {
    let original = PROFILE_STRING
        .get()
        .expect("the original is stored in DllMain, before the host makes its first call");
    let length = original(section, key, default, buffer, size, file);
    // SAFETY: both are null or NUL-terminated UTF-16; the API wrote a NUL-terminated value into `buffer`.
    let default_used = !buffer.is_null()
        && unsafe { reference::wide(buffer) } == unsafe { reference::wide(default) };
    log_capped(
        &PROFILE_EVENTS,
        &format!(
            "\"ev\":\"profile\",\"api\":\"GetPrivateProfileStringW\",\"section\":{},\"key\":{},\"file\":{},\"length\":{length},\"default_used\":{default_used}",
            wide_or_null(section),
            wide_or_null(key),
            wide_or_null(file)
        ),
    );
    length
}

extern "system" fn profile_int_hook(
    section: *const u16,
    key: *const u16,
    default: i32,
    file: *const u16,
) -> u32 {
    let original = PROFILE_INT
        .get()
        .expect("the original is stored in DllMain, before the host makes its first call");
    let value = original(section, key, default, file);
    log_capped(
        &PROFILE_EVENTS,
        &format!(
            "\"ev\":\"profile\",\"api\":\"GetPrivateProfileIntW\",\"section\":{},\"key\":{},\"file\":{},\"default\":{default},\"value\":{value}",
            wide_or_null(section),
            wide_or_null(key),
            wide_or_null(file)
        ),
    );
    value
}

fn log_query(api: &str, key: isize, name: &str, status: i32, kind: *const u32, size: *const u32) {
    let read = |value: *const u32| {
        // SAFETY: RegQueryValueEx's contract: each is null or a u32 it wrote on return.
        unsafe { value.as_ref() }.map_or_else(|| "null".to_owned(), u32::to_string)
    };
    log_capped(
        &REGISTRY_EVENTS,
        &format!(
            "\"ev\":\"registry\",\"api\":\"{api}\",\"key\":\"{key:#x}\",\"name\":{name},\"status\":{status},\"type\":{},\"size\":{}",
            read(kind),
            read(size)
        ),
    );
}

extern "system" fn query_value_w_hook(
    key: isize,
    name: *const u16,
    reserved: *const u32,
    kind: *mut u32,
    data: *mut u8,
    size: *mut u32,
) -> i32 {
    let original = QUERY_VALUE_W
        .get()
        .expect("the original is stored in DllMain, before the host makes its first call");
    let status = original(key, name, reserved, kind, data, size);
    log_query(
        "RegQueryValueExW",
        key,
        &wide_or_null(name),
        status,
        kind,
        size,
    );
    status
}

extern "system" fn query_value_a_hook(
    key: isize,
    name: *const u8,
    reserved: *const u32,
    kind: *mut u32,
    data: *mut u8,
    size: *mut u32,
) -> i32 {
    let original = QUERY_VALUE_A
        .get()
        .expect("the original is stored in DllMain, before the host makes its first call");
    let status = original(key, name, reserved, kind, data, size);
    let text = if name.is_null() {
        "null".to_owned()
    } else {
        // SAFETY: RegQueryValueExA's contract: a NUL-terminated ANSI name. Bytes outside ASCII show as U+FFFD.
        trace::string(&String::from_utf8_lossy(
            unsafe { CStr::from_ptr(name.cast()) }.to_bytes(),
        ))
    };
    log_query("RegQueryValueExA", key, &text, status, kind, size);
    status
}
