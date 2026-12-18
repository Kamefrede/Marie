//! A double-buffered 960x544 GXM renderer that draws textured, alpha-blended quads from GXP programs.

use core::ffi::{c_char, c_int, c_uint, c_void};

use crate::memory::{GpuBlock, Kind, Mapping, patcher_alloc, patcher_free};
use crate::{Error, check};

const WIDTH: u32 = 960;
const HEIGHT: u32 = 544;
/// sceDisplay needs a pitch that is a multiple of 64 pixels; 960 already is.
const PITCH: u32 = WIDTH;
const FRAME_BYTES: usize = (PITCH * HEIGHT * 4) as usize;
const BUFFERS: usize = 2;
/// One vertex: x, y, u, v as f32.
const VERTEX_BYTES: u16 = 16;
const QUAD_INDICES: [u16; 4] = [0, 1, 2, 3];

const DISPLAY_PIXELFORMAT_A8B8G8R8: u32 = 0;
const DISPLAY_SETBUF_NEXTFRAME: c_int = 1;
const PARAMETER_BUFFER_SIZE: u32 = 16 * 1024 * 1024;
const CONTEXT_HOST_MEM_SIZE: usize = 2 * 1024;
const VDM_RING_SIZE: usize = 128 * 1024;
const VERTEX_RING_SIZE: usize = 2 * 1024 * 1024;
const FRAGMENT_RING_SIZE: usize = 512 * 1024;
const FRAGMENT_USSE_RING_SIZE: usize = 16 * 1024;
const PATCHER_BUFFER_SIZE: usize = 64 * 1024;
const PATCHER_USSE_SIZE: usize = 64 * 1024;
const COLOR_FORMAT_A8B8G8R8: u32 = 0;
const TEXTURE_FORMAT_A8B8G8R8: u32 = 0x0C00_0000;
const COLOR_SURFACE_LINEAR: u32 = 0;
const COLOR_SURFACE_SCALE_NONE: u32 = 0;
const OUTPUT_REGISTER_SIZE_32BIT: u32 = 0;
const OUTPUT_REGISTER_FORMAT_UCHAR4: u32 = 1;
const MULTISAMPLE_NONE: u32 = 0;
const ATTRIBUTE_FORMAT_F32: u8 = 9;
const INDEX_SOURCE_INDEX_16BIT: u16 = 0;
const PRIMITIVE_TRIANGLE_STRIP: u32 = 0x0C00_0000;
const INDEX_FORMAT_U16: u32 = 0;
const CULL_NONE: u32 = 0;
const TEXTURE_FILTER_POINT: u32 = 0;
const TEXTURE_ADDR_CLAMP: u32 = 2;
/// An invalid UID asks sceGxm to allocate the render target's driver memory itself.
const UID_INVALID: c_int = -1;
/// `SceGxmBlendInfo` as its four bytes (GCC packs the 4-bit fields low nibble first): every channel written,
/// colour = src * `src_alpha` + dst * (1 - `src_alpha`), alpha = src + dst * (1 - `src_alpha`).
static BLEND_ALPHA_OVER: [u8; 4] = [0x0F, 0x11, 0x54, 0x51];

type Handle = *mut c_void;

#[repr(C)]
struct InitializeParams {
    flags: u32,
    display_queue_max_pending_count: u32,
    display_queue_callback: unsafe extern "C" fn(*const c_void),
    display_queue_callback_data_size: u32,
    parameter_buffer_size: u32,
}

#[repr(C)]
struct ContextParams {
    host_mem: *mut c_void,
    host_mem_size: u32,
    vdm_ring_buffer_mem: *mut c_void,
    vdm_ring_buffer_mem_size: u32,
    vertex_ring_buffer_mem: *mut c_void,
    vertex_ring_buffer_mem_size: u32,
    fragment_ring_buffer_mem: *mut c_void,
    fragment_ring_buffer_mem_size: u32,
    fragment_usse_ring_buffer_mem: *mut c_void,
    fragment_usse_ring_buffer_mem_size: u32,
    fragment_usse_ring_buffer_offset: u32,
}
const _: () = assert!(size_of::<ContextParams>() == 0x2C);

#[repr(C)]
struct RenderTargetParams {
    flags: u32,
    width: u16,
    height: u16,
    scenes_per_frame: u16,
    multisample_mode: u16,
    multisample_locations: u32,
    driver_mem_block: c_int,
}
const _: () = assert!(size_of::<RenderTargetParams>() == 0x14);

type UsseAlloc = unsafe extern "C" fn(*mut c_void, c_uint, *mut c_uint) -> *mut c_void;
type UsseFree = unsafe extern "C" fn(*mut c_void, *mut c_void);

#[repr(C)]
struct ShaderPatcherParams {
    user_data: *mut c_void,
    host_alloc_callback: unsafe extern "C" fn(*mut c_void, c_uint) -> *mut c_void,
    host_free_callback: unsafe extern "C" fn(*mut c_void, *mut c_void),
    buffer_alloc_callback: Option<unsafe extern "C" fn(*mut c_void, c_uint) -> *mut c_void>,
    buffer_free_callback: Option<unsafe extern "C" fn(*mut c_void, *mut c_void)>,
    buffer_mem: *mut c_void,
    buffer_mem_size: u32,
    vertex_usse_alloc_callback: Option<UsseAlloc>,
    vertex_usse_free_callback: Option<UsseFree>,
    vertex_usse_mem: *mut c_void,
    vertex_usse_mem_size: u32,
    vertex_usse_offset: u32,
    fragment_usse_alloc_callback: Option<UsseAlloc>,
    fragment_usse_free_callback: Option<UsseFree>,
    fragment_usse_mem: *mut c_void,
    fragment_usse_mem_size: u32,
    fragment_usse_offset: u32,
}
const _: () = assert!(size_of::<ShaderPatcherParams>() == 0x44);

#[repr(C)]
struct VertexAttribute {
    stream_index: u16,
    offset: u16,
    format: u8,
    component_count: u8,
    reg_index: u16,
}

#[repr(C)]
struct VertexStream {
    stride: u16,
    index_source: u16,
}

/// `SceGxmColorSurface`, opaque.
#[repr(C)]
#[derive(Clone, Copy)]
struct ColorSurface([u32; 12]);

/// `SceGxmTexture`, opaque.
#[repr(C)]
#[derive(Clone, Copy)]
struct Texture([u32; 4]);

#[repr(C)]
struct DisplayFrameBuf {
    size: u32,
    base: *mut c_void,
    pitch: u32,
    pixelformat: u32,
    width: u32,
    height: u32,
}

/// What the display queue hands its callback for each flip.
#[repr(C)]
struct DisplayData {
    base: *mut c_void,
}

unsafe extern "C" {
    fn sceGxmInitialize(params: *const InitializeParams) -> c_int;
    fn sceGxmTerminate() -> c_int;
    fn sceGxmCreateContext(params: *const ContextParams, context: *mut Handle) -> c_int;
    fn sceGxmDestroyContext(context: Handle) -> c_int;
    fn sceGxmCreateRenderTarget(params: *const RenderTargetParams, target: *mut Handle) -> c_int;
    fn sceGxmDestroyRenderTarget(target: Handle) -> c_int;
    fn sceGxmColorSurfaceInit(
        surface: *mut ColorSurface,
        format: u32,
        surface_type: u32,
        scale_mode: u32,
        output_register_size: u32,
        width: u32,
        height: u32,
        stride_in_pixels: u32,
        data: *mut c_void,
    ) -> c_int;
    fn sceGxmSyncObjectCreate(sync: *mut Handle) -> c_int;
    fn sceGxmSyncObjectDestroy(sync: Handle) -> c_int;
    fn sceGxmShaderPatcherCreate(params: *const ShaderPatcherParams, patcher: *mut Handle)
    -> c_int;
    fn sceGxmShaderPatcherDestroy(patcher: Handle) -> c_int;
    fn sceGxmProgramCheck(program: *const c_void) -> c_int;
    fn sceGxmProgramGetSize(program: *const c_void) -> c_uint;
    fn sceGxmProgramFindParameterByName(
        program: *const c_void,
        name: *const c_char,
    ) -> *const c_void;
    fn sceGxmProgramParameterGetResourceIndex(parameter: *const c_void) -> c_uint;
    fn sceGxmShaderPatcherRegisterProgram(
        patcher: Handle,
        program: *const c_void,
        id: *mut Handle,
    ) -> c_int;
    fn sceGxmShaderPatcherUnregisterProgram(patcher: Handle, id: Handle) -> c_int;
    fn sceGxmShaderPatcherCreateVertexProgram(
        patcher: Handle,
        id: Handle,
        attributes: *const VertexAttribute,
        attribute_count: c_uint,
        streams: *const VertexStream,
        stream_count: c_uint,
        program: *mut Handle,
    ) -> c_int;
    fn sceGxmShaderPatcherCreateFragmentProgram(
        patcher: Handle,
        id: Handle,
        output_format: u32,
        multisample_mode: u32,
        blend_info: *const [u8; 4],
        vertex_program: *const c_void,
        program: *mut Handle,
    ) -> c_int;
    fn sceGxmShaderPatcherReleaseVertexProgram(patcher: Handle, program: Handle) -> c_int;
    fn sceGxmShaderPatcherReleaseFragmentProgram(patcher: Handle, program: Handle) -> c_int;
    fn sceGxmTextureInitLinear(
        texture: *mut Texture,
        data: *const c_void,
        format: u32,
        width: c_uint,
        height: c_uint,
        mip_count: c_uint,
    ) -> c_int;
    fn sceGxmTextureSetMinFilter(texture: *mut Texture, filter: u32) -> c_int;
    fn sceGxmTextureSetMagFilter(texture: *mut Texture, filter: u32) -> c_int;
    fn sceGxmTextureSetUAddrMode(texture: *mut Texture, mode: u32) -> c_int;
    fn sceGxmTextureSetVAddrMode(texture: *mut Texture, mode: u32) -> c_int;
    fn sceGxmBeginScene(
        context: Handle,
        flags: c_uint,
        target: Handle,
        valid_region: *const c_void,
        vertex_sync: Handle,
        fragment_sync: Handle,
        color_surface: *const ColorSurface,
        depth_stencil: *const c_void,
    ) -> c_int;
    fn sceGxmEndScene(
        context: Handle,
        vertex_notification: *const c_void,
        fragment_notification: *const c_void,
    ) -> c_int;
    fn sceGxmSetViewport(
        context: Handle,
        x_offset: f32,
        x_scale: f32,
        y_offset: f32,
        y_scale: f32,
        z_offset: f32,
        z_scale: f32,
    );
    fn sceGxmSetCullMode(context: Handle, mode: u32);
    fn sceGxmSetVertexProgram(context: Handle, program: Handle);
    fn sceGxmSetFragmentProgram(context: Handle, program: Handle);
    fn sceGxmSetVertexStream(context: Handle, index: c_uint, data: *const c_void) -> c_int;
    fn sceGxmSetFragmentTexture(context: Handle, index: c_uint, texture: *const Texture) -> c_int;
    fn sceGxmDraw(
        context: Handle,
        primitive: u32,
        index_format: u32,
        indices: *const c_void,
        count: c_uint,
    ) -> c_int;
    fn sceGxmFinish(context: Handle);
    fn sceGxmDisplayQueueAddEntry(old: Handle, new: Handle, data: *const DisplayData) -> c_int;
    fn sceGxmDisplayQueueFinish() -> c_int;
    fn sceDisplaySetFrameBuf(frame: *const DisplayFrameBuf, sync: c_int) -> c_int;
    fn sceDisplayWaitVblankStart() -> c_int;
}

/// A texture uploaded with [`Renderer::texture`].
#[derive(Clone, Copy)]
pub struct TextureId(usize);

/// A quad uploaded with [`Renderer::quad`].
#[derive(Clone, Copy)]
pub struct QuadId(usize);

/// A vertex and fragment program pair built with [`Renderer::programs`].
#[derive(Clone, Copy)]
pub struct ProgramsId(usize);

/// One registered GXP pair and the programs the patcher built from it.
struct Programs {
    /// The GXP copies stay alive while the patcher holds them registered.
    gxp: [Vec<u32>; 2],
    ids: [Handle; 2],
    vertex: Handle,
    fragment: Handle,
    texture_unit: c_uint,
}

/// GXM, initialised with one context, one render target, two display buffers and a shader patcher.
pub struct Renderer {
    context: Handle,
    target: Handle,
    patcher: Handle,
    programs: Vec<Programs>,
    surfaces: [ColorSurface; BUFFERS],
    syncs: [Handle; BUFFERS],
    textures: Vec<Texture>,
    quads: Vec<*const c_void>,
    indices: *const c_void,
    /// The buffer last queued for display; the next frame draws into the other one.
    front: usize,
    /// Context host memory, freed after the context.
    host_memory: Vec<u64>,
    /// Every block the GPU reads or writes; the first `BUFFERS` are the display buffers.
    blocks: Vec<GpuBlock>,
}

impl Renderer {
    /// Initialises GXM.
    ///
    /// # Errors
    /// The first SCE call that fails.
    pub fn new() -> Result<Self, Error> {
        let params = InitializeParams {
            flags: 0,
            display_queue_max_pending_count: 2,
            display_queue_callback: display_callback,
            display_queue_callback_data_size: u32::try_from(size_of::<DisplayData>()).unwrap_or(4),
            parameter_buffer_size: PARAMETER_BUFFER_SIZE,
        };
        // SAFETY: `params` is a valid InitializeParams and the callback matches its contract.
        check("sceGxmInitialize", unsafe {
            sceGxmInitialize(&raw const params)
        })?;
        let mut renderer = Self {
            context: core::ptr::null_mut(),
            target: core::ptr::null_mut(),
            patcher: core::ptr::null_mut(),
            programs: Vec::new(),
            surfaces: [ColorSurface([0; 12]); BUFFERS],
            syncs: [core::ptr::null_mut(); BUFFERS],
            textures: Vec::new(),
            quads: Vec::new(),
            indices: core::ptr::null(),
            front: BUFFERS - 1,
            host_memory: vec![0; CONTEXT_HOST_MEM_SIZE / 8],
            blocks: Vec::new(),
        };
        renderer.create_display_buffers()?;
        renderer.create_context()?;
        renderer.create_target()?;
        renderer.create_patcher()?;
        let mut indices = GpuBlock::new(Kind::Uncached, size_of_val(&QUAD_INDICES), Mapping::Read)?;
        indices.write(&QUAD_INDICES.map(u16::to_le_bytes).concat())?;
        renderer.indices = indices.base();
        renderer.blocks.push(indices);
        Ok(renderer)
    }

    fn create_display_buffers(&mut self) -> Result<(), Error> {
        for index in 0..BUFFERS {
            let block = GpuBlock::new(Kind::Cdram, FRAME_BYTES, Mapping::ReadWrite)?;
            // SAFETY: the surface is writable and the block holds a PITCH x HEIGHT A8B8G8R8 image.
            check("sceGxmColorSurfaceInit", unsafe {
                sceGxmColorSurfaceInit(
                    &raw mut self.surfaces[index],
                    COLOR_FORMAT_A8B8G8R8,
                    COLOR_SURFACE_LINEAR,
                    COLOR_SURFACE_SCALE_NONE,
                    OUTPUT_REGISTER_SIZE_32BIT,
                    WIDTH,
                    HEIGHT,
                    PITCH,
                    block.base(),
                )
            })?;
            self.blocks.push(block);
            // SAFETY: the out-pointer is valid; Drop destroys the object.
            check("sceGxmSyncObjectCreate", unsafe {
                sceGxmSyncObjectCreate(&raw mut self.syncs[index])
            })?;
        }
        Ok(())
    }

    fn create_context(&mut self) -> Result<(), Error> {
        let vdm = GpuBlock::new(Kind::Uncached, VDM_RING_SIZE, Mapping::Read)?;
        let vertex = GpuBlock::new(Kind::Uncached, VERTEX_RING_SIZE, Mapping::Read)?;
        let fragment = GpuBlock::new(Kind::Uncached, FRAGMENT_RING_SIZE, Mapping::Read)?;
        let fragment_usse = GpuBlock::new(
            Kind::Uncached,
            FRAGMENT_USSE_RING_SIZE,
            Mapping::FragmentUsse,
        )?;
        let params = ContextParams {
            host_mem: self.host_memory.as_mut_ptr().cast(),
            host_mem_size: size_u32(CONTEXT_HOST_MEM_SIZE)?,
            vdm_ring_buffer_mem: vdm.base(),
            vdm_ring_buffer_mem_size: size_u32(vdm.size())?,
            vertex_ring_buffer_mem: vertex.base(),
            vertex_ring_buffer_mem_size: size_u32(vertex.size())?,
            fragment_ring_buffer_mem: fragment.base(),
            fragment_ring_buffer_mem_size: size_u32(fragment.size())?,
            fragment_usse_ring_buffer_mem: fragment_usse.base(),
            fragment_usse_ring_buffer_mem_size: size_u32(fragment_usse.size())?,
            fragment_usse_ring_buffer_offset: fragment_usse.usse_offset,
        };
        self.blocks.extend([vdm, vertex, fragment, fragment_usse]);
        // SAFETY: every buffer in `params` is mapped and owned by `self` until Drop, after the context is destroyed.
        check("sceGxmCreateContext", unsafe {
            sceGxmCreateContext(&raw const params, &raw mut self.context)
        })
        .map(drop)
    }

    fn create_target(&mut self) -> Result<(), Error> {
        let params = RenderTargetParams {
            flags: 0,
            width: u16::try_from(WIDTH).unwrap_or(u16::MAX),
            height: u16::try_from(HEIGHT).unwrap_or(u16::MAX),
            scenes_per_frame: 1,
            multisample_mode: 0,
            multisample_locations: 0,
            driver_mem_block: UID_INVALID,
        };
        // SAFETY: `params` is valid and the out-pointer is writable.
        check("sceGxmCreateRenderTarget", unsafe {
            sceGxmCreateRenderTarget(&raw const params, &raw mut self.target)
        })
        .map(drop)
    }

    fn create_patcher(&mut self) -> Result<(), Error> {
        let buffer = GpuBlock::new(Kind::Uncached, PATCHER_BUFFER_SIZE, Mapping::ReadWrite)?;
        let vertex_usse = GpuBlock::new(Kind::Uncached, PATCHER_USSE_SIZE, Mapping::VertexUsse)?;
        let fragment_usse =
            GpuBlock::new(Kind::Uncached, PATCHER_USSE_SIZE, Mapping::FragmentUsse)?;
        let params = ShaderPatcherParams {
            user_data: core::ptr::null_mut(),
            host_alloc_callback: patcher_alloc,
            host_free_callback: patcher_free,
            buffer_alloc_callback: None,
            buffer_free_callback: None,
            buffer_mem: buffer.base(),
            buffer_mem_size: size_u32(buffer.size())?,
            vertex_usse_alloc_callback: None,
            vertex_usse_free_callback: None,
            vertex_usse_mem: vertex_usse.base(),
            vertex_usse_mem_size: size_u32(vertex_usse.size())?,
            vertex_usse_offset: vertex_usse.usse_offset,
            fragment_usse_alloc_callback: None,
            fragment_usse_free_callback: None,
            fragment_usse_mem: fragment_usse.base(),
            fragment_usse_mem_size: size_u32(fragment_usse.size())?,
            fragment_usse_offset: fragment_usse.usse_offset,
        };
        self.blocks.extend([buffer, vertex_usse, fragment_usse]);
        // SAFETY: the memory in `params` is mapped and owned by `self` until Drop, after the patcher is destroyed.
        check("sceGxmShaderPatcherCreate", unsafe {
            sceGxmShaderPatcherCreate(&raw const params, &raw mut self.patcher)
        })
        .map(drop)
    }

    /// Registers a vertex and fragment GXP pair and builds its programs: the vertex program reads `aPosition`
    /// and `aTexcoord` (float2 each, one interleaved stream), the fragment program samples `tex` and blends.
    ///
    /// # Errors
    /// [`Error::Invalid`] when a GXP is malformed or lacks a parameter, or the failing SCE call.
    pub fn programs(
        &mut self,
        vertex_gxp: &[u8],
        fragment_gxp: &[u8],
    ) -> Result<ProgramsId, Error> {
        self.programs.push(Programs {
            gxp: [to_words(vertex_gxp), to_words(fragment_gxp)],
            ids: [core::ptr::null_mut(); 2],
            vertex: core::ptr::null_mut(),
            fragment: core::ptr::null_mut(),
            texture_unit: 0,
        });
        let index = self.programs.len() - 1;
        let programs = &mut self.programs[index];
        for (program, id) in programs.gxp.iter().zip(&mut programs.ids) {
            let header = checked_program(program)?;
            // SAFETY: `header` passed sceGxmProgramCheck and lives in `self.programs` until Drop unregisters it.
            check("sceGxmShaderPatcherRegisterProgram", unsafe {
                sceGxmShaderPatcherRegisterProgram(self.patcher, header, id)
            })?;
        }
        let [vertex_header, fragment_header] =
            [0, 1].map(|stage| programs.gxp[stage].as_ptr().cast::<c_void>());
        let attributes = [
            VertexAttribute {
                stream_index: 0,
                offset: 0,
                format: ATTRIBUTE_FORMAT_F32,
                component_count: 2,
                reg_index: resource_index(vertex_header, c"aPosition")?,
            },
            VertexAttribute {
                stream_index: 0,
                offset: 8,
                format: ATTRIBUTE_FORMAT_F32,
                component_count: 2,
                reg_index: resource_index(vertex_header, c"aTexcoord")?,
            },
        ];
        let stream = VertexStream {
            stride: VERTEX_BYTES,
            index_source: INDEX_SOURCE_INDEX_16BIT,
        };
        // SAFETY: the program id is registered, the arrays hold the counts passed, and the out-pointer is valid.
        check("sceGxmShaderPatcherCreateVertexProgram", unsafe {
            sceGxmShaderPatcherCreateVertexProgram(
                self.patcher,
                programs.ids[0],
                attributes.as_ptr(),
                2,
                &raw const stream,
                1,
                &raw mut programs.vertex,
            )
        })?;
        // SAFETY: as above; the blend info is four bytes and the vertex header is the registered vertex GXP.
        check("sceGxmShaderPatcherCreateFragmentProgram", unsafe {
            sceGxmShaderPatcherCreateFragmentProgram(
                self.patcher,
                programs.ids[1],
                OUTPUT_REGISTER_FORMAT_UCHAR4,
                MULTISAMPLE_NONE,
                &raw const BLEND_ALPHA_OVER,
                vertex_header,
                &raw mut programs.fragment,
            )
        })?;
        programs.texture_unit = c_uint::from(resource_index(fragment_header, c"tex")?);
        Ok(ProgramsId(index))
    }

    /// Uploads an RGBA texture, sampled with point filtering and clamped edges.
    ///
    /// # Errors
    /// [`Error::Invalid`] when `rgba` is not `width` x `height` x 4 bytes, or the failing SCE call.
    pub fn texture(&mut self, width: u32, height: u32, rgba: &[u8]) -> Result<TextureId, Error> {
        if usize::try_from(u64::from(width) * u64::from(height) * 4).ok() != Some(rgba.len()) {
            return Err(Error::Invalid("texture bytes do not match its size"));
        }
        let mut block = GpuBlock::new(Kind::Uncached, rgba.len(), Mapping::Read)?;
        block.write(rgba)?;
        let mut texture = Texture([0; 4]);
        // SAFETY: the block holds width x height A8B8G8R8 texels and stays mapped while `self` lives.
        check("sceGxmTextureInitLinear", unsafe {
            sceGxmTextureInitLinear(
                &raw mut texture,
                block.base(),
                TEXTURE_FORMAT_A8B8G8R8,
                width,
                height,
                0,
            )
        })?;
        // SAFETY: `texture` was initialised above.
        unsafe {
            check(
                "sceGxmTextureSetMinFilter",
                sceGxmTextureSetMinFilter(&raw mut texture, TEXTURE_FILTER_POINT),
            )?;
            check(
                "sceGxmTextureSetMagFilter",
                sceGxmTextureSetMagFilter(&raw mut texture, TEXTURE_FILTER_POINT),
            )?;
            check(
                "sceGxmTextureSetUAddrMode",
                sceGxmTextureSetUAddrMode(&raw mut texture, TEXTURE_ADDR_CLAMP),
            )?;
            check(
                "sceGxmTextureSetVAddrMode",
                sceGxmTextureSetVAddrMode(&raw mut texture, TEXTURE_ADDR_CLAMP),
            )?;
        }
        self.blocks.push(block);
        self.textures.push(texture);
        Ok(TextureId(self.textures.len() - 1))
    }

    /// Uploads a quad as a four-vertex triangle strip of (x, y, u, v), x and y in normalised device coordinates.
    ///
    /// # Errors
    /// The failing SCE call.
    pub fn quad(&mut self, vertices: &[[f32; 4]; 4]) -> Result<QuadId, Error> {
        let bytes: Vec<u8> = vertices
            .iter()
            .flatten()
            .flat_map(|value| value.to_le_bytes())
            .collect();
        let mut block = GpuBlock::new(Kind::Uncached, bytes.len(), Mapping::Read)?;
        block.write(&bytes)?;
        self.quads.push(block.base().cast_const());
        self.blocks.push(block);
        Ok(QuadId(self.quads.len() - 1))
    }

    /// Draws `draws` in order with `programs` into the back buffer, alpha-blended, and queues it for display.
    ///
    /// # Errors
    /// [`Error::Invalid`] for an id from another renderer, or the failing SCE call.
    pub fn frame(
        &mut self,
        programs: ProgramsId,
        draws: &[(QuadId, TextureId)],
    ) -> Result<(), Error> {
        let programs = self
            .programs
            .get(programs.0)
            .ok_or(Error::Invalid("unknown programs"))?;
        let back = (self.front + 1) % BUFFERS;
        // SAFETY: every handle was created in `new`, and the surface and sync object belong to the back buffer.
        check("sceGxmBeginScene", unsafe {
            sceGxmBeginScene(
                self.context,
                0,
                self.target,
                core::ptr::null(),
                core::ptr::null_mut(),
                self.syncs[back],
                &raw const self.surfaces[back],
                core::ptr::null(),
            )
        })?;
        let scene_drawn = self.draw(programs, draws);
        // SAFETY: a scene is open on this context; null notifications mean "none".
        let scene_ended = check("sceGxmEndScene", unsafe {
            sceGxmEndScene(self.context, core::ptr::null(), core::ptr::null())
        });
        scene_drawn?;
        scene_ended?;
        let data = DisplayData {
            base: self.blocks[back].base(),
        };
        // SAFETY: both sync objects are live; GXM copies `data` before returning.
        check("sceGxmDisplayQueueAddEntry", unsafe {
            sceGxmDisplayQueueAddEntry(self.syncs[self.front], self.syncs[back], &raw const data)
        })?;
        self.front = back;
        Ok(())
    }

    fn draw(&self, programs: &Programs, draws: &[(QuadId, TextureId)]) -> Result<(), Error> {
        let half_width = f32::from(u16::try_from(WIDTH / 2).unwrap_or(0));
        let half_height = f32::from(u16::try_from(HEIGHT / 2).unwrap_or(0));
        // SAFETY: a scene is open on this live context, and an id is only handed out once both programs exist.
        unsafe {
            sceGxmSetViewport(
                self.context,
                half_width,
                half_width,
                half_height,
                -half_height,
                0.5,
                0.5,
            );
            sceGxmSetCullMode(self.context, CULL_NONE);
            sceGxmSetVertexProgram(self.context, programs.vertex);
            sceGxmSetFragmentProgram(self.context, programs.fragment);
        }
        for &(QuadId(quad), TextureId(texture)) in draws {
            let vertices = *self.quads.get(quad).ok_or(Error::Invalid("unknown quad"))?;
            let texture = self
                .textures
                .get(texture)
                .ok_or(Error::Invalid("unknown texture"))?;
            // SAFETY: the vertices, texture and indices live in blocks `self` owns, mapped for GPU reads.
            unsafe {
                check(
                    "sceGxmSetVertexStream",
                    sceGxmSetVertexStream(self.context, 0, vertices),
                )?;
                check(
                    "sceGxmSetFragmentTexture",
                    sceGxmSetFragmentTexture(self.context, programs.texture_unit, texture),
                )?;
                check(
                    "sceGxmDraw",
                    sceGxmDraw(
                        self.context,
                        PRIMITIVE_TRIANGLE_STRIP,
                        INDEX_FORMAT_U16,
                        self.indices,
                        4,
                    ),
                )?;
            }
        }
        Ok(())
    }

    /// Waits for the GPU and the display queue, then returns the last frame drawn as RGBA bytes, row-major.
    #[must_use]
    pub fn finish(&mut self) -> Vec<u8> {
        self.wait_idle();
        self.blocks[self.front].read(FRAME_BYTES)
    }

    fn wait_idle(&self) {
        // SAFETY: the context is live; both calls only block until the GPU and display queue drain.
        unsafe {
            sceGxmFinish(self.context);
            sceGxmDisplayQueueFinish();
        }
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        // SAFETY: each object is destroyed once, after the GPU is idle and before the memory it uses, and
        // GXM terminates last. Null handles are those `new` never created.
        unsafe {
            if !self.context.is_null() {
                self.wait_idle();
            }
            for programs in &self.programs {
                if !programs.fragment.is_null() {
                    sceGxmShaderPatcherReleaseFragmentProgram(self.patcher, programs.fragment);
                }
                if !programs.vertex.is_null() {
                    sceGxmShaderPatcherReleaseVertexProgram(self.patcher, programs.vertex);
                }
                for id in programs.ids.into_iter().filter(|id| !id.is_null()) {
                    sceGxmShaderPatcherUnregisterProgram(self.patcher, id);
                }
            }
            if !self.patcher.is_null() {
                sceGxmShaderPatcherDestroy(self.patcher);
            }
            if !self.target.is_null() {
                sceGxmDestroyRenderTarget(self.target);
            }
            if !self.context.is_null() {
                sceGxmDestroyContext(self.context);
            }
            for sync in self.syncs.into_iter().filter(|sync| !sync.is_null()) {
                sceGxmSyncObjectDestroy(sync);
            }
        }
        self.blocks.clear();
        // SAFETY: nothing GXM created is left.
        unsafe { sceGxmTerminate() };
    }
}

/// Flips the display to the buffer in `data`, a `DisplayData`, on the display queue's thread.
unsafe extern "C" fn display_callback(data: *const c_void) {
    // SAFETY: GXM passes the DisplayData copied by sceGxmDisplayQueueAddEntry.
    let base = unsafe { (*data.cast::<DisplayData>()).base };
    let frame = DisplayFrameBuf {
        size: u32::try_from(size_of::<DisplayFrameBuf>()).unwrap_or(0),
        base,
        pitch: PITCH,
        pixelformat: DISPLAY_PIXELFORMAT_A8B8G8R8,
        width: WIDTH,
        height: HEIGHT,
    };
    // SAFETY: `frame` describes a display buffer the renderer keeps mapped until the queue drains.
    unsafe {
        sceDisplaySetFrameBuf(&raw const frame, DISPLAY_SETBUF_NEXTFRAME);
        sceDisplayWaitVblankStart();
    }
}

/// Copies a GXP into 4-byte aligned words, zero-padded at the end.
fn to_words(gxp: &[u8]) -> Vec<u32> {
    let (words, rest) = gxp.as_chunks::<4>();
    let mut out: Vec<u32> = words.iter().map(|word| u32::from_le_bytes(*word)).collect();
    if !rest.is_empty() {
        let mut last = [0; 4];
        last[..rest.len()].copy_from_slice(rest);
        out.push(u32::from_le_bytes(last));
    }
    out
}

/// Returns the program header after sceGxmProgramCheck and a size check pass.
fn checked_program(program: &[u32]) -> Result<*const c_void, Error> {
    const HEADER_BYTES: usize = 0x20;
    let available = size_of_val(program);
    if available < HEADER_BYTES {
        return Err(Error::Invalid("GXP shorter than its header"));
    }
    let header = program.as_ptr().cast::<c_void>();
    // SAFETY: at least a header's worth of bytes is readable at `header`.
    check("sceGxmProgramCheck", unsafe { sceGxmProgramCheck(header) })?;
    // SAFETY: the header passed sceGxmProgramCheck.
    let size = unsafe { sceGxmProgramGetSize(header) } as usize;
    if size > available {
        return Err(Error::Invalid("GXP claims more bytes than it has"));
    }
    Ok(header)
}

fn resource_index(program: *const c_void, name: &core::ffi::CStr) -> Result<u16, Error> {
    // SAFETY: `program` is a checked, registered GXP and `name` is NUL-terminated.
    let parameter = unsafe { sceGxmProgramFindParameterByName(program, name.as_ptr()) };
    if parameter.is_null() {
        return Err(Error::Invalid("a GXP lacks aPosition, aTexcoord or tex"));
    }
    // SAFETY: `parameter` belongs to `program`.
    let index = unsafe { sceGxmProgramParameterGetResourceIndex(parameter) };
    u16::try_from(index).map_err(|_| Error::Invalid("resource index over 16 bits"))
}

fn size_u32(size: usize) -> Result<u32, Error> {
    u32::try_from(size).map_err(|_| Error::Invalid("buffer over 4 GiB"))
}
