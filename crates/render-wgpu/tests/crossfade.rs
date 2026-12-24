//! A character's picture change, drawn: the screen shows (1 - p) x (under + old) + p x (under + new), the PC's `OL3D`
//! crossfade, so where old and new both cover a pixel the background never shows.

use gfx::{CaptureSlot, Renderer as _, TextureId, WIDTH};
use scene::{Content, Crossfade, Ease, Layer, Scene, Tile, Tween};

const SIDE: u32 = 16;
/// The fade's length; the frame at half of it shows p = 1/2.
const FADE: u64 = 350_000;

fn square(texture: TextureId, left: f32) -> Layer {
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
        scale: [1.0; 2],
        turn: 0.0,
        offset: [left, 0.0],
        opacity: Tween::constant(1.0),
        blend: gfx::Blend::Alpha,
        filter: None,
        standard: None,
    }
}

/// A crossfade from `old` to `new` in `slot`, starting at 0.
const fn crossfade(slot: u8, old: Vec<Layer>, new: Vec<Layer>) -> Layer {
    Layer {
        content: Content::Crossfade(Crossfade {
            slot: CaptureSlot(slot),
            progress: Tween {
                start: 0,
                duration: FADE,
                from: 0.0,
                to: 1.0,
                ease: Ease::Linear,
            },
            old,
            new,
            rule: None,
        }),
        scale: [1.0; 2],
        turn: 0.0,
        offset: [0.0; 2],
        opacity: Tween::constant(1.0),
        blend: gfx::Blend::Over,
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

/// Runs on the main thread (`harness = false`), as `mask` does: Dozen faults at exit when opened from a harness thread.
fn main() {
    let mut renderer = render_wgpu::Renderer::headless(render_wgpu::Grid::Display).unwrap();
    let solid = |renderer: &mut render_wgpu::Renderer, rgba: [u8; 4]| {
        let texels: Vec<u8> = (0..SIDE * SIDE).flat_map(|_| rgba).collect();
        renderer.upload(SIDE, SIDE, &texels).unwrap()
    };
    let white = solid(&mut renderer, [255; 4]);
    let red = solid(&mut renderer, [255, 0, 0, 255]);
    let green = solid(&mut renderer, [0, 255, 0, 255]);
    let blue = solid(&mut renderer, [0, 0, 255, 255]);
    let background = Layer {
        scale: [8.0; 2],
        ..square(red, 0.0)
    };
    // Character one changes green to blue at x 0; character two at x 32 changes blue to green, its old picture also
    // covering x 48, where its new one does not.
    let scene = Scene {
        white,
        layers: vec![
            background,
            crossfade(2, vec![square(green, 0.0)], vec![square(blue, 0.0)]),
            crossfade(
                3,
                vec![square(blue, 32.0), square(blue, 48.0)],
                vec![square(green, 32.0)],
            ),
        ],
        window: Vec::new(),
        overlap: None,
        effect: None,
        aspect: format::tf::Aspect::Wide,
        staged: 0,
    };
    let mut draw = |time| {
        renderer.submit(&scene.frame(time)).unwrap();
        renderer.read_frame().unwrap()
    };

    let start = draw(0);
    assert_near(pixel(&start, 8, 8), [0, 255, 0], "one at p 0");
    assert_near(pixel(&start, 40, 8), [0, 0, 255], "two at p 0");
    assert_near(pixel(&start, 56, 8), [0, 0, 255], "two's old alone at p 0");

    let half = draw(FADE / 2);
    assert_near(pixel(&half, 8, 8), [0, 127, 127], "one at p 1/2: no red");
    assert_near(pixel(&half, 40, 8), [0, 127, 127], "two at p 1/2: no red");
    assert_near(
        pixel(&half, 56, 8),
        [127, 0, 127],
        "two's old alone at p 1/2: half the background",
    );
    assert_near(pixel(&half, 100, 8), [255, 0, 0], "background outside");

    for step in 0..=20 {
        let frame = draw(FADE * step / 20);
        assert_eq!(
            pixel(&frame, 8, 8)[0],
            0,
            "the background never shows where both pictures cover it, step {step}"
        );
    }

    let end = draw(FADE);
    assert_near(pixel(&end, 8, 8), [0, 0, 255], "one at p 1");
    assert_near(pixel(&end, 40, 8), [0, 255, 0], "two at p 1");
    assert_near(pixel(&end, 56, 8), [255, 0, 0], "two's old gone at p 1");
}
