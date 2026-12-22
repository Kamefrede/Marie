use gfx::{Blend, CaptureSlot, DrawList, Pass, Program, Quad, Renderer as _, Source, Target};

const SLOT: CaptureSlot = CaptureSlot(0);

const fn quad(source: Source, [left, top, right, bottom]: [f32; 4]) -> Quad {
    Quad {
        source,
        uv: [0.0, 0.0, 1.0, 1.0],
        corners: [[left, top], [left, bottom], [right, top], [right, bottom]],
        colour: [1.0; 4],
        program: Program::Texture,
        blend: Blend::Alpha,
        pc_texels: None,
    }
}

/// The white pixels of a 1280x720 frame, as (x, y) in reading order.
fn white(frame: &[u8]) -> Vec<(usize, usize)> {
    frame
        .as_chunks::<4>()
        .0
        .iter()
        .enumerate()
        .filter(|(_, pixel)| pixel[..3] == [255; 3])
        .map(|(index, _)| (index % 1280, index / 1280))
        .collect()
}

/// Runs on the main thread (`harness = false`), as `mask` does: Dozen faults at exit when opened from a harness thread.
fn main() {
    let mut renderer = render_wgpu::Renderer::headless(render_wgpu::Grid::Pc).unwrap();
    let texture = renderer.upload(1, 1, &[255; 4]).unwrap();
    // Display corners on the PC's grid by (x, y - 2) * 4/3: top-left 3x3 at y 2 is the PC's 4x4 at the origin, and
    // the bottom-right 3x3 ending at y 542 is its last 4x4.
    let corners = [[0.0, 2.0, 3.0, 5.0], [957.0, 539.0, 960.0, 542.0]];
    // Into a capture first, then the capture across the whole grid, display rows 2 to 542, sampled at those rows as
    // the scene's overlap samples it: the capture is the PC's size too, so its texels land 1:1 and the frame reads
    // back exactly.
    let mut old = quad(Source::Capture(SLOT), [0.0, 2.0, 960.0, 542.0]);
    old.uv = [0.0, 2.0 / 544.0, 1.0, 542.0 / 544.0];
    let list = DrawList {
        passes: vec![
            Pass {
                target: Target::Capture(SLOT),
                clear: [0, 0, 0, 255],
                quads: corners
                    .map(|rect| quad(Source::Texture(texture), rect))
                    .to_vec(),
            },
            Pass {
                target: Target::Display,
                clear: [0, 0, 0, 255],
                quads: vec![old],
            },
        ],
    };
    renderer.submit(&list).unwrap();
    let frame = renderer.read_frame().unwrap();
    assert_eq!(frame.len(), 1280 * 720 * 4);
    let square = |left: usize, top: usize| {
        (top..top + 4).flat_map(move |y| (left..left + 4).map(move |x| (x, y)))
    };
    let expected: Vec<_> = square(0, 0).chain(square(1276, 716)).collect();
    assert_eq!(white(&frame), expected);
}
