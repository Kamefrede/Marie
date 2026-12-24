//! A screen's sweep over a page, drawn both ways: the page's message window and text go with the story under the one
//! crossfade, so half way each of their pixels is the mean of the story's side and the screen's.

use gfx::{CaptureSlot, Quad, Renderer as _, Source, TextureId, WIDTH};
use scene::text::splice;
use scene::{Content, Layer, Scene, Tile, Tween};

const SIDE: u32 = 16;
const FADE: u64 = 300_000;
/// Where the page's text, the window's frame and the story alone show.
const TEXT: [u32; 2] = [8, 8];
const WINDOW: [u32; 2] = [136, 8];
const STORY: [u32; 2] = [40, 40];

const fn layer(content: Content, offset: [f32; 2]) -> Layer {
    Layer {
        content,
        scale: [4.0; 2],
        turn: 0.0,
        offset,
        opacity: Tween::constant(1.0),
        blend: gfx::Blend::Alpha,
        filter: None,
        standard: None,
    }
}

fn square(texture: TextureId, offset: [f32; 2]) -> Layer {
    let tile = Tile {
        texture,
        x: 0,
        y: 0,
        width: SIDE,
        height: SIDE,
        shown: [SIDE; 2],
        border: 0,
    };
    layer(Content::Picture(vec![tile]), offset)
}

/// The page's text: one opaque quad over `TEXT`.
fn page(texture: TextureId) -> Vec<Quad> {
    let side = 16.0;
    vec![Quad {
        source: Source::Texture(texture),
        uv: [0.0, 0.0, 1.0, 1.0],
        corners: [[0.0, 0.0], [0.0, side], [side, 0.0], [side, side]],
        colour: [1.0; 4],
        program: gfx::Program::Texture,
        blend: gfx::Blend::Alpha,
        pc_texels: None,
    }]
}

const fn pixel(frame: &[u8], [x, y]: [u32; 2]) -> [u8; 3] {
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

struct Sides {
    story: Vec<Layer>,
    window: Vec<Layer>,
    screen: Vec<Layer>,
}

fn draw(
    renderer: &mut render_wgpu::Renderer,
    scene: &Scene,
    text: TextureId,
    time: u64,
) -> Vec<u8> {
    let (mut list, marks) = scene.marked_frame(time);
    splice(&mut list, &marks, || page(text), &[]);
    renderer.submit(&list).unwrap();
    renderer.read_frame().unwrap()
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
    let blue = solid(&mut renderer, [0, 0, 255, 255]);
    let green = solid(&mut renderer, [0, 255, 0, 255]);
    let sides = Sides {
        story: vec![square(red, [0.0; 2]), layer(Content::Window, [0.0; 2])],
        window: vec![square(blue, [128.0, 0.0])],
        screen: vec![
            layer(Content::Window, [0.0; 2]),
            layer(Content::fill([255; 4]), [0.0; 2]),
        ],
    };
    let mut scene = Scene {
        white,
        layers: Vec::new(),
        window: Vec::new(),
        overlap: None,
        effect: None,
        aspect: format::tf::Aspect::Wide,
        staged: 0,
    };

    // The open: the story with its window and page, then the screen with the window hidden.
    scene.layers.clone_from(&sides.story);
    scene.window.clone_from(&sides.window);
    scene.begin_sweep(0, 0, FADE, CaptureSlot(2), None);
    scene.layers.clone_from(&sides.screen);
    scene.window.clear();
    let first = draw(&mut renderer, &scene, green, 0);
    assert_near(
        pixel(&first, TEXT),
        [0, 255, 0],
        "open, first frame: the page",
    );
    assert_near(
        pixel(&first, WINDOW),
        [0, 0, 255],
        "open, first frame: the window",
    );
    let half = draw(&mut renderer, &scene, green, FADE / 2);
    assert_near(
        pixel(&half, TEXT),
        [127, 255, 127],
        "open, half way: the page",
    );
    assert_near(
        pixel(&half, WINDOW),
        [127, 127, 255],
        "open, half way: the window",
    );
    assert_near(
        pixel(&half, STORY),
        [255, 127, 127],
        "open, half way: the story",
    );

    // The close: the screen, then the story with its window and page shown again.
    scene.overlap = None;
    scene.begin_sweep(FADE, FADE, FADE, CaptureSlot(2), None);
    scene.layers.clone_from(&sides.story);
    scene.window.clone_from(&sides.window);
    let first = draw(&mut renderer, &scene, green, FADE);
    assert_near(
        pixel(&first, TEXT),
        [255, 255, 255],
        "close, first frame: no page over the screen",
    );
    assert_near(
        pixel(&first, WINDOW),
        [255, 255, 255],
        "close, first frame: no window over the screen",
    );
    let half = draw(&mut renderer, &scene, green, FADE + FADE / 2);
    assert_near(
        pixel(&half, TEXT),
        [127, 255, 127],
        "close, half way: the page",
    );
    assert_near(
        pixel(&half, WINDOW),
        [127, 127, 255],
        "close, half way: the window",
    );
    assert_near(
        pixel(&half, STORY),
        [255, 127, 127],
        "close, half way: the story",
    );
}
