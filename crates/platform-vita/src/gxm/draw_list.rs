//! [`gfx::Renderer`] on the GXM renderer: draw lists into the display buffers and capture slots.
//!
//! The programs are Sony's compiler's output (`tools/build-shaders-vita3k.sh`): open-shacccg refuses a varying
//! beyond the texture coordinate and any arithmetic on a sampled texel.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use vitasdk_sys::{
    SCE_GXM_BLEND_FACTOR_ONE, SCE_GXM_BLEND_FACTOR_ONE_MINUS_DST_COLOR,
    SCE_GXM_BLEND_FACTOR_ONE_MINUS_SRC_ALPHA, SCE_GXM_BLEND_FACTOR_ONE_MINUS_SRC_COLOR,
    SCE_GXM_BLEND_FACTOR_SRC_ALPHA, SCE_GXM_BLEND_FACTOR_ZERO, SCE_GXM_BLEND_FUNC_ADD,
    SCE_GXM_COLOR_FORMAT_A8B8G8R8, SCE_GXM_COLOR_MASK_A, SCE_GXM_COLOR_MASK_B,
    SCE_GXM_COLOR_MASK_G, SCE_GXM_COLOR_MASK_R, SCE_GXM_COLOR_SURFACE_LINEAR,
    SCE_GXM_COLOR_SURFACE_SCALE_NONE, SCE_GXM_COLOR_SURFACE_SWIZZLED, SCE_GXM_INDEX_FORMAT_U16,
    SCE_GXM_INDEX_SOURCE_INDEX_16BIT, SCE_GXM_MULTISAMPLE_NONE,
    SCE_GXM_OUTPUT_REGISTER_FORMAT_UCHAR4, SCE_GXM_OUTPUT_REGISTER_SIZE_32BIT,
    SCE_GXM_PRIMITIVE_TRIANGLES, SceGxmBlendInfo, SceGxmColorSurface, SceGxmFragmentProgram,
    SceGxmProgram, SceGxmRenderTarget, SceGxmRenderTargetParams, SceGxmShaderPatcherId,
    SceGxmSyncObject, SceGxmTexture, SceGxmVertexAttribute, SceGxmVertexProgram,
    SceGxmVertexStream, sceGxmBeginScene, sceGxmColorSurfaceInit, sceGxmCreateRenderTarget,
    sceGxmDestroyRenderTarget, sceGxmDraw, sceGxmEndScene, sceGxmSetFragmentProgram,
    sceGxmSetFragmentTexture, sceGxmSetVertexProgram, sceGxmSetVertexStream,
    sceGxmShaderPatcherCreateFragmentProgram, sceGxmShaderPatcherCreateVertexProgram,
    sceGxmShaderPatcherRegisterProgram, sceGxmShaderPatcherReleaseFragmentProgram,
    sceGxmShaderPatcherReleaseVertexProgram, sceGxmShaderPatcherUnregisterProgram,
    sceGxmTextureGetData, sceGxmTextureGetHeight, sceGxmTextureGetWidth,
};

use super::{
    BUFFERS, EarlyFree, FRAME_BYTES, Filter, FreedKind, HEIGHT, PITCH, Renderer, Submits,
    TexelFormat, TextureMemory, UID_INVALID, WIDTH, alpha_over, checked_program, linear_texture,
    movie_texture, resource_index, set_bias, set_levels, set_sampler, swizzled_texture, to_words,
    wait_display,
};
use crate::memory::{GpuBlock, Kind, Mapping, Patience, UNCACHED_BLOCK};
use crate::movie::VideoFrame;
use crate::{Error, check};
use gfx::{Blend, CaptureSlot, DrawList, Program, Quad, Source, Target, TextureId};
use texture_memory::IdTable;

const VERTEX_GXP: &[u8] = include_bytes!("../../../vita-app/shaders/shacccg/gfx_v.gxp");
const TEXTURE_GXP: &[u8] = include_bytes!("../../../vita-app/shaders/shacccg/gfx_texture_f.gxp");
const MASK_GXP: &[u8] = include_bytes!("../../../vita-app/shaders/shacccg/gfx_mask_f.gxp");
const MASK_WEIGHT_GXP: &[u8] =
    include_bytes!("../../../vita-app/shaders/shacccg/gfx_mask_weight_f.gxp");
const RED_ALPHA_GXP: &[u8] =
    include_bytes!("../../../vita-app/shaders/shacccg/gfx_red_alpha_f.gxp");
const PREMULTIPLIED_GXP: &[u8] =
    include_bytes!("../../../vita-app/shaders/shacccg/gfx_premultiplied_f.gxp");
const FILTERED_GXP: &[u8] = include_bytes!("../../../vita-app/shaders/shacccg/gfx_filtered_f.gxp");
const SHADE_VERTEX_GXP: &[u8] = include_bytes!("../../../vita-app/shaders/shacccg/gfx_shade_v.gxp");
const SHADE_GXP: &[u8] = include_bytes!("../../../vita-app/shaders/shacccg/gfx_shade_f.gxp");
/// x, y in normalised device coordinates, u, v, colour r, g, b, a, and the program parameter: as render-wgpu.
const VERTEX_FLOATS: usize = 9;
/// [`DrawListState::gxp`]'s index of the shade's vertex program.
const SHADE_VERTEX: usize = 8;
const QUAD_BYTES: usize = 4 * VERTEX_FLOATS * 4;
/// Vertex memory for this many quads a frame: a full novel page of edged text is about 2,700 (nine per glyph).
/// Its vertices stay within the 16-bit indices' reach.
const MAX_QUADS: usize = 8192;
const _: () = assert!(MAX_QUADS * 4 <= 1 << 16);
const WHITE_SIDE: u32 = 8;

/// Which fragment program a quad uses, and the blend its patched program was built with.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Fragment {
    Texture,
    Mask,
    RedAsAlpha,
    Premultiplied,
    MaskWeight,
    Filtered,
    Shade,
}

/// How a patched fragment program blends: one of [`Blend`], or the opaque write that clears a target.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Write {
    Blend(Blend),
    Opaque,
}

/// One capture slot: a display-sized colour surface in video memory, its own render target, and a texture over
/// the same memory.
struct Capture {
    surface: SceGxmColorSurface,
    target: *mut SceGxmRenderTarget,
    texture: SceGxmTexture,
    memory: GpuBlock,
}

/// Where a texture's texels lie.
enum Backing {
    Own {
        memory: GpuBlock,
    },
    /// An index into [`DrawListState::shared`].
    Shared(usize),
    /// A movie's decoder frame, which the movie's player owns.
    Movie,
}

/// A texture, where its texels lie, and the last submit that sampled it.
struct Entry {
    texture: SceGxmTexture,
    backing: Backing,
    /// The stored texels' format and mip levels, which a bake reads; `None` for the white and movie textures.
    layout: Option<(TexelFormat, u32)>,
    /// [`DrawListState::submits`] when a draw list last sampled the texture; 0 for never.
    drawn: u64,
}

/// What the draw-list renderer adds to [`Renderer`], made on its first use.
pub(super) struct DrawListState {
    /// The GXP words stay alive while the patcher holds them registered: vertex first, then one per [`Fragment`],
    /// then the shade's vertex program.
    gxp: Vec<Vec<u32>>,
    ids: Vec<SceGxmShaderPatcherId>,
    vertex: *mut SceGxmVertexProgram,
    /// [`Fragment::Shade`]'s vertex program, which makes its four taps.
    shade_vertex: *mut SceGxmVertexProgram,
    fragments: HashMap<(Fragment, Write), *mut SceGxmFragmentProgram>,
    /// The sampler unit of `tex` in each fragment program.
    units: HashMap<Fragment, u32>,
    /// The sampler unit of `table`, col's table, in [`Fragment::Filtered`].
    table_unit: u32,
    /// Each filter's table (`gfx::Filter::table`), 256x1 and point-sampled, made on its first bake.
    tables: HashMap<gfx::Filter, (GpuBlock, SceGxmTexture)>,
    /// Each texture with its memory, the white one first. Ids are never reused.
    textures: IdTable<Entry>,
    /// Each filtered picture's copy, baked as the PC bakes it before its upload, by source texture and filter: a
    /// filtered quad draws its copy through the plain programs, so the filter maps texels before they are blended,
    /// and the filter's arithmetic runs once per texel rather than every frame.
    baked: HashMap<(TextureId, gfx::Filter), TextureId>,
    /// The levels [`gfx::Renderer::bake_ahead`] made, drawn before the next submit's own.
    ahead: Vec<BakeLevel>,
    /// The filtered pictures drawn unfiltered since [`Renderer::take_unbaked`] last ran, for want of their copy's
    /// memory, with the bake's error.
    unbaked: Vec<(TextureId, gfx::Filter, Error)>,
    /// One render target per baked level size, kept for the next bake.
    bake_targets: HashMap<(u32, u32), *mut SceGxmRenderTarget>,
    /// Draw lists submitted so far. `submit` waits for the GPU before it draws, so only the latest may still run.
    submits: u64,
    /// Texture memory [`Renderer::upload_in`] took, with the number of live textures in it; several textures may
    /// lie in one block, and the block is freed with its last texture, its place then reused.
    shared: Vec<Option<(GpuBlock, usize)>>,
    captures: HashMap<CaptureSlot, Capture>,
    /// The save thumbnail's targets, made on the first thumbnail.
    thumb: Vec<Capture>,
    thumb_due: Option<ThumbDue>,
    white: SceGxmTexture,
    vertices: GpuBlock,
    /// The frame's vertex bytes, built here and copied into `vertices` in one write; kept so its capacity is reused.
    staging: Vec<u8>,
    /// Two triangles per quad over consecutive quads' vertices, so one draw covers a run of quads.
    indices: GpuBlock,
}

/// Where a save's thumbnail stands between [`Renderer::request_thumbnail`] and [`Renderer::take_thumbnail`].
#[derive(Clone, Copy)]
enum ThumbDue {
    /// The next submit draws it.
    Asked { width: u32, height: u32 },
    /// Drawn with [`DrawListState::submits`] `submit`; readable once a later submit has waited for the GPU.
    Drawn {
        submit: u64,
        width: u32,
        height: u32,
    },
}

/// What [`Renderer::copy_texels`] reads: a picture's stored texels and its baked copy's, every level of each.
pub struct CopyTexels {
    pub format: TexelFormat,
    pub levels: u32,
    pub width: u32,
    pub height: u32,
    pub picture: Vec<u8>,
    pub copy: Vec<u8>,
}

/// One level of a copy [`Renderer::bake`] makes, drawn in its own scene before the frame's.
struct BakeLevel {
    /// The picture whose level this is: a picture freed before the draw drops its pending levels.
    picture: TextureId,
    /// The picture's level, point-sampled.
    source: SceGxmTexture,
    surface: SceGxmColorSurface,
    target: *mut SceGxmRenderTarget,
    width: u32,
    height: u32,
    filter: gfx::Filter,
}

impl Renderer {
    fn draw_list_state(&mut self) -> Result<&mut DrawListState, Error> {
        if self.draw_list.is_none() {
            let state = self.new_draw_list_state()?;
            self.draw_list = Some(state);
        }
        self.draw_list
            .as_mut()
            .ok_or(Error::Invalid("draw-list state missing"))
    }

    fn new_draw_list_state(&mut self) -> Result<DrawListState, Error> {
        let mut state = DrawListState {
            gxp: [
                VERTEX_GXP,
                TEXTURE_GXP,
                MASK_GXP,
                RED_ALPHA_GXP,
                PREMULTIPLIED_GXP,
                MASK_WEIGHT_GXP,
                FILTERED_GXP,
                SHADE_GXP,
                SHADE_VERTEX_GXP,
            ]
            .map(to_words)
            .into(),
            ids: Vec::new(),
            vertex: core::ptr::null_mut(),
            shade_vertex: core::ptr::null_mut(),
            fragments: HashMap::new(),
            units: HashMap::new(),
            table_unit: 0,
            tables: HashMap::new(),
            textures: IdTable::new(),
            baked: HashMap::new(),
            ahead: Vec::new(),
            unbaked: Vec::new(),
            bake_targets: HashMap::new(),
            submits: 0,
            shared: Vec::new(),
            captures: HashMap::new(),
            thumb: Vec::new(),
            thumb_due: None,
            // SAFETY: SceGxmTexture is plain words; it is initialised below before use.
            white: unsafe { core::mem::zeroed() },
            vertices: GpuBlock::new(Kind::Uncached, MAX_QUADS * QUAD_BYTES, Mapping::Read)?,
            staging: Vec::new(),
            indices: quad_list_indices()?,
        };
        for program in &state.gxp {
            let header = checked_program(program)?;
            let mut id = core::ptr::null_mut();
            // SAFETY: `header` passed sceGxmProgramCheck and lives in `state` until Drop unregisters it.
            check("sceGxmShaderPatcherRegisterProgram", unsafe {
                sceGxmShaderPatcherRegisterProgram(self.patcher, header, &raw mut id)
            })?;
            state.ids.push(id);
        }
        state.vertex = self.vertex_program(
            &state,
            0,
            &[c"aPosition", c"aTexcoord", c"aColour", c"aParameter"],
        )?;
        state.shade_vertex = self.vertex_program(
            &state,
            SHADE_VERTEX,
            &[c"aPosition", c"aTexcoord", c"aColour"],
        )?;
        for (fragment, index) in [
            (Fragment::Texture, 1),
            (Fragment::Mask, 2),
            (Fragment::RedAsAlpha, 3),
            (Fragment::Premultiplied, 4),
            (Fragment::MaskWeight, 5),
            (Fragment::Filtered, 6),
            (Fragment::Shade, 7),
        ] {
            let header = state.gxp[index].as_ptr().cast::<SceGxmProgram>();
            state
                .units
                .insert(fragment, u32::from(resource_index(header, c"tex")?));
        }
        let filtered = state.gxp[6].as_ptr().cast::<SceGxmProgram>();
        state.table_unit = u32::from(resource_index(filtered, c"table")?);
        let mut white = GpuBlock::new(
            Kind::Uncached,
            TexelFormat::A8B8G8R8.bytes(WHITE_SIDE, WHITE_SIDE),
            Mapping::Read,
        )?;
        white.write(0, &[255; (WHITE_SIDE * WHITE_SIDE * 4) as usize])?;
        state.white = linear_texture(white.base(), TexelFormat::A8B8G8R8, WHITE_SIDE, WHITE_SIDE)?;
        state.textures.push(Entry {
            texture: state.white,
            backing: Backing::Own { memory: white },
            layout: None,
            drawn: 0,
        });
        Ok(state)
    }

    /// Patches GXP `index`, a registered vertex program, over the vertex layout's first `attributes`, by name.
    fn vertex_program(
        &self,
        state: &DrawListState,
        index: usize,
        attributes: &[&core::ffi::CStr],
    ) -> Result<*mut SceGxmVertexProgram, Error> {
        let header = state.gxp[index].as_ptr().cast::<SceGxmProgram>();
        let layout = [(0, 2), (8, 2), (16, 4), (32, 1)];
        let attributes = attributes
            .iter()
            .zip(layout)
            .map(|(&name, (offset, components))| {
                Ok(SceGxmVertexAttribute {
                    streamIndex: 0,
                    offset,
                    format: u8::try_from(vitasdk_sys::SCE_GXM_ATTRIBUTE_FORMAT_F32).unwrap_or(0),
                    componentCount: components,
                    regIndex: resource_index(header, name)?,
                })
            })
            .collect::<Result<Vec<_>, Error>>()?;
        let stream = SceGxmVertexStream {
            stride: u16::try_from(VERTEX_FLOATS * 4).unwrap_or(0),
            indexSource: u16::try_from(SCE_GXM_INDEX_SOURCE_INDEX_16BIT).unwrap_or(0),
        };
        let mut program = core::ptr::null_mut();
        // SAFETY: the vertex id is registered, the arrays hold the counts passed, and the out-pointer is valid.
        check("sceGxmShaderPatcherCreateVertexProgram", unsafe {
            sceGxmShaderPatcherCreateVertexProgram(
                self.patcher,
                state.ids[index],
                attributes.as_ptr(),
                u32::try_from(attributes.len()).unwrap_or(0),
                &raw const stream,
                1,
                &raw mut program,
            )
        })?;
        Ok(program)
    }

    fn fragment_program(
        &mut self,
        fragment: Fragment,
        write: Write,
    ) -> Result<*mut SceGxmFragmentProgram, Error> {
        let patcher = self.patcher;
        let state = self.draw_list_state()?;
        if let Some(&program) = state.fragments.get(&(fragment, write)) {
            return Ok(program);
        }
        let index = match fragment {
            Fragment::Texture => 1,
            Fragment::Mask => 2,
            Fragment::RedAsAlpha => 3,
            Fragment::Premultiplied => 4,
            Fragment::MaskWeight => 5,
            Fragment::Filtered => 6,
            Fragment::Shade => 7,
        };
        let vertex = if fragment == Fragment::Shade {
            SHADE_VERTEX
        } else {
            0
        };
        let blend = blend_info(write);
        let mut program = core::ptr::null_mut();
        // SAFETY: the fragment id is registered, the vertex header is the registered vertex GXP, and the
        // out-pointer is valid.
        check("sceGxmShaderPatcherCreateFragmentProgram", unsafe {
            sceGxmShaderPatcherCreateFragmentProgram(
                patcher,
                state.ids[index],
                SCE_GXM_OUTPUT_REGISTER_FORMAT_UCHAR4,
                SCE_GXM_MULTISAMPLE_NONE,
                &raw const blend,
                state.gxp[vertex].as_ptr().cast(),
                &raw mut program,
            )
        })?;
        state.fragments.insert((fragment, write), program);
        Ok(program)
    }

    fn capture(&mut self, slot: CaptureSlot) -> Result<&Capture, Error> {
        let state = self.draw_list_state()?;
        if let std::collections::hash_map::Entry::Vacant(entry) = state.captures.entry(slot) {
            entry.insert(new_capture()?);
        }
        state
            .captures
            .get(&slot)
            .ok_or(Error::Invalid("capture slot missing"))
    }

    fn draw_pass(
        &mut self,
        target: Target,
        quads: &[Quad],
        first_quad: usize,
    ) -> Result<(), Error> {
        let back = (self.front + 1) % BUFFERS;
        let (render_target, sync, surface): (_, *mut SceGxmSyncObject, *const SceGxmColorSurface) =
            match target {
                Target::Display => (
                    self.target,
                    self.syncs[back],
                    &raw const self.surfaces[back],
                ),
                Target::Capture(slot) => {
                    let capture = self.capture(slot)?;
                    (
                        capture.target,
                        core::ptr::null_mut(),
                        &raw const capture.surface,
                    )
                }
            };
        // SAFETY: every handle is live; the surface belongs to the target drawn, and the depth/stencil surface is
        // the renderer's own.
        check("sceGxmBeginScene", unsafe {
            sceGxmBeginScene(
                self.context,
                0,
                render_target,
                core::ptr::null(),
                core::ptr::null_mut(),
                sync,
                surface,
                &raw const self.depth_stencil,
            )
        })?;
        let drawn = self.draw_quads(quads, first_quad);
        // SAFETY: a scene is open on this context; null notifications mean "none".
        let ended = check("sceGxmEndScene", unsafe {
            sceGxmEndScene(self.context, core::ptr::null(), core::ptr::null())
        });
        drawn?;
        ended?;
        if target != Target::Display {
            return Ok(());
        }
        self.queue(back)
    }

    /// Draws the clear quad (the pass's clear colour is in its vertices), then `quads`, whose vertices sit in the vertex
    /// block from quad `first_quad + 1` on. Consecutive quads with the same program, blend, source and bias share one draw.
    /// The clear is skipped when the first quad replaces the whole target, as a shade step's does: it would only be
    /// overwritten, and it costs a full-screen pass (scoreboard row 85).
    fn draw_quads(&mut self, quads: &[Quad], first_quad: usize) -> Result<(), Error> {
        self.set_viewport();
        let full = full_screen([0; 4]).corners;
        let covered = quads
            .first()
            .is_some_and(|quad| quad.blend == Blend::Opaque && quad.corners == full);
        if !covered {
            let clear_program = self.fragment_program(Fragment::Texture, Write::Opaque)?;
            let white = self.draw_list_state()?.white;
            self.draw_run(clear_program, Fragment::Texture, &white, first_quad, 1)?;
        }
        let mut first = first_quad + 1;
        for run in quads.chunk_by(|a, b| {
            a.source == b.source
                && a.blend == b.blend
                && fragment(a.program) == fragment(b.program)
                && a.bias_eighths() == b.bias_eighths()
        }) {
            let quad = &run[0];
            let program =
                self.fragment_program(fragment(quad.program), Write::Blend(quad.blend))?;
            let mut texture = self.source_texture(quad.source)?;
            if quad.bias_eighths() != 0 {
                set_bias(&mut texture, quad.bias_eighths())?;
            }
            self.draw_run(program, fragment(quad.program), &texture, first, run.len())?;
            first += run.len();
        }
        Ok(())
    }

    fn source_texture(&mut self, source: Source) -> Result<SceGxmTexture, Error> {
        match source {
            Source::Texture(TextureId(index)) => {
                let state = self.draw_list_state()?;
                let submits = state.submits;
                let entry = usize::try_from(index)
                    .ok()
                    .and_then(|index| state.textures.get_mut(index + 1))
                    .ok_or(Error::Invalid("unknown texture"))?;
                entry.drawn = submits;
                Ok(entry.texture)
            }
            Source::Capture(slot) => self
                .draw_list_state()?
                .captures
                .get(&slot)
                .map(|capture| capture.texture)
                .ok_or(Error::Invalid("capture slot sampled before it was drawn")),
        }
    }

    fn draw_run(
        &mut self,
        program: *mut SceGxmFragmentProgram,
        fragment: Fragment,
        texture: &SceGxmTexture,
        first_quad: usize,
        quads: usize,
    ) -> Result<(), Error> {
        let context = self.context;
        let state = self.draw_list_state()?;
        let unit = state.units[&fragment];
        let index_count = u32::try_from(quads * 6).map_err(|_| Error::Invalid("run too long"))?;
        // SAFETY: the run's quads lie within the vertex block, checked when their vertices were written.
        let vertices = unsafe {
            state
                .vertices
                .base()
                .cast::<u8>()
                .add(first_quad * QUAD_BYTES)
        };
        // SAFETY: a scene is open on this live context; the programs, vertices, texture and indices live in memory
        // the renderer owns, mapped for GPU reads; the index block covers MAX_QUADS quads.
        unsafe {
            let vertex = if fragment == Fragment::Shade {
                state.shade_vertex
            } else {
                state.vertex
            };
            sceGxmSetVertexProgram(context, vertex);
            sceGxmSetFragmentProgram(context, program);
            check(
                "sceGxmSetVertexStream",
                sceGxmSetVertexStream(context, 0, vertices.cast()),
            )?;
            check(
                "sceGxmSetFragmentTexture",
                sceGxmSetFragmentTexture(context, unit, texture),
            )?;
            check(
                "sceGxmDraw",
                sceGxmDraw(
                    context,
                    SCE_GXM_PRIMITIVE_TRIANGLES,
                    SCE_GXM_INDEX_FORMAT_U16,
                    state.indices.base(),
                    index_count,
                ),
            )?;
        }
        Ok(())
    }
}

impl Renderer {
    /// `quad` as drawn: a filtered quad samples its picture's baked copy through [`Program::Texture`] or
    /// [`Program::Premultiplied`], the copy's levels added to `bakes` on its first draw.
    fn baked(&mut self, quad: &Quad, bakes: &mut Vec<BakeLevel>) -> Result<Quad, Error> {
        let Program::Filtered {
            filter,
            premultiply,
        } = quad.program
        else {
            return Ok(*quad);
        };
        let Source::Texture(picture) = quad.source else {
            return Err(Error::Invalid("a filter on a capture"));
        };
        let known = self
            .draw_list_state()?
            .baked
            .get(&(picture, filter))
            .copied();
        let program = if premultiply {
            Program::Premultiplied
        } else {
            Program::Texture
        };
        let copy = if let Some(copy) = known {
            copy
        } else {
            // Without memory for the copy the picture still shows, unfiltered, and the next frame tries again: the
            // per-frame filter program this replaces cost a 111 MHz GPU every frame the filter showed.
            let copy = match self.bake(picture, filter, bakes) {
                Ok(copy) => copy,
                Err(error) => {
                    self.draw_list_state()?
                        .unbaked
                        .push((picture, filter, error));
                    return Ok(Quad { program, ..*quad });
                }
            };
            self.draw_list_state()?
                .baked
                .insert((picture, filter), copy);
            copy
        };
        Ok(Quad {
            source: Source::Texture(copy),
            program,
            ..*quad
        })
    }

    /// The filtered pictures the submits since the last call drew unfiltered, as no copy could be baked, with why.
    ///
    /// # Errors
    /// When the draw-list state cannot be made.
    pub fn take_unbaked(&mut self) -> Result<Vec<(TextureId, gfx::Filter, Error)>, Error> {
        Ok(std::mem::take(&mut self.draw_list_state()?.unbaked))
    }

    /// The baked copies made so far, by picture and filter.
    ///
    /// # Errors
    /// When the draw-list state cannot be made.
    pub fn copies(&mut self) -> Result<Vec<(TextureId, gfx::Filter)>, Error> {
        Ok(self.draw_list_state()?.baked.keys().copied().collect())
    }

    /// `picture`'s stored texels and its `filter` copy's, every level, with the picture's format, levels and size: a
    /// test run's check of the bake on the host. Read it only once the GPU has finished the bake.
    ///
    /// # Errors
    /// When `picture` has no such copy.
    pub fn copy_texels(
        &mut self,
        picture: TextureId,
        filter: gfx::Filter,
    ) -> Result<CopyTexels, Error> {
        let state = self.draw_list_state()?;
        let copy = *state
            .baked
            .get(&(picture, filter))
            .ok_or(Error::Invalid("no such copy"))?;
        let entry = |id: TextureId| {
            usize::try_from(id.0)
                .ok()
                .and_then(|index| state.textures.get(index + 1))
                .ok_or(Error::Invalid("unknown texture"))
        };
        let (source, copy) = (entry(picture)?, entry(copy)?);
        let (format, levels) = source
            .layout
            .ok_or(Error::Invalid("a texture that cannot be baked"))?;
        // SAFETY: both textures are live textures this renderer initialised.
        let (source_texels, copy_texels, width, height) = unsafe {
            (
                sceGxmTextureGetData(&raw const source.texture).cast::<u8>(),
                sceGxmTextureGetData(&raw const copy.texture).cast::<u8>(),
                sceGxmTextureGetWidth(&raw const source.texture),
                sceGxmTextureGetHeight(&raw const source.texture),
            )
        };
        let swizzled = format.is_swizzled();
        let sum = |format: TexelFormat| -> usize {
            (0..levels)
                .map(|level| {
                    let (width, height) = ((width >> level).max(1), (height >> level).max(1));
                    let rows = if swizzled {
                        width
                    } else {
                        width.next_multiple_of(8)
                    };
                    format.bytes(rows, height)
                })
                .sum()
        };
        // SAFETY: each texture's memory holds its levels, summed as `bake` laid them out.
        let (picture, copy) = unsafe {
            (
                core::slice::from_raw_parts(source_texels, sum(format)).to_vec(),
                core::slice::from_raw_parts(copy_texels, sum(TexelFormat::A8B8G8R8)).to_vec(),
            )
        };
        Ok(CopyTexels {
            format,
            levels,
            width,
            height,
            picture,
            copy,
        })
    }

    /// The bytes `picture`'s baked copy takes ([`Renderer::bake`]); None for a picture that cannot be baked.
    ///
    /// # Errors
    /// When the draw-list state cannot be made.
    pub fn copy_bytes(&mut self, picture: TextureId) -> Result<Option<usize>, Error> {
        let state = self.draw_list_state()?;
        let Some(entry) = usize::try_from(picture.0)
            .ok()
            .and_then(|index| state.textures.get(index + 1))
        else {
            return Ok(None);
        };
        let Some((format, levels)) = entry.layout else {
            return Ok(None);
        };
        // SAFETY: `entry.texture` is a live texture this renderer initialised.
        let (width, height) = unsafe {
            (
                sceGxmTextureGetWidth(&raw const entry.texture),
                sceGxmTextureGetHeight(&raw const entry.texture),
            )
        };
        Ok(Some(copy_bytes(format, levels, width, height)))
    }

    /// Makes `picture`'s copy through `filter`: A8B8G8R8 at the picture's stored size and levels, laid out as
    /// [`copy_format`] says, each level a render target `bakes` draws.
    fn bake(
        &mut self,
        picture: TextureId,
        filter: gfx::Filter,
        bakes: &mut Vec<BakeLevel>,
    ) -> Result<TextureId, Error> {
        let state = self.draw_list_state()?;
        let entry = usize::try_from(picture.0)
            .ok()
            .and_then(|index| state.textures.get(index + 1))
            .ok_or(Error::Invalid("unknown texture"))?;
        let (format, levels) = entry
            .layout
            .ok_or(Error::Invalid("a filter on a texture that cannot be baked"))?;
        // SAFETY: `entry.texture` is a live texture this renderer initialised.
        let (texels, width, height) = unsafe {
            (
                sceGxmTextureGetData(&raw const entry.texture).cast::<u8>(),
                sceGxmTextureGetWidth(&raw const entry.texture),
                sceGxmTextureGetHeight(&raw const entry.texture),
            )
        };
        if width > WIDTH || height > HEIGHT {
            return Err(Error::Invalid("a filtered texture larger than the display"));
        }
        let copy_format = copy_format(format, levels, width, height);
        let kind = if copy_format.is_swizzled() {
            SCE_GXM_COLOR_SURFACE_SWIZZLED
        } else {
            SCE_GXM_COLOR_SURFACE_LINEAR
        };
        let sizes: Vec<(u32, u32)> = (0..levels)
            .map(|level| ((width >> level).max(1), (height >> level).max(1)))
            .collect();
        let bytes = copy_bytes(format, levels, width, height);
        let memory = GpuBlock::texture(bytes, Patience::Ask)?;
        // Queued only once every level is made: a scene drawn after an error would write a block another texture has.
        let mut scenes = Vec::with_capacity(sizes.len());
        let (mut from, mut to) = (0, 0);
        for &(width, height) in &sizes {
            // SAFETY: the picture's levels follow level 0 in its memory, each half the last's size
            // (`sample_levels`); the copy's block holds every level, summed above.
            let (source_texels, copy_texels) = unsafe {
                (
                    texels.add(from).cast(),
                    memory.base().cast::<u8>().add(to).cast(),
                )
            };
            let mut source = if format.is_swizzled() {
                swizzled_texture(source_texels, format, width, height)?
            } else {
                linear_texture(source_texels, format, width, height)?
            };
            set_sampler(&mut source, Filter::Point)?;
            // SAFETY: SceGxmColorSurface is plain words; sceGxmColorSurfaceInit fills it below.
            let mut surface: SceGxmColorSurface = unsafe { core::mem::zeroed() };
            // SAFETY: the surface is writable and the copy's block holds this level's A8B8G8R8 texels at `to`.
            check("sceGxmColorSurfaceInit", unsafe {
                sceGxmColorSurfaceInit(
                    &raw mut surface,
                    SCE_GXM_COLOR_FORMAT_A8B8G8R8,
                    kind,
                    SCE_GXM_COLOR_SURFACE_SCALE_NONE,
                    SCE_GXM_OUTPUT_REGISTER_SIZE_32BIT,
                    width,
                    height,
                    row_texels(copy_format, width),
                    copy_texels,
                )
            })?;
            let target = self.bake_target(width, height)?;
            scenes.push(BakeLevel {
                picture,
                source,
                surface,
                target,
                width,
                height,
                filter,
            });
            from += format.bytes(row_texels(format, width), height);
            to += copy_format.bytes(row_texels(copy_format, width), height);
        }
        let mut texture = if copy_format.is_swizzled() {
            swizzled_texture(memory.base(), copy_format, width, height)?
        } else {
            linear_texture(memory.base(), copy_format, width, height)?
        };
        set_sampler(&mut texture, Filter::Linear)?;
        set_levels(&mut texture, levels)?;
        bakes.append(&mut scenes);
        let state = self.draw_list_state()?;
        state.textures.push(Entry {
            texture,
            backing: Backing::Own { memory },
            layout: Some((copy_format, levels)),
            drawn: 0,
        });
        u32::try_from(state.textures.next_id() - 2)
            .map(TextureId)
            .map_err(|_| Error::Invalid("too many textures"))
    }

    fn bake_target(&mut self, width: u32, height: u32) -> Result<*mut SceGxmRenderTarget, Error> {
        let state = self.draw_list_state()?;
        if let Some(&target) = state.bake_targets.get(&(width, height)) {
            return Ok(target);
        }
        let params = SceGxmRenderTargetParams {
            flags: 0,
            width: u16::try_from(width).unwrap_or(u16::MAX),
            height: u16::try_from(height).unwrap_or(u16::MAX),
            scenesPerFrame: 1,
            multisampleMode: 0,
            multisampleLocations: 0,
            driverMemBlock: UID_INVALID,
        };
        let mut target = core::ptr::null_mut();
        // SAFETY: `params` is valid and the out-pointer is writable.
        check("sceGxmCreateRenderTarget", unsafe {
            sceGxmCreateRenderTarget(&raw const params, &raw mut target)
        })?;
        state.bake_targets.insert((width, height), target);
        Ok(target)
    }

    /// `filter`'s table texture, made on its first use.
    fn table(&mut self, filter: gfx::Filter) -> Result<SceGxmTexture, Error> {
        let state = self.draw_list_state()?;
        if let Some((_, texture)) = state.tables.get(&filter) {
            return Ok(*texture);
        }
        let mut memory = GpuBlock::new(
            Kind::Uncached,
            TexelFormat::A8B8G8R8.bytes(256, 1),
            Mapping::Read,
        )?;
        memory.write(0, filter.table().as_flattened())?;
        let mut texture = linear_texture(memory.base(), TexelFormat::A8B8G8R8, 256, 1)?;
        set_sampler(&mut texture, Filter::Point)?;
        state.tables.insert(filter, (memory, texture));
        Ok(texture)
    }

    /// Records each of `bakes` in its own scene; their quads sit in the vertex block from quad 0 on.
    fn draw_bakes(&mut self, bakes: &[BakeLevel]) -> Result<(), Error> {
        let program = self.fragment_program(Fragment::Filtered, Write::Opaque)?;
        let unit = self.draw_list_state()?.table_unit;
        for (index, bake) in bakes.iter().enumerate() {
            self.source_texture(Source::Texture(bake.picture))?;
            let table = self.table(bake.filter)?;
            // SAFETY: every handle is live; the surface belongs to the target drawn, and the depth/stencil surface is
            // the renderer's own, larger than the target.
            check("sceGxmBeginScene", unsafe {
                sceGxmBeginScene(
                    self.context,
                    0,
                    bake.target,
                    core::ptr::null(),
                    core::ptr::null_mut(),
                    core::ptr::null_mut(),
                    &raw const bake.surface,
                    &raw const self.depth_stencil,
                )
            })?;
            self.set_viewport();
            // SAFETY: a scene is open on this live context, and the table's memory lives in `tables`.
            let table = check("sceGxmSetFragmentTexture", unsafe {
                sceGxmSetFragmentTexture(self.context, unit, &raw const table)
            });
            let drawn = table
                .and_then(|_| self.draw_run(program, Fragment::Filtered, &bake.source, index, 1));
            // SAFETY: a scene is open on this context; null notifications mean "none".
            let ended = check("sceGxmEndScene", unsafe {
                sceGxmEndScene(self.context, core::ptr::null(), core::ptr::null())
            });
            drawn?;
            ended?;
        }
        Ok(())
    }
}

/// The quad that bakes `bake`: its whole target, texel for texel, written as the filter maps it.
fn bake_quad(bake: &BakeLevel) -> Quad {
    let (right, bottom) = (pixels(bake.width), pixels(bake.height));
    Quad {
        source: Source::Texture(TextureId(0)),
        uv: [0.0, 0.0, 1.0, 1.0],
        corners: [[0.0, 0.0], [0.0, bottom], [right, 0.0], [right, bottom]],
        colour: [1.0; 4],
        program: Program::Filtered {
            filter: bake.filter,
            premultiply: false,
        },
        blend: Blend::Opaque,
        pc_texels: None,
    }
}

const fn fragment(program: Program) -> Fragment {
    match program {
        Program::Texture => Fragment::Texture,
        Program::MaskWeight { .. } => Fragment::MaskWeight,
        Program::Mask { .. } => Fragment::Mask,
        Program::RedAsAlpha => Fragment::RedAsAlpha,
        Program::Premultiplied => Fragment::Premultiplied,
        Program::Filtered { .. } => Fragment::Filtered,
        Program::Shade => Fragment::Shade,
    }
}

/// Indices for `MAX_QUADS` quads, each two triangles over its four vertices (top-left, bottom-left, top-right,
/// bottom-right).
fn quad_list_indices() -> Result<GpuBlock, Error> {
    let indices: Vec<u8> = (0..MAX_QUADS)
        .flat_map(|quad| {
            let base = u16::try_from(quad * 4).unwrap_or(u16::MAX);
            [base, base + 1, base + 2, base + 2, base + 1, base + 3]
        })
        .flat_map(u16::to_le_bytes)
        .collect();
    let mut block = GpuBlock::new(Kind::Uncached, indices.len(), Mapping::Read)?;
    block.write(0, &indices)?;
    Ok(block)
}

impl gfx::Renderer for Renderer {
    type Error = Error;

    fn upload(&mut self, width: u32, height: u32, rgba: &[u8]) -> Result<TextureId, Error> {
        let (width_px, height_px) = (width as usize, height as usize);
        if rgba.len() != width_px * height_px * 4 {
            return Err(Error::Invalid("texture bytes do not match its size"));
        }
        // A linear texture's rows are 8 texels apart at least.
        let stride = width.next_multiple_of(8);
        let row_bytes = width_px * 4;
        let mut block =
            GpuBlock::texture(TexelFormat::A8B8G8R8.bytes(stride, height), Patience::Ask)?;
        for (row, texels) in rgba.chunks_exact(row_bytes).enumerate() {
            block.write(row * stride as usize * 4, texels)?;
        }
        let mut texture = linear_texture(block.base(), TexelFormat::A8B8G8R8, width, height)?;
        set_sampler(&mut texture, Filter::Linear)?;
        let state = self.draw_list_state()?;
        state.textures.push(Entry {
            texture,
            backing: Backing::Own { memory: block },
            layout: Some((TexelFormat::A8B8G8R8, 1)),
            drawn: 0,
        });
        u32::try_from(state.textures.next_id() - 2)
            .map(TextureId)
            .map_err(|_| Error::Invalid("too many textures"))
    }

    fn update(&mut self, texture: TextureId, rgba: &[u8]) -> Result<(), Error> {
        let index = usize::try_from(texture.0)
            .ok()
            .and_then(|index| index.checked_add(1))
            .ok_or(Error::Invalid("unknown texture"))?;
        let state = self.draw_list_state()?;
        let in_flight = state
            .textures
            .get(index)
            .is_some_and(|entry| entry.drawn != 0 && entry.drawn == state.submits);
        if in_flight {
            let started = crate::process_time_us();
            self.wait_idle();
            self.updates.waited += 1;
            self.updates.wait_us += crate::process_time_us() - started;
        }
        let started = crate::process_time_us();
        let Entry {
            texture, backing, ..
        } = self
            .draw_list_state()?
            .textures
            .get_mut(index)
            .ok_or(Error::Invalid("unknown texture"))?;
        let Backing::Own { memory: block } = backing else {
            return Err(Error::Invalid(
                "texture shares its memory and cannot be replaced",
            ));
        };
        // SAFETY: `texture` is a live texture this renderer initialised.
        let (width, height) = unsafe {
            (
                sceGxmTextureGetWidth(texture),
                sceGxmTextureGetHeight(texture),
            )
        };
        let row_bytes = width as usize * 4;
        if rgba.len() != row_bytes * height as usize {
            return Err(Error::Invalid("texture bytes do not match its size"));
        }
        let stride = width.next_multiple_of(8) as usize * 4;
        for (row, texels) in rgba.chunks_exact(row_bytes).enumerate() {
            block.write(row * stride, texels)?;
        }
        self.updates.write_us += crate::process_time_us() - started;
        Ok(())
    }

    fn write(
        &mut self,
        texture: TextureId,
        at: [u32; 2],
        size: [u32; 2],
        rgba: &[u8],
    ) -> Result<(), Error> {
        let started = crate::process_time_us();
        let index = usize::try_from(texture.0)
            .ok()
            .and_then(|index| index.checked_add(1))
            .ok_or(Error::Invalid("unknown texture"))?;
        let Entry {
            texture, backing, ..
        } = self
            .draw_list_state()?
            .textures
            .get_mut(index)
            .ok_or(Error::Invalid("unknown texture"))?;
        let Backing::Own { memory: block } = backing else {
            return Err(Error::Invalid(
                "texture shares its memory and cannot be written",
            ));
        };
        // SAFETY: `texture` is a live texture this renderer initialised.
        let (width, height) = unsafe {
            (
                sceGxmTextureGetWidth(texture),
                sceGxmTextureGetHeight(texture),
            )
        };
        let row_bytes = size[0] as usize * 4;
        if at[0] + size[0] > width
            || at[1] + size[1] > height
            || rgba.len() != row_bytes * size[1] as usize
        {
            return Err(Error::Invalid("texels do not match their place"));
        }
        let stride = width.next_multiple_of(8) as usize * 4;
        let start = at[1] as usize * stride + at[0] as usize * 4;
        for (row, texels) in rgba.chunks_exact(row_bytes.max(1)).enumerate() {
            block.write(start + row * stride, texels)?;
        }
        self.updates.write_us += crate::process_time_us() - started;
        Ok(())
    }

    fn bake_ahead(&mut self, texture: TextureId, filter: gfx::Filter) -> Result<(), Error> {
        if self
            .draw_list_state()?
            .baked
            .contains_key(&(texture, filter))
        {
            return Ok(());
        }
        let mut ahead = core::mem::take(&mut self.draw_list_state()?.ahead);
        let copy = self.bake(texture, filter, &mut ahead);
        let state = self.draw_list_state()?;
        state.ahead = ahead;
        state.baked.insert((texture, filter), copy?);
        Ok(())
    }

    fn submit(&mut self, list: &DrawList) -> Result<(), Error> {
        // The GPU may still read the last frame's vertices; this replay waits rather than keeping a ring.
        let started = crate::process_time_us();
        self.wait_gpu();
        let gpu_done = crate::process_time_us();
        wait_display();
        let display_done = crate::process_time_us();
        let mut bakes = core::mem::take(&mut self.draw_list_state()?.ahead);
        let mut passes = Vec::with_capacity(list.passes.len());
        for pass in &list.passes {
            let quads = if pass
                .quads
                .iter()
                .any(|quad| matches!(quad.program, Program::Filtered { .. }))
            {
                Cow::Owned(
                    pass.quads
                        .iter()
                        .map(|quad| self.baked(quad, &mut bakes))
                        .collect::<Result<Vec<_>, _>>()?,
                )
            } else {
                Cow::Borrowed(pass.quads.as_slice())
            };
            passes.push((pass.target, pass.clear, quads));
        }
        let state = self.draw_list_state()?;
        state.submits += 1;
        let quads: usize = passes.iter().map(|(_, _, quads)| quads.len() + 1).sum();
        let bytes = &mut state.staging;
        bytes.clear();
        bytes.reserve((bakes.len() + quads) * QUAD_BYTES);
        for bake in &bakes {
            push_vertex_bytes(bytes, &bake_quad(bake));
        }
        for (_, clear, quads) in &passes {
            push_vertex_bytes(bytes, &full_screen(*clear));
            for quad in quads.iter() {
                push_vertex_bytes(bytes, quad);
            }
        }
        let thumb = match state.thumb_due {
            Some(ThumbDue::Asked { width, height }) => {
                let sizes = thumb_sizes(width, height);
                for &(width, height) in &sizes {
                    push_vertex_bytes(bytes, &thumb_quad(width, height));
                }
                state.thumb_due = Some(ThumbDue::Drawn {
                    submit: state.submits,
                    width,
                    height,
                });
                Some(sizes)
            }
            _ => None,
        };
        state
            .vertices
            .write(0, &state.staging)
            .map_err(|_| Error::Invalid("more quads than the vertex block holds"))?;
        let built = crate::process_time_us();
        // The display buffer the thumbnail scales is the one shown before this list's frame.
        let shown = self.front;
        self.draw_bakes(&bakes)?;
        let mut first = bakes.len();
        for (target, _, quads) in &passes {
            self.draw_pass(*target, quads, first)?;
            first += quads.len() + 1;
        }
        if let Some(sizes) = thumb {
            self.draw_thumbnail(shown, sizes, first)?;
        }
        self.submits = Submits {
            gpu_wait: gpu_done - started,
            display_wait: display_done - gpu_done,
            vertex: built - display_done,
            draw: crate::process_time_us() - built,
        };
        Ok(())
    }

    fn read_frame(&mut self) -> Result<Vec<u8>, Error> {
        let frame = self.finish();
        if frame.len() == FRAME_BYTES {
            Ok(frame)
        } else {
            Err(Error::Invalid("display buffer read short"))
        }
    }
}

impl Renderer {
    /// As [`Renderer::textures_in`], for draw lists: takes `memory` and makes one [`TextureId`] per
    /// `(offset, width, height, format)` in it, sampled bilinearly with clamped edges. A block-compressed texture is
    /// made at its [`TexelFormat::stored_size`], padding included, so a quad must sample only its top-left `width` x
    /// `height` texels. A linear texture's rows lie `width` rounded up to 8 texels apart, as [`gfx::Renderer::upload`]
    /// lays them out.
    ///
    /// # Errors
    /// [`Error::Invalid`] when a texture overruns the memory or is not 16-byte aligned, or the failing SCE call.
    pub fn upload_in(
        &mut self,
        mut memory: TextureMemory,
        layouts: &[(usize, u32, u32, TexelFormat)],
    ) -> Result<Vec<TextureId>, Error> {
        let size = memory.block.size();
        let base = memory.bytes().as_mut_ptr();
        let mut textures = Vec::with_capacity(layouts.len());
        for &(offset, width, height, format) in layouts {
            let (width, height) = format.stored_size(width, height);
            let swizzled = format.is_swizzled();
            let rows = if swizzled {
                width
            } else {
                width.next_multiple_of(8)
            };
            let bytes = format.bytes(rows, height);
            if offset.checked_add(bytes).is_none_or(|end| end > size) {
                return Err(Error::Invalid("texture overruns its memory"));
            }
            if !offset.is_multiple_of(16) {
                return Err(Error::Invalid("texture misaligned"));
            }
            // SAFETY: `offset` + `bytes` lies within the block, checked above.
            let texels = unsafe { base.add(offset) }.cast();
            let mut texture = if swizzled {
                swizzled_texture(texels, format, width, height)?
            } else {
                linear_texture(texels, format, width, height)?
            };
            set_sampler(&mut texture, Filter::Linear)?;
            textures.push((texture, format));
        }
        // Textures enter the state only once every layout succeeded: a texture in the state while `memory` drops
        // on an error would point at freed memory.
        let state = self.draw_list_state()?;
        let first = state.textures.next_id() - 1;
        let ids = (first..first + textures.len())
            .map(|id| u32::try_from(id).map(TextureId))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| Error::Invalid("too many textures"))?;
        let shared = state
            .shared
            .iter()
            .position(Option::is_none)
            .unwrap_or(state.shared.len());
        if shared == state.shared.len() {
            state.shared.push(None);
        }
        for (texture, format) in textures {
            state.textures.push(Entry {
                texture,
                backing: Backing::Shared(shared),
                layout: Some((format, 1)),
                drawn: 0,
            });
        }
        state.shared[shared] = Some((memory.block, ids.len()));
        Ok(ids)
    }

    /// Samples texture `id`, made by [`Renderer::upload_in`], between its first `levels` mip levels, which follow level
    /// 0 in its memory, each half the last's size.
    ///
    /// # Errors
    /// [`Error::Invalid`] for an unknown texture, or the failing SCE call.
    pub fn sample_levels(&mut self, id: TextureId, levels: u32) -> Result<(), Error> {
        let state = self.draw_list_state()?;
        let entry = usize::try_from(id.0)
            .ok()
            .and_then(|index| state.textures.get_mut(index + 1))
            .ok_or(Error::Invalid("unknown texture"))?;
        if let Some((_, count)) = &mut entry.layout {
            *count = levels;
        }
        set_levels(&mut entry.texture, levels)
    }

    /// Re-points swizzled texture `id`, made by [`Renderer::upload_in`], at another `width` x `height` texture of
    /// `format` at `offset` in the same memory: a short movie's frames share one block, and its one texture shows
    /// each frame in turn. The GPU may still read the frame shown before; the block outlives both.
    ///
    /// # Errors
    /// [`Error::Invalid`] for an unknown texture, one of its own memory, a frame that overruns the block or is not
    /// 16-byte aligned, or the failing SCE call.
    pub fn point_in_block(
        &mut self,
        id: TextureId,
        offset: usize,
        width: u32,
        height: u32,
        format: TexelFormat,
    ) -> Result<(), Error> {
        let (width, height) = format.stored_size(width, height);
        let state = self.draw_list_state()?;
        let entry = usize::try_from(id.0)
            .ok()
            .and_then(|index| state.textures.get_mut(index + 1))
            .ok_or(Error::Invalid("unknown texture"))?;
        let Backing::Shared(block) = entry.backing else {
            return Err(Error::Invalid("not a texture in shared memory"));
        };
        let (memory, _) = state
            .shared
            .get(block)
            .and_then(Option::as_ref)
            .ok_or(Error::Invalid("a freed block"))?;
        if offset
            .checked_add(format.bytes(width, height))
            .is_none_or(|end| end > memory.size())
        {
            return Err(Error::Invalid("texture overruns its memory"));
        }
        if !offset.is_multiple_of(16) || !format.is_swizzled() {
            return Err(Error::Invalid("texture misaligned or not swizzled"));
        }
        // SAFETY: `offset` + the texture's bytes lie within the block, checked above.
        let texels = unsafe { memory.base().cast::<u8>().add(offset) }.cast();
        let mut texture = swizzled_texture(texels, format, width, height)?;
        set_sampler(&mut texture, Filter::Linear)?;
        entry.texture = texture;
        entry.layout = Some((format, 1));
        Ok(())
    }

    /// Makes a texture over decoder frame `frame` ([`Renderer::movie_texture`]'s sampling, at the frame's padded size),
    /// or with `texture` re-points that movie texture at it. The frame must stay valid while a submitted draw list
    /// may sample it.
    ///
    /// # Errors
    /// [`Error::Invalid`] for an unknown texture or one that is not a movie's, or the failing SCE call.
    pub fn point_movie(
        &mut self,
        texture: Option<TextureId>,
        frame: &VideoFrame,
    ) -> Result<TextureId, Error> {
        let pointed = movie_texture(frame)?;
        let state = self.draw_list_state()?;
        let Some(id) = texture else {
            state.textures.push(Entry {
                texture: pointed,
                backing: Backing::Movie,
                layout: None,
                drawn: 0,
            });
            return u32::try_from(state.textures.next_id() - 2)
                .map(TextureId)
                .map_err(|_| Error::Invalid("too many textures"));
        };
        let entry = usize::try_from(id.0)
            .ok()
            .and_then(|index| state.textures.get_mut(index + 1))
            .ok_or(Error::Invalid("unknown texture"))?;
        if !matches!(entry.backing, Backing::Movie) {
            return Err(Error::Invalid("not a movie texture"));
        }
        entry.texture = pointed;
        Ok(id)
    }

    /// Frees texture `id`, and its block with the block's last texture. The caller frees it only after a submit that
    /// does not draw it: one the last submit drew is waited for and counted ([`super::Updates::early_frees`]), as the
    /// GPU faults on a block unmapped under it. A later draw list naming `id` fails.
    ///
    /// # Errors
    /// When the draw-list state cannot be made.
    pub fn free(&mut self, id: TextureId) -> Result<(), Error> {
        self.free_all(&[id])
    }

    /// Frees each of `ids` as [`Renderer::free`] does, their copies found in one search: a skip gives up a thousand tiles at
    /// once.
    ///
    /// # Errors
    /// No draw-list state.
    pub fn free_all(&mut self, ids: &[TextureId]) -> Result<(), Error> {
        if ids.is_empty() {
            return Ok(());
        }
        let freed: HashSet<TextureId> = ids.iter().copied().collect();
        let state = self.draw_list_state()?;
        state.ahead.retain(|bake| !freed.contains(&bake.picture));
        let copies: Vec<TextureId> = state
            .baked
            .extract_if(|(source, _), _| freed.contains(source))
            .map(|(_, copy)| copy)
            .collect();
        ids.iter()
            .chain(&copies)
            .try_for_each(|&id| self.free_one(id))
    }

    /// Frees one texture's memory. A copy has no copies of its own.
    fn free_one(&mut self, id: TextureId) -> Result<(), Error> {
        let state = self.draw_list_state()?;
        let in_flight = usize::try_from(id.0)
            .ok()
            .and_then(|index| state.textures.get(index + 1))
            .filter(|entry| entry.drawn != 0 && entry.drawn == state.submits)
            .map(|entry| EarlyFree {
                texture: id,
                // SAFETY: `entry.texture` is a live texture this renderer initialised.
                size: unsafe {
                    [
                        sceGxmTextureGetWidth(&raw const entry.texture),
                        sceGxmTextureGetHeight(&raw const entry.texture),
                    ]
                },
                kind: match entry.backing {
                    Backing::Movie => FreedKind::Movie,
                    Backing::Own { .. } => FreedKind::Copy,
                    Backing::Shared(_) => FreedKind::Picture,
                },
            });
        if let Some(early) = in_flight {
            self.wait_gpu();
            self.updates.early_frees.push(early);
        }
        let state = self.draw_list_state()?;
        let entry = usize::try_from(id.0)
            .ok()
            .and_then(|index| state.textures.take(index + 1));
        let Some(Entry {
            backing: Backing::Shared(block),
            ..
        }) = entry
        else {
            return Ok(());
        };
        let Some(Some((_, live))) = state.shared.get_mut(block) else {
            return Ok(());
        };
        *live -= 1;
        if *live == 0 {
            state.shared[block] = None;
        }
        Ok(())
    }

    /// Swaps what textures `a` and `b` show: each id draws the other's texels from the next submit on, so a picture's
    /// tiles change whole between two frames. Each baked filter copy moves with the texels it was baked from; the id
    /// now showing other texels bakes its copy again on the draw that names it.
    ///
    /// # Errors
    /// [`Error::Invalid`] for an unknown texture, or when the draw-list state cannot be made.
    pub fn swap_textures(&mut self, a: TextureId, b: TextureId) -> Result<(), Error> {
        let state = self.draw_list_state()?;
        let index = |id: TextureId| {
            usize::try_from(id.0)
                .ok()
                .map(|index| index + 1)
                .filter(|&index| state.textures.get(index).is_some())
                .ok_or(Error::Invalid("unknown texture"))
        };
        let (a_index, b_index) = (index(a)?, index(b)?);
        state.textures.swap(a_index, b_index);
        let moved: Vec<((TextureId, gfx::Filter), TextureId)> = state
            .baked
            .extract_if(|&(source, _), _| source == a || source == b)
            .collect();
        for ((source, filter), copy) in moved {
            let source = if source == a { b } else { a };
            state.baked.insert((source, filter), copy);
        }
        Ok(())
    }

    /// Makes capture slots 0 to `count - 1` now, so no frame pays for a render target's creation mid-fade.
    ///
    /// # Errors
    /// The failing SCE call or allocation.
    pub fn make_captures(&mut self, count: u8) -> Result<(), Error> {
        for slot in 0..count {
            self.capture(CaptureSlot(slot))?;
        }
        Ok(())
    }

    /// Asks for the displayed frame scaled on the GPU to `width` x `height` RGBA8, for a save's thumbnail: halved,
    /// halved again in width, each texel one bilinear tap, then scaled bilinearly to the size. Near the box mean
    /// `saves::slot::Thumbnail::scaled` takes ([`thumb_sizes`]), and the frame's 2 MB never reach the CPU.
    /// The next [`Renderer::submit`] draws it after its frame; [`Renderer::take_thumbnail`] reads it once a later submit
    /// has waited for the GPU, so no call waits for the thumbnail. Asked again before it is drawn, it is asked once.
    ///
    /// # Errors
    /// When the draw-list state cannot be made.
    pub fn request_thumbnail(&mut self, width: u32, height: u32) -> Result<(), Error> {
        let state = self.draw_list_state()?;
        state.thumb_due = Some(ThumbDue::Asked { width, height });
        Ok(())
    }

    /// The thumbnail [`Renderer::request_thumbnail`] asked for, rows packed, once the GPU has drawn it; `None` before.
    ///
    /// # Errors
    /// When the draw-list state cannot be made or the thumbnail's target is missing.
    pub fn take_thumbnail(&mut self) -> Result<Option<Vec<u8>>, Error> {
        let state = self.draw_list_state()?;
        let Some(ThumbDue::Drawn {
            submit,
            width,
            height,
        }) = state.thumb_due
        else {
            return Ok(None);
        };
        // `submit` waits for the GPU before it draws, so a submit after the thumbnail's has seen it finish.
        if state.submits <= submit {
            return Ok(None);
        }
        state.thumb_due = None;
        let out = state
            .thumb
            .last()
            .ok_or(Error::Invalid("thumbnail target missing"))?;
        let row_bytes = width as usize * 4;
        let pitch_bytes = width.next_multiple_of(8) as usize * 4;
        let texels = out.memory.read(pitch_bytes * height as usize);
        Ok(Some(
            texels
                .chunks_exact(pitch_bytes)
                .flat_map(|row| &row[..row_bytes])
                .copied()
                .collect(),
        ))
    }

    /// Records the thumbnail's three scenes over display buffer `shown`; their quads sit in the vertex block from
    /// `first_quad` on, written with the frame's.
    fn draw_thumbnail(
        &mut self,
        shown: usize,
        sizes: [(u32, u32); 3],
        first_quad: usize,
    ) -> Result<(), Error> {
        let mut display = linear_texture(
            self.blocks[shown].base(),
            TexelFormat::A8B8G8R8,
            PITCH,
            HEIGHT,
        )?;
        set_sampler(&mut display, Filter::Linear)?;
        let program = self.fragment_program(Fragment::Texture, Write::Opaque)?;
        let state = self.draw_list_state()?;
        if state.thumb.is_empty() {
            state.thumb = sizes
                .iter()
                .map(|&(width, height)| new_target(width, height))
                .collect::<Result<_, _>>()?;
        }
        let stages: Vec<_> = state
            .thumb
            .iter()
            .map(|stage| (stage.target, &raw const stage.surface, stage.texture))
            .collect();
        let mut source = display;
        for (index, &(target, surface, texture)) in stages.iter().enumerate() {
            // SAFETY: every handle is live; the surface belongs to the target drawn, and the depth/stencil surface is
            // the renderer's own, larger than the target.
            check("sceGxmBeginScene", unsafe {
                sceGxmBeginScene(
                    self.context,
                    0,
                    target,
                    core::ptr::null(),
                    core::ptr::null_mut(),
                    core::ptr::null_mut(),
                    surface,
                    &raw const self.depth_stencil,
                )
            })?;
            self.set_viewport();
            let drawn = self.draw_run(program, Fragment::Texture, &source, first_quad + index, 1);
            // SAFETY: a scene is open on this context; null notifications mean "none".
            let ended = check("sceGxmEndScene", unsafe {
                sceGxmEndScene(self.context, core::ptr::null(), core::ptr::null())
            });
            drawn?;
            ended?;
            source = texture;
        }
        Ok(())
    }

    /// Releases what [`DrawListState`] made with the patcher; called from `Drop` before the patcher goes.
    pub(super) fn release_draw_list(&mut self) {
        let Some(state) = self.draw_list.take() else {
            return;
        };
        // SAFETY: the GPU is idle (Drop waits first); each object is released once, before the patcher.
        unsafe {
            for &program in state.fragments.values() {
                sceGxmShaderPatcherReleaseFragmentProgram(self.patcher, program);
            }
            for vertex in [state.vertex, state.shade_vertex] {
                if !vertex.is_null() {
                    sceGxmShaderPatcherReleaseVertexProgram(self.patcher, vertex);
                }
            }
            for &id in &state.ids {
                sceGxmShaderPatcherUnregisterProgram(self.patcher, id);
            }
            for capture in state.captures.values().chain(&state.thumb) {
                sceGxmDestroyRenderTarget(capture.target);
            }
            for &target in state.bake_targets.values() {
                sceGxmDestroyRenderTarget(target);
            }
        }
    }
}

/// Halved, its width halved again, then the asked size: 213x160 takes from 240x272 within 4.34 of 255 of the box
/// mean, where a second full halving leaves 136 rows to stretch to 160 (5.16, files-24 `vita-stages.txt`).
const fn thumb_sizes(width: u32, height: u32) -> [(u32, u32); 3] {
    [
        (WIDTH / 2, HEIGHT / 2),
        (WIDTH / 4, HEIGHT / 2),
        (width, height),
    ]
}

fn thumb_quad(width: u32, height: u32) -> Quad {
    let (right, bottom) = (pixels(width), pixels(height));
    Quad {
        source: Source::Texture(TextureId(0)),
        uv: [0.0, 0.0, 1.0, 1.0],
        corners: [[0.0, 0.0], [0.0, bottom], [right, 0.0], [right, bottom]],
        colour: [1.0; 4],
        program: Program::Texture,
        blend: Blend::Opaque,
        pc_texels: None,
    }
}

fn pixels(extent: u32) -> f32 {
    f32::from(u16::try_from(extent).unwrap_or(u16::MAX))
}

fn new_capture() -> Result<Capture, Error> {
    new_target(WIDTH, HEIGHT)
}

/// A `width` x `height` colour surface whose rows lie `width` rounded up to 8 texels apart, as a linear texture's do,
/// with its own render target and a bilinear texture over it.
fn new_target(width: u32, height: u32) -> Result<Capture, Error> {
    let pitch = width.next_multiple_of(8);
    let memory = GpuBlock::new(
        Kind::Cdram,
        (pitch * height * 4) as usize,
        Mapping::ReadWrite,
    )?;
    // SAFETY: SceGxmColorSurface is plain words; sceGxmColorSurfaceInit fills it below.
    let mut surface: SceGxmColorSurface = unsafe { core::mem::zeroed() };
    // SAFETY: the surface is writable and the block holds a pitch x height A8B8G8R8 image.
    check("sceGxmColorSurfaceInit", unsafe {
        sceGxmColorSurfaceInit(
            &raw mut surface,
            SCE_GXM_COLOR_FORMAT_A8B8G8R8,
            SCE_GXM_COLOR_SURFACE_LINEAR,
            SCE_GXM_COLOR_SURFACE_SCALE_NONE,
            SCE_GXM_OUTPUT_REGISTER_SIZE_32BIT,
            width,
            height,
            pitch,
            memory.base(),
        )
    })?;
    let params = SceGxmRenderTargetParams {
        flags: 0,
        width: u16::try_from(width).unwrap_or(u16::MAX),
        height: u16::try_from(height).unwrap_or(u16::MAX),
        scenesPerFrame: 1,
        multisampleMode: 0,
        multisampleLocations: 0,
        driverMemBlock: UID_INVALID,
    };
    let mut target = core::ptr::null_mut();
    // SAFETY: `params` is valid and the out-pointer is writable.
    check("sceGxmCreateRenderTarget", unsafe {
        sceGxmCreateRenderTarget(&raw const params, &raw mut target)
    })?;
    let mut texture = linear_texture(memory.base(), TexelFormat::A8B8G8R8, pitch, height)?;
    set_sampler(&mut texture, Filter::Linear)?;
    Ok(Capture {
        surface,
        target,
        texture,
        memory,
    })
}

/// The quad that clears a target: the white texture over the whole target, tinted `colour`.
fn full_screen(colour: gfx::Rgba) -> Quad {
    let (width, height) = (
        f32::from(u16::try_from(WIDTH).unwrap_or(0)),
        f32::from(u16::try_from(HEIGHT).unwrap_or(0)),
    );
    Quad {
        source: Source::Texture(TextureId(0)),
        uv: [0.0, 0.0, 1.0, 1.0],
        corners: [[0.0, 0.0], [0.0, height], [width, 0.0], [width, height]],
        colour: colour.map(|channel| f32::from(channel) / 255.0),
        program: Program::Texture,
        blend: Blend::Alpha,
        pc_texels: None,
    }
}

/// Appends the quad's four vertices as the vertex block holds them.
fn push_vertex_bytes(out: &mut Vec<u8>, quad: &Quad) {
    let [left, top, right, bottom] = quad.sampled_uv(1.0);
    let uvs = [[left, top], [left, bottom], [right, top], [right, bottom]];
    let (colour, parameter) = match quad.program {
        Program::Texture | Program::RedAsAlpha | Program::Premultiplied => (quad.colour, 0.0),
        Program::Shade => (gfx::shade_vertex(gfx::DISPLAY_PC_ROWS), 0.0),
        Program::MaskWeight { sweep } | Program::Mask { sweep } => (quad.colour, f32::from(sweep)),
        Program::Filtered {
            filter,
            premultiply,
        } => filter.vertex(premultiply, quad.colour),
    };
    let half = |extent: u32| f32::from(u16::try_from(extent / 2).unwrap_or(u16::MAX));
    for (&[x, y], [u, v]) in quad.corners.iter().zip(uvs) {
        let mut vertex = [0.0; VERTEX_FLOATS];
        vertex[..2].copy_from_slice(&[x / half(WIDTH) - 1.0, 1.0 - y / half(HEIGHT)]);
        vertex[2..4].copy_from_slice(&[u, v]);
        vertex[4..8].copy_from_slice(&colour);
        vertex[8] = parameter;
        for value in vertex {
            out.extend_from_slice(&value.to_le_bytes());
        }
    }
}

fn blend_info(write: Write) -> SceGxmBlendInfo {
    let nibble = |value: u32| u8::try_from(value).unwrap_or(0);
    let replace = |mask: u32| SceGxmBlendInfo {
        colorMask: nibble(mask),
        _bitfield_align_1: [],
        _bitfield_1: SceGxmBlendInfo::new_bitfield_1(
            nibble(SCE_GXM_BLEND_FUNC_ADD),
            nibble(SCE_GXM_BLEND_FUNC_ADD),
            nibble(SCE_GXM_BLEND_FACTOR_ONE),
            nibble(SCE_GXM_BLEND_FACTOR_ZERO),
            nibble(SCE_GXM_BLEND_FACTOR_ONE),
            nibble(SCE_GXM_BLEND_FACTOR_ZERO),
        ),
    };
    let colour_only = |src: u32, dst: u32| SceGxmBlendInfo {
        colorMask: nibble(SCE_GXM_COLOR_MASK_R | SCE_GXM_COLOR_MASK_G | SCE_GXM_COLOR_MASK_B),
        _bitfield_align_1: [],
        _bitfield_1: SceGxmBlendInfo::new_bitfield_1(
            nibble(SCE_GXM_BLEND_FUNC_ADD),
            nibble(SCE_GXM_BLEND_FUNC_ADD),
            nibble(src),
            nibble(dst),
            nibble(SCE_GXM_BLEND_FACTOR_ZERO),
            nibble(SCE_GXM_BLEND_FACTOR_ONE),
        ),
    };
    let all_channels = |src: u32, dst: u32| SceGxmBlendInfo {
        colorMask: nibble(vitasdk_sys::SCE_GXM_COLOR_MASK_ALL),
        _bitfield_align_1: [],
        _bitfield_1: SceGxmBlendInfo::new_bitfield_1(
            nibble(SCE_GXM_BLEND_FUNC_ADD),
            nibble(SCE_GXM_BLEND_FUNC_ADD),
            nibble(src),
            nibble(dst),
            nibble(src),
            nibble(dst),
        ),
    };
    match write {
        Write::Blend(Blend::Alpha) => alpha_over(),
        Write::Blend(Blend::ReplaceAlpha) => replace(SCE_GXM_COLOR_MASK_A),
        Write::Blend(Blend::Screen) => SceGxmBlendInfo {
            colorMask: nibble(SCE_GXM_COLOR_MASK_R | SCE_GXM_COLOR_MASK_G | SCE_GXM_COLOR_MASK_B),
            _bitfield_align_1: [],
            _bitfield_1: SceGxmBlendInfo::new_bitfield_1(
                nibble(SCE_GXM_BLEND_FUNC_ADD),
                nibble(SCE_GXM_BLEND_FUNC_ADD),
                nibble(SCE_GXM_BLEND_FACTOR_ONE),
                nibble(SCE_GXM_BLEND_FACTOR_ONE_MINUS_SRC_COLOR),
                nibble(SCE_GXM_BLEND_FACTOR_ZERO),
                nibble(SCE_GXM_BLEND_FACTOR_ONE),
            ),
        },
        Write::Blend(Blend::Add) => SceGxmBlendInfo {
            colorMask: nibble(SCE_GXM_COLOR_MASK_R | SCE_GXM_COLOR_MASK_G | SCE_GXM_COLOR_MASK_B),
            _bitfield_align_1: [],
            _bitfield_1: SceGxmBlendInfo::new_bitfield_1(
                nibble(SCE_GXM_BLEND_FUNC_ADD),
                nibble(SCE_GXM_BLEND_FUNC_ADD),
                nibble(SCE_GXM_BLEND_FACTOR_SRC_ALPHA),
                nibble(SCE_GXM_BLEND_FACTOR_ONE),
                nibble(SCE_GXM_BLEND_FACTOR_ZERO),
                nibble(SCE_GXM_BLEND_FACTOR_ONE),
            ),
        },
        Write::Blend(Blend::Fade) => colour_only(
            SCE_GXM_BLEND_FACTOR_ZERO,
            SCE_GXM_BLEND_FACTOR_ONE_MINUS_SRC_COLOR,
        ),
        Write::Blend(Blend::Sum) => colour_only(SCE_GXM_BLEND_FACTOR_ONE, SCE_GXM_BLEND_FACTOR_ONE),
        Write::Blend(Blend::Invert) => colour_only(
            SCE_GXM_BLEND_FACTOR_ONE_MINUS_DST_COLOR,
            SCE_GXM_BLEND_FACTOR_ZERO,
        ),
        Write::Blend(Blend::Accumulate) => {
            all_channels(SCE_GXM_BLEND_FACTOR_ONE, SCE_GXM_BLEND_FACTOR_ONE)
        }
        Write::Blend(Blend::Over) => all_channels(
            SCE_GXM_BLEND_FACTOR_ONE,
            SCE_GXM_BLEND_FACTOR_ONE_MINUS_SRC_ALPHA,
        ),
        Write::Opaque | Write::Blend(Blend::Opaque) => replace(vitasdk_sys::SCE_GXM_COLOR_MASK_ALL),
    }
}

/// The least side of a swizzled colour surface: GXM refuses a smaller one.
const SWIZZLED_SURFACE_SIDE: u32 = 16;

/// The layout of the A8B8G8R8 copy of a `format` picture of `width` x `height` with `levels` levels: the picture's own,
/// but linear for a swizzled one with a level too small for a swizzled colour surface, as an edge tile has.
const fn copy_format(format: TexelFormat, levels: u32, width: u32, height: u32) -> TexelFormat {
    let side = if width < height { width } else { height };
    if format.is_swizzled() && side >> levels.saturating_sub(1) >= SWIZZLED_SURFACE_SIDE {
        TexelFormat::A8B8G8R8Swizzled
    } else {
        TexelFormat::A8B8G8R8
    }
}

/// The texels a row of `width` takes: a linear layout's rows are a multiple of 8.
const fn row_texels(format: TexelFormat, width: u32) -> u32 {
    if format.is_swizzled() {
        width
    } else {
        width.next_multiple_of(8)
    }
}

/// The main memory an A8B8G8R8 copy of a `format` picture of `width` x `height` with `levels` levels takes, laid out
/// as [`copy_format`] says, its block a multiple of [`UNCACHED_BLOCK`].
fn copy_bytes(format: TexelFormat, levels: u32, width: u32, height: u32) -> usize {
    let copy = copy_format(format, levels, width, height);
    let bytes: usize = (0..levels)
        .map(|level| {
            let (width, height) = ((width >> level).max(1), (height >> level).max(1));
            copy.bytes(row_texels(copy, width), height)
        })
        .sum();
    bytes.next_multiple_of(UNCACHED_BLOCK)
}
