//! The PC's draw list (research/drawlist.md): with `MARIE_RECORDER_DRAWLIST=1`, every `IDirect3DDevice9` draw call
//! (`DrawPrimitive`, `DrawIndexedPrimitive`, their `UP` forms, plus `Clear` and `StretchRect`) is one `dl_draw` event,
//! every call to the sprite draw `0x515720` one `dl_quad` event, and each `Present` one `dl_frame` event with the
//! frame's counts. Draws and quads share one per-frame `order`, so a quad's draws follow it.
//!
//! A draw is attributed to the quad path when it runs inside `0x515720`; otherwise its call site names the path. The
//! device methods are reached through naked entries that save the return address and the caller's `ebp` before
//! jumping to the hook, since a Rust hook cannot read its own return address. `stack` walks the caller's `ebp` chain:
//! every engine function seen so far starts `push ebp; mov ebp,esp`; a frame without one ends the walk early.
#![allow(unsafe_code)]

use core::ffi::c_void;
use std::cell::Cell;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

use detour::TypedDetour;

use crate::{clock, mask, reveal, trace};

mod page;
mod texture;
mod window;

pub use page::call as page_call;
pub use page::log_line as page_log_line;
pub use page::message as page_message;

pub use texture::enable as enable_texture_names;

const CREATE_TEXTURE_SLOT: usize = 23;
const CLEAR_SLOT: usize = 43;
const STRETCH_RECT_SLOT: usize = 34;
const GET_RENDER_TARGET_SLOT: usize = 38;
const GET_TRANSFORM_SLOT: usize = 45;
/// `IDirect3DSurface9` vtable slots: `GetContainer`, `GetDesc`.
const SURFACE_GET_CONTAINER_SLOT: usize = 11;
const SURFACE_GET_DESC_SLOT: usize = 12;
/// `IID_IDirect3DTexture9`, {85C31227-3DE5-4f00-9B3A-F11AC38C18B5}, as its sixteen bytes.
static IID_TEXTURE: [u8; 16] = [
    0x27, 0x12, 0xc3, 0x85, 0xe5, 0x3d, 0x00, 0x4f, 0x9b, 0x3a, 0xf1, 0x1a, 0xc3, 0x8c, 0x18, 0xb5,
];
const GET_RENDER_STATE_SLOT: usize = 58;
const GET_TEXTURE_SLOT: usize = 64;
const GET_TEXTURE_STAGE_STATE_SLOT: usize = 66;
const GET_SAMPLER_STATE_SLOT: usize = 68;
const RESOURCE_GET_TYPE_SLOT: usize = 10;
const D3DRTYPE_TEXTURE: u32 = 3;
/// `IDirect3DTexture9::GetLevelDesc`.
const TEXTURE_GET_LEVEL_DESC_SLOT: usize = 17;
/// `D3DRS_ALPHATESTENABLE`, `D3DRS_COLORWRITEENABLE`, `D3DRS_ALPHAREF`, `D3DRS_ALPHAFUNC`.
const ALPHA_TEST_ENABLE: u32 = 15;
const COLOR_WRITE_ENABLE: u32 = 168;
const ALPHA_REF: u32 = 24;
const ALPHA_FUNC: u32 = 25;
const DRAW_PRIMITIVE_SLOT: usize = 81;
const DRAW_INDEXED_PRIMITIVE_SLOT: usize = 82;
const DRAW_PRIMITIVE_UP_SLOT: usize = 83;
const DRAW_INDEXED_PRIMITIVE_UP_SLOT: usize = 84;
const GET_FVF_SLOT: usize = 90;
const GET_PIXEL_SHADER_SLOT: usize = 108;
const RELEASE_SLOT: usize = 2;
/// `D3DRS_ALPHABLENDENABLE`, `D3DRS_SRCBLEND`, `D3DRS_DESTBLEND`, `D3DRS_BLENDOP`.
const BLEND_STATES: [u32; 4] = [27, 19, 20, 171];
/// `D3DTSS_COLOROP`, `COLORARG1`, `COLORARG2`, `ALPHAOP`, `ALPHAARG1`, `ALPHAARG2`, `TEXCOORDINDEX`, `COLORARG0`,
/// `ALPHAARG0`, `RESULTARG`.
const STAGE_STATES: [u32; 10] = [1, 2, 3, 4, 5, 6, 11, 26, 27, 28];
const D3DTOP_DISABLE: u32 = 1;
/// Fixed-function texture stages in D3D9.
const MAX_STAGES: u32 = 8;
/// `D3DSAMP_MAGFILTER`, `D3DSAMP_MINFILTER`, `D3DSAMP_MIPFILTER`.
const SAMPLER_STATES: [u32; 3] = [5, 6, 7];
/// The samplers a pixel-shader draw's samplers are read from.
const PS_SAMPLERS: u32 = 3;
const D3DRS_TEXTUREFACTOR: u32 = 60;
/// `D3DTS_WORLD`, `D3DTS_VIEW`, `D3DTS_PROJECTION`.
const TRANSFORMS: [(&str, u32); 3] = [("world", 256), ("view", 2), ("proj", 3)];
const D3DPT_TRIANGLELIST: u32 = 4;
const D3DPT_TRIANGLESTRIP: u32 = 5;
const D3DPT_TRIANGLEFAN: u32 = 6;
const FVF_POSITION_MASK: u32 = 0xe;
const FVF_XYZRHW: u32 = 0x4;
const FVF_NORMAL: u32 = 0x10;
const FVF_PSIZE: u32 = 0x20;
const FVF_DIFFUSE: u32 = 0x40;
const FVF_SPECULAR: u32 = 0x80;
const FVF_TEXCOUNT_MASK: u32 = 0xf00;
/// Vertices logged per `UP` draw: a quad is four (strip) or six (list).
const MAX_VERTICES: usize = 6;
const STACK_DEPTH: usize = 6;
/// Texture creation sits deeper below the loaders that name it than a draw sits below its window callback.
const CREATE_STACK_DEPTH: usize = 14;
/// The walk stops at a frame pointer further than this above the entry's.
const STACK_SPAN: usize = 0x10_0000;
const EXE_START: usize = 0x0040_0000;
const EXE_END: usize = 0x0100_0000;

type DrawPrimitive = extern "system" fn(*mut c_void, u32, u32, u32) -> i32;
type DrawIndexedPrimitive = extern "system" fn(*mut c_void, u32, i32, u32, u32, u32, u32) -> i32;
type DrawPrimitiveUp = extern "system" fn(*mut c_void, u32, u32, *const u8, u32) -> i32;
type DrawIndexedPrimitiveUp =
    extern "system" fn(*mut c_void, u32, u32, u32, u32, *const c_void, u32, *const u8, u32) -> i32;
type CreateTexture = extern "system" fn(
    *mut c_void,
    u32,
    u32,
    u32,
    u32,
    u32,
    u32,
    *mut *mut c_void,
    *mut c_void,
) -> i32;
type Clear = extern "system" fn(*mut c_void, u32, *const c_void, u32, u32, f32, u32) -> i32;
type StretchRect = extern "system" fn(
    *mut c_void,
    *mut c_void,
    *const c_void,
    *mut c_void,
    *const c_void,
    u32,
) -> i32;
type GetRenderTarget = extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32;
type GetContainer = extern "system" fn(*mut c_void, *const [u8; 16], *mut *mut c_void) -> i32;
/// `D3DSURFACE_DESC`: format, type, usage, pool, multisample type and quality, width, height.
type GetDesc = extern "system" fn(*mut c_void, *mut [u32; 8]) -> i32;
type GetType = extern "system" fn(*mut c_void) -> u32;
type GetLevelDesc = extern "system" fn(*mut c_void, u32, *mut [u32; 8]) -> i32;
type GetRenderState = extern "system" fn(*mut c_void, u32, *mut u32) -> i32;
type GetTransform = extern "system" fn(*mut c_void, u32, *mut [f32; 16]) -> i32;
type GetTextureStageState = extern "system" fn(*mut c_void, u32, u32, *mut u32) -> i32;
type GetSamplerState = extern "system" fn(*mut c_void, u32, u32, *mut u32) -> i32;
type GetTexture = extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32;
type GetFvf = extern "system" fn(*mut c_void, *mut u32) -> i32;
type GetPixelShader = extern "system" fn(*mut c_void, *mut *mut c_void) -> i32;
type Release = extern "system" fn(*mut c_void) -> u32;

static DRAW_PRIMITIVE: OnceLock<TypedDetour<DrawPrimitive>> = OnceLock::new();
static DRAW_INDEXED_PRIMITIVE: OnceLock<TypedDetour<DrawIndexedPrimitive>> = OnceLock::new();
static DRAW_PRIMITIVE_UP: OnceLock<TypedDetour<DrawPrimitiveUp>> = OnceLock::new();
static DRAW_INDEXED_PRIMITIVE_UP: OnceLock<TypedDetour<DrawIndexedPrimitiveUp>> = OnceLock::new();
static CREATE_TEXTURE: OnceLock<TypedDetour<CreateTexture>> = OnceLock::new();
static CLEAR: OnceLock<TypedDetour<Clear>> = OnceLock::new();
static STRETCH_RECT: OnceLock<TypedDetour<StretchRect>> = OnceLock::new();
static ENABLED: OnceLock<bool> = OnceLock::new();
/// The return address of the PC's frame clear, the back buffer's (`tools drawlist-diff`'s `FRAME_CLEAR`).
const FRAME_CLEAR_RETURN: usize = 0x0051_7106;

/// The return address and caller `ebp` the naked entry saw last. Drawing runs on one thread: a draw from a second
/// thread between an entry and its hook would mix two calls' sites.
static RETURN: AtomicUsize = AtomicUsize::new(0);
static CALLER_EBP: AtomicUsize = AtomicUsize::new(0);
static ENTRY_ESP: AtomicUsize = AtomicUsize::new(0);

#[derive(Default)]
struct Frame {
    order: u32,
    quads: u32,
    draws: BTreeMap<&'static str, u32>,
    in_quad: u32,
    /// Draws outside a quad, per call site.
    sites: BTreeMap<usize, u32>,
}

static FRAME: Mutex<Option<Frame>> = Mutex::new(None);

/// The transforms the last `dl_transform` logged, and its id: draws carry the id, a change logs a new record.
static TRANSFORM: Mutex<Option<(u32, [[f32; 16]; 3])>> = Mutex::new(None);

thread_local! {
    /// Inside a `0x515720` call: its order in the frame.
    static QUAD: Cell<Option<u32>> = const { Cell::new(None) };
}

fn with_frame<R>(f: impl FnOnce(&mut Frame) -> R) -> R {
    let mut guard = FRAME.lock().unwrap_or_else(PoisonError::into_inner);
    f(guard.get_or_insert_with(Frame::default))
}

/// `MARIE_RECORDER_PAGES=1` with the draw list: only the `page` records, no `dl_draw`, `dl_quad` or `dl_frame`.
pub fn pages_only() -> bool {
    static PAGES_ONLY: OnceLock<bool> = OnceLock::new();
    *PAGES_ONLY
        .get_or_init(|| std::env::var("MARIE_RECORDER_PAGES").is_ok_and(|value| value == "1"))
}

pub fn enabled() -> bool {
    *ENABLED
        .get_or_init(|| std::env::var("MARIE_RECORDER_DRAWLIST").is_ok_and(|value| value == "1"))
}

/// The device's method at `slot`, typed as `F`.
///
/// # Safety
/// `device` must be a live `IDirect3DDevice9` and `F` the signature of its method `slot`.
const unsafe fn method<F: Copy>(device: *mut c_void, slot: usize) -> F {
    // SAFETY: the caller's contract; a COM object starts with its vtable pointer.
    unsafe {
        let table = device.cast::<*const usize>().read();
        core::mem::transmute_copy::<usize, F>(&table.add(slot).read())
    }
}

/// Detours d3d9.dll's code for the six draw methods of `device`, as `direct3d` does for `Present`.
///
/// # Safety
/// `device` must be a live `IDirect3DDevice9`, created on this thread, that has not drawn yet.
pub unsafe fn hook(device: *mut c_void) -> Result<(), String> {
    fn enable<F: detour::Function>(
        lock: &'static OnceLock<TypedDetour<F>>,
        target: F,
        entry: F,
    ) -> Result<(), String> {
        // SAFETY: target and entry share the signature; the entry jumps to a hook of that signature.
        let detour =
            unsafe { TypedDetour::new(target, entry) }.map_err(|error| error.to_string())?;
        let detour = lock.get_or_init(|| detour);
        // SAFETY: the device has not drawn, so no thread runs these prologues.
        unsafe { detour.enable() }.map_err(|error| error.to_string())
    }
    // SAFETY: the caller's contract; each slot has the signature named.
    unsafe {
        enable(
            &DRAW_PRIMITIVE,
            method(device, DRAW_PRIMITIVE_SLOT),
            draw_primitive_entry as DrawPrimitive,
        )?;
        enable(
            &DRAW_INDEXED_PRIMITIVE,
            method(device, DRAW_INDEXED_PRIMITIVE_SLOT),
            draw_indexed_primitive_entry as DrawIndexedPrimitive,
        )?;
        enable(
            &DRAW_PRIMITIVE_UP,
            method(device, DRAW_PRIMITIVE_UP_SLOT),
            draw_primitive_up_entry as DrawPrimitiveUp,
        )?;
        enable(
            &DRAW_INDEXED_PRIMITIVE_UP,
            method(device, DRAW_INDEXED_PRIMITIVE_UP_SLOT),
            draw_indexed_primitive_up_entry as DrawIndexedPrimitiveUp,
        )?;
        enable(&CLEAR, method(device, CLEAR_SLOT), clear_entry as Clear)?;
        enable(
            &CREATE_TEXTURE,
            method(device, CREATE_TEXTURE_SLOT),
            create_texture_entry as CreateTexture,
        )?;
        enable(
            &STRETCH_RECT,
            method(device, STRETCH_RECT_SLOT),
            stretch_rect_entry as StretchRect,
        )?;
        window::hook()?;
    }
    Ok(())
}

macro_rules! entry {
    ($entry:ident, $hook:ident, ($($arg:ident: $arg_type:ty),*)) => {
        #[unsafe(naked)]
        extern "system" fn $entry($($arg: $arg_type),*) -> i32 {
            core::arch::naked_asm!(
                "mov eax, [esp]",
                "mov [{ret}], eax",
                "mov [{ebp}], ebp",
                "mov [{esp}], esp",
                "jmp {hook}",
                ret = sym RETURN,
                ebp = sym CALLER_EBP,
                esp = sym ENTRY_ESP,
                hook = sym $hook,
            )
        }
    };
}

entry!(draw_primitive_entry, draw_primitive_hook, (a: *mut c_void, b: u32, c: u32, d: u32));
entry!(
    draw_indexed_primitive_entry,
    draw_indexed_primitive_hook,
    (a: *mut c_void, b: u32, c: i32, d: u32, e: u32, f: u32, g: u32)
);
entry!(
    draw_primitive_up_entry,
    draw_primitive_up_hook,
    (a: *mut c_void, b: u32, c: u32, d: *const u8, e: u32)
);
entry!(
    draw_indexed_primitive_up_entry,
    draw_indexed_primitive_up_hook,
    (a: *mut c_void, b: u32, c: u32, d: u32, e: u32, f: *const c_void, g: u32, h: *const u8, i: u32)
);
entry!(
    create_texture_entry,
    create_texture_hook,
    (a: *mut c_void, b: u32, c: u32, d: u32, e: u32, f: u32, g: u32, h: *mut *mut c_void, i: *mut c_void)
);
entry!(clear_entry, clear_hook, (a: *mut c_void, b: u32, c: *const c_void, d: u32, e: u32, f: f32, g: u32));
entry!(
    stretch_rect_entry,
    stretch_rect_hook,
    (a: *mut c_void, b: *mut c_void, c: *const c_void, d: *mut c_void, e: *const c_void, f: u32)
);

/// The return addresses above the entry's caller, read along its `ebp` chain.
fn stack(depth: usize) -> Vec<usize> {
    let esp = ENTRY_ESP.load(Ordering::Relaxed);
    let mut ebp = CALLER_EBP.load(Ordering::Relaxed);
    let mut addresses = Vec::new();
    while addresses.len() < depth && ebp > esp && ebp < esp + STACK_SPAN && ebp % 4 == 0 {
        // SAFETY: `ebp` lies on this thread's stack above the entry's `esp`, within the span the walk allows.
        let (next, ret) = unsafe {
            (
                core::ptr::with_exposed_provenance::<usize>(ebp).read(),
                core::ptr::with_exposed_provenance::<usize>(ebp + 4).read(),
            )
        };
        addresses.push(ret);
        if next <= ebp {
            break;
        }
        ebp = next;
    }
    addresses
}

fn in_exe(address: usize) -> bool {
    (EXE_START..EXE_END).contains(&address)
}

/// The device's render state `state`, or `u32::MAX` on failure.
fn render_state(device: *mut c_void, state: u32) -> u32 {
    let mut value = u32::MAX;
    // SAFETY: slot 58 is `GetRenderState(this, state, DWORD*)`.
    let get = unsafe { method::<GetRenderState>(device, GET_RENDER_STATE_SLOT) };
    get(device, state, &raw mut value);
    value
}

/// Calls a getter that hands back an `AddRef`ed interface and releases it at once: only its address is kept.
fn interface_address(get: impl FnOnce(*mut *mut c_void) -> i32) -> usize {
    let mut object = core::ptr::null_mut();
    if get(&raw mut object) < 0 || object.is_null() {
        return 0;
    }
    // SAFETY: the getter's own reference; every COM vtable has Release at slot 2.
    let release = unsafe { method::<Release>(object, RELEASE_SLOT) };
    release(object);
    object.expose_provenance()
}

/// A surface as a JSON object: its address, the texture it is a level of (0 for none) and its size.
fn surface(surface: *mut c_void) -> String {
    let address = surface.expose_provenance();
    if surface.is_null() {
        return "null".to_owned();
    }
    // SAFETY: a live `IDirect3DSurface9`; slot 11 is `GetContainer(this, REFIID, void**)`.
    let get_container = unsafe { method::<GetContainer>(surface, SURFACE_GET_CONTAINER_SLOT) };
    let texture = interface_address(|out| get_container(surface, &raw const IID_TEXTURE, out));
    let mut desc = [0; 8];
    // SAFETY: slot 12 is `GetDesc(this, D3DSURFACE_DESC*)`, eight DWORDs.
    let get_desc = unsafe { method::<GetDesc>(surface, SURFACE_GET_DESC_SLOT) };
    get_desc(surface, &raw mut desc);
    let [format, .., width, height] = desc;
    format!(
        "{{\"surf\":\"{address:#x}\",\"tex\":\"{texture:#x}\",\"w\":{width},\"h\":{height},\"format\":{format}}}"
    )
}

/// The device's render target 0 as a `surface` object.
fn render_target(device: *mut c_void) -> String {
    // SAFETY: slot 38 is `GetRenderTarget(this, index, IDirect3DSurface9**)`.
    let get = unsafe { method::<GetRenderTarget>(device, GET_RENDER_TARGET_SLOT) };
    let mut target = core::ptr::null_mut();
    if get(device, 0, &raw mut target) < 0 || target.is_null() {
        return "null".to_owned();
    }
    let fields = surface(target);
    // SAFETY: GetRenderTarget's own reference; Release is slot 2.
    let release = unsafe { method::<Release>(target, RELEASE_SLOT) };
    release(target);
    fields
}

/// Stage-0 texture, pixel shader, FVF, blend states and every active texture stage (up to the first `DISABLE`), as JSON members.
fn state_fields(device: *mut c_void) -> String {
    // SAFETY: slot 64 is `GetTexture(this, stage, IDirect3DBaseTexture9**)`.
    let get_texture = unsafe { method::<GetTexture>(device, GET_TEXTURE_SLOT) };
    let texture = interface_address(|out| get_texture(device, 0, out));
    // SAFETY: slot 108 is `GetPixelShader(this, IDirect3DPixelShader9**)`.
    let get_shader = unsafe { method::<GetPixelShader>(device, GET_PIXEL_SHADER_SLOT) };
    let shader = interface_address(|out| get_shader(device, out));
    let mut fvf = 0;
    // SAFETY: slot 90 is `GetFVF(this, DWORD*)`.
    let get_fvf = unsafe { method::<GetFvf>(device, GET_FVF_SLOT) };
    get_fvf(device, &raw mut fvf);
    let blend = BLEND_STATES.map(|state| render_state(device, state).to_string());
    // SAFETY: slot 66 is `GetTextureStageState(this, stage, type, DWORD*)`.
    let get_stage = unsafe { method::<GetTextureStageState>(device, GET_TEXTURE_STAGE_STATE_SLOT) };
    let stage_state = |stage, state| {
        let mut value = u32::MAX;
        get_stage(device, stage, state, &raw mut value);
        value
    };
    // SAFETY: slot 68 is `GetSamplerState(this, sampler, type, DWORD*)`.
    let get_sampler = unsafe { method::<GetSamplerState>(device, GET_SAMPLER_STATE_SLOT) };
    let sampler_state = |sampler, state| {
        let mut value = u32::MAX;
        get_sampler(device, sampler, state, &raw mut value);
        value
    };
    let stages: Vec<String> = (0..MAX_STAGES)
        .map_while(|stage| {
            let ops = STAGE_STATES.map(|state| stage_state(stage, state));
            if ops[0] == D3DTOP_DISABLE {
                return None;
            }
            let stage_texture = interface_address(|out| get_texture(device, stage, out));
            let ops = ops.map(|value| value.to_string()).join(",");
            let filter = SAMPLER_STATES
                .map(|state| sampler_state(stage, state).to_string())
                .join(",");
            Some(format!(
                "{{\"ops\":[{ops}],\"tex\":\"{stage_texture:#x}\",\"filter\":[{filter}]}}"
            ))
        })
        .collect();
    // A pixel shader reads samplers the fixed-function stages above do not name: the movie's `yuv.fx` reads Y, U and V.
    let samplers: Vec<String> = if shader == 0 {
        Vec::new()
    } else {
        (0..PS_SAMPLERS)
            .map(|sampler| {
                let sampler_texture = interface_address(|out| get_texture(device, sampler, out));
                let filter = SAMPLER_STATES
                    .map(|state| sampler_state(sampler, state).to_string())
                    .join(",");
                format!("{{\"tex\":\"{sampler_texture:#x}\",\"filter\":[{filter}]}}")
            })
            .collect()
    };
    let factor = render_state(device, D3DRS_TEXTUREFACTOR);
    format!(
        "\"tex\":\"{texture:#x}\",\"ps\":\"{shader:#x}\",\"fvf\":\"{fvf:#x}\",\"blend\":[{}],\"stages\":[{}],\"ps_samplers\":[{}],\"tfactor\":\"{factor:#010x}\",\"xform\":{},\"rt\":{}",
        blend.join(","),
        stages.join(","),
        samplers.join(","),
        transform_id(device),
        render_target(device)
    )
}

/// The id of the device's world, view and projection transforms; logs a `dl_transform` when they changed.
fn transform_id(device: *mut c_void) -> u32 {
    // SAFETY: slot 45 is `GetTransform(this, D3DTRANSFORMSTATETYPE, D3DMATRIX*)`.
    let get = unsafe { method::<GetTransform>(device, GET_TRANSFORM_SLOT) };
    let matrices = TRANSFORMS.map(|(_, state)| {
        let mut matrix = [f32::NAN; 16];
        get(device, state, &raw mut matrix);
        matrix
    });
    let mut last = TRANSFORM.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((id, logged)) = *last
        && logged
            .iter()
            .flatten()
            .map(|value| value.to_bits())
            .eq(matrices.iter().flatten().map(|value| value.to_bits()))
    {
        return id;
    }
    let id = last.map_or(1, |(id, _)| id + 1);
    *last = Some((id, matrices));
    drop(last);
    let members: Vec<String> = TRANSFORMS
        .iter()
        .zip(&matrices)
        .map(|((name, _), matrix)| {
            let values: Vec<String> = matrix.iter().map(ToString::to_string).collect();
            format!("\"{name}\":[{}]", values.join(","))
        })
        .collect();
    trace::event(&format!(
        "\"ev\":\"dl_transform\",\"frame\":{},\"xform\":{id},{}",
        reveal::frames(),
        members.join(",")
    ));
    id
}

const fn vertex_count(primitive: u32, count: u32) -> u32 {
    match primitive {
        D3DPT_TRIANGLELIST => count * 3,
        D3DPT_TRIANGLESTRIP | D3DPT_TRIANGLEFAN => count + 2,
        _ => 0,
    }
}

/// Position, diffuse colour and first texture coordinate of the first vertices, decoded by `fvf`; `null` when the
/// FVF has no position this decodes.
fn vertices(device: *mut c_void, data: *const u8, stride: u32, count: u32) -> String {
    let mut fvf = 0;
    // SAFETY: slot 90 is `GetFVF(this, DWORD*)`.
    let get_fvf = unsafe { method::<GetFvf>(device, GET_FVF_SLOT) };
    get_fvf(device, &raw mut fvf);
    let position = match fvf & FVF_POSITION_MASK {
        0x2 => 3,
        FVF_XYZRHW => 4,
        _ => return "null".to_owned(),
    };
    let mut offset = position * 4;
    offset += if fvf & FVF_NORMAL == 0 { 0 } else { 12 };
    offset += if fvf & FVF_PSIZE == 0 { 0 } else { 4 };
    let diffuse = (fvf & FVF_DIFFUSE != 0).then_some(offset);
    offset += if fvf & FVF_DIFFUSE == 0 { 0 } else { 4 };
    offset += if fvf & FVF_SPECULAR == 0 { 0 } else { 4 };
    let uv = (fvf & FVF_TEXCOUNT_MASK != 0).then_some(offset);
    let stride = stride as usize;
    let shown = usize::try_from(count).unwrap_or(0).min(MAX_VERTICES);
    let mut list = String::new();
    for index in 0..shown {
        let vertex = data.wrapping_add(index * stride);
        // SAFETY: the caller's vertex data holds `count` vertices of `stride` bytes laid out by its FVF.
        let float_at = |at: usize| unsafe { vertex.add(at).cast::<f32>().read_unaligned() };
        // SAFETY: as above.
        let word_at = |at: usize| unsafe { vertex.add(at).cast::<u32>().read_unaligned() };
        let coords: Vec<String> = (0..position)
            .map(|axis| float_at(axis * 4).to_string())
            .collect();
        if !list.is_empty() {
            list.push(',');
        }
        let _ = write!(list, "[{}", coords.join(","));
        if let Some(at) = diffuse {
            let _ = write!(list, ",\"{:#010x}\"", word_at(at));
        }
        if let Some(at) = uv {
            let _ = write!(list, ",{},{}", float_at(at), float_at(at + 4));
        }
        list.push(']');
    }
    format!("[{list}]")
}

/// Folds a picture or fill draw outside the glyph path into the page record: its `XYZ` corners through the
/// device's transforms, its first vertex's alpha, the texture factor's alpha and its blend.
fn page_picture(device: *mut c_void, data: *const u8, stride: u32, count: u32) {
    let mut fvf = 0;
    // SAFETY: slot 90 is `GetFVF(this, DWORD*)`.
    let get_fvf = unsafe { method::<GetFvf>(device, GET_FVF_SLOT) };
    get_fvf(device, &raw mut fvf);
    if fvf & FVF_POSITION_MASK != 0x2 || data.is_null() {
        return;
    }
    // SAFETY: slot 45 is `GetTransform(this, D3DTRANSFORMSTATETYPE, D3DMATRIX*)`.
    let get = unsafe { method::<GetTransform>(device, GET_TRANSFORM_SLOT) };
    let matrices = TRANSFORMS.map(|(_, state)| {
        let mut matrix = [f32::NAN; 16];
        get(device, state, &raw mut matrix);
        matrix
    });
    let diffuse =
        12 + if fvf & FVF_NORMAL == 0 { 0 } else { 12 } + if fvf & FVF_PSIZE == 0 { 0 } else { 4 };
    let shown = usize::try_from(count).unwrap_or(0).min(MAX_VERTICES);
    let stride = stride as usize;
    let corners: Vec<[f32; 3]> = (0..shown)
        .map(|index| {
            let vertex = data.wrapping_add(index * stride);
            // SAFETY: the caller's vertex data holds `count` vertices of `stride` bytes, each starting with an XYZ position.
            core::array::from_fn(|axis| unsafe {
                vertex.add(axis * 4).cast::<f32>().read_unaligned()
            })
        })
        .collect();
    let colour = if fvf & FVF_DIFFUSE == 0 {
        u32::MAX
    } else {
        // SAFETY: as above; the diffuse colour follows the position, normal and point size.
        unsafe { data.add(diffuse).cast::<u32>().read_unaligned() }
    };
    let factor = render_state(device, D3DRS_TEXTUREFACTOR).to_be_bytes()[0];
    // SAFETY: slot 64 is `GetTexture(this, stage, IDirect3DBaseTexture9**)`.
    let get_texture = unsafe { method::<GetTexture>(device, GET_TEXTURE_SLOT) };
    let texture = interface_address(|out| get_texture(device, 0, out));
    let blend = [
        render_state(device, BLEND_STATES[1]),
        render_state(device, BLEND_STATES[2]),
    ];
    let mut uv = diffuse + if fvf & FVF_DIFFUSE == 0 { 0 } else { 4 };
    uv += if fvf & FVF_SPECULAR == 0 { 0 } else { 4 };
    let uvs = if fvf & FVF_TEXCOUNT_MASK == 0 {
        Vec::new()
    } else {
        (0..shown)
            .map(|index| {
                let vertex = data.wrapping_add(index * stride + uv);
                // SAFETY: as above; texture set 0's two floats follow the colours.
                core::array::from_fn(|axis| unsafe {
                    vertex.add(axis * 4).cast::<f32>().read_unaligned()
                })
            })
            .collect()
    };
    let size = (texture != 0).then(|| texture_size(device)).flatten();
    // SAFETY: slot 68 is `GetSamplerState(this, sampler, type, DWORD*)`.
    let get_sampler = unsafe { method::<GetSamplerState>(device, GET_SAMPLER_STATE_SLOT) };
    let sampling = SAMPLER_STATES.map(|state| {
        let mut value = u32::MAX;
        get_sampler(device, 0, state, &raw mut value);
        value
    });
    let states = [
        BLEND_STATES[3],
        ALPHA_TEST_ENABLE,
        COLOR_WRITE_ENABLE,
        ALPHA_REF,
        ALPHA_FUNC,
    ]
    .map(|state| render_state(device, state));
    let look = page::Look {
        target: target_texture(device),
        uvs,
        size,
        sampling,
        states,
    };
    page::picture(texture, &corners, &matrices, colour, factor, blend, &look);
}

/// The texture render target 0 is a level of, 0 for the back buffer.
fn target_texture(device: *mut c_void) -> usize {
    // SAFETY: slot 38 is `GetRenderTarget(this, index, IDirect3DSurface9**)`.
    let get = unsafe { method::<GetRenderTarget>(device, GET_RENDER_TARGET_SLOT) };
    let mut target = core::ptr::null_mut();
    if get(device, 0, &raw mut target) < 0 || target.is_null() {
        return 0;
    }
    // SAFETY: a live `IDirect3DSurface9`; slot 11 is `GetContainer(this, REFIID, void**)`.
    let get_container = unsafe { method::<GetContainer>(target, SURFACE_GET_CONTAINER_SLOT) };
    let texture = interface_address(|out| get_container(target, &raw const IID_TEXTURE, out));
    // SAFETY: GetRenderTarget's own reference; Release is slot 2.
    let release = unsafe { method::<Release>(target, RELEASE_SLOT) };
    release(target);
    texture
}

/// Stage 0's texture's level 0 width and height.
fn texture_size(device: *mut c_void) -> Option<[u32; 2]> {
    // SAFETY: slot 64 is `GetTexture(this, stage, IDirect3DBaseTexture9**)`.
    let get_texture = unsafe { method::<GetTexture>(device, GET_TEXTURE_SLOT) };
    let mut texture = core::ptr::null_mut();
    if get_texture(device, 0, &raw mut texture) < 0 || texture.is_null() {
        return None;
    }
    let mut desc = [0; 8];
    // SAFETY: slot 10 of every `IDirect3DResource9` is `GetType(this)`.
    let get_type = unsafe { method::<GetType>(texture, RESOURCE_GET_TYPE_SLOT) };
    let described = get_type(texture) == D3DRTYPE_TEXTURE && {
        // SAFETY: an `IDirect3DTexture9`; slot 17 is `GetLevelDesc(this, level, D3DSURFACE_DESC*)`.
        let get_level_desc =
            unsafe { method::<GetLevelDesc>(texture, TEXTURE_GET_LEVEL_DESC_SLOT) };
        get_level_desc(texture, 0, &raw mut desc) >= 0
    };
    // SAFETY: `GetTexture`'s own reference; every COM vtable has Release at slot 2.
    let release = unsafe { method::<Release>(texture, RELEASE_SLOT) };
    release(texture);
    let [.., width, height] = desc;
    described.then_some([width, height])
}

/// Logs one draw call `kind` with its call site and the device state it draws with.
fn record(kind: &'static str, device: *mut c_void, fields: &str) {
    if pages_only() {
        return;
    }
    let ret = RETURN.load(Ordering::Relaxed);
    let stack = stack(STACK_DEPTH);
    let window = window::owner();
    let quad = QUAD.with(Cell::get);
    let order = with_frame(|frame| {
        frame.order += 1;
        *frame.draws.entry(kind).or_default() += 1;
        if quad.is_some() {
            frame.in_quad += 1;
        } else {
            *frame.sites.entry(ret).or_default() += 1;
        }
        frame.order
    });
    let site = core::iter::once(ret)
        .chain(stack.iter().copied())
        .find(|&address| in_exe(address))
        .unwrap_or(ret);
    let stack: Vec<String> = stack
        .iter()
        .map(|address| format!("\"{address:#x}\""))
        .collect();
    let quad = quad.map_or_else(|| "null".to_owned(), |order| order.to_string());
    trace::event(&format!(
        "\"ev\":\"dl_draw\",\"frame\":{},\"order\":{order},\"call\":\"{kind}\",\"ret\":\"{ret:#x}\",\"site\":\"{site:#x}\",\"stack\":[{}],\"quad\":{quad},{window},{},{fields}",
        reveal::frames(),
        stack.join(","),
        state_fields(device)
    ));
}

extern "system" fn draw_primitive_hook(
    device: *mut c_void,
    primitive: u32,
    start: u32,
    count: u32,
) -> i32 {
    record(
        "dp",
        device,
        &format!("\"prim\":{primitive},\"count\":{count},\"start\":{start}"),
    );
    let detour = DRAW_PRIMITIVE
        .get()
        .expect("the detour is stored before it is enabled");
    detour.original().call(device, primitive, start, count)
}

extern "system" fn draw_indexed_primitive_hook(
    device: *mut c_void,
    primitive: u32,
    base: i32,
    min: u32,
    vertices: u32,
    start: u32,
    count: u32,
) -> i32 {
    record(
        "dip",
        device,
        &format!("\"prim\":{primitive},\"count\":{count},\"vertices\":{vertices}"),
    );
    let detour = DRAW_INDEXED_PRIMITIVE
        .get()
        .expect("the detour is stored before it is enabled");
    detour
        .original()
        .call(device, primitive, base, min, vertices, start, count)
}

extern "system" fn draw_primitive_up_hook(
    device: *mut c_void,
    primitive: u32,
    count: u32,
    data: *const u8,
    stride: u32,
) -> i32 {
    let verts = vertices(device, data, stride, vertex_count(primitive, count));
    record(
        "dpup",
        device,
        &format!("\"prim\":{primitive},\"count\":{count},\"stride\":{stride},\"v\":{verts}"),
    );
    if QUAD.with(Cell::get).is_none() {
        page_picture(device, data, stride, vertex_count(primitive, count));
    }
    let detour = DRAW_PRIMITIVE_UP
        .get()
        .expect("the detour is stored before it is enabled");
    detour
        .original()
        .call(device, primitive, count, data, stride)
}

extern "system" fn draw_indexed_primitive_up_hook(
    device: *mut c_void,
    primitive: u32,
    min: u32,
    vertices_count: u32,
    count: u32,
    indices: *const c_void,
    format: u32,
    data: *const u8,
    stride: u32,
) -> i32 {
    let verts = vertices(device, data, stride, vertices_count);
    record(
        "dipup",
        device,
        &format!("\"prim\":{primitive},\"count\":{count},\"stride\":{stride},\"v\":{verts}"),
    );
    let detour = DRAW_INDEXED_PRIMITIVE_UP
        .get()
        .expect("the detour is stored before it is enabled");
    detour.original().call(
        device,
        primitive,
        min,
        vertices_count,
        count,
        indices,
        format,
        data,
        stride,
    )
}

extern "system" fn create_texture_hook(
    device: *mut c_void,
    width: u32,
    height: u32,
    levels: u32,
    usage: u32,
    format: u32,
    pool: u32,
    texture: *mut *mut c_void,
    shared: *mut c_void,
) -> i32 {
    let ret = RETURN.load(Ordering::Relaxed);
    let stack = stack(CREATE_STACK_DEPTH);
    let detour = CREATE_TEXTURE
        .get()
        .expect("the detour is stored before it is enabled");
    let result = detour.original().call(
        device, width, height, levels, usage, format, pool, texture, shared,
    );
    let created = if result < 0 {
        0
    } else {
        // SAFETY: CreateTexture's contract: `texture` points at the out pointer it fills on success.
        unsafe { texture.as_ref() }.map_or(0, |texture| texture.expose_provenance())
    };
    let stack: Vec<String> = stack
        .iter()
        .map(|address| format!("\"{address:#x}\""))
        .collect();
    trace::event(&format!(
        "\"ev\":\"dl_texture\",\"frame\":{},\"tex\":\"{created:#x}\",\"w\":{width},\"h\":{height},\"levels\":{levels},\"usage\":\"{usage:#x}\",\"format\":{format},\"pool\":{pool},\"hr\":{result},\"ret\":\"{ret:#x}\",\"stack\":[{}]",
        reveal::frames(),
        stack.join(",")
    ));
    result
}

/// `Clear`'s rects as `[[x1,y1,x2,y2],...]`, or `null` when it clears the whole viewport.
fn clear_rects(count: u32, rects: *const c_void) -> String {
    if rects.is_null() {
        return "null".to_owned();
    }
    // SAFETY: Clear's contract: `rects` points at `count` D3DRECTs of four i32 each.
    let values = unsafe { core::slice::from_raw_parts(rects.cast::<[i32; 4]>(), count as usize) };
    let rects: Vec<String> = values
        .iter()
        .map(|[x1, y1, x2, y2]| format!("[{x1},{y1},{x2},{y2}]"))
        .collect();
    format!("[{}]", rects.join(","))
}

extern "system" fn clear_hook(
    device: *mut c_void,
    rects: u32,
    rect: *const c_void,
    flags: u32,
    color: u32,
    z: f32,
    stencil: u32,
) -> i32 {
    if RETURN.load(Ordering::Relaxed) == FRAME_CLEAR_RETURN {
        page::clear(color);
    }
    record(
        "clear",
        device,
        &format!(
            "\"rects\":{rects},\"rect\":{},\"flags\":\"{flags:#x}\",\"color\":\"{color:#010x}\",\"z\":{z},\"stencil\":{stencil}",
            clear_rects(rects, rect)
        ),
    );
    let detour = CLEAR
        .get()
        .expect("the detour is stored before it is enabled");
    detour
        .original()
        .call(device, rects, rect, flags, color, z, stencil)
}

extern "system" fn stretch_rect_hook(
    device: *mut c_void,
    source: *mut c_void,
    source_rect: *const c_void,
    dest: *mut c_void,
    dest_rect: *const c_void,
    filter: u32,
) -> i32 {
    record(
        "stretch",
        device,
        &format!(
            "\"src\":{},\"dst\":{},\"filter\":{filter}",
            surface(source),
            surface(dest)
        ),
    );
    let detour = STRETCH_RECT
        .get()
        .expect("the detour is stored before it is enabled");
    detour
        .original()
        .call(device, source, source_rect, dest, dest_rect, filter)
}

/// One call to the sprite draw `0x515720` begins: the draws until `quad_end` belong to it.
pub fn quad_begin(dest: *const f32, src: *const f32, texture: usize, flags: u32, colors: [u32; 3]) {
    let order = with_frame(|frame| {
        frame.order += 1;
        frame.quads += 1;
        frame.order
    });
    QUAD.with(|quad| quad.set(Some(order)));
    let rect = |pointer: *const f32| {
        if pointer.is_null() {
            return "null".to_owned();
        }
        // SAFETY: `0x515720` reads four floats at each of its rect arguments.
        let values = unsafe { core::slice::from_raw_parts(pointer, 4) };
        format!(
            "[{}]",
            values
                .iter()
                .map(f32::to_string)
                .collect::<Vec<_>>()
                .join(",")
        )
    };
    let [fill, fill_2, edge] = colors;
    if !dest.is_null() {
        // SAFETY: as in `rect`.
        let values = unsafe { core::slice::from_raw_parts(dest, 4) };
        page::glyph([values[0], values[1], values[2], values[3]], fill, edge);
    }
    if pages_only() {
        return;
    }
    trace::event(&format!(
        "\"ev\":\"dl_quad\",\"frame\":{},\"order\":{order},\"dest\":{},\"src\":{},\"texture\":\"{texture:#x}\",\"flags\":\"{flags:#x}\",\"fill\":\"{fill:#010x}\",\"fill_2\":\"{fill_2:#010x}\",\"edge\":\"{edge:#010x}\"",
        reveal::frames(),
        rect(dest),
        rect(src)
    ));
}

pub fn quad_end() {
    QUAD.with(|quad| quad.set(None));
}

/// A `Present` returned: logs the frame's counts and starts the next frame.
pub fn frame_end() {
    let frame = with_frame(core::mem::take);
    page::frame_end(reveal::frames());
    if pages_only() {
        return;
    }
    let draws: Vec<String> = frame
        .draws
        .iter()
        .map(|(kind, count)| format!("\"{kind}\":{count}"))
        .collect();
    let sites: Vec<String> = frame
        .sites
        .iter()
        .map(|(site, count)| format!("\"{site:#x}\":{count}"))
        .collect();
    trace::event(&format!(
        "\"ev\":\"dl_frame\",\"frame\":{},\"ms\":{},\"clock\":{},\"now\":{},\"quads\":{},\"draws\":{{{}}},\"in_quad\":{},\"sites\":{{{}}}",
        reveal::frames(),
        clock::engine_ms(),
        mask::engine_clock(),
        mask::reveal_clock(),
        frame.quads,
        draws.join(","),
        frame.in_quad,
        sites.join(",")
    ));
}
