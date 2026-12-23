//! Every `DirectSound` buffer the exe makes, so a sound that bypasses `0x696c50` (the movie's) shows its volume too.
//!
//! The exe imports only `DSOUND.dll` ordinal 1, `DirectSoundCreate`, at IAT RVA `0x318030`. The hook points the
//! returned `IDirectSound` at a vtable copy whose `CreateSoundBuffer` and `DuplicateSoundBuffer` wrap each new buffer
//! the same way. Events: `ds_buffer` (flags, size, format), `ds_volume` (every `SetVolume`), `ds_play`, `ds_stop`,
//! `ds_position`, and `ds_unlock` (bytes written, peak and sum of squares of the 16-bit samples). Each buffer's written
//! bytes go to `dsound/<id>.raw` next to the exe, at most `DUMP_BYTES` per buffer, in write order.
//! `MARIE_RECORDER_DSOUND_FROM_MS=<ms>` holds back the dumps and `ds_unlock` events until `<ms>` of wall time after
//! the proxy loads, and lifts the dump cap: a long track's end is dumped after minutes of play, nothing before it.
#![allow(unsafe_code)]

use core::ffi::c_void;
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::fs::File;
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use crate::{clock, iat, reveal, trace};

const CREATE_RVA: usize = 0x0031_8030;
const DS_METHODS: usize = 11;
const CREATE_BUFFER_SLOT: usize = 3;
const DUPLICATE_SLOT: usize = 5;
const BUFFER_METHODS: usize = 21;
const QUERY_SLOT: usize = 0;
const SET_POSITION_SLOT: usize = 13;
const PLAY_SLOT: usize = 12;
const SET_VOLUME_SLOT: usize = 15;
const STOP_SLOT: usize = 18;
const UNLOCK_SLOT: usize = 19;
const DUMP_BYTES: u64 = 48 << 20;

type Create = extern "system" fn(*const c_void, *mut *mut *const usize, *mut c_void) -> i32;
type CreateBuffer =
    extern "system" fn(*mut *const usize, *const u32, *mut *mut *const usize, *mut c_void) -> i32;
type Duplicate =
    extern "system" fn(*mut *const usize, *mut *const usize, *mut *mut *const usize) -> i32;
type Query = extern "system" fn(*mut *const usize, *const c_void, *mut *mut *const usize) -> i32;
type SetPosition = extern "system" fn(*mut *const usize, u32) -> i32;
type Play = extern "system" fn(*mut *const usize, u32, u32, u32) -> i32;
type SetVolume = extern "system" fn(*mut *const usize, i32) -> i32;
type Stop = extern "system" fn(*mut *const usize) -> i32;
type Unlock = extern "system" fn(*mut *const usize, *const u8, u32, *const u8, u32) -> i32;

static CREATE: OnceLock<Create> = OnceLock::new();
static DS_ORIGINAL: OnceLock<[usize; DS_METHODS]> = OnceLock::new();

struct Buffers {
    /// Our vtable copy's address -> dsound's own vtable.
    originals: HashMap<usize, &'static [usize; BUFFER_METHODS]>,
    /// dsound's vtable -> our copy, so all buffers of one class share one copy.
    copies: HashMap<usize, &'static [usize; BUFFER_METHODS]>,
    ids: HashMap<usize, u32>,
    dumps: HashMap<usize, (File, u64)>,
    next: u32,
}

static BUFFERS: Mutex<Option<Buffers>> = Mutex::new(None);
static FOLDER: OnceLock<PathBuf> = OnceLock::new();
static FROM: OnceLock<Option<(Instant, Duration)>> = OnceLock::new();

fn writes_logged() -> bool {
    FROM.get()
        .copied()
        .flatten()
        .is_none_or(|(loaded, from)| loaded.elapsed() >= from)
}

fn dump_cap() -> u64 {
    match FROM.get() {
        Some(Some(_)) => u64::MAX,
        _ => DUMP_BYTES,
    }
}

/// Runs in `DllMain`, before the exe makes any `DirectSound` call.
pub fn attach(exe: &std::path::Path) {
    let folder = exe.with_file_name("dsound");
    let made = std::fs::create_dir_all(&folder).is_ok();
    FOLDER.get_or_init(|| folder);
    FROM.get_or_init(|| {
        let from = std::env::var("MARIE_RECORDER_DSOUND_FROM_MS")
            .ok()?
            .parse()
            .ok()?;
        Some((Instant::now(), Duration::from_millis(from)))
    });
    let previous = iat::patch_slot(CREATE_RVA, create_hook as Create as usize);
    if let Some(previous) = previous {
        // SAFETY: the slot held the loader-bound `DirectSoundCreate`.
        CREATE.get_or_init(|| unsafe { core::mem::transmute::<usize, Create>(previous) });
    }
    trace::event(&format!(
        "\"ev\":\"iat\",\"import\":\"DSOUND.dll!1\",\"ok\":{},\"dump_folder\":{made}",
        previous.is_some()
    ));
}

fn stamp() -> String {
    format!(
        "\"frame\":{},\"ms\":{}",
        reveal::frames(),
        clock::engine_ms()
    )
}

fn with_buffers<T>(f: impl FnOnce(&mut Buffers) -> T) -> T {
    let mut guard = BUFFERS.lock().unwrap_or_else(PoisonError::into_inner);
    f(guard.get_or_insert_with(|| Buffers {
        originals: HashMap::new(),
        copies: HashMap::new(),
        ids: HashMap::new(),
        dumps: HashMap::new(),
        next: 0,
    }))
}

extern "system" fn create_hook(
    guid: *const c_void,
    out: *mut *mut *const usize,
    outer: *mut c_void,
) -> i32 {
    let original = CREATE.get().expect("stored in DllMain");
    let result = original(guid, out, outer);
    // SAFETY: on success `out` holds the new IDirectSound, whose first field is its vtable pointer.
    let object = unsafe { out.as_ref() }.copied().filter(|_| result >= 0);
    if let Some(object) = object.filter(|object| !object.is_null()) {
        // SAFETY: IDirectSound has DS_METHODS entries.
        let methods = unsafe { object.read().cast::<[usize; DS_METHODS]>().read() };
        DS_ORIGINAL.get_or_init(|| methods);
        let mut copy = Box::new(methods);
        copy[CREATE_BUFFER_SLOT] = create_buffer_hook as CreateBuffer as usize;
        copy[DUPLICATE_SLOT] = duplicate_hook as Duplicate as usize;
        let table: &'static [usize; DS_METHODS] = Box::leak(copy);
        // SAFETY: the exe's own fresh object.
        unsafe { object.write(table.as_ptr()) };
    }
    trace::event(&format!(
        "\"ev\":\"ds_create\",{},\"hr\":\"{:#010x}\"",
        stamp(),
        result.cast_unsigned()
    ));
    result
}

/// # Safety
/// `F` must be the signature of `IDirectSound` method `slot`.
unsafe fn ds_method<F: Copy>(slot: usize) -> F {
    let methods = DS_ORIGINAL
        .get()
        .expect("saved before the copy is installed");
    // SAFETY: the caller's contract.
    unsafe { core::mem::transmute_copy::<usize, F>(&methods[slot]) }
}

/// Points a buffer at the shared copy of its class's vtable and gives it an id (a new one when `fresh`: dsound may
/// reuse a released buffer's address). Returns the id.
fn wrap(buffer: *mut *const usize, fresh: bool) -> u32 {
    // SAFETY: a live COM object; its first field is its vtable pointer.
    let vtable = unsafe { buffer.read() }.addr();
    let key = buffer.addr();
    with_buffers(|buffers| {
        if fresh {
            buffers.ids.remove(&key);
            buffers.dumps.remove(&key);
        }
        if !buffers.originals.contains_key(&vtable) {
            let copy = *buffers.copies.entry(vtable).or_insert_with(|| {
                // SAFETY: IDirectSoundBuffer has BUFFER_METHODS entries.
                let methods: &'static [usize; BUFFER_METHODS] =
                    unsafe { &*core::ptr::with_exposed_provenance(vtable) };
                let mut copy = Box::new(*methods);
                copy[QUERY_SLOT] = query_hook as Query as usize;
                copy[SET_POSITION_SLOT] = set_position_hook as SetPosition as usize;
                copy[PLAY_SLOT] = play_hook as Play as usize;
                copy[SET_VOLUME_SLOT] = set_volume_hook as SetVolume as usize;
                copy[STOP_SLOT] = stop_hook as Stop as usize;
                copy[UNLOCK_SLOT] = unlock_hook as Unlock as usize;
                Box::leak(copy)
            });
            // SAFETY: as above.
            let methods: &'static [usize; BUFFER_METHODS] =
                unsafe { &*core::ptr::with_exposed_provenance(vtable) };
            buffers.originals.insert(copy.as_ptr().addr(), methods);
            // SAFETY: the buffer was just made for the exe; swapping its vtable pointer is a single aligned store.
            unsafe { buffer.write(copy.as_ptr()) };
        }
        if let Some(&id) = buffers.ids.get(&key) {
            return id;
        }
        let id = buffers.next;
        buffers.next += 1;
        buffers.ids.insert(key, id);
        id
    })
}

/// dsound's own method `slot` for this (wrapped) buffer, and the buffer's id.
///
/// # Safety
/// `F` must be the signature of `IDirectSoundBuffer` method `slot`.
unsafe fn buffer_method<F: Copy>(buffer: *mut *const usize, slot: usize) -> (F, u32) {
    // SAFETY: a live COM object.
    let vtable = unsafe { buffer.read() }.addr();
    let (methods, id) = with_buffers(|buffers| {
        (
            buffers.originals.get(&vtable).copied(),
            buffers.ids.get(&buffer.addr()).copied(),
        )
    });
    let methods = methods.expect("only wrapped buffers reach the hooks");
    // SAFETY: the caller's contract.
    (
        unsafe { core::mem::transmute_copy::<usize, F>(&methods[slot]) },
        id.unwrap_or(u32::MAX),
    )
}

extern "system" fn create_buffer_hook(
    this: *mut *const usize,
    desc: *const u32,
    out: *mut *mut *const usize,
    outer: *mut c_void,
) -> i32 {
    // SAFETY: slot 3 is CreateSoundBuffer.
    let result = unsafe { ds_method::<CreateBuffer>(CREATE_BUFFER_SLOT) }(this, desc, out, outer);
    // SAFETY: DSBUFFERDESC: dwSize, dwFlags, dwBufferBytes, dwReserved, lpwfxFormat.
    let [_, flags, bytes, _, format] = unsafe { desc.cast::<[u32; 5]>().read_unaligned() };
    let format = if format == 0 {
        "null".to_owned()
    } else {
        // SAFETY: WAVEFORMATEX: tag u16, channels u16, rate u32, bytes/s u32, align u16, bits u16.
        let raw: [u8; 16] = unsafe {
            core::ptr::with_exposed_provenance::<[u8; 16]>(format as usize).read_unaligned()
        };
        let half = |at: usize| u16::from_le_bytes([raw[at], raw[at + 1]]);
        let rate = u32::from_le_bytes([raw[4], raw[5], raw[6], raw[7]]);
        format!(
            "{{\"tag\":{},\"channels\":{},\"rate\":{rate},\"bits\":{}}}",
            half(0),
            half(2),
            half(14)
        )
    };
    // SAFETY: on success `out` holds the new buffer.
    let buffer = unsafe { out.as_ref() }.copied().filter(|_| result >= 0);
    let id = buffer.filter(|buffer| !buffer.is_null()).map_or_else(
        || "null".to_owned(),
        |buffer| wrap(buffer, true).to_string(),
    );
    trace::event(&format!(
        "\"ev\":\"ds_buffer\",{},\"id\":{id},\"flags\":\"{flags:#x}\",\"bytes\":{bytes},\"format\":{format},\"hr\":\"{:#010x}\"",
        stamp(),
        result.cast_unsigned()
    ));
    result
}

extern "system" fn duplicate_hook(
    this: *mut *const usize,
    source: *mut *const usize,
    out: *mut *mut *const usize,
) -> i32 {
    // SAFETY: slot 5 is DuplicateSoundBuffer.
    let result = unsafe { ds_method::<Duplicate>(DUPLICATE_SLOT) }(this, source, out);
    let source_id = with_buffers(|buffers| buffers.ids.get(&source.addr()).copied());
    // SAFETY: on success `out` holds the new buffer.
    let buffer = unsafe { out.as_ref() }.copied().filter(|_| result >= 0);
    let id = buffer.filter(|buffer| !buffer.is_null()).map_or_else(
        || "null".to_owned(),
        |buffer| wrap(buffer, true).to_string(),
    );
    trace::event(&format!(
        "\"ev\":\"ds_duplicate\",{},\"id\":{id},\"source\":{},\"hr\":\"{:#010x}\"",
        stamp(),
        source_id.map_or_else(|| "null".to_owned(), |id| id.to_string()),
        result.cast_unsigned()
    ));
    result
}

extern "system" fn query_hook(
    this: *mut *const usize,
    iid: *const c_void,
    out: *mut *mut *const usize,
) -> i32 {
    // SAFETY: slot 0 is QueryInterface.
    let (original, id) = unsafe { buffer_method::<Query>(this, QUERY_SLOT) };
    let result = original(this, iid, out);
    // SAFETY: on success `out` holds an interface on the same buffer.
    let other = unsafe { out.as_ref() }.copied().filter(|_| result >= 0);
    if let Some(other) = other.filter(|other| !other.is_null() && *other != this) {
        // SAFETY: the interface's first field is a vtable pointer; a buffer interface (IDirectSoundBuffer8) shares
        // the IDirectSoundBuffer layout. Wrapped only when it is not this pointer, so it gets its own id.
        let other_id = wrap(other, false);
        trace::event(&format!(
            "\"ev\":\"ds_query\",{},\"id\":{id},\"other\":{other_id}",
            stamp()
        ));
    }
    result
}

extern "system" fn set_position_hook(this: *mut *const usize, position: u32) -> i32 {
    // SAFETY: slot 13 is SetCurrentPosition.
    let (original, id) = unsafe { buffer_method::<SetPosition>(this, SET_POSITION_SLOT) };
    let result = original(this, position);
    trace::event(&format!(
        "\"ev\":\"ds_position\",{},\"id\":{id},\"position\":{position}",
        stamp()
    ));
    result
}

extern "system" fn play_hook(
    this: *mut *const usize,
    reserved: u32,
    priority: u32,
    flags: u32,
) -> i32 {
    // SAFETY: slot 12 is Play.
    let (original, id) = unsafe { buffer_method::<Play>(this, PLAY_SLOT) };
    let result = original(this, reserved, priority, flags);
    trace::event(&format!(
        "\"ev\":\"ds_play\",{},\"id\":{id},\"flags\":{flags}",
        stamp()
    ));
    result
}

extern "system" fn set_volume_hook(this: *mut *const usize, volume: i32) -> i32 {
    // SAFETY: slot 15 is SetVolume.
    let (original, id) = unsafe { buffer_method::<SetVolume>(this, SET_VOLUME_SLOT) };
    let result = original(this, volume);
    trace::event(&format!(
        "\"ev\":\"ds_volume\",{},\"id\":{id},\"volume\":{volume}",
        stamp()
    ));
    result
}

extern "system" fn stop_hook(this: *mut *const usize) -> i32 {
    // SAFETY: slot 18 is Stop.
    let (original, id) = unsafe { buffer_method::<Stop>(this, STOP_SLOT) };
    let result = original(this);
    trace::event(&format!("\"ev\":\"ds_stop\",{},\"id\":{id}", stamp()));
    result
}

/// Peak and sum of squares of little-endian 16-bit samples.
fn level(bytes: &[u8]) -> (i32, f64) {
    bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| i32::from(i16::from_le_bytes(*pair)))
        .fold((0, 0.0), |(peak, squares), sample| {
            (peak.max(sample.abs()), squares + f64::from(sample * sample))
        })
}

fn dump(this: usize, id: u32, parts: [&[u8]; 2]) {
    let Some(folder) = FOLDER.get() else { return };
    with_buffers(|buffers| {
        let (file, written) = match buffers.dumps.entry(this) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let Ok(file) = File::create(folder.join(format!("{id}.raw"))) else {
                    return;
                };
                entry.insert((file, 0))
            }
        };
        for part in parts {
            let room = usize::try_from(dump_cap().saturating_sub(*written)).unwrap_or(usize::MAX);
            let take = &part[..part.len().min(room)];
            if file.write_all(take).is_ok() {
                *written += take.len() as u64;
            }
        }
    });
}

extern "system" fn unlock_hook(
    this: *mut *const usize,
    first: *const u8,
    first_bytes: u32,
    second: *const u8,
    second_bytes: u32,
) -> i32 {
    // SAFETY: slot 19 is Unlock.
    let (original, id) = unsafe { buffer_method::<Unlock>(this, UNLOCK_SLOT) };
    let part = |pointer: *const u8, bytes: u32| -> &[u8] {
        if pointer.is_null() {
            return &[];
        }
        // SAFETY: the locked region the exe just wrote, still mapped until the original Unlock below.
        unsafe { core::slice::from_raw_parts(pointer, bytes as usize) }
    };
    if !writes_logged() {
        return original(this, first, first_bytes, second, second_bytes);
    }
    let parts = [part(first, first_bytes), part(second, second_bytes)];
    let (peak_a, squares_a) = level(parts[0]);
    let (peak_b, squares_b) = level(parts[1]);
    dump(this.addr(), id, parts);
    trace::event(&format!(
        "\"ev\":\"ds_unlock\",{},\"id\":{id},\"bytes\":{},\"peak\":{},\"squares\":{:.0}",
        stamp(),
        first_bytes + second_bytes,
        peak_a.max(peak_b),
        squares_a + squares_b
    ));
    original(this, first, first_bytes, second, second_bytes)
}
