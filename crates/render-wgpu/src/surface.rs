//! The display shown in a window: the frame [`Renderer`] drew, whole, as large as fits, black bars around it.

use super::{Grid, Renderer, extent};

/// Where the display lands in a window `size`: left, top, width and height in pixels, the display's shape kept.
#[must_use]
pub fn letterbox(grid: Grid, size: [u32; 2]) -> [u32; 4] {
    let [width, height] = grid.size().map(u64::from);
    let [across, down] = size.map(u64::from);
    let [fitted, tall] = if across * height <= down * width {
        [across, (across * height + width / 2) / width]
    } else {
        [(down * width + height / 2) / height, down]
    };
    let pixels = |extent: u64| u32::try_from(extent).unwrap_or(u32::MAX);
    let [fitted, tall] = [pixels(fitted), pixels(tall)];
    [
        (size[0] - fitted) / 2,
        (size[1] - tall) / 2,
        fitted.max(1),
        tall.max(1),
    ]
}

/// A window's surface.
pub struct Surface {
    target: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    screen: Screen,
}

/// The draw that puts the display on a target of one format.
struct Screen(wgpu::RenderPipeline);

const SHADER: &str = "
struct Varyings {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}
@group(0) @binding(0) var image: texture_2d<f32>;
@group(0) @binding(1) var bilinear: sampler;
@vertex fn vs(@builtin(vertex_index) index: u32) -> Varyings {
    let uv = vec2(f32(index & 1u), f32(index >> 1u));
    return Varyings(vec4(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0), uv);
}
@fragment fn fs(in: Varyings) -> @location(0) vec4<f32> {
    return vec4(textureSample(image, bilinear, in.uv).rgb, 1.0);
}
";

impl Screen {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("screen"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        Self(
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("screen"),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleStrip,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    targets: &[Some(format.into())],
                }),
                multiview_mask: None,
                cache: None,
            }),
        )
    }

    /// Draws `renderer`'s display on `target`, black around it.
    fn draw(&self, renderer: &Renderer, target: &wgpu::Texture) {
        let view =
            |texture: &wgpu::Texture| texture.create_view(&wgpu::TextureViewDescriptor::default());
        let group = renderer
            .device
            .create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &self.0.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&view(&renderer.display)),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&renderer.sampler),
                    },
                ],
            });
        let mut encoder = renderer
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let target_view = view(target);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("screen"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        #[allow(
            clippy::cast_precision_loss,
            reason = "a window's sides stay below 2^24"
        )]
        let [left, top, width, height] =
            letterbox(renderer.grid, [target.width(), target.height()]).map(|side| side as f32);
        pass.set_viewport(left, top, width, height, 0.0, 1.0);
        pass.set_pipeline(&self.0);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..4, 0..1);
        drop(pass);
        renderer.queue.submit([encoder.finish()]);
    }
}

impl Surface {
    /// Configures `surface` for a window `size`, in a format that stores the display's bytes as they are.
    pub(super) fn new(
        surface: wgpu::Surface<'static>,
        adapter: &wgpu::Adapter,
        device: &wgpu::Device,
        size: [u32; 2],
    ) -> Result<Self, String> {
        let capabilities = surface.get_capabilities(adapter);
        let format = capabilities
            .formats
            .iter()
            .copied()
            .find(|format| {
                matches!(
                    format,
                    wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm
                )
            })
            .ok_or_else(|| {
                format!(
                    "the window takes no 8-bit linear format, only {:?}",
                    capabilities.formats
                )
            })?;
        let mut config = surface
            .get_default_config(adapter, size[0].max(1), size[1].max(1))
            .ok_or("the adapter draws to no window")?;
        config.format = format;
        config.present_mode = wgpu::PresentMode::AutoVsync;
        surface.configure(device, &config);
        Ok(Self {
            target: surface,
            config,
            screen: Screen::new(device, format),
        })
    }

    /// The window's size in pixels.
    #[must_use]
    pub const fn size(&self) -> [u32; 2] {
        [self.config.width, self.config.height]
    }

    /// The window is now `size`; a minimised one, with no pixels, keeps the last.
    pub fn resize(&mut self, renderer: &Renderer, size: [u32; 2]) {
        if size.contains(&0) || size == self.size() {
            return;
        }
        [self.config.width, self.config.height] = size;
        self.target.configure(&renderer.device, &self.config);
    }

    /// Shows the frame `renderer` last drew. A window that takes no frame now (hidden, resized since) misses this one.
    ///
    /// # Errors
    /// When the surface is lost.
    pub fn present(&self, renderer: &Renderer) -> Result<(), String> {
        let texture = match self.target.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(texture)
            | wgpu::CurrentSurfaceTexture::Suboptimal(texture) => texture,
            wgpu::CurrentSurfaceTexture::Outdated => {
                self.target.configure(&renderer.device, &self.config);
                return Ok(());
            }
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                return Ok(());
            }
            wgpu::CurrentSurfaceTexture::Lost => return Err("the window's surface is lost".into()),
            wgpu::CurrentSurfaceTexture::Validation => {
                return Err("the window's surface failed wgpu's validation".into());
            }
        };
        self.screen.draw(renderer, &texture.texture);
        renderer.queue.present(texture);
        Ok(())
    }
}

impl Renderer {
    /// Opens the adapter that draws to `window`, `size` pixels large, and the window's surface.
    ///
    /// # Errors
    /// When no GPU draws to the window.
    pub fn windowed(
        grid: Grid,
        display: impl wgpu::wgt::WgpuHasDisplayHandle,
        window: impl Into<wgpu::SurfaceTarget<'static>>,
        size: [u32; 2],
    ) -> Result<(Self, Surface), String> {
        let instance = Self::instance(wgpu::InstanceDescriptor::new_with_display_handle(Box::new(
            display,
        )));
        let surface = instance
            .create_surface(window)
            .map_err(|error| format!("no surface on the window: {error}"))?;
        let (adapter, renderer) = Self::open(&instance, grid, Some(&surface))?;
        let surface = Surface::new(surface, &adapter, &renderer.device, size)?;
        Ok((renderer, surface))
    }

    /// The window `size` pixels large the display would show in, as RGBA rows: what [`Surface::present`] draws, on a
    /// texture instead of a window, for a test to read.
    ///
    /// # Errors
    /// When the GPU fails.
    pub fn read_window(&self, size: [u32; 2]) -> Result<Vec<u8>, String> {
        let target = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("window"),
            size: extent(size[0], size[1]),
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: super::FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        Screen::new(&self.device, super::FORMAT).draw(self, &target);
        self.read_texture(&target)
    }
}
