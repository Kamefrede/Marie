//! A double-buffered 960x544 GXM renderer that draws textured, alpha-blended quads from GXP programs.

use core::ffi::{c_uint, c_void};
use core::sync::atomic::{AtomicI32, Ordering};

use vitasdk_sys::{
    SCE_DISPLAY_PIXELFORMAT_A8B8G8R8, SCE_DISPLAY_SETBUF_NEXTFRAME, SCE_GXM_ATTRIBUTE_FORMAT_F32,
    SCE_GXM_BLEND_FACTOR_ONE, SCE_GXM_BLEND_FACTOR_ONE_MINUS_SRC_ALPHA,
    SCE_GXM_BLEND_FACTOR_SRC_ALPHA, SCE_GXM_BLEND_FUNC_ADD, SCE_GXM_COLOR_FORMAT_A8B8G8R8,
    SCE_GXM_COLOR_MASK_ALL, SCE_GXM_COLOR_SURFACE_LINEAR, SCE_GXM_COLOR_SURFACE_SCALE_NONE,
    SCE_GXM_CULL_NONE, SCE_GXM_DEPTH_FUNC_ALWAYS, SCE_GXM_DEPTH_STENCIL_FORMAT_S8D24,
    SCE_GXM_DEPTH_STENCIL_SURFACE_TILED, SCE_GXM_INDEX_FORMAT_U16,
    SCE_GXM_INDEX_SOURCE_INDEX_16BIT, SCE_GXM_MULTISAMPLE_NONE,
    SCE_GXM_OUTPUT_REGISTER_FORMAT_UCHAR4, SCE_GXM_OUTPUT_REGISTER_SIZE_32BIT,
    SCE_GXM_PRIMITIVE_TRIANGLE_STRIP, SCE_GXM_TEXTURE_ADDR_CLAMP, SCE_GXM_TEXTURE_FILTER_LINEAR,
    SCE_GXM_TEXTURE_FILTER_POINT, SCE_GXM_TEXTURE_FORMAT_A8B8G8R8,
    SCE_GXM_TEXTURE_FORMAT_UBC1_ABGR, SCE_GXM_TEXTURE_FORMAT_UBC3_ABGR,
    SCE_GXM_TEXTURE_FORMAT_YVU420P2_CSC1, SCE_GXM_TEXTURE_MIP_FILTER_DISABLED,
    SCE_GXM_TEXTURE_MIP_FILTER_ENABLED, SceCommonDialogUpdateParam, SceDisplayFrameBuf,
    SceGxmBlendInfo, SceGxmColorSurface, SceGxmContext, SceGxmContextParams,
    SceGxmDepthStencilSurface, SceGxmFragmentProgram, SceGxmInitializeParams, SceGxmProgram,
    SceGxmRenderTarget, SceGxmRenderTargetParams, SceGxmShaderPatcher, SceGxmShaderPatcherId,
    SceGxmShaderPatcherParams, SceGxmSyncObject, SceGxmTexture, SceGxmVertexAttribute,
    SceGxmVertexProgram, SceGxmVertexStream, SceUID, sceCommonDialogUpdate, sceDisplayGetVcount,
    sceDisplaySetFrameBuf, sceDisplayWaitVblankStart, sceGxmBeginScene, sceGxmColorSurfaceInit,
    sceGxmCreateContext, sceGxmCreateRenderTarget, sceGxmDepthStencilSurfaceInit,
    sceGxmDestroyContext, sceGxmDestroyRenderTarget, sceGxmDisplayQueueAddEntry,
    sceGxmDisplayQueueFinish, sceGxmDraw, sceGxmEndScene, sceGxmFinish, sceGxmInitialize,
    sceGxmProgramCheck, sceGxmProgramFindParameterByName, sceGxmProgramGetSize,
    sceGxmProgramParameterGetResourceIndex, sceGxmSetCullMode, sceGxmSetFragmentProgram,
    sceGxmSetFragmentTexture, sceGxmSetFrontDepthFunc, sceGxmSetVertexProgram,
    sceGxmSetVertexStream, sceGxmSetViewport, sceGxmShaderPatcherCreate,
    sceGxmShaderPatcherCreateFragmentProgram, sceGxmShaderPatcherCreateVertexProgram,
    sceGxmShaderPatcherDestroy, sceGxmShaderPatcherRegisterProgram,
    sceGxmShaderPatcherReleaseFragmentProgram, sceGxmShaderPatcherReleaseVertexProgram,
    sceGxmShaderPatcherUnregisterProgram, sceGxmSyncObjectCreate, sceGxmSyncObjectDestroy,
    sceGxmTerminate, sceGxmTextureInitLinear, sceGxmTextureInitSwizzled, sceGxmTextureSetLodBias,
    sceGxmTextureSetMagFilter, sceGxmTextureSetMinFilter, sceGxmTextureSetMipFilter,
    sceGxmTextureSetMipmapCount, sceGxmTextureSetUAddrMode, sceGxmTextureSetVAddrMode,
};

mod draw_list;

use crate::memory::{GpuBlock, Kind, Mapping, Patience, patcher_alloc, patcher_free};
use crate::movie::VideoFrame;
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
const QUAD_BYTES: usize = 4 * VERTEX_BYTES as usize;
/// Room for this many quads between two [`Renderer::release`] calls, all in one memory block as libvita2d keeps its
/// vertex pool: the scene step draws up to 81 quads a frame.
const MAX_QUADS: usize = 1024;
/// The quads [`Renderer::draw_probe`] draws, as many as a full scene step's tiles.
const PROBE_QUADS: usize = 72;
/// Depth/stencil surfaces come in 32x32-sample tiles (`SCE_GXM_TILE_SIZEX`, `SCE_GXM_TILE_SIZEY`).
const DEPTH_WIDTH: u32 = WIDTH.next_multiple_of(32);
const DEPTH_HEIGHT: u32 = HEIGHT.next_multiple_of(32);
/// S8D24: four bytes a sample, stencil interleaved with depth.
const DEPTH_BYTES: usize = (DEPTH_WIDTH * DEPTH_HEIGHT * 4) as usize;

const PARAMETER_BUFFER_SIZE: u32 = 16 * 1024 * 1024;
const CONTEXT_HOST_MEM_SIZE: usize = 2 * 1024;
const VDM_RING_SIZE: usize = 128 * 1024;
const VERTEX_RING_SIZE: usize = 2 * 1024 * 1024;
const FRAGMENT_RING_SIZE: usize = 512 * 1024;
const FRAGMENT_USSE_RING_SIZE: usize = 16 * 1024;
const PATCHER_BUFFER_SIZE: usize = 64 * 1024;
const PATCHER_USSE_SIZE: usize = 64 * 1024;
/// `SCE_UID_INVALID_UID`, a cast macro bindgen leaves out of vitasdk-sys. As a render target's driver memory
/// block, it asks sceGxm to allocate that memory itself.
const UID_INVALID: SceUID = -1;

/// What the display queue hands its callback for each flip.
#[repr(C)]
struct DisplayData {
    base: *mut c_void,
}

/// How a texture's texels are stored: four bytes a texel in rows or swizzled, or swizzled 4x4 blocks of BC1 (8 bytes)
/// or BC3 (16 bytes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TexelFormat {
    A8B8G8R8,
    A8B8G8R8Swizzled,
    Bc1,
    Bc3,
}

impl TexelFormat {
    /// Whether texels are stored in GXM's swizzled order rather than in rows. Real GXM refuses block-compressed
    /// formats in a linear layout (`sceGxmTextureInitLinear` returns `SCE_GXM_ERROR_UNSUPPORTED`, 0x805B0009); the
    /// emulator accepts them.
    #[must_use]
    pub const fn is_swizzled(self) -> bool {
        !matches!(self, Self::A8B8G8R8)
    }

    /// The size of the texture holding a `width` x `height` image. Swizzled images need power-of-two sides, so
    /// their sides (block counts for block-compressed ones) round up to one; other images keep their size.
    #[must_use]
    pub const fn stored_size(self, width: u32, height: u32) -> (u32, u32) {
        match self {
            Self::A8B8G8R8 => (width, height),
            Self::A8B8G8R8Swizzled => (width.next_power_of_two(), height.next_power_of_two()),
            Self::Bc1 | Self::Bc3 => (
                width.div_ceil(4).next_power_of_two() * 4,
                height.div_ceil(4).next_power_of_two() * 4,
            ),
        }
    }

    /// The bytes a `width` x `height` texture of this format takes, rows packed.
    #[must_use]
    pub const fn bytes(self, width: u32, height: u32) -> usize {
        let (width, height) = (width as usize, height as usize);
        let blocks = width.div_ceil(4) * height.div_ceil(4);
        match self {
            Self::A8B8G8R8 | Self::A8B8G8R8Swizzled => width * height * 4,
            Self::Bc1 => blocks * 8,
            Self::Bc3 => blocks * 16,
        }
    }

    const fn gxm(self) -> vitasdk_sys::SceGxmTextureFormat {
        match self {
            Self::A8B8G8R8 | Self::A8B8G8R8Swizzled => SCE_GXM_TEXTURE_FORMAT_A8B8G8R8,
            Self::Bc1 => SCE_GXM_TEXTURE_FORMAT_UBC1_ABGR,
            Self::Bc3 => SCE_GXM_TEXTURE_FORMAT_UBC3_ABGR,
        }
    }
}

/// How a texture is sampled between texels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter {
    Point,
    Linear,
}

/// One variant of [`Renderer::draw_probe`]'s draw state.
#[derive(Clone, Copy, Debug)]
pub struct DrawProbe {
    /// The texture's `mipCount` argument to `sceGxmTextureInitLinear`.
    pub mip_count: u32,
    /// Whether `sceGxmBeginScene` gets the depth/stencil surface or null.
    pub depth_stencil: bool,
    /// Whether every quad's vertices sit in the renderer's one vertex block, or each quad in a block of its own.
    pub shared_vertices: bool,
    pub filter: Filter,
    /// libvita2d's texture setup: video memory mapped read-write, and the sampler state `sceGxmTextureInitLinear`
    /// leaves (no filter or address mode set). Otherwise the renderer's own: uncached main memory mapped read-only,
    /// clamped edges.
    pub vita2d_texture: bool,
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
    ids: [SceGxmShaderPatcherId; 2],
    vertex: *mut SceGxmVertexProgram,
    fragment: *mut SceGxmFragmentProgram,
    texture_unit: c_uint,
}

/// GXM, initialised with one context, one render target, two display buffers and a shader patcher.
pub struct Renderer {
    context: *mut SceGxmContext,
    target: *mut SceGxmRenderTarget,
    patcher: *mut SceGxmShaderPatcher,
    programs: Vec<Programs>,
    surfaces: [SceGxmColorSurface; BUFFERS],
    syncs: [*mut SceGxmSyncObject; BUFFERS],
    textures: Vec<SceGxmTexture>,
    quads: Vec<*const c_void>,
    /// Every quad's vertices, `vertices_used` bytes of them; [`Renderer::release`] empties it.
    vertices: GpuBlock,
    vertices_used: usize,
    indices: *const c_void,
    depth_stencil: SceGxmDepthStencilSurface,
    /// Whether a common dialog is open, drawn over each frame before it is queued.
    dialog: bool,
    /// The buffer last queued for display; the next frame draws into the other one.
    front: usize,
    /// Context host memory, freed after the context.
    host_memory: Vec<u64>,
    /// Every block the GPU reads or writes for the renderer's life; the first `BUFFERS` are the display buffers.
    blocks: Vec<GpuBlock>,
    /// The blocks behind `textures` and `quads`, freed by [`Renderer::release`].
    drawables: Vec<GpuBlock>,
    /// The `gfx::Renderer` programs, textures and capture slots, made on the first draw list.
    draw_list: Option<draw_list::DrawListState>,
    /// What [`gfx::Renderer::update`] cost since the caller last took it.
    pub updates: Updates,
    /// What the last [`gfx::Renderer::submit`] cost, by part.
    pub submits: Submits,
}

/// The cost of texture updates: how many waited for the GPU, and the microseconds spent waiting and writing; and the
/// textures freed while the last submit drew them, each a fault of the caller's the free waited out.
#[derive(Clone, Debug, Default)]
pub struct Updates {
    pub waited: u32,
    pub wait_us: u64,
    pub write_us: u64,
    pub early_frees: Vec<EarlyFree>,
}

/// A texture freed while the last submit drew it.
#[derive(Clone, Copy, Debug)]
pub struct EarlyFree {
    pub texture: gfx::TextureId,
    /// Width and height in texels.
    pub size: [u32; 2],
    pub kind: FreedKind,
}

#[derive(Clone, Copy, Debug)]
pub enum FreedKind {
    /// A picture's tile, exact or not, a mask or a thumbnail.
    Picture,
    /// A picture's copy baked through a filter.
    Copy,
    Movie,
}

/// The parts of a draw-list submit, in microseconds: waiting for the GPU to finish the last frame (`sceGxmFinish`),
/// waiting for the display queue to flip it (`sceGxmDisplayQueueFinish`, paced by vblank), building and writing the
/// vertices, and recording the scenes.
#[derive(Clone, Copy, Debug, Default)]
pub struct Submits {
    pub gpu_wait: u64,
    pub display_wait: u64,
    pub vertex: u64,
    pub draw: u64,
}

/// GPU-mapped memory the CPU fills with texels before [`Renderer::textures_in`] takes it.
///
/// Create it after the [`Renderer`], and hand it over or drop it before the renderer goes.
pub struct TextureMemory {
    block: GpuBlock,
}

impl TextureMemory {
    /// Allocates at least `bytes` of uncached memory, mapped for GPU reads: main memory, or CDRAM when main memory has
    /// no room. With neither it waits for the frame thread to evict pictures ([`crate::take_wanted_texture_bytes`]),
    /// so call it off that thread.
    ///
    /// # Errors
    /// The failing SCE call, or no room in time.
    pub fn new(bytes: usize) -> Result<Self, Error> {
        Ok(Self {
            block: GpuBlock::texture(bytes, Patience::Wait)?,
        })
    }

    /// As [`TextureMemory::new`], for a copy its picture can do without: it neither waits nor evicts.
    ///
    /// # Errors
    /// The failing SCE call, or no room.
    pub fn spare(bytes: usize) -> Result<Self, Error> {
        Ok(Self {
            block: GpuBlock::texture(bytes, Patience::Spare)?,
        })
    }

    pub const fn bytes(&mut self) -> &mut [u8] {
        let len = self.block.size();
        // SAFETY: the block is `size` bytes of mapped memory this value owns, borrowed mutably with `self`.
        unsafe { core::slice::from_raw_parts_mut(self.block.base().cast::<u8>(), len) }
    }
}

impl Renderer {
    /// Initialises GXM.
    ///
    /// # Errors
    /// The first SCE call that fails.
    pub fn new() -> Result<Self, Error> {
        let params = SceGxmInitializeParams {
            flags: 0,
            displayQueueMaxPendingCount: 2,
            displayQueueCallback: Some(display_callback),
            displayQueueCallbackDataSize: u32::try_from(size_of::<DisplayData>()).unwrap_or(4),
            parameterBufferSize: PARAMETER_BUFFER_SIZE,
        };
        // SAFETY: `params` is a valid InitializeParams and the callback matches its contract.
        check("sceGxmInitialize", unsafe {
            sceGxmInitialize(&raw const params)
        })?;
        let vertices = GpuBlock::new(Kind::Uncached, MAX_QUADS * QUAD_BYTES, Mapping::Read)?;
        let mut renderer = Self {
            context: core::ptr::null_mut(),
            target: core::ptr::null_mut(),
            patcher: core::ptr::null_mut(),
            programs: Vec::new(),
            // SAFETY: SceGxmColorSurface is plain words; sceGxmColorSurfaceInit fills it before use.
            surfaces: [unsafe { core::mem::zeroed() }; BUFFERS],
            syncs: [core::ptr::null_mut(); BUFFERS],
            textures: Vec::new(),
            quads: Vec::new(),
            vertices,
            vertices_used: 0,
            indices: core::ptr::null(),
            // SAFETY: SceGxmDepthStencilSurface is plain words; sceGxmDepthStencilSurfaceInit fills it before use.
            depth_stencil: unsafe { core::mem::zeroed() },
            dialog: false,
            front: BUFFERS - 1,
            host_memory: vec![0; CONTEXT_HOST_MEM_SIZE / 8],
            blocks: Vec::new(),
            drawables: Vec::new(),
            draw_list: None,
            updates: Updates::default(),
            submits: Submits::default(),
        };
        renderer.create_display_buffers()?;
        renderer.create_depth_stencil()?;
        renderer.create_context()?;
        renderer.create_target()?;
        renderer.create_patcher()?;
        let mut indices = GpuBlock::new(Kind::Uncached, size_of_val(&QUAD_INDICES), Mapping::Read)?;
        indices.write(0, &QUAD_INDICES.map(u16::to_le_bytes).concat())?;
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
                    SCE_GXM_COLOR_FORMAT_A8B8G8R8,
                    SCE_GXM_COLOR_SURFACE_LINEAR,
                    SCE_GXM_COLOR_SURFACE_SCALE_NONE,
                    SCE_GXM_OUTPUT_REGISTER_SIZE_32BIT,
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

    /// A depth/stencil surface for the scene, as libvita2d, gxmfun and SDL2's renderer all pass to
    /// `sceGxmBeginScene`. The depth test is set to always pass, so draws still land in order.
    fn create_depth_stencil(&mut self) -> Result<(), Error> {
        let block = GpuBlock::new(Kind::Uncached, DEPTH_BYTES, Mapping::ReadWrite)?;
        // SAFETY: the surface is writable and the block holds DEPTH_WIDTH x DEPTH_HEIGHT S8D24 samples; S8D24 keeps
        // stencil with depth, so the stencil pointer is null as in gxmfun.
        check("sceGxmDepthStencilSurfaceInit", unsafe {
            sceGxmDepthStencilSurfaceInit(
                &raw mut self.depth_stencil,
                SCE_GXM_DEPTH_STENCIL_FORMAT_S8D24,
                SCE_GXM_DEPTH_STENCIL_SURFACE_TILED,
                DEPTH_WIDTH,
                block.base(),
                core::ptr::null_mut(),
            )
        })?;
        self.blocks.push(block);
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
        let params = SceGxmContextParams {
            hostMem: self.host_memory.as_mut_ptr().cast(),
            hostMemSize: size_u32(CONTEXT_HOST_MEM_SIZE)?,
            vdmRingBufferMem: vdm.base(),
            vdmRingBufferMemSize: size_u32(vdm.size())?,
            vertexRingBufferMem: vertex.base(),
            vertexRingBufferMemSize: size_u32(vertex.size())?,
            fragmentRingBufferMem: fragment.base(),
            fragmentRingBufferMemSize: size_u32(fragment.size())?,
            fragmentUsseRingBufferMem: fragment_usse.base(),
            fragmentUsseRingBufferMemSize: size_u32(fragment_usse.size())?,
            fragmentUsseRingBufferOffset: fragment_usse.usse_offset,
        };
        self.blocks.extend([vdm, vertex, fragment, fragment_usse]);
        // SAFETY: every buffer in `params` is mapped and owned by `self` until Drop, after the context is destroyed.
        check("sceGxmCreateContext", unsafe {
            sceGxmCreateContext(&raw const params, &raw mut self.context)
        })
        .map(drop)
    }

    fn create_target(&mut self) -> Result<(), Error> {
        let params = SceGxmRenderTargetParams {
            flags: 0,
            width: u16::try_from(WIDTH).unwrap_or(u16::MAX),
            height: u16::try_from(HEIGHT).unwrap_or(u16::MAX),
            scenesPerFrame: 1,
            multisampleMode: 0,
            multisampleLocations: 0,
            driverMemBlock: UID_INVALID,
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
        let params = SceGxmShaderPatcherParams {
            userData: core::ptr::null_mut(),
            hostAllocCallback: Some(patcher_alloc),
            hostFreeCallback: Some(patcher_free),
            bufferAllocCallback: None,
            bufferFreeCallback: None,
            bufferMem: buffer.base(),
            bufferMemSize: size_u32(buffer.size())?,
            vertexUsseAllocCallback: None,
            vertexUsseFreeCallback: None,
            vertexUsseMem: vertex_usse.base(),
            vertexUsseMemSize: size_u32(vertex_usse.size())?,
            vertexUsseOffset: vertex_usse.usse_offset,
            fragmentUsseAllocCallback: None,
            fragmentUsseFreeCallback: None,
            fragmentUsseMem: fragment_usse.base(),
            fragmentUsseMemSize: size_u32(fragment_usse.size())?,
            fragmentUsseOffset: fragment_usse.usse_offset,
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
            [0, 1].map(|stage| programs.gxp[stage].as_ptr().cast::<SceGxmProgram>());
        let attributes = [
            SceGxmVertexAttribute {
                streamIndex: 0,
                offset: 0,
                format: u8::try_from(SCE_GXM_ATTRIBUTE_FORMAT_F32).unwrap_or(0),
                componentCount: 2,
                regIndex: resource_index(vertex_header, c"aPosition")?,
            },
            SceGxmVertexAttribute {
                streamIndex: 0,
                offset: 8,
                format: u8::try_from(SCE_GXM_ATTRIBUTE_FORMAT_F32).unwrap_or(0),
                componentCount: 2,
                regIndex: resource_index(vertex_header, c"aTexcoord")?,
            },
        ];
        let stream = SceGxmVertexStream {
            stride: VERTEX_BYTES,
            indexSource: u16::try_from(SCE_GXM_INDEX_SOURCE_INDEX_16BIT).unwrap_or(0),
        };
        let blend = alpha_over();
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
        // SAFETY: as above; the vertex header is the registered vertex GXP.
        check("sceGxmShaderPatcherCreateFragmentProgram", unsafe {
            sceGxmShaderPatcherCreateFragmentProgram(
                self.patcher,
                programs.ids[1],
                SCE_GXM_OUTPUT_REGISTER_FORMAT_UCHAR4,
                SCE_GXM_MULTISAMPLE_NONE,
                &raw const blend,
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
        block.write(0, rgba)?;
        let texture = linear_texture(block.base(), TexelFormat::A8B8G8R8, width, height)?;
        self.drawables.push(block);
        self.textures.push(texture);
        Ok(TextureId(self.textures.len() - 1))
    }

    /// Points a texture at a decoder frame, sampled through the hardware's YUV-to-RGB conversion
    /// (`YVU420P2_CSC1`) with bilinear filtering. Pass the texture back in to re-point it at each new frame.
    ///
    /// # Errors
    /// [`Error::Invalid`] for an id from another renderer, or the failing SCE call.
    pub fn movie_texture(
        &mut self,
        texture: Option<TextureId>,
        frame: &VideoFrame,
    ) -> Result<TextureId, Error> {
        let initialised = movie_texture(frame)?;
        let Some(TextureId(index)) = texture else {
            self.textures.push(initialised);
            return Ok(TextureId(self.textures.len() - 1));
        };
        *self
            .textures
            .get_mut(index)
            .ok_or(Error::Invalid("unknown texture"))? = initialised;
        Ok(TextureId(index))
    }

    /// Takes `memory` and makes one texture per `(offset, width, height, format)` in it, from byte `offset`:
    /// `width` x `height` texels with rows packed, or for a block-compressed format the swizzled blocks of the
    /// [`TexelFormat::stored_size`] texture. Sampled like [`Renderer::texture`].
    ///
    /// # Errors
    /// [`Error::Invalid`] when a texture overruns the memory, is not 16-byte aligned or, laid out linearly, its
    /// width is not a multiple of 8 (a linear texture's row stride), or the failing SCE call.
    pub fn textures_in(
        &mut self,
        mut memory: TextureMemory,
        layouts: &[(usize, u32, u32, TexelFormat)],
    ) -> Result<Vec<TextureId>, Error> {
        let size = memory.block.size();
        let base = memory.bytes().as_mut_ptr();
        let mut ids = Vec::with_capacity(layouts.len());
        for &(offset, width, height, format) in layouts {
            let (width, height) = format.stored_size(width, height);
            let bytes = format.bytes(width, height);
            if offset.checked_add(bytes).is_none_or(|end| end > size) {
                return Err(Error::Invalid("texture overruns its memory"));
            }
            let swizzled = format.is_swizzled();
            if !offset.is_multiple_of(16) || (!swizzled && !width.is_multiple_of(8)) {
                return Err(Error::Invalid("texture misaligned"));
            }
            // SAFETY: `offset` + `bytes` lies within the block, checked above.
            let texels = unsafe { base.add(offset) }.cast();
            let texture = if swizzled {
                swizzled_texture(texels, format, width, height)?
            } else {
                linear_texture(texels, format, width, height)?
            };
            self.textures.push(texture);
            ids.push(TextureId(self.textures.len() - 1));
        }
        self.drawables.push(memory.block);
        Ok(ids)
    }

    /// Samples `texture` with `filter` both ways and between its first `levels` mip levels, which follow level 0 in
    /// its memory, each half the last's size; one level turns mip filtering off.
    ///
    /// # Errors
    /// [`Error::Invalid`] for an id from another renderer, or the failing SCE call.
    pub fn sample(&mut self, texture: TextureId, filter: Filter, levels: u32) -> Result<(), Error> {
        let texture = self
            .textures
            .get_mut(texture.0)
            .ok_or(Error::Invalid("unknown texture"))?;
        set_sampler(texture, filter)?;
        set_levels(texture, levels)
    }

    /// Draws a frame like [`Renderer::frame`] from an idle GPU and display queue, and returns the microseconds spent
    /// recording it and then waiting for the GPU to finish it: the second is the frame's GPU time plus the
    /// submission latency.
    ///
    /// # Errors
    /// As [`Renderer::frame`].
    pub fn timed_frame(
        &mut self,
        programs: ProgramsId,
        draws: &[(QuadId, TextureId)],
    ) -> Result<(u64, u64), Error> {
        self.wait_idle();
        let started = crate::process_time_us();
        self.scene(programs, draws, true)?;
        let recorded = crate::process_time_us();
        self.wait_gpu();
        Ok((recorded - started, crate::process_time_us() - recorded))
    }

    /// Waits for the GPU to finish what was submitted and returns the microseconds waited.
    #[must_use]
    pub fn wait_gpu_us(&self) -> u64 {
        let started = crate::process_time_us();
        self.wait_gpu();
        crate::process_time_us() - started
    }

    /// Waits for the GPU, then frees every texture and quad; their ids become invalid.
    pub fn release(&mut self) {
        self.wait_idle();
        self.textures.clear();
        self.quads.clear();
        self.vertices_used = 0;
        self.drawables.clear();
    }

    /// Uploads a quad as a four-vertex triangle strip of (x, y, u, v), x and y in normalised device coordinates.
    ///
    /// # Errors
    /// [`Error::Invalid`] when the renderer holds `MAX_QUADS` quads already.
    pub fn quad(&mut self, vertices: &[[f32; 4]; 4]) -> Result<QuadId, Error> {
        let offset = self.vertices_used;
        self.vertices
            .write(offset, &quad_bytes(vertices))
            .map_err(|_| Error::Invalid("more quads than the vertex block holds"))?;
        self.vertices_used += QUAD_BYTES;
        // SAFETY: `offset` lies within the block, checked by the write above.
        let base = unsafe { self.vertices.base().cast::<u8>().add(offset) };
        self.quads.push(base.cast_const().cast());
        Ok(QuadId(self.quads.len() - 1))
    }

    /// Uploads a quad like [`Renderer::quad`], into a memory block of its own: the layout every quad had before
    /// the shared vertex block, kept for [`Renderer::draw_probe`].
    fn quad_in_own_block(&mut self, vertices: &[[f32; 4]; 4]) -> Result<QuadId, Error> {
        let mut block = GpuBlock::new(Kind::Uncached, QUAD_BYTES, Mapping::Read)?;
        block.write(0, &quad_bytes(vertices))?;
        self.quads.push(block.base().cast_const());
        self.drawables.push(block);
        Ok(QuadId(self.quads.len() - 1))
    }

    /// Draws `PROBE_QUADS` copies of an 8x8 white quad in the top-left corner under `probe`'s draw state, as one
    /// frame, then releases them like [`Renderer::release`]. The first failing call's error comes back, so a plan
    /// can run every variant and see which state the hardware refuses.
    ///
    /// # Errors
    /// The failing SCE call.
    pub fn draw_probe(&mut self, programs: ProgramsId, probe: &DrawProbe) -> Result<(), Error> {
        let drawn = self.probe_frame(programs, probe);
        self.release();
        drawn
    }

    fn probe_frame(&mut self, programs: ProgramsId, probe: &DrawProbe) -> Result<(), Error> {
        const SIDE: u32 = 8;
        let rgba = [255_u8; (SIDE * SIDE * 4) as usize];
        let (kind, mapping) = if probe.vita2d_texture {
            (Kind::Cdram, Mapping::ReadWrite)
        } else {
            (Kind::Uncached, Mapping::Read)
        };
        let mut block = GpuBlock::new(kind, rgba.len(), mapping)?;
        block.write(0, &rgba)?;
        // SAFETY: SceGxmTexture is plain words; sceGxmTextureInitLinear fills it before use.
        let mut texture: SceGxmTexture = unsafe { core::mem::zeroed() };
        // SAFETY: the block holds SIDE x SIDE A8B8G8R8 texels and stays mapped until `release`.
        check("sceGxmTextureInitLinear", unsafe {
            sceGxmTextureInitLinear(
                &raw mut texture,
                block.base(),
                SCE_GXM_TEXTURE_FORMAT_A8B8G8R8,
                SIDE,
                SIDE,
                probe.mip_count,
            )
        })?;
        self.drawables.push(block);
        if !probe.vita2d_texture {
            set_sampler(&mut texture, probe.filter)?;
        }
        self.textures.push(texture);
        let texture = TextureId(self.textures.len() - 1);
        #[expect(
            clippy::cast_precision_loss,
            reason = "the screen size is far below 2^24"
        )]
        let (right, bottom) = (
            (SIDE * 2) as f32 / WIDTH as f32 - 1.0,
            1.0 - (SIDE * 2) as f32 / HEIGHT as f32,
        );
        let vertices = [
            [-1.0, 1.0, 0.0, 0.0],
            [-1.0, bottom, 0.0, 1.0],
            [right, 1.0, 1.0, 0.0],
            [right, bottom, 1.0, 1.0],
        ];
        let mut draws = Vec::with_capacity(PROBE_QUADS);
        for _ in 0..PROBE_QUADS {
            let quad = if probe.shared_vertices {
                self.quad(&vertices)?
            } else {
                self.quad_in_own_block(&vertices)?
            };
            draws.push((quad, texture));
        }
        self.scene(programs, &draws, probe.depth_stencil)?;
        self.wait_idle();
        Ok(())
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
        self.scene(programs, draws, true)
    }

    fn scene(
        &mut self,
        programs: ProgramsId,
        draws: &[(QuadId, TextureId)],
        depth_stencil: bool,
    ) -> Result<(), Error> {
        let depth_stencil: *const SceGxmDepthStencilSurface = if depth_stencil {
            &raw const self.depth_stencil
        } else {
            core::ptr::null()
        };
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
                depth_stencil,
            )
        })?;
        let scene_drawn = self.draw(programs, draws);
        // SAFETY: a scene is open on this context; null notifications mean "none".
        let scene_ended = check("sceGxmEndScene", unsafe {
            sceGxmEndScene(self.context, core::ptr::null(), core::ptr::null())
        });
        scene_drawn?;
        scene_ended?;
        self.queue(back)
    }

    /// Queues display buffer `back` for display. While a common dialog is open ([`Renderer::set_dialog`]), the dialog
    /// first draws itself over the buffer, as the system asks of every frame it is up.
    fn queue(&mut self, back: usize) -> Result<(), Error> {
        if self.dialog {
            // SAFETY: plain data; all zero is valid, and the reserved bytes must be zero.
            let mut update: SceCommonDialogUpdateParam = unsafe { core::mem::zeroed() };
            update.renderTarget.depthSurfaceData = self.depth_stencil.depthData;
            update.renderTarget.colorSurfaceData = self.blocks[back].base();
            update.renderTarget.surfaceType = SCE_GXM_COLOR_SURFACE_LINEAR;
            update.renderTarget.colorFormat = SCE_GXM_COLOR_FORMAT_A8B8G8R8;
            update.renderTarget.width = WIDTH;
            update.renderTarget.height = HEIGHT;
            update.renderTarget.strideInPixels = PITCH;
            update.displaySyncObject = self.syncs[back];
            // SAFETY: the surface and the sync object are the back buffer's, live for the renderer's life.
            check("sceCommonDialogUpdate", unsafe {
                sceCommonDialogUpdate(&raw const update)
            })?;
        }
        let data = DisplayData {
            base: self.blocks[back].base(),
        };
        // SAFETY: both sync objects are live; GXM copies `data` before returning.
        check("sceGxmDisplayQueueAddEntry", unsafe {
            sceGxmDisplayQueueAddEntry(
                self.syncs[self.front],
                self.syncs[back],
                (&raw const data).cast(),
            )
        })?;
        self.front = back;
        Ok(())
    }

    /// While `open`, each frame queued for display first takes a common dialog, such as [`crate::Keyboard`], over it.
    pub const fn set_dialog(&mut self, open: bool) {
        self.dialog = open;
    }

    /// Maps normalised device coordinates onto the whole display, with no culling and no depth test.
    fn set_viewport(&self) {
        let half_width = f32::from(u16::try_from(WIDTH / 2).unwrap_or(0));
        let half_height = f32::from(u16::try_from(HEIGHT / 2).unwrap_or(0));
        // SAFETY: a scene is open on this live context.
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
            sceGxmSetCullMode(self.context, SCE_GXM_CULL_NONE);
            sceGxmSetFrontDepthFunc(self.context, SCE_GXM_DEPTH_FUNC_ALWAYS);
        }
    }

    fn draw(&self, programs: &Programs, draws: &[(QuadId, TextureId)]) -> Result<(), Error> {
        self.set_viewport();
        // SAFETY: a scene is open on this live context, and an id is only handed out once both programs exist.
        unsafe {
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
                        SCE_GXM_PRIMITIVE_TRIANGLE_STRIP,
                        SCE_GXM_INDEX_FORMAT_U16,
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
        self.wait_gpu();
        wait_display();
    }

    fn wait_gpu(&self) {
        // SAFETY: the context is live; the call only blocks until the GPU drains.
        unsafe { sceGxmFinish(self.context) };
    }
}

fn wait_display() {
    // SAFETY: the call only blocks until the display queue drains.
    unsafe { sceGxmDisplayQueueFinish() };
}

impl Drop for Renderer {
    fn drop(&mut self) {
        if !self.context.is_null() {
            self.wait_idle();
        }
        self.release_draw_list();
        crate::memory::give_back_texture_blocks();
        // SAFETY: each object is destroyed once, after the GPU is idle and before the memory it uses, and
        // GXM terminates last. Null handles are those `new` never created.
        unsafe {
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
        self.drawables.clear();
        self.blocks.clear();
        // SAFETY: nothing GXM created is left.
        unsafe { sceGxmTerminate() };
    }
}

/// A linear texture over `base`, sampled with point filtering and clamped edges.
fn linear_texture(
    base: *mut c_void,
    format: TexelFormat,
    width: u32,
    height: u32,
) -> Result<SceGxmTexture, Error> {
    if format.is_swizzled() {
        return Err(Error::Invalid(
            "block-compressed and swizzled formats need a swizzled texture",
        ));
    }
    // SAFETY: SceGxmTexture is plain words; sceGxmTextureInitLinear fills it before use.
    let mut texture: SceGxmTexture = unsafe { core::mem::zeroed() };
    // SAFETY: the caller's memory holds width x height texels of `format` and stays mapped while the texture is used.
    check("sceGxmTextureInitLinear", unsafe {
        sceGxmTextureInitLinear(&raw mut texture, base, format.gxm(), width, height, 0)
    })?;
    set_sampler(&mut texture, Filter::Point)?;
    Ok(texture)
}

/// A swizzled texture over `base`, sampled with point filtering and clamped edges. `width` and `height` are powers
/// of two.
fn swizzled_texture(
    base: *mut c_void,
    format: TexelFormat,
    width: u32,
    height: u32,
) -> Result<SceGxmTexture, Error> {
    // SAFETY: SceGxmTexture is plain words; sceGxmTextureInitSwizzled fills it before use.
    let mut texture: SceGxmTexture = unsafe { core::mem::zeroed() };
    // SAFETY: the caller's memory holds width x height swizzled texels of `format` and stays mapped while the
    // texture is used.
    check("sceGxmTextureInitSwizzled", unsafe {
        sceGxmTextureInitSwizzled(&raw mut texture, base, format.gxm(), width, height, 0)
    })?;
    set_sampler(&mut texture, Filter::Point)?;
    Ok(texture)
}

/// Sets `filter` both ways and clamped edges on an initialised texture.
/// A texture over decoder frame `frame`, sampled through the hardware's YUV-to-RGB conversion (`YVU420P2_CSC1`)
/// with bilinear filtering, at the frame's padded size: the chroma plane follows the padded luma plane. CSC1 is BT.709
/// video range, the PC's matrix once the installer's encode (`H264_ARGS`) has mapped the levels into video range.
fn movie_texture(frame: &VideoFrame) -> Result<SceGxmTexture, Error> {
    // SAFETY: SceGxmTexture is plain words; sceGxmTextureInitLinear fills it before use.
    let mut texture: SceGxmTexture = unsafe { core::mem::zeroed() };
    // SAFETY: the decoder frame is padded NV12 of this size in phycont memory mapped for GPU reads, and stays
    // valid until the take after next (`VideoFrame`).
    check("sceGxmTextureInitLinear", unsafe {
        sceGxmTextureInitLinear(
            &raw mut texture,
            frame.data.cast_const().cast(),
            SCE_GXM_TEXTURE_FORMAT_YVU420P2_CSC1,
            frame.padded_width(),
            frame.padded_height(),
            0,
        )
    })?;
    set_sampler(&mut texture, Filter::Linear)?;
    Ok(texture)
}

/// Adds `eighths` of a level to the level of detail `texture` is sampled at.
fn set_bias(texture: &mut SceGxmTexture, eighths: i8) -> Result<(), Error> {
    /// The register's value for no bias; one step is an eighth of a level.
    const NO_BIAS: u32 = 31;
    // SAFETY: `texture` is an initialised texture borrowed mutably for the call.
    check("sceGxmTextureSetLodBias", unsafe {
        sceGxmTextureSetLodBias(texture, NO_BIAS.saturating_add_signed(eighths.into()))
    })?;
    Ok(())
}

/// Samples `texture` between its first `levels` mip levels, which follow level 0 in its memory, each half the last's
/// size; one level turns mip filtering off.
fn set_levels(texture: &mut SceGxmTexture, levels: u32) -> Result<(), Error> {
    let mip_filter = if levels > 1 {
        SCE_GXM_TEXTURE_MIP_FILTER_ENABLED
    } else {
        SCE_GXM_TEXTURE_MIP_FILTER_DISABLED
    };
    let texture: *mut SceGxmTexture = texture;
    // SAFETY: `texture` is an initialised texture borrowed mutably for the calls.
    unsafe {
        check(
            "sceGxmTextureSetMipmapCount",
            sceGxmTextureSetMipmapCount(texture, levels),
        )?;
        check(
            "sceGxmTextureSetMipFilter",
            sceGxmTextureSetMipFilter(texture, mip_filter),
        )?;
    }
    Ok(())
}

fn set_sampler(texture: &mut SceGxmTexture, filter: Filter) -> Result<(), Error> {
    let filter = match filter {
        Filter::Point => SCE_GXM_TEXTURE_FILTER_POINT,
        Filter::Linear => SCE_GXM_TEXTURE_FILTER_LINEAR,
    };
    let texture: *mut SceGxmTexture = texture;
    // SAFETY: `texture` is an initialised texture borrowed mutably for the call.
    unsafe {
        check(
            "sceGxmTextureSetMinFilter",
            sceGxmTextureSetMinFilter(texture, filter),
        )?;
        check(
            "sceGxmTextureSetMagFilter",
            sceGxmTextureSetMagFilter(texture, filter),
        )?;
        check(
            "sceGxmTextureSetUAddrMode",
            sceGxmTextureSetUAddrMode(texture, SCE_GXM_TEXTURE_ADDR_CLAMP),
        )?;
        check(
            "sceGxmTextureSetVAddrMode",
            sceGxmTextureSetVAddrMode(texture, SCE_GXM_TEXTURE_ADDR_CLAMP),
        )?;
    }
    Ok(())
}

fn quad_bytes(vertices: &[[f32; 4]; 4]) -> Vec<u8> {
    vertices
        .iter()
        .flatten()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

/// The vblank count (`sceDisplayGetVcount`) at which the last flip became visible.
static FLIPPED_AT: AtomicI32 = AtomicI32::new(i32::MIN);

/// The vblank count at which the last flip became visible: the display queue has shown every frame submitted before the
/// last `submit`.
#[must_use]
pub fn flipped_at() -> i32 {
    FLIPPED_AT.load(Ordering::Relaxed)
}

/// Flips the display to the buffer in `data`, a `DisplayData`, on the display queue's thread, no sooner than two vblanks
/// after the last flip.
///
/// The display runs at 59.94 Hz and the frames at 30.00: a flip at the first vblank after each frame left some frames up
/// for one vblank and others for three wherever the two drifted past each other. Two vblanks a flip keeps them even; the
/// frame loop's clock steps a frame without drawing it when the display falls half a frame behind.
unsafe extern "C" fn display_callback(data: *const c_void) {
    // SAFETY: GXM passes the DisplayData copied by sceGxmDisplayQueueAddEntry.
    let base = unsafe { (*data.cast::<DisplayData>()).base };
    let frame = SceDisplayFrameBuf {
        size: u32::try_from(size_of::<SceDisplayFrameBuf>()).unwrap_or(0),
        base,
        pitch: PITCH,
        pixelformat: SCE_DISPLAY_PIXELFORMAT_A8B8G8R8,
        width: WIDTH,
        height: HEIGHT,
    };
    // SAFETY: `frame` describes a display buffer the renderer keeps mapped until the queue drains.
    unsafe {
        if sceDisplayGetVcount() == FLIPPED_AT.load(Ordering::Relaxed) {
            sceDisplayWaitVblankStart();
        }
        sceDisplaySetFrameBuf(&raw const frame, SCE_DISPLAY_SETBUF_NEXTFRAME);
        sceDisplayWaitVblankStart();
        FLIPPED_AT.store(sceDisplayGetVcount(), Ordering::Relaxed);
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
fn checked_program(program: &[u32]) -> Result<*const SceGxmProgram, Error> {
    const HEADER_BYTES: usize = 0x20;
    let available = size_of_val(program);
    if available < HEADER_BYTES {
        return Err(Error::Invalid("GXP shorter than its header"));
    }
    let header = program.as_ptr().cast::<SceGxmProgram>();
    // SAFETY: at least a header's worth of bytes is readable at `header`.
    check("sceGxmProgramCheck", unsafe { sceGxmProgramCheck(header) })?;
    // SAFETY: the header passed sceGxmProgramCheck.
    let size = unsafe { sceGxmProgramGetSize(header) } as usize;
    if size > available {
        return Err(Error::Invalid("GXP claims more bytes than it has"));
    }
    Ok(header)
}

fn resource_index(program: *const SceGxmProgram, name: &core::ffi::CStr) -> Result<u16, Error> {
    // SAFETY: `program` is a checked, registered GXP and `name` is NUL-terminated.
    let parameter = unsafe { sceGxmProgramFindParameterByName(program, name.as_ptr()) };
    if parameter.is_null() {
        return Err(Error::Invalid("a GXP lacks aPosition, aTexcoord or tex"));
    }
    // SAFETY: `parameter` belongs to `program`.
    let index = unsafe { sceGxmProgramParameterGetResourceIndex(parameter) };
    u16::try_from(index).map_err(|_| Error::Invalid("resource index over 16 bits"))
}

/// Every channel written, colour = src * `src_alpha` + dst * (1 - `src_alpha`), alpha = src + dst * (1 - `src_alpha`).
fn alpha_over() -> SceGxmBlendInfo {
    let nibble = |value: u32| u8::try_from(value).unwrap_or(0);
    SceGxmBlendInfo {
        colorMask: nibble(SCE_GXM_COLOR_MASK_ALL),
        _bitfield_align_1: [],
        _bitfield_1: SceGxmBlendInfo::new_bitfield_1(
            nibble(SCE_GXM_BLEND_FUNC_ADD),
            nibble(SCE_GXM_BLEND_FUNC_ADD),
            nibble(SCE_GXM_BLEND_FACTOR_SRC_ALPHA),
            nibble(SCE_GXM_BLEND_FACTOR_ONE_MINUS_SRC_ALPHA),
            nibble(SCE_GXM_BLEND_FACTOR_ONE),
            nibble(SCE_GXM_BLEND_FACTOR_ONE_MINUS_SRC_ALPHA),
        ),
    }
}

fn size_u32(size: usize) -> Result<u32, Error> {
    u32::try_from(size).map_err(|_| Error::Invalid("buffer over 4 GiB"))
}
