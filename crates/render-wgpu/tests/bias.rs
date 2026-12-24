//! A picture's level-of-detail bias: a black full-size level over a white half-size one, drawn at two texels a pixel,
//! shows the weight the half-size level has.

use gfx::{
    Blend, DrawList, Filter, Pass, PcTexels, Program, Quad, Renderer as _, Source, Target,
    TextureId,
};

fn grey(
    renderer: &mut render_wgpu::Renderer,
    texture: TextureId,
    program: Program,
    bias_eighths: i8,
) -> u8 {
    let quad = Quad {
        source: Source::Texture(texture),
        uv: [0.0, 0.0, 1.0, 1.0],
        corners: [[0.0, 0.0], [0.0, 32.0], [32.0, 0.0], [32.0, 32.0]],
        colour: [1.0; 4],
        program,
        blend: Blend::Alpha,
        pc_texels: Some(PcTexels {
            size: [64, 64],
            bias_eighths,
        }),
    };
    let list = DrawList {
        passes: vec![Pass {
            target: Target::Display,
            clear: [0, 0, 0, 255],
            quads: vec![quad],
        }],
    };
    renderer.submit(&list).unwrap();
    let frame = renderer.read_frame().unwrap();
    frame[(16 * gfx::WIDTH as usize + 16) * 4]
}

/// Runs on the main thread (`harness = false`), as `mask` does: Dozen faults at exit when opened from a harness thread.
fn main() {
    let mut renderer = render_wgpu::Renderer::headless(render_wgpu::Grid::Display).unwrap();
    let black = [0, 0, 0, 255].repeat(64 * 64);
    let white = [255; 4].repeat(32 * 32);
    let texture = renderer
        .upload_levels(&[(64, 64, &black), (32, 32, &white)])
        .unwrap();
    let baked = Program::Filtered {
        filter: Filter::Inv { weight: 0 },
        premultiply: false,
    };
    for program in [Program::Texture, Program::Premultiplied, baked] {
        for (bias, weight) in [(0, 1.0), (-3, 0.625), (-8, 0.0)] {
            let got = f64::from(grey(&mut renderer, texture, program, bias)) / 255.0;
            assert!(
                (got - weight).abs() < 0.01,
                "{program:?} at {bias} eighths: {got}, want {weight}"
            );
        }
    }
}
