//! The backlog's open, drawn: one plain overlap blends the story out over the whole new screen, so half way a pixel
//! under the backlog's five opaque layers is the mean of the story and the backlog, as the PC's `EFFECT_overlap`.

use gfx::{CaptureSlot, Renderer as _, TextureId, WIDTH};
use scene::{Content, Layer, Scene, Tile, Tween};

const SIDE: u32 = 16;
const FADE: u64 = 300_000;

fn square(texture: TextureId) -> Layer {
    Layer {
        content: Content::Picture(vec![Tile {
            texture,
            x: 0,
            y: 0,
            width: SIDE,
            height: SIDE,
            shown: [SIDE; 2],
            border: 0,
        }]),
        scale: [4.0; 2],
        turn: 0.0,
        offset: [0.0; 2],
        opacity: Tween::constant(1.0),
        blend: gfx::Blend::Alpha,
        filter: None,
        standard: None,
    }
}

const fn pixel(frame: &[u8], x: u32, y: u32) -> [u8; 3] {
    let at = ((y * WIDTH + x) * 4) as usize;
    [frame[at], frame[at + 1], frame[at + 2]]
}

fn assert_near(got: [u8; 3], want: [u8; 3], what: &str) {
    let close = got
        .iter()
        .zip(want)
        .all(|(got, want)| got.abs_diff(want) <= 2);
    assert!(close, "{what}: {got:?}, want {want:?}");
}

/// Runs on the main thread (`harness = false`), as `crossfade` does.
fn main() {
    let mut renderer = render_wgpu::Renderer::headless(render_wgpu::Grid::Display).unwrap();
    let solid = |renderer: &mut render_wgpu::Renderer, rgba: [u8; 4]| {
        let texels: Vec<u8> = (0..SIDE * SIDE).flat_map(|_| rgba).collect();
        renderer.upload(SIDE, SIDE, &texels).unwrap()
    };
    let white = solid(&mut renderer, [255; 4]);
    let red = solid(&mut renderer, [255, 0, 0, 255]);
    let under = [
        [0, 0, 0, 255],
        [0, 0, 255, 255],
        [255, 255, 255, 255],
        [0, 0, 255, 255],
    ]
    .map(|rgba| solid(&mut renderer, rgba));
    let green = solid(&mut renderer, [0, 255, 0, 255]);

    let mut scene = Scene {
        white,
        layers: vec![square(red)],
        window: Vec::new(),
        overlap: None,
        effect: None,
        aspect: format::tf::Aspect::Wide,
        staged: 0,
    };
    scene.begin_overlap(0, 0, FADE, CaptureSlot(2), None);
    scene.layers = under.iter().copied().chain([green]).map(square).collect();
    let mut draw = |time| {
        renderer.submit(&scene.frame(time)).unwrap();
        renderer.read_frame().unwrap()
    };

    assert_near(pixel(&draw(0), 8, 8), [255, 0, 0], "the story at the start");
    assert_near(
        pixel(&draw(FADE / 2), 8, 8),
        [127, 127, 0],
        "half way: the mean of the story and the backlog's top",
    );
    assert_near(
        pixel(&draw(FADE), 8, 8),
        [0, 255, 0],
        "the backlog at the end",
    );
}
