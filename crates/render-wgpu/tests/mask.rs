use gfx::{Blend, DrawList, Pass, Program, Quad, Renderer as _, Source, Target};

/// A white texel with mask value `mask` drawn with the mask program over black: the display's top-left pixel keeps
/// `255 x clamp(2 - m - 2 x progress)`, the weight the PC's `EFFECT_overlap` gives the old screen.
fn weight(renderer: &mut render_wgpu::Renderer, mask: u8, progress: f32) -> u8 {
    let texture = renderer.upload(1, 1, &[255, 255, 255, mask]).unwrap();
    let quad = Quad {
        source: Source::Texture(texture),
        uv: [0.0, 0.0, 1.0, 1.0],
        corners: [[0.0, 0.0], [0.0, 8.0], [8.0, 0.0], [8.0, 8.0]],
        colour: [1.0; 4],
        program: Program::Mask { progress },
        blend: Blend::Alpha,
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
    renderer.free(texture);
    frame[0]
}

/// Runs on the main thread (`harness = false`): under WSL, a process that opened Dozen from a test-harness thread
/// faults at exit (SIGSEGV even with the renderer leaked); the same open and drop on the main thread exits 0.
fn main() {
    let mut renderer = render_wgpu::Renderer::headless().unwrap();
    // (mask byte, progress, expected byte): s = 1 - 2 x progress, weight = clamp(1 - m + s).
    let cases = [
        (255, 0.0, 255),
        (0, 1.0, 0),
        (0, 0.5, 255),
        (255, 0.5, 0),
        (51, 0.5, 204),
        (51, 0.75, 77),
        (204, 0.25, 178),
        (0, 0.75, 128),
        (255, 0.25, 128),
    ];
    for (mask, progress, expected) in cases {
        let got = weight(&mut renderer, mask, progress);
        assert!(
            got.abs_diff(expected) <= 1,
            "mask {mask} progress {progress}: {got}, want {expected}"
        );
    }
}
