use gfx::{Blend, DrawList, Pass, Program, Quad, Renderer as _, Source, Target};

/// One texel drawn over a cleared display with `blend`: the display's top-left pixel.
fn draw(
    renderer: &mut render_wgpu::Renderer,
    clear: [u8; 4],
    texel: [u8; 4],
    blend: Blend,
) -> [u8; 4] {
    let texture = renderer.upload(1, 1, &texel).unwrap();
    let quad = Quad {
        source: Source::Texture(texture),
        uv: [0.0, 0.0, 1.0, 1.0],
        corners: [[0.0, 0.0], [0.0, 8.0], [8.0, 0.0], [8.0, 8.0]],
        colour: [1.0; 4],
        program: Program::Texture,
        blend,
        pc_texels: None,
    };
    let list = DrawList {
        passes: vec![Pass {
            target: Target::Display,
            clear,
            quads: vec![quad],
        }],
    };
    renderer.submit(&list).unwrap();
    let frame = renderer.read_frame().unwrap();
    renderer.free(texture);
    [frame[0], frame[1], frame[2], frame[3]]
}

/// Runs on the main thread (`harness = false`), as `mask` does: Dozen faults at exit when opened from a harness thread.
fn main() {
    let mut renderer = render_wgpu::Renderer::headless(render_wgpu::Grid::Display).unwrap();
    // The PC's <ef> pass B blend [1,5,2,1]: src * src_alpha + dst, clamped; the target's alpha is kept.
    let cases = [
        ([64, 64, 64, 255], [200, 100, 0, 128], [164, 114, 64, 255]),
        (
            [64, 64, 64, 255],
            [255, 255, 255, 255],
            [255, 255, 255, 255],
        ),
        ([10, 20, 30, 200], [255, 0, 0, 0], [10, 20, 30, 200]),
    ];
    for (clear, texel, expected) in cases {
        let got = draw(&mut renderer, clear, texel, Blend::Add);
        let close = got
            .iter()
            .zip(expected)
            .all(|(got, want)| got.abs_diff(want) <= 1);
        assert!(
            close,
            "clear {clear:?} texel {texel:?}: {got:?}, want {expected:?}"
        );
    }
}
