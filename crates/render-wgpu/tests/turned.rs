//! A turned picture of four tiles, drawn: tiles that share an edge leave no gap and draw no pixel twice along it,
//! at an angle as straight. Half-opaque white over black shows a gap as black and a double edge as brighter.

use gfx::{Renderer as _, WIDTH};
use scene::{Content, Layer, Scene, Tile, Tween};

const SIDE: u32 = 16;
const SCALE: f32 = 8.0;
const TURN: f32 = std::f32::consts::FRAC_PI_6;
const ORIGIN: [f32; 2] = [480.0, 140.0];

const fn red(frame: &[u8], [x, y]: [f32; 2]) -> u8 {
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "points on the display"
    )]
    let [x, y] = [x.floor() as usize, y.floor() as usize];
    frame[(y * WIDTH as usize + x) * 4]
}

/// Runs on the main thread (`harness = false`), as `mask` does: Dozen faults at exit when opened from a harness thread.
fn main() {
    let mut renderer = render_wgpu::Renderer::headless(render_wgpu::Grid::Display).unwrap();
    let texels: Vec<u8> = (0..SIDE * SIDE).flat_map(|_| [255; 4]).collect();
    let white = renderer.upload(SIDE, SIDE, &texels).unwrap();
    let tile = |x, y| Tile {
        texture: white,
        x,
        y,
        width: SIDE,
        height: SIDE,
        shown: [SIDE; 2],
        border: 0,
    };
    let picture = Layer {
        content: Content::Picture(vec![
            tile(0, 0),
            tile(SIDE, 0),
            tile(0, SIDE),
            tile(SIDE, SIDE),
        ]),
        scale: [SCALE; 2],
        turn: TURN,
        offset: ORIGIN,
        opacity: Tween::constant(0.5),
        blend: gfx::Blend::Alpha,
        filter: None,
        standard: None,
    };
    let scene = Scene {
        white,
        layers: vec![picture],
        window: Vec::new(),
        overlap: None,
        effect: None,
        aspect: format::tf::Aspect::Wide,
        staged: 0,
    };
    renderer.submit(&scene.frame(0)).unwrap();
    let frame = renderer.read_frame().unwrap();

    let half = 127;
    let brighter = frame
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|pixel| pixel[0] > half + 2)
        .count();
    assert_eq!(brighter, 0, "no pixel is drawn twice");
    let (sin, cos) = TURN.sin_cos();
    let shown = |[x, y]: [f32; 2]| {
        let [x, y] = [x * SCALE, y * SCALE];
        [
            cos.mul_add(x, (-sin).mul_add(y, ORIGIN[0])),
            sin.mul_add(x, cos.mul_add(y, ORIGIN[1])),
        ]
    };
    let seam = 16.0;
    let mut checked = 0;
    for step in 1..64u8 {
        let along = f32::from(step) / 2.0;
        for point in [[seam, along], [along, seam]] {
            let got = red(&frame, shown(point));
            assert!(got.abs_diff(half) <= 2, "the seam at {point:?} reads {got}");
            checked += 1;
        }
    }
    assert_eq!(checked, 126);
    assert!(
        red(&frame, shown([-1.0, 16.0])) == 0,
        "black outside the picture"
    );
}
