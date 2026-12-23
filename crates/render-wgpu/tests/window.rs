//! What a window shows is the display's own frame: byte for byte in a 960x544 window, and whole between black bars in
//! one of another shape.

use gfx::{Blend, DrawList, Pass, Program, Quad, Renderer as _, Source, Target};
use render_wgpu::{Grid, Renderer, letterbox};

/// A picture of every byte value, no row or column like its neighbour, so a shifted or filtered pixel shows.
fn picture() -> Vec<u8> {
    let [width, height] = Grid::Display.size();
    (0..width * height)
        .flat_map(|texel| {
            let [x, y] = [texel % width, texel / width];
            [x * 7 + y, y * 5 + x, x ^ y, 255].map(|byte| u8::try_from(byte % 256).unwrap())
        })
        .collect()
}

/// Runs on the main thread (`harness = false`), as `mask` does: Dozen faults at exit when opened from a harness thread.
fn main() {
    assert_eq!(letterbox(Grid::Display, [960, 544]), [0, 0, 960, 544]);
    assert_eq!(letterbox(Grid::Display, [1920, 1080]), [7, 0, 1906, 1080]);
    assert_eq!(letterbox(Grid::Display, [960, 1000]), [0, 228, 960, 544]);

    let mut renderer = Renderer::headless(Grid::Display).unwrap();
    let texture = renderer.upload(960, 544, &picture()).unwrap();
    renderer
        .submit(&DrawList {
            passes: vec![Pass {
                target: Target::Display,
                clear: [0; 4],
                quads: vec![Quad {
                    source: Source::Texture(texture),
                    uv: [0.0, 0.0, 1.0, 1.0],
                    corners: [[0.0, 0.0], [0.0, 544.0], [960.0, 0.0], [960.0, 544.0]],
                    colour: [1.0; 4],
                    program: Program::Texture,
                    blend: Blend::Opaque,
                    pc_texels: None,
                }],
            }],
        })
        .unwrap();
    let frame = renderer.read_frame().unwrap();
    assert!(frame == picture(), "the headless frame is the picture");
    assert!(
        renderer.read_window([960, 544]).unwrap() == frame,
        "the window shows the headless frame's bytes"
    );

    let [width, height] = [1024_usize, 700];
    let shown = renderer.read_window([1024, 700]).unwrap();
    let [left, top, across, down] = letterbox(Grid::Display, [1024, 700]).map(|side| side as usize);
    assert_eq!([left, top, across, down], [0, 60, 1024, 580]);
    for (at, pixel) in shown.as_chunks::<4>().0.iter().enumerate() {
        let row = at / width;
        if row < top || row >= top + down {
            assert_eq!(*pixel, [0, 0, 0, 255], "row {row} is a bar");
        }
    }
    let texel = |bytes: &[u8], pitch: usize, x: usize, y: usize| {
        let at = (y * pitch + x) * 4;
        [bytes[at], bytes[at + 1], bytes[at + 2]]
    };
    assert_eq!(texel(&shown, width, 0, top), texel(&frame, 960, 0, 0));
    assert_eq!(
        texel(&shown, width, width - 1, height - top - 1),
        texel(&frame, 960, 959, 543)
    );
    println!("window: ok");
}
