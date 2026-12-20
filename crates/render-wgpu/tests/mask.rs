use gfx::{Blend, DrawList, Pass, Program, Quad, Renderer as _, Source, Target};

/// A white texel with mask value `mask` drawn with the mask program over black: the display's top-left pixel keeps
/// `clamp(255 - m + sweep, 0, 255)`, the weight the PC's `EFFECT_overlap` gives the old screen.
fn weight(renderer: &mut render_wgpu::Renderer, mask: u8, sweep: i16) -> u8 {
    let texture = renderer.upload(1, 1, &[255, 255, 255, mask]).unwrap();
    let quad = Quad {
        source: Source::Texture(texture),
        uv: [0.0, 0.0, 1.0, 1.0],
        corners: [[0.0, 0.0], [0.0, 8.0], [8.0, 0.0], [8.0, 8.0]],
        colour: [1.0; 4],
        program: Program::Mask { sweep },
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
    // (mask byte, sweep byte, expected byte): the PC's 8-bit stages, clamp(255 - m + sweep, 0, 255), exactly.
    let cases = [
        (255, 255, 255),
        (0, -255, 0),
        (0, 0, 255),
        (255, 0, 0),
        (51, 0, 204),
        (51, -127, 77),
        (204, 127, 178),
        (0, -127, 128),
        (255, 127, 127),
        (255, 101, 101),
        (1, -254, 0),
        (128, 1, 128),
    ];
    for (mask, sweep, expected) in cases {
        let got = weight(&mut renderer, mask, sweep);
        assert_eq!(got, expected, "mask {mask} sweep {sweep}");
    }
}
