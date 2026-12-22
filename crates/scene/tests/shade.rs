//! A `<cg wipe='shade'>` over 1 s: the old screen captured, blurred once each 60 Hz step, faded linearly over the new.

use gfx::{Blend, CaptureSlot, Program, Source, Target, TextureId};
use scene::{Content, Layer, Scene, Tween};

const FRAME: u64 = 1_000_000 / 30;
const SLOT: CaptureSlot = CaptureSlot(0);
const BLUR: CaptureSlot = CaptureSlot(2);

fn fill(colour: [u8; 4]) -> Layer {
    Layer {
        content: Content::fill(colour),
        scale: [1.0; 2],
        turn: 0.0,
        offset: [0.0, 0.0],
        opacity: Tween::constant(1.0),
        blend: Blend::Alpha,
        filter: None,
    }
}

fn shade() -> Scene {
    let mut scene = Scene {
        white: TextureId(0),
        layers: vec![fill([255, 0, 0, 255])],
        window: Vec::new(),
        overlap: None,
        effect: None,
    };
    scene.begin_shade(FRAME, FRAME, 30 * FRAME, SLOT, BLUR);
    scene.layers.push(fill([0, 0, 255, 255]));
    scene
}

/// The blur passes of a frame, as (target, source) slots.
fn blurs(scene: &Scene, frame: u64) -> Vec<(CaptureSlot, CaptureSlot)> {
    scene
        .frame(frame * FRAME)
        .passes
        .iter()
        .filter(|pass| {
            pass.quads.len() == 4 && pass.quads.iter().all(|quad| quad.blend == Blend::Sum)
        })
        .map(|pass| {
            let Target::Capture(target) = pass.target else {
                panic!("a blur step draws into a capture");
            };
            let Source::Capture(source) = pass.quads[0].source else {
                panic!("a blur step samples a capture");
            };
            (target, source)
        })
        .collect()
}

/// The display's last quad: the old screen over the new.
fn old(scene: &Scene, frame: u64) -> (Source, f32) {
    let list = scene.frame(frame * FRAME);
    let display = list.passes.last().expect("a display pass");
    let quad = display.quads.last().expect("a quad");
    assert_eq!((quad.program, quad.blend), (Program::Texture, Blend::Alpha));
    (quad.source, quad.colour[3])
}

#[test]
fn the_old_screen_blurs_twice_a_frame_and_fades_linearly_over_the_new() {
    let scene = shade();

    assert!(scene.captures(FRAME), "the start captures the old screen");
    assert!(blurs(&scene, 1).is_empty(), "the start frame takes no step");
    let (source, alpha) = old(&scene, 1);
    assert_eq!((source, alpha), (Source::Capture(SLOT), 1.0));

    for frame in 2..31 {
        assert!(
            scene.captures(frame * FRAME),
            "frame {frame} must be drawn: the blur builds on it"
        );
        assert_eq!(
            blurs(&scene, frame),
            [(BLUR, SLOT), (SLOT, BLUR)],
            "frame {frame}"
        );
        let (source, alpha) = old(&scene, frame);
        assert_eq!(
            source,
            Source::Capture(SLOT),
            "two steps end where they began"
        );
        #[allow(clippy::cast_precision_loss, reason = "small frame counts")]
        let linear = 1.0 - (frame - 1) as f32 / 30.0;
        assert!(
            (alpha - linear).abs() < 1.0 / 255.0,
            "frame {frame}: alpha {alpha}, linear {linear}"
        );
    }

    let end = scene.frame(31 * FRAME);
    assert_eq!(end.passes.len(), 1, "the end draws the new picture alone");
    assert!(!scene.captures(31 * FRAME));
}

#[test]
fn a_blur_step_weighs_its_four_taps_to_one() {
    let scene = shade();
    let list = scene.frame(2 * FRAME);
    let step = list
        .passes
        .iter()
        .find(|pass| pass.target == Target::Capture(BLUR))
        .expect("a step into the blur slot");
    assert_eq!(step.clear, [0, 0, 0, 255]);
    let weights: Vec<f32> = step.quads.iter().map(|quad| quad.colour[0]).collect();
    assert_eq!(weights, [0.375, 0.375, 0.125, 0.125]);
    let offsets: Vec<[f32; 2]> = step
        .quads
        .iter()
        .map(|quad| [quad.uv[0], quad.uv[1]])
        .collect();
    for [u, v] in &offsets {
        assert!((u.abs() * 960.0 - 0.5625).abs() < 1e-4 && (v.abs() * 544.0 - 0.5625).abs() < 1e-4);
    }
    assert_eq!(
        offsets[0],
        offsets[1].map(|x| -x),
        "the first two taps share one diagonal"
    );
    assert_eq!(offsets[2], offsets[3].map(|x| -x), "the last two the other");
}
