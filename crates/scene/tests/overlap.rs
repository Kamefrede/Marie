//! A picture change through the overlap transition, as the replay drives it: black, then a tiled picture over 700 ms.

use gfx::{Blend, CaptureSlot, Program, Quad, Source, Target, TextureId};
use scene::{Content, Layer, Scene, Tween};

const FRAME: u64 = 1_000_000 / 30;
const SLOT: CaptureSlot = CaptureSlot(0);
const MASK: TextureId = TextureId(9);

fn change() -> Scene {
    let mut scene = Scene {
        white: TextureId(0),
        layers: vec![Layer {
            content: Content::fill([0, 0, 0, 255]),
            scale: [1.0; 2],
            offset: [0.0, 0.0],
            opacity: Tween::constant(1.0),
            blend: gfx::Blend::Alpha,
        }],
        window: Vec::new(),
        overlap: None,
        effect: None,
    };
    scene.begin_overlap(FRAME, FRAME, 21 * FRAME, SLOT, Some(MASK));
    let tiles = vec![
        scene::Tile {
            texture: TextureId(1),
            x: 0,
            y: 0,
            width: 256,
            height: 256,
            shown: [256, 256],
        },
        scene::Tile {
            texture: TextureId(2),
            x: 256,
            y: 0,
            width: 64,
            height: 256,
            shown: [64, 256],
        },
    ];
    scene.layers.push(Layer {
        content: Content::Picture(tiles),
        scale: [0.6; 2],
        offset: [0.0, -88.0],
        opacity: Tween::constant(1.0),
        blend: gfx::Blend::Alpha,
    });
    scene
}

#[test]
fn shows_the_old_picture_then_captures_it_once_sweeps_the_mask_and_ends() {
    let scene = change();
    let before = scene.frame(0);
    assert_eq!(before.passes.len(), 1);
    assert_eq!(before.passes[0].quads.len(), 1);
    assert_eq!(
        before.passes[0].quads[0].source,
        Source::Texture(TextureId(0))
    );

    let first = scene.frame(FRAME);
    assert_eq!(first.passes.len(), 2);
    assert_eq!(first.passes[0].target, Target::Capture(SLOT));
    let mask = first.passes[0].quads[1];
    assert_eq!(
        (mask.source, mask.program, mask.blend),
        (
            Source::Texture(MASK),
            Program::RedAsAlpha,
            Blend::ReplaceAlpha
        )
    );
    assert_eq!(
        first.passes[0].quads[0].source,
        Source::Texture(TextureId(0))
    );
    let display = &first.passes[1];
    assert_eq!(display.target, Target::Display);
    assert_eq!(display.quads.len(), 4);
    assert_eq!(
        display.quads[1].corners[3],
        [
            256.0f32.mul_add(0.6, 64.0 * 0.6),
            256.0f32.mul_add(0.6, -88.0)
        ]
    );
    let steps = |quads: &[Quad]| {
        [
            (quads[2].program, quads[2].blend),
            (quads[3].program, quads[3].blend),
        ]
    };
    assert_eq!(
        steps(&display.quads),
        [
            (Program::MaskWeight { sweep: 255 }, Blend::Fade),
            (Program::Mask { sweep: 255 }, Blend::Sum)
        ],
        "the PC's two EFFECT_overlap draws: the new picture faded, then the old one added"
    );
    let area = [[0.0, 2.0], [0.0, 542.0], [960.0, 2.0], [960.0, 542.0]];
    assert_eq!(
        (mask.corners, mask.uv),
        (area, [0.0, 0.0, 1.0, 1.0]),
        "the whole mask over the picture area, the PC's back buffer"
    );
    for step in &display.quads[2..] {
        assert_eq!(
            (step.corners, step.uv),
            (area, [0.0, 2.0 / 544.0, 1.0, 542.0 / 544.0]),
            "the capture's picture area over the picture area"
        );
    }

    let middle = scene.frame(FRAME + 21 * FRAME / 2);
    assert_eq!(middle.passes.len(), 1);
    assert_eq!(
        middle.passes[0].quads[3].program,
        Program::Mask { sweep: 0 }
    );
    // A quarter through, |2p - 1| x 255 = 127.5: the PC cuts the sweep byte to 127, not 128.
    let quarter = scene.frame(FRAME + 21 * FRAME / 4);
    assert_eq!(
        quarter.passes[0].quads[3].program,
        Program::Mask { sweep: 127 }
    );
    let three_quarters = scene.frame(FRAME + 21 * FRAME * 3 / 4);
    assert_eq!(
        three_quarters.passes[0].quads[3].program,
        Program::Mask { sweep: -127 }
    );

    let after = scene.frame(22 * FRAME);
    assert_eq!(after.passes.len(), 1);
    assert_eq!(after.passes[0].quads.len(), 2);
}

#[test]
fn without_a_mask_the_old_picture_fades_evenly() {
    let mut scene = change();
    scene.overlap.as_mut().unwrap().mask = None;
    let quad = scene.frame(FRAME + 7 * FRAME).passes[0].quads[2];
    assert_eq!(quad.program, Program::Texture);
    assert!((quad.colour[3] - 2.0 / 3.0).abs() < 0.01);
}
