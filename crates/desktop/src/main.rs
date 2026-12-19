//! Desktop probe: renders the scene headless through wgpu, checks it against the CPU reference and writes a PPM.
//! `desktop compare A.ppm B.ppm` instead diffs two frames, such as the Vita's against this one.
//! `desktop compare-rgba FRAME.ppm IMAGE.rgba` diffs a frame against the raw 960x544 RGBA image art-bench drew
//! full-screen; that draw has no quad edges, so every pixel counts.

use std::process::ExitCode;
use std::task::{Context, Poll, Waker};

use scene::probe::{CLEAR, HEIGHT, Rgba, TEXTURE_SIZE, WIDTH};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// Backends may round a blend differently by one level; the brief's pass bar.
const TOLERANCE: u8 = 1;
const SHADER: &str = "
struct Varyings { @builtin(position) position: vec4<f32>, @location(0) uv: vec2<f32> }
@group(0) @binding(0) var image: texture_2d<f32>;
@group(0) @binding(1) var nearest: sampler;
@vertex fn vs(@location(0) position: vec2<f32>, @location(1) uv: vec2<f32>) -> Varyings {
    return Varyings(vec4(position, 0.0, 1.0), uv);
}
@fragment fn fs(in: Varyings) -> @location(0) vec4<f32> { return textureSample(image, nearest, in.uv); }
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.as_slice() {
        [command, a, b] if command == "compare" => compare(a, b),
        [command, frame, image] if command == "compare-rgba" => compare_rgba(frame, image),
        [] => run("frame.ppm"),
        [out] => run(out),
        _ => Err("usage: desktop [OUT.ppm] | desktop compare A.ppm B.ppm | desktop compare-rgba FRAME.ppm IMAGE.rgba".to_owned()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("desktop: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(out: &str) -> Result<(), String> {
    let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
    descriptor.backends = wgpu::Backends::VULKAN | wgpu::Backends::GL;
    // Dozen (Vulkan on D3D12 under WSL2) reports conformance 0.0.0.0 and wgpu hides it without this flag.
    descriptor.flags |= wgpu::InstanceFlags::ALLOW_UNDERLYING_NONCOMPLIANT_ADAPTER;
    let instance = wgpu::Instance::new(descriptor);
    let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    }))
    .map_err(|error| format!("no adapter: {error}"))?;
    let info = adapter.get_info();
    println!(
        "adapter: {} ({:?}, {:?}, {})",
        info.name, info.backend, info.device_type, info.driver_info
    );
    if info.device_type == wgpu::DeviceType::Cpu {
        return Err(format!("refusing the CPU adapter {}", info.name));
    }
    let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        .map_err(|error| format!("no device: {error}"))?;

    let rgba = render(&device, &queue)?;
    let rgb: Vec<u8> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|pixel| &pixel[..3])
        .copied()
        .collect();
    std::fs::write(out, ppm(&rgb)).map_err(|error| format!("write {out}: {error}"))?;
    let reference: Vec<u8> = (0..HEIGHT)
        .flat_map(|y| (0..WIDTH).map(move |x| (x, y)))
        .flat_map(|(x, y)| {
            <[u8; 3]>::try_from(&scene::probe::reference(x, y)[..3]).unwrap_or_default()
        })
        .collect();
    println!("wrote {out}");
    verdict(
        "desktop vs CPU reference",
        &diff(&rgb, &reference, scene::probe::on_quad_edge),
    )
}

fn compare(a: &str, b: &str) -> Result<(), String> {
    let (a_rgb, b_rgb) = (read_ppm(a)?, read_ppm(b)?);
    verdict(
        &format!("{a} vs {b}"),
        &diff(&a_rgb, &b_rgb, scene::probe::on_quad_edge),
    )
}

fn compare_rgba(frame: &str, image: &str) -> Result<(), String> {
    let frame_rgb = read_ppm(frame)?;
    let rgba = std::fs::read(image).map_err(|error| format!("read {image}: {error}"))?;
    if rgba.len() != frame_rgb.len() / 3 * 4 {
        return Err(format!(
            "{image} holds {} bytes, not a {WIDTH}x{HEIGHT} RGBA image",
            rgba.len()
        ));
    }
    let image_rgb: Vec<u8> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|pixel| &pixel[..3])
        .copied()
        .collect();
    verdict(
        &format!("{frame} vs {image}"),
        &diff(&frame_rgb, &image_rgb, |_, _| false),
    )
}

/// Per-channel differences between two frames, split at an edge band such as the quad's one-pixel edges.
#[derive(Default)]
struct Diff {
    max_outside_edges: u8,
    max_on_edges: u8,
    pixels_over_tolerance_outside_edges: usize,
    pixels_differing: usize,
}

fn diff(a: &[u8], b: &[u8], on_edge: impl Fn(u32, u32) -> bool) -> Diff {
    let coordinates = (0..HEIGHT).flat_map(|y| (0..WIDTH).map(move |x| (x, y)));
    let mut result = Diff::default();
    for ((pa, pb), (x, y)) in a
        .as_chunks::<3>()
        .0
        .iter()
        .zip(b.as_chunks::<3>().0)
        .zip(coordinates)
    {
        let worst = pa
            .iter()
            .zip(pb)
            .map(|(ca, cb)| ca.abs_diff(*cb))
            .max()
            .unwrap_or(0);
        result.pixels_differing += usize::from(worst > 0);
        if on_edge(x, y) {
            result.max_on_edges = result.max_on_edges.max(worst);
        } else {
            result.max_outside_edges = result.max_outside_edges.max(worst);
            result.pixels_over_tolerance_outside_edges += usize::from(worst > TOLERANCE);
        }
    }
    result
}

fn verdict(what: &str, diff: &Diff) -> Result<(), String> {
    let summary = format!(
        "{what}: max channel diff {} outside the quad edges, {} on them; {} px differ, {} px over {TOLERANCE} outside the edges",
        diff.max_outside_edges,
        diff.max_on_edges,
        diff.pixels_differing,
        diff.pixels_over_tolerance_outside_edges
    );
    if diff.max_outside_edges > TOLERANCE {
        return Err(format!("FAIL {summary}"));
    }
    println!("PASS {summary}");
    Ok(())
}

/// Reads a binary 960x544 PPM with an 8-bit maximum and returns its RGB bytes.
fn read_ppm(path: &str) -> Result<Vec<u8>, String> {
    let bytes = std::fs::read(path).map_err(|error| format!("read {path}: {error}"))?;
    let header = format!("P6\n{WIDTH} {HEIGHT}\n255\n");
    let pixels = bytes
        .strip_prefix(header.as_bytes())
        .ok_or_else(|| format!("{path} is not a P6 {WIDTH}x{HEIGHT} PPM with this exact header"))?;
    let expected = usize::try_from(WIDTH * HEIGHT * 3).map_err(|error| error.to_string())?;
    if pixels.len() != expected {
        return Err(format!(
            "{path} holds {} pixel bytes, not {expected}",
            pixels.len()
        ));
    }
    Ok(pixels.to_vec())
}

fn render(device: &wgpu::Device, queue: &wgpu::Queue) -> Result<Vec<u8>, String> {
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("target"),
        size: extent(WIDTH, HEIGHT),
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let target_view = target.create_view(&wgpu::TextureViewDescriptor::default());
    let texture_view = upload_texture(device, queue);
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("nearest"),
        ..Default::default()
    });
    let vertices = vertex_bytes(&scene::probe::quad());
    let vertex_buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("quad"),
        size: u64::try_from(vertices.len()).map_err(|error| error.to_string())?,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    queue.write_buffer(&vertex_buffer, 0, &vertices);
    let pipeline = pipeline(device)?;
    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("quad"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&texture_view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(&sampler),
            },
        ],
    });
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("readback"),
        size: u64::from(WIDTH * 4 * HEIGHT),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });

    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("frame"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(clear_colour()),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.set_vertex_buffer(0, vertex_buffer.slice(..));
        pass.draw(0..4, 0..1);
    }
    encoder.copy_texture_to_buffer(
        target.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(WIDTH * 4),
                rows_per_image: None,
            },
        },
        extent(WIDTH, HEIGHT),
    );
    queue.submit([encoder.finish()]);
    readback.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|error| format!("poll: {error}"))?;
    let pixels = readback
        .slice(..)
        .get_mapped_range()
        .map_err(|error| format!("map: {error}"))?
        .to_vec();
    readback.unmap();
    Ok(pixels)
}

fn pipeline(device: &wgpu::Device) -> Result<wgpu::RenderPipeline, String> {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("quad"),
        source: wgpu::ShaderSource::Wgsl(SHADER.into()),
    });
    Ok(
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("quad"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: u64::try_from(size_of::<scene::probe::Vertex>())
                        .map_err(|error| error.to_string())?,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2],
                })],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: FORMAT,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        }),
    )
}

fn upload_texture(device: &wgpu::Device, queue: &wgpu::Queue) -> wgpu::TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("quad texture"),
        size: extent(TEXTURE_SIZE, TEXTURE_SIZE),
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    queue.write_texture(
        texture.as_image_copy(),
        &scene::probe::texture(),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(TEXTURE_SIZE * 4),
            rows_per_image: None,
        },
        extent(TEXTURE_SIZE, TEXTURE_SIZE),
    );
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

fn vertex_bytes(vertices: &[scene::probe::Vertex]) -> Vec<u8> {
    vertices
        .iter()
        .flatten()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

fn clear_colour() -> wgpu::Color {
    let [r, g, b, a] = unit(CLEAR).map(f64::from);
    wgpu::Color { r, g, b, a }
}

fn unit(colour: Rgba) -> [f32; 4] {
    colour.map(|channel| f32::from(channel) / 255.0)
}

const fn extent(width: u32, height: u32) -> wgpu::Extent3d {
    wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    }
}

fn ppm(rgb: &[u8]) -> Vec<u8> {
    let mut out = format!("P6\n{WIDTH} {HEIGHT}\n255\n").into_bytes();
    out.extend_from_slice(rgb);
    out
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
