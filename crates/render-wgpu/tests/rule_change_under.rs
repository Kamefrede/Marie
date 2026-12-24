//! A rule picture's change (`mask-src`) of translucent pictures over a coloured layer under it, drawn: each pixel the
//! new picture covers shows (1 - w') (under + old) + w' (under + new), as the PC's capture does (main-7 run `layer2`).

use gfx::{CaptureSlot, Renderer as _, TextureId, WIDTH};
use scene::{Content, Crossfade, Ease, Layer, Mask, Rule, Scene, Tile, Tween};

/// The change's length.
const CHANGE: u64 = 300_000;
const MASK_BYTES: [u8; 5] = [0, 64, 128, 192, 255];
/// The PC's picture area, the mask's size.
const PC: [u32; 2] = [1280, 720];
/// The PC pixels of one mask band, a fifth of the width.
const BAND: u32 = PC[0] / 5;
const OLD: [u8; 3] = [200, 40, 10];
const NEW: [u8; 3] = [20, 180, 240];
const UNDER: [u8; 3] = [60, 220, 90];
/// The old and new pictures' alpha.
const TRANSLUCENT: u8 = 128;
/// Where the moved pictures sit on the display, and how tall each is.
const LEFT: f32 = 0.0;
const TOP: f32 = 62.0;
const TOP_ROW: u32 = 62;
const OLD_HEIGHT: u32 = 300;
const NEW_HEIGHT: u32 = 200;

fn picture(texture: TextureId, height: u32) -> Layer {
    Layer {
        content: Content::Picture(vec![Tile {
            texture,
            x: 0,
            y: 0,
            width: WIDTH,
            height,
            shown: [WIDTH, height],
            border: 0,
        }]),
        scale: [1.0; 2],
        turn: 0.0,
        offset: [LEFT, TOP],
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

/// The PC's sweep at `progress`: 255 at the start, -255 at the end.
fn sweep(progress: f64) -> f64 {
    255.0 * 2.0f64.mul_add(-progress, 1.0)
}

fn mix(old: [f64; 3], new: [f64; 3], weight: f64) -> [f64; 3] {
    [0, 1, 2].map(|at| (1.0 - weight).mul_add(old[at], weight * new[at]))
}

/// `picture` drawn at alpha [`TRANSLUCENT`] over `under`.
fn over(picture: [u8; 3], under: [u8; 3]) -> [f64; 3] {
    let alpha = f64::from(TRANSLUCENT) / 255.0;
    [0, 1, 2].map(|at| alpha.mul_add(f64::from(picture[at]), (1.0 - alpha) * f64::from(under[at])))
}

fn assert_within_two(got: [u8; 3], want: [f64; 3], what: &str) {
    let close = got
        .iter()
        .zip(want)
        .all(|(&got, want)| (f64::from(got) - want).abs() <= 2.0);
    assert!(close, "{what}: {got:?}, want {want:?}");
}

/// Runs on the main thread (`harness = false`), as `crossfade` does.
fn main() {
    let mut renderer = render_wgpu::Renderer::headless(render_wgpu::Grid::Display).unwrap();
    let solid = |renderer: &mut render_wgpu::Renderer, height: u32, rgb: [u8; 3], alpha: u8| {
        let texels: Vec<u8> = (0..WIDTH * height)
            .flat_map(|_| [rgb[0], rgb[1], rgb[2], alpha])
            .collect();
        renderer.upload(WIDTH, height, &texels).unwrap()
    };
    let white = renderer.upload(1, 1, &[255; 4]).unwrap();
    let under = solid(&mut renderer, OLD_HEIGHT, UNDER, 255);
    let old = solid(&mut renderer, OLD_HEIGHT, OLD, TRANSLUCENT);
    let new = solid(&mut renderer, NEW_HEIGHT, NEW, TRANSLUCENT);
    let pitch = (PC[0] as usize + 1) * 4;
    let mut texels = vec![0; pitch * (PC[1] as usize + 1)];
    for row in texels.chunks_exact_mut(pitch).take(PC[1] as usize) {
        for x in 0..PC[0] {
            let byte = MASK_BYTES[(x / BAND) as usize];
            let at = x as usize * 4;
            row[at..at + 4].copy_from_slice(&[byte, byte, byte, 255]);
        }
    }
    scene::pad_mask(&mut texels, pitch, PC);
    let mask = Mask {
        texture: renderer.upload(PC[0] + 1, PC[1] + 1, &texels).unwrap(),
        size: PC,
        aspect: format::tf::Aspect::Wide,
    };
    let change = Layer {
        content: Content::Crossfade(Crossfade {
            slot: CaptureSlot(2),
            progress: Tween {
                start: 0,
                duration: CHANGE,
                from: 0.0,
                to: 1.0,
                ease: Ease::Linear,
            },
            old: vec![picture(old, OLD_HEIGHT)],
            new: vec![picture(new, NEW_HEIGHT)],
            rule: Some(Rule {
                mask,
                slot: CaptureSlot(3),
            }),
        }),
        scale: [1.0; 2],
        turn: 0.0,
        offset: [0.0; 2],
        opacity: Tween::constant(1.0),
        blend: gfx::Blend::Over,
        filter: None,
        standard: None,
    };
    let scene = Scene {
        white,
        layers: vec![picture(under, OLD_HEIGHT), change],
        window: Vec::new(),
        overlap: None,
        effect: None,
        aspect: format::tf::Aspect::Wide,
        staged: 0,
    };

    let band_x = |band: u32| (band * BAND + BAND / 2) * 3 / 4;
    let inside_new = TOP_ROW + NEW_HEIGHT / 2;
    let old_alone = TOP_ROW + NEW_HEIGHT.midpoint(OLD_HEIGHT);
    for quarter in 0..=4_u64 {
        let progress = f64::from(u8::try_from(quarter).unwrap()) / 4.0;
        renderer.submit(&scene.frame(CHANGE * quarter / 4)).unwrap();
        let frame = renderer.read_frame().unwrap();
        for (band, byte) in (0..).zip(MASK_BYTES) {
            let weight = (f64::from(byte) - sweep(progress)).clamp(0.0, 255.0) / 255.0;
            assert_within_two(
                pixel(&frame, band_x(band), inside_new),
                mix(over(OLD, UNDER), over(NEW, UNDER), weight),
                &format!("mask byte {byte} at p {progress}"),
            );
            assert_within_two(
                pixel(&frame, band_x(band), old_alone),
                over(OLD, UNDER),
                &format!("outside the new picture, mask byte {byte} at p {progress}"),
            );
        }
    }
}
