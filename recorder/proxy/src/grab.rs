//! Single-frame back-buffer readback, so a pixel prediction can be checked against one known Present.
//!
//! `MARIE_RECORDER_GRAB` picks the Presents: `mask` grabs every frame in which the mask update (`mask.rs`) ran, and
//! `<first>-<last>` grabs that range of frame numbers (Presents so far, as every event's `frame`), and `filter:<n>` grabs
//! `n` frames from the first load of a filtered picture (`name.dzi@filter`, `drawlist/texture.rs`), whose frame number
//! moves from run to run, and `shade:<n>` grabs `n` frames from the first `<cg wipe='shade'>` tag, and `clicks:<n>` grabs `n` frames from each click
//! posted once a right click was (the menu's screens, not the story's page clicks). Each grab copies the
//! back buffer before `Present` (`GetRenderTargetData` into one system-memory surface) and writes it as a binary PPM
//! `frame-<n>.ppm` under `MARIE_RECORDER_GRAB_DIR`, then logs a `grab` event with its result.
#![allow(unsafe_code)]

use core::ffi::c_void;
use std::io::Write as _;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

use crate::{reveal, trace};

const GET_BACK_BUFFER_SLOT: usize = 18;
const GET_RENDER_TARGET_DATA_SLOT: usize = 32;
const CREATE_OFFSCREEN_PLAIN_SURFACE_SLOT: usize = 36;
const RELEASE_SLOT: usize = 2;
const GET_DESC_SLOT: usize = 12;
const LOCK_RECT_SLOT: usize = 13;
const UNLOCK_RECT_SLOT: usize = 14;
const D3DBACKBUFFER_TYPE_MONO: u32 = 0;
const D3DPOOL_SYSTEMMEM: u32 = 2;
const D3DLOCK_READONLY: u32 = 0x10;
/// `D3DSURFACE_DESC`: format, type, usage, pool, multisample type, quality, width, height.
const DESC_DWORDS: usize = 8;
const FORMAT_X8R8G8B8: u32 = 22;
const FORMAT_A8R8G8B8: u32 = 21;

type Release = extern "system" fn(*mut c_void) -> u32;
type GetBackBuffer = extern "system" fn(*mut c_void, u32, u32, u32, *mut *mut c_void) -> i32;
type GetRenderTargetData = extern "system" fn(*mut c_void, *mut c_void, *mut c_void) -> i32;
type CreateOffscreenPlainSurface =
    extern "system" fn(*mut c_void, u32, u32, u32, u32, *mut *mut c_void, *mut c_void) -> i32;
type GetDesc = extern "system" fn(*mut c_void, *mut [u32; DESC_DWORDS]) -> i32;
type LockRect = extern "system" fn(*mut c_void, *mut LockedRect, *const c_void, u32) -> i32;

/// `D3DLOCKED_RECT`.
#[repr(C)]
struct LockedRect {
    pitch: i32,
    bits: *const u8,
}
type UnlockRect = extern "system" fn(*mut c_void) -> i32;

enum Pick {
    Mask,
    Frames(u32, u32),
    Filtered(u32),
    Shade(u32),
    Clicks(u32),
}

static PICK: OnceLock<Option<Pick>> = OnceLock::new();
static DIR: OnceLock<String> = OnceLock::new();
/// The mask update ran since the last Present.
static MASK_TICKED: AtomicBool = AtomicBool::new(false);
/// The system-memory copy, made at the first grab and kept for the device's life.
static SURFACE: AtomicUsize = AtomicUsize::new(0);
/// The frame of the first filtered picture's load, 0 before it.
static FILTERED_FROM: AtomicU32 = AtomicU32::new(0);
/// The frame of the first shade tag, 0 before it.
static SHADE_FROM: AtomicU32 = AtomicU32::new(0);
/// A right click was posted.
static RIGHT_CLICKED: AtomicBool = AtomicBool::new(false);
/// The frame of the last click since a right click, 0 before it.
static CLICKED_AT: AtomicU32 = AtomicU32::new(0);

fn pick() -> Option<&'static Pick> {
    PICK.get_or_init(|| {
        let value = std::env::var("MARIE_RECORDER_GRAB").ok()?;
        if value == "mask" {
            return Some(Pick::Mask);
        }
        if let Some(count) = value.strip_prefix("shade:") {
            return Some(Pick::Shade(count.parse().ok()?));
        }
        if let Some(count) = value.strip_prefix("clicks:") {
            return Some(Pick::Clicks(count.parse().ok()?));
        }
        if let Some(count) = value.strip_prefix("filter:") {
            return Some(Pick::Filtered(count.parse().ok()?));
        }
        let (first, last) = value.split_once('-')?;
        Some(Pick::Frames(first.parse().ok()?, last.parse().ok()?))
    })
    .as_ref()
}

/// The mask update ran this frame.
pub fn mask_ticked() {
    MASK_TICKED.store(true, Ordering::Relaxed);
}

/// A picture named `name.dzi@filter` loaded in `frame`.
pub fn filtered_loaded(frame: u32) {
    let _ = FILTERED_FROM.compare_exchange(0, frame.max(1), Ordering::Relaxed, Ordering::Relaxed);
}

/// The script ran tag `text` in `frame`.
pub fn tag_ran(text: &str, frame: u32) {
    if text.contains("wipe='shade'") {
        let _ = SHADE_FROM.compare_exchange(0, frame.max(1), Ordering::Relaxed, Ordering::Relaxed);
    }
}

/// The input plan posted a click in `frame`, `right` for the right button.
pub fn clicked(right: bool, frame: u32) {
    if right {
        RIGHT_CLICKED.store(true, Ordering::Relaxed);
    }
    if RIGHT_CLICKED.load(Ordering::Relaxed) {
        CLICKED_AT.store(frame.max(1), Ordering::Relaxed);
    }
}

/// Before `Present` on `device`: grabs the back buffer when this frame is picked.
pub fn before_present(device: *mut c_void) {
    let ticked = MASK_TICKED.swap(false, Ordering::Relaxed);
    let frame = reveal::frames();
    let picked = match pick() {
        None => false,
        Some(Pick::Mask) => ticked,
        Some(Pick::Frames(first, last)) => (*first..=*last).contains(&frame),
        Some(Pick::Filtered(count)) => {
            let from = FILTERED_FROM.load(Ordering::Relaxed);
            from != 0 && (from..from + count).contains(&frame)
        }
        Some(Pick::Shade(count)) => {
            let from = SHADE_FROM.load(Ordering::Relaxed);
            from != 0 && (from..from + count).contains(&frame)
        }
        Some(Pick::Clicks(count)) => {
            let from = CLICKED_AT.load(Ordering::Relaxed);
            from != 0 && (from..from + count).contains(&frame)
        }
    };
    if !picked {
        return;
    }
    let outcome = grab(device, frame);
    trace::event(&format!(
        "\"ev\":\"grab\",\"frame\":{frame},\"result\":\"{}\"",
        outcome.unwrap_or_else(|error| error)
    ));
}

/// The device's method at `slot`, typed as `F`.
///
/// # Safety
/// `object` must be a live COM object and `F` the signature of its method `slot`.
const unsafe fn method<F: Copy>(object: *mut c_void, slot: usize) -> F {
    // SAFETY: the caller's contract; a COM object starts with its vtable pointer.
    unsafe {
        let table = object.cast::<*const usize>().read();
        core::mem::transmute_copy::<usize, F>(&table.add(slot).read())
    }
}

fn check(what: &str, result: i32) -> Result<(), String> {
    if result < 0 {
        return Err(format!("{what} {:#010x}", result.cast_unsigned()));
    }
    Ok(())
}

fn grab(device: *mut c_void, frame: u32) -> Result<String, String> {
    let mut back = core::ptr::null_mut();
    // SAFETY: slot 18 is GetBackBuffer(swap chain, index, type, out surface).
    let result = unsafe { method::<GetBackBuffer>(device, GET_BACK_BUFFER_SLOT) }(
        device,
        0,
        0,
        D3DBACKBUFFER_TYPE_MONO,
        &raw mut back,
    );
    check("GetBackBuffer", result)?;
    let copied = copy(device, back);
    // SAFETY: GetBackBuffer added a reference to `back`.
    let release = unsafe { method::<Release>(back, RELEASE_SLOT) };
    release(back);
    let (width, height, rows) = copied?;
    let dir = DIR.get_or_init(|| {
        std::env::var("MARIE_RECORDER_GRAB_DIR").unwrap_or_else(|_| ".".to_owned())
    });
    let path = format!("{dir}/frame-{frame}.ppm");
    let mut file = std::fs::File::create(&path).map_err(|error| format!("{path}: {error}"))?;
    write!(file, "P6\n{width} {height}\n255\n")
        .and_then(|()| file.write_all(&rows))
        .map_err(|error| format!("{path}: {error}"))?;
    Ok(format!("{width}x{height}"))
}

/// Copies render target `back` into the system-memory surface and reads it as RGB rows.
fn copy(device: *mut c_void, back: *mut c_void) -> Result<(u32, u32, Vec<u8>), String> {
    let mut desc = [0_u32; DESC_DWORDS];
    // SAFETY: slot 12 is the surface's GetDesc; the buffer is a whole D3DSURFACE_DESC.
    let get_desc = unsafe { method::<GetDesc>(back, GET_DESC_SLOT) };
    check("GetDesc", get_desc(back, &raw mut desc))?;
    let [format, _, _, _, _, _, width, height] = desc;
    if format != FORMAT_X8R8G8B8 && format != FORMAT_A8R8G8B8 {
        return Err(format!("format {format}"));
    }
    let surface = system_surface(device, width, height, format)?;
    // SAFETY: slot 32 is GetRenderTargetData(render target, system-memory surface of its size and format).
    let result = unsafe { method::<GetRenderTargetData>(device, GET_RENDER_TARGET_DATA_SLOT) }(
        device, back, surface,
    );
    check("GetRenderTargetData", result)?;
    let mut locked = LockedRect {
        pitch: 0,
        bits: core::ptr::null(),
    };
    // SAFETY: slot 13 is LockRect(out locked rect, whole surface, flags).
    let result = unsafe { method::<LockRect>(surface, LOCK_RECT_SLOT) }(
        surface,
        &raw mut locked,
        core::ptr::null(),
        D3DLOCK_READONLY,
    );
    check("LockRect", result)?;
    let row_bytes = width as usize * 4;
    let mut rows = Vec::with_capacity(width as usize * height as usize * 3);
    let mut start = locked.bits;
    for _ in 0..height {
        // SAFETY: the lock maps `height` rows of `pitch` bytes, each holding `width` BGRX pixels.
        let pixels = unsafe { core::slice::from_raw_parts(start, row_bytes) };
        for [blue, green, red, _] in pixels.as_chunks::<4>().0 {
            rows.extend_from_slice(&[*red, *green, *blue]);
        }
        start = start.wrapping_offset(locked.pitch as isize);
    }
    // SAFETY: slot 14 is UnlockRect; the surface is locked.
    let unlock = unsafe { method::<UnlockRect>(surface, UNLOCK_RECT_SLOT) };
    check("UnlockRect", unlock(surface))?;
    Ok((width, height, rows))
}

fn system_surface(
    device: *mut c_void,
    width: u32,
    height: u32,
    format: u32,
) -> Result<*mut c_void, String> {
    let kept = SURFACE.load(Ordering::Relaxed);
    if kept != 0 {
        return Ok(core::ptr::with_exposed_provenance_mut(kept));
    }
    let mut surface = core::ptr::null_mut();
    // SAFETY: slot 36 is CreateOffscreenPlainSurface(width, height, format, pool, out surface, no shared handle).
    let result = unsafe {
        method::<CreateOffscreenPlainSurface>(device, CREATE_OFFSCREEN_PLAIN_SURFACE_SLOT)
    }(
        device,
        width,
        height,
        format,
        D3DPOOL_SYSTEMMEM,
        &raw mut surface,
        core::ptr::null_mut(),
    );
    check("CreateOffscreenPlainSurface", result)?;
    SURFACE.store(surface.expose_provenance(), Ordering::Relaxed);
    Ok(surface)
}
