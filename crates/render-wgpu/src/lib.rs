//! [`gfx::Renderer`] on wgpu, headless: the display is a texture read back on request, 960x544 or, to compare with the
//! PC pixel for pixel, the PC's 1280x720 ([`Grid`]).
//!
//! The development desktop reaches its GPU through Dozen (Vulkan over D3D12) under WSL, which wgpu hides unless
//! told to allow a non-conformant adapter. A CPU adapter is refused: llvmpipe misses the float reference.

mod surface;

use std::collections::HashMap;
use std::task::{Context, Poll, Waker};

use gfx::{
    Blend, CaptureSlot, DrawList, Filter, HEIGHT, Program, Quad, Source, Target, TextureId, WIDTH,
};

pub use surface::{Surface, letterbox};

/// The pixel grid the renderer draws on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grid {
    /// The display's own 960x544.
    Display,
    /// The PC's 1280x720: each display corner `(x, y)` lands on `(x, y - 2) * 4/3`, the rule `dl_quad.dest` writes
    /// (research/drawlist.md). Display rows 0-1 and 542-543 fall outside.
    Pc,
}

impl Grid {
    /// Width and height in pixels.
    #[must_use]
    pub const fn size(self) -> [u32; 2] {
        match self {
            Self::Display => [WIDTH, HEIGHT],
            Self::Pc => [1280, 720],
        }
    }

    /// How many display units one of this grid's pixels spans.
    const fn pixel(self) -> f32 {
        match self {
            Self::Display => 1.0,
            Self::Pc => 0.75,
        }
    }

    /// Display corner `(x, y)` in normalised device coordinates.
    fn position(self, [x, y]: [f32; 2]) -> [f32; 2] {
        let (top, height) = match self {
            Self::Display => (0.0, HEIGHT),
            Self::Pc => (2.0, 540),
        };
        let half = |extent: u32| f32::from(u16::try_from(extent / 2).unwrap_or(u16::MAX));
        [x / half(WIDTH) - 1.0, 1.0 - (y - top) / half(height)]
    }

    /// The PC row of this grid's capture `v`, `v * rows[0] + rows[1]`.
    const fn pc_rows(self) -> [f32; 2] {
        match self {
            Self::Display => gfx::DISPLAY_PC_ROWS,
            Self::Pc => [720.0, 0.0],
        }
    }

    /// A capture's `v` as the display's own grid gives it, on this grid's capture. The PC's capture holds display rows
    /// 2-542 only, so the scene's display-row texture coordinates shift and stretch onto it.
    fn capture_v(self, v: f32) -> f32 {
        match self {
            Self::Display => v,
            Self::Pc => {
                v.mul_add(f32::from(u16::try_from(HEIGHT).unwrap_or(u16::MAX)), -2.0) / 540.0
            }
        }
    }
}

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// x, y in normalised device coordinates, u, v, colour r, g, b, a, the program parameter and the level-of-detail bias.
const VERTEX_FLOATS: usize = 10;
const VERTEX_BYTES: usize = VERTEX_FLOATS * 4;

const SHADER: &str = "
struct Varyings {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) colour: vec4<f32>,
    @location(2) parameter: f32,
    @location(3) bias: f32,
}
@group(0) @binding(0) var image: texture_2d<f32>;
@group(0) @binding(1) var bilinear: sampler;
/// col's table (`gfx::Filter::table`), 256x1, read by `filtered` only.
@group(0) @binding(2) var table: texture_2d<f32>;
@vertex fn vs(
    @location(0) position: vec2<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) colour: vec4<f32>,
    @location(3) parameter: f32,
    @location(4) bias: f32,
) -> Varyings {
    return Varyings(vec4(position, 0.0, 1.0), uv, colour, parameter, bias);
}
@fragment fn texture(in: Varyings) -> @location(0) vec4<f32> {
    return textureSampleBias(image, bilinear, in.uv, in.bias) * in.colour;
}
fn mask_weight(in: Varyings, texel: vec4<f32>) -> f32 {
    let mask = floor(texel.a * 255.0 + 0.5);
    return in.colour.a * clamp(255.0 - mask + in.parameter, 0.0, 255.0) / 255.0;
}
@fragment fn mask_weight_only(in: Varyings) -> @location(0) vec4<f32> {
    return vec4(mask_weight(in, textureSample(image, bilinear, in.uv)));
}
@fragment fn masked(in: Varyings) -> @location(0) vec4<f32> {
    let texel = textureSample(image, bilinear, in.uv);
    let weight = mask_weight(in, texel);
    return vec4(texel.rgb * in.colour.rgb * weight, weight);
}
@fragment fn premultiplied(in: Varyings) -> @location(0) vec4<f32> {
    let texel = textureSampleBias(image, bilinear, in.uv, in.bias) * in.colour;
    return vec4(texel.rgb * texel.a, texel.a);
}
fn div255(t: vec3<f32>) -> vec3<f32> {
    return trunc(t / 255.0);
}
// col's luminance, the PC's `trunc(0.298912 r + 0.586611 g + 0.114478 b)` in parts each exact in an f32: one f32 sum
// is a step low at 57 colours (gfx's `luminance_in_integer_parts_matches_the_pcs_doubles`).
fn luminance(c: vec3<f32>) -> f32 {
    let hundreds = dot(c, vec3(298.0, 586.0, 114.0));
    let ones = dot(c, vec3(912.0, 611.0, 478.0));
    let thousands = floor(hundreds / 1000.0);
    let rest = (hundreds - 1000.0 * thousands) * 1000.0 + ones;
    return thousands + select(0.0, 1.0, rest >= 1000000.0);
}
@fragment fn filtered(in: Varyings) -> @location(0) vec4<f32> {
    let texel = textureLoad(image, vec2<i32>(in.position.xy), 0);
    let c = floor(texel.rgb * 255.0 + 0.5);
    let parameter = floor(in.parameter + 0.5);
    let kind = parameter % 4.0;
    let weight = floor(parameter / 8.0);
    var filtered = c + div255((255.0 - 2.0 * c) * weight);
    if kind == 2.0 {
        let y = i32(luminance(c));
        let table = floor(textureLoad(table, vec2<i32>(y, 0), 0).rgb * 255.0 + 0.5);
        filtered = c + div255((table - c) * weight);
    }
    return vec4(filtered / 255.0, texel.a);
}
struct Taps {
    @builtin(position) position: vec4<f32>,
    @location(0) first: vec4<f32>,
    @location(1) second: vec4<f32>,
    @location(2) rows: vec4<f32>,
}
@vertex fn vs_shade(
    @location(0) position: vec2<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) colour: vec4<f32>,
) -> Taps {
    let tap = colour.xy;
    let first = vec4(uv + tap, uv - tap);
    let second = vec4(uv + vec2(tap.x, -tap.y), uv + vec2(-tap.x, tap.y));
    let rows = vec4(first.y, first.w, second.y, second.w) * colour.z + colour.w;
    return Taps(vec4(position, 0.0, 1.0), first, second, rows);
}
@fragment fn shade(in: Taps) -> @location(0) vec4<f32> {
    let kept = 1.0 - clamp(in.rows - 719.5, vec4(0.0), vec4(1.0));
    let sum = 0.375 * (textureSample(image, bilinear, in.first.xy).rgb * kept.x
        + textureSample(image, bilinear, in.first.zw).rgb * kept.y)
        + 0.125 * (textureSample(image, bilinear, in.second.xy).rgb * kept.z
        + textureSample(image, bilinear, in.second.zw).rgb * kept.w);
    return vec4(sum, 1.0);
}
@fragment fn red_as_alpha(in: Varyings) -> @location(0) vec4<f32> {
    return vec4(0.0, 0.0, 0.0, textureSample(image, bilinear, in.uv).r * in.colour.a);
}
";

pub struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    grid: Grid,
    display: wgpu::Texture,
    captures: HashMap<CaptureSlot, wgpu::Texture>,
    /// Indexed by [`TextureId`]; a freed texture's place stays empty, so ids are never reused.
    textures: Vec<Option<wgpu::Texture>>,
    /// Each filtered picture's copy, baked as the PC bakes it before its upload, by source texture and filter: a
    /// filtered quad draws its copy through the plain programs, so the filter maps texels before they are blended.
    baked: HashMap<(TextureId, Filter), TextureId>,
    /// The copies draws had to bake, as nobody baked them ahead.
    pub drawn_bakes: Vec<(TextureId, Filter)>,
    sampler: wgpu::Sampler,
    /// Pictures' sampler: trilinear, as the PC samples its two-level picture textures (row 74).
    pictures: wgpu::Sampler,
    /// One pipeline per fragment entry point and blend.
    pipelines: HashMap<(&'static str, Blend), wgpu::RenderPipeline>,
    /// The writes a GPU that shares its textures with the CPU, as the Vita's does, would wait on.
    pub in_flight: gfx::InFlight,
}

impl Renderer {
    /// Uploads a texture of `levels`, each `(width, height, rgba)` with rows packed, the first the largest.
    ///
    /// # Errors
    /// When a level's bytes are not its size.
    pub fn upload_levels(&mut self, levels: &[(u32, u32, &[u8])]) -> Result<TextureId, String> {
        let Some(&(width, height, _)) = levels.first() else {
            return Err("a texture of no levels".to_owned());
        };
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: extent(width, height),
            mip_level_count: u32::try_from(levels.len()).map_err(|error| error.to_string())?,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        for (mip_level, &(width, height, rgba)) in (0..).zip(levels) {
            if usize::try_from(u64::from(width) * u64::from(height) * 4).ok() != Some(rgba.len()) {
                return Err(format!(
                    "{} bytes are not a {width}x{height} RGBA image",
                    rgba.len()
                ));
            }
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    mip_level,
                    ..texture.as_image_copy()
                },
                rgba,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(width * 4),
                    rows_per_image: None,
                },
                extent(width, height),
            );
        }
        self.textures.push(Some(texture));
        let index = u32::try_from(self.textures.len() - 1).map_err(|error| error.to_string())?;
        Ok(TextureId(index))
    }

    /// The bytes `picture`'s baked copy takes in the Vita's memory, there RGBA8 at the picture's size and levels.
    /// None for an unknown texture.
    #[must_use]
    pub fn copy_bytes(&self, picture: TextureId) -> Option<usize> {
        let texture = self
            .textures
            .get(usize::try_from(picture.0).ok()?)?
            .as_ref()?;
        let bytes = (0..texture.mip_level_count())
            .map(|level| {
                let width = (texture.width() >> level).max(1) as usize;
                let height = (texture.height() >> level).max(1) as usize;
                width * height * 4
            })
            .sum();
        Some(bytes)
    }

    /// The textures uploaded and not freed.
    #[must_use]
    pub fn textures_alive(&self) -> usize {
        self.textures.iter().flatten().count()
    }

    /// Hands the texture writes made so far to the GPU without a frame. wgpu keeps every write's copy until the next
    /// submit, so a run that draws nothing fills the memory while a movie plays (`r_0_1_pro`, 2,800 frames in).
    pub fn flush_writes(&self) {
        self.queue.submit([]);
    }

    /// Frees texture `id` and its baked copies; a later draw list naming it fails.
    pub fn free(&mut self, id: TextureId) {
        let baked: Vec<TextureId> = self
            .baked
            .extract_if(|&(source, _), _| source == id)
            .map(|(_, copy)| copy)
            .collect();
        for copy in baked {
            self.free(copy);
        }
        let texture = usize::try_from(id.0)
            .ok()
            .and_then(|index| self.textures.get_mut(index))
            .and_then(Option::take);
        if let Some(texture) = texture {
            texture.destroy();
        }
    }

    /// The grid the display and every capture are drawn on.
    #[must_use]
    pub const fn grid(&self) -> Grid {
        self.grid
    }

    /// Opens the high-performance adapter and logs it; the display and every capture are `grid`'s size.
    ///
    /// # Errors
    /// When no adapter or device opens, or the adapter is a CPU.
    pub fn headless(grid: Grid) -> Result<Self, String> {
        let instance = Self::instance(wgpu::InstanceDescriptor::new_without_display_handle());
        Self::open(&instance, grid, None).map(|(_, renderer)| renderer)
    }

    fn instance(mut descriptor: wgpu::InstanceDescriptor) -> wgpu::Instance {
        descriptor.backends = wgpu::Backends::VULKAN | wgpu::Backends::GL;
        descriptor.flags |= wgpu::InstanceFlags::ALLOW_UNDERLYING_NONCOMPLIANT_ADAPTER;
        wgpu::Instance::new(descriptor)
    }

    /// The renderer on the high-performance adapter, one that draws to `surface` when given.
    fn open(
        instance: &wgpu::Instance,
        grid: Grid,
        surface: Option<&wgpu::Surface<'_>>,
    ) -> Result<(wgpu::Adapter, Self), String> {
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: surface,
            ..Default::default()
        }))
        .map_err(|error| format!("no adapter: {error}"))?;
        let info = adapter.get_info();
        eprintln!(
            "adapter: {} ({:?}, {:?}, {})",
            info.name, info.backend, info.device_type, info.driver_info
        );
        if info.device_type == wgpu::DeviceType::Cpu {
            return Err(format!("refusing the CPU adapter {}", info.name));
        }
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
            .map_err(|error| format!("no device: {error}"))?;
        let display = target(
            &device,
            grid,
            "display",
            wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::TEXTURE_BINDING,
        );
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("bilinear"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let pictures = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("trilinear"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("quad"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let mut pipelines = HashMap::new();
        for entry in [
            "texture",
            "mask_weight_only",
            "masked",
            "red_as_alpha",
            "premultiplied",
            "filtered",
            "shade",
        ] {
            for blend in [
                Blend::Alpha,
                Blend::ReplaceAlpha,
                Blend::Screen,
                Blend::Add,
                Blend::Fade,
                Blend::Sum,
                Blend::Accumulate,
                Blend::Over,
                Blend::Opaque,
                Blend::Invert,
            ] {
                pipelines.insert((entry, blend), pipeline(&device, &shader, entry, blend));
            }
        }
        let renderer = Self {
            device,
            queue,
            grid,
            display,
            captures: HashMap::new(),
            textures: Vec::new(),
            baked: HashMap::new(),
            drawn_bakes: Vec::new(),
            sampler,
            pictures,
            pipelines,
            in_flight: gfx::InFlight::default(),
        };
        Ok((adapter, renderer))
    }

    /// `texture`'s RGBA texels, rows packed.
    fn read_texture(&self, texture: &wgpu::Texture) -> Result<Vec<u8>, String> {
        let [width, height] = [texture.width(), texture.height()];
        let pitch = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let readback = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: u64::from(pitch * height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(pitch),
                    rows_per_image: None,
                },
            },
            extent(width, height),
        );
        self.queue.submit([encoder.finish()]);
        readback.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|error| format!("poll: {error}"))?;
        let pixels = readback
            .slice(..)
            .get_mapped_range()
            .map_err(|error| format!("map: {error}"))?
            .chunks(pitch as usize)
            .flat_map(|row| &row[..width as usize * 4])
            .copied()
            .collect();
        readback.unmap();
        Ok(pixels)
    }
    fn texture(&self, TextureId(index): TextureId) -> Result<&wgpu::Texture, String> {
        usize::try_from(index)
            .ok()
            .and_then(|index| self.textures.get(index))
            .and_then(Option::as_ref)
            .ok_or_else(|| format!("unknown texture {index}"))
    }

    fn view(&self, source: Source) -> Result<wgpu::TextureView, String> {
        let texture = match source {
            Source::Texture(id) => self.texture(id)?,
            Source::Capture(slot) => self
                .captures
                .get(&slot)
                .ok_or_else(|| format!("capture slot {} sampled before it was drawn", slot.0))?,
        };
        Ok(texture.create_view(&wgpu::TextureViewDescriptor::default()))
    }

    fn bind_group(&self, quad: &Quad) -> Result<(&wgpu::RenderPipeline, wgpu::BindGroup), String> {
        let image = self.view(quad.source)?;
        let entries = [
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&image),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(if quad.pc_texels.is_some() {
                    &self.pictures
                } else {
                    &self.sampler
                }),
            },
        ];
        let entry = match quad.program {
            Program::Texture => "texture",
            Program::MaskWeight { .. } => "mask_weight_only",
            Program::Mask { .. } => "masked",
            Program::RedAsAlpha => "red_as_alpha",
            Program::Premultiplied => "premultiplied",
            Program::Filtered { .. } => return Err("a filtered quad drawn unbaked".to_owned()),
            Program::Shade => "shade",
        };
        let pipeline = &self.pipelines[&(entry, quad.blend)];
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &entries,
        });
        Ok((pipeline, group))
    }

    /// `quad` as drawn: a filtered quad samples its picture's baked copy through [`Program::Texture`] or
    /// [`Program::Premultiplied`], the copy baked into `encoder` on the copy's first draw.
    fn baked(&mut self, quad: &Quad, encoder: &mut wgpu::CommandEncoder) -> Result<Quad, String> {
        let Program::Filtered {
            filter,
            premultiply,
        } = quad.program
        else {
            return Ok(*quad);
        };
        let Source::Texture(picture) = quad.source else {
            return Err("a filter on a capture".to_owned());
        };
        let copy = if let Some(&copy) = self.baked.get(&(picture, filter)) {
            copy
        } else {
            let copy = self.bake(picture, filter, encoder)?;
            self.baked.insert((picture, filter), copy);
            self.drawn_bakes.push((picture, filter));
            copy
        };
        let program = if premultiply {
            Program::Premultiplied
        } else {
            Program::Texture
        };
        Ok(Quad {
            source: Source::Texture(copy),
            program,
            ..*quad
        })
    }

    /// `filter`'s table (`gfx::Filter::table`), 256x1, which the bake reads texel for texel.
    fn table(&self, filter: Filter) -> wgpu::TextureView {
        let size = wgpu::Extent3d {
            width: 256,
            height: 1,
            depth_or_array_layers: 1,
        };
        let table = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("col table"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        self.queue.write_texture(
            table.as_image_copy(),
            filter.table().as_flattened(),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(256 * 4),
                rows_per_image: None,
            },
            size,
        );
        table.create_view(&wgpu::TextureViewDescriptor::default())
    }

    /// Records the draws that bake `picture` through `filter`, each level texel for texel, into a new texture.
    fn bake(
        &mut self,
        picture: TextureId,
        filter: Filter,
        encoder: &mut wgpu::CommandEncoder,
    ) -> Result<TextureId, String> {
        let source = self.texture(picture)?;
        let levels = source.mip_level_count();
        let copy = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("baked"),
            size: source.size(),
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let (colour, parameter) = filter.vertex(false, [1.0; 4]);
        let vertices: Vec<u8> = [[-1.0, 1.0], [-1.0, -1.0], [1.0, 1.0], [1.0, -1.0]]
            .into_iter()
            .flat_map(|position: [f32; 2]| {
                let mut vertex = [0.0; VERTEX_FLOATS];
                vertex[..2].copy_from_slice(&position);
                vertex[4..8].copy_from_slice(&colour);
                vertex[8] = parameter;
                vertex
            })
            .flat_map(f32::to_le_bytes)
            .collect();
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("bake"),
            size: u64::try_from(vertices.len()).map_err(|error| error.to_string())?,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&buffer, 0, &vertices);
        let table = self.table(filter);
        let pipeline = &self.pipelines[&("filtered", Blend::Opaque)];
        for level in 0..levels {
            let one_level = wgpu::TextureViewDescriptor {
                base_mip_level: level,
                mip_level_count: Some(1),
                ..Default::default()
            };
            let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &pipeline.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(
                            &source.create_view(&one_level),
                        ),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&table),
                    },
                ],
            });
            let view = copy.create_view(&one_level);
            let mut render = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("bake"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            render.set_vertex_buffer(0, buffer.slice(..));
            render.set_pipeline(pipeline);
            render.set_bind_group(0, &group, &[]);
            render.draw(0..4, 0..1);
        }
        self.textures.push(Some(copy));
        let index = u32::try_from(self.textures.len() - 1).map_err(|error| error.to_string())?;
        Ok(TextureId(index))
    }
}

impl gfx::Renderer for Renderer {
    type Error = String;

    fn upload(&mut self, width: u32, height: u32, rgba: &[u8]) -> Result<TextureId, String> {
        self.upload_levels(&[(width, height, rgba)])
    }

    fn update(&mut self, texture: TextureId, rgba: &[u8]) -> Result<(), String> {
        self.in_flight.updated(texture);
        let texture = usize::try_from(texture.0)
            .ok()
            .and_then(|index| self.textures.get(index)?.as_ref())
            .ok_or_else(|| format!("texture {} is unknown", texture.0))?;
        let size = texture.size();
        if usize::try_from(u64::from(size.width) * u64::from(size.height) * 4).ok()
            != Some(rgba.len())
        {
            return Err(format!(
                "{} bytes are not a {}x{} RGBA image",
                rgba.len(),
                size.width,
                size.height
            ));
        }
        self.queue.write_texture(
            texture.as_image_copy(),
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size.width * 4),
                rows_per_image: None,
            },
            size,
        );
        Ok(())
    }

    fn write(
        &mut self,
        texture: TextureId,
        at: [u32; 2],
        size: [u32; 2],
        rgba: &[u8],
    ) -> Result<(), String> {
        let id = texture;
        let texture = usize::try_from(texture.0)
            .ok()
            .and_then(|index| self.textures.get(index)?.as_ref())
            .ok_or_else(|| format!("texture {} is unknown", texture.0))?;
        let [width, height] = size;
        let whole = [texture.width(), texture.height()];
        self.in_flight.written(id, at, size, whole);
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                origin: wgpu::Origin3d {
                    x: at[0],
                    y: at[1],
                    z: 0,
                },
                ..texture.as_image_copy()
            },
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        Ok(())
    }

    fn bake_ahead(&mut self, texture: TextureId, filter: Filter) -> Result<(), String> {
        if self.baked.contains_key(&(texture, filter)) {
            return Ok(());
        }
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let copy = self.bake(texture, filter, &mut encoder)?;
        self.baked.insert((texture, filter), copy);
        self.queue.submit([encoder.finish()]);
        Ok(())
    }

    fn submit(&mut self, list: &DrawList) -> Result<(), String> {
        self.in_flight.submitted(list);
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let mut passes = Vec::with_capacity(list.passes.len());
        for pass in &list.passes {
            let quads = pass
                .quads
                .iter()
                .map(|quad| self.baked(quad, &mut encoder))
                .collect::<Result<Vec<_>, _>>()?;
            passes.push((pass, quads));
        }
        for (pass, quads) in &passes {
            if let Target::Capture(slot) = pass.target {
                self.captures.entry(slot).or_insert_with(|| {
                    target(
                        &self.device,
                        self.grid,
                        "capture",
                        wgpu::TextureUsages::TEXTURE_BINDING,
                    )
                });
            }
            let vertices: Vec<u8> = quads
                .iter()
                .flat_map(|quad| vertex_bytes(self.grid, quad))
                .collect();
            let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("quads"),
                size: u64::try_from(vertices.len().max(VERTEX_BYTES))
                    .map_err(|error| error.to_string())?,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.queue.write_buffer(&buffer, 0, &vertices);
            let draws = quads
                .iter()
                .map(|quad| self.bind_group(quad))
                .collect::<Result<Vec<_>, _>>()?;
            let view = match pass.target {
                Target::Display => &self.display,
                Target::Capture(slot) => &self.captures[&slot],
            }
            .create_view(&wgpu::TextureViewDescriptor::default());
            let [r, g, b, a] = pass.clear.map(|channel| f64::from(channel) / 255.0);
            let mut render = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            render.set_vertex_buffer(0, buffer.slice(..));
            for (first, (pipeline, group)) in (0..).step_by(4).zip(&draws) {
                render.set_pipeline(pipeline);
                render.set_bind_group(0, group, &[]);
                render.draw(first..first + 4, 0..1);
            }
        }
        self.queue.submit([encoder.finish()]);
        Ok(())
    }

    fn read_frame(&mut self) -> Result<Vec<u8>, String> {
        self.read_texture(&self.display)
    }
}

/// A render target `grid`'s size, also usable as `usage`.
fn target(
    device: &wgpu::Device,
    grid: Grid,
    label: &str,
    usage: wgpu::TextureUsages,
) -> wgpu::Texture {
    let [width, height] = grid.size();
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: extent(width, height),
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | usage,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

const SCREEN: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::OneMinusSrc,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent::OVER,
};

const ADD: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::SrcAlpha,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent::OVER,
};

const FADE: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::Zero,
        dst_factor: wgpu::BlendFactor::OneMinusSrc,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent::OVER,
};

const INVERT: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::OneMinusDst,
        dst_factor: wgpu::BlendFactor::Zero,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent::OVER,
};

const SUM: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent::OVER,
};

const ACCUMULATE: wgpu::BlendState = wgpu::BlendState {
    color: SUM.color,
    alpha: SUM.color,
};

fn pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    fragment: &str,
    blend: Blend,
) -> wgpu::RenderPipeline {
    let (blend, write_mask) = match blend {
        Blend::Alpha => (wgpu::BlendState::ALPHA_BLENDING, wgpu::ColorWrites::ALL),
        Blend::ReplaceAlpha => (wgpu::BlendState::REPLACE, wgpu::ColorWrites::ALPHA),
        Blend::Screen => (SCREEN, wgpu::ColorWrites::COLOR),
        Blend::Add => (ADD, wgpu::ColorWrites::COLOR),
        Blend::Fade => (FADE, wgpu::ColorWrites::COLOR),
        Blend::Invert => (INVERT, wgpu::ColorWrites::COLOR),
        Blend::Sum => (SUM, wgpu::ColorWrites::COLOR),
        Blend::Accumulate => (ACCUMULATE, wgpu::ColorWrites::ALL),
        Blend::Over => (
            wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING,
            wgpu::ColorWrites::ALL,
        ),
        Blend::Opaque => (wgpu::BlendState::REPLACE, wgpu::ColorWrites::ALL),
    };
    let vertex = if fragment == "shade" {
        "vs_shade"
    } else {
        "vs"
    };
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(fragment),
        layout: None,
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some(vertex),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: VERTEX_BYTES as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![
                    0 => Float32x2, 1 => Float32x2, 2 => Float32x4, 3 => Float32, 4 => Float32
                ],
            })],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleStrip,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(fragment),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: FORMAT,
                blend: Some(blend),
                write_mask,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// The quad's four vertices as the vertex buffer holds them.
fn vertex_bytes(grid: Grid, quad: &Quad) -> Vec<u8> {
    let [left, top, right, bottom] = quad.sampled_uv(grid.pixel());
    let uvs = [[left, top], [left, bottom], [right, top], [right, bottom]];
    let (colour, parameter) = match quad.program {
        Program::Texture | Program::RedAsAlpha | Program::Premultiplied => (quad.colour, 0.0),
        Program::Shade => (gfx::shade_vertex(grid.pc_rows()), 0.0),
        Program::MaskWeight { sweep } | Program::Mask { sweep } => (quad.colour, f32::from(sweep)),
        Program::Filtered {
            filter,
            premultiply,
        } => filter.vertex(premultiply, quad.colour),
    };
    quad.corners
        .iter()
        .zip(uvs)
        .flat_map(|(&corner, [u, v])| {
            let position = grid.position(corner);
            let v = match quad.source {
                Source::Capture(_) => grid.capture_v(v),
                Source::Texture(_) => v,
            };
            let mut vertex = [0.0; VERTEX_FLOATS];
            vertex[..2].copy_from_slice(&position);
            vertex[2..4].copy_from_slice(&[u, v]);
            vertex[4..8].copy_from_slice(&colour);
            vertex[8] = parameter;
            vertex[9] = f32::from(quad.bias_eighths()) / 8.0;
            vertex
        })
        .flat_map(f32::to_le_bytes)
        .collect()
}

const fn extent(width: u32, height: u32) -> wgpu::Extent3d {
    wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    }
}

/// wgpu's native futures complete without an executor, so polling until ready is enough.
fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    loop {
        if let Poll::Ready(output) = future.as_mut().poll(&mut context) {
            return output;
        }
        std::thread::yield_now();
    }
}
