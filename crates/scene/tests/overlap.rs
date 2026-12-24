//! A picture change through the overlap transition, as the replay drives it: black, then a tiled picture over 700 ms.

use gfx::{Blend, CaptureSlot, Program, Quad, Source, Target, TextureId};
use scene::{Content, Layer, Mask, Scene, Tween};

const FRAME: u64 = 1_000_000 / 30;
const SLOT: CaptureSlot = CaptureSlot(0);
const MASK: Mask = Mask {
    texture: TextureId(9),
    size: [640, 480],
    aspect: format::tf::Aspect::Wide,
};

fn change() -> Scene {
    let mut scene = Scene {
        white: TextureId(0),
        layers: vec![Layer {
            content: Content::fill([0, 0, 0, 255]),
            scale: [1.0; 2],
            turn: 0.0,
            offset: [0.0, 0.0],
            opacity: Tween::constant(1.0),
            blend: gfx::Blend::Alpha,
            filter: None,
            standard: None,
        }],
        window: Vec::new(),
        overlap: None,
        effect: None,
        aspect: format::tf::Aspect::Wide,
        staged: 0,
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
            border: 0,
        },
        scene::Tile {
            texture: TextureId(2),
            x: 256,
            y: 0,
            width: 64,
            height: 256,
            shown: [64, 256],
            border: 0,
        },
    ];
    scene.layers.push(Layer {
        content: Content::Picture(tiles),
        scale: [0.6; 2],
        turn: 0.0,
        offset: [0.0, -88.0],
        opacity: Tween::constant(1.0),
        blend: gfx::Blend::Alpha,
        filter: None,
        standard: None,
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

    assert!(!scene.captures(0));
    assert!(scene.captures(FRAME), "the frame that must be drawn");
    assert!(!scene.captures(2 * FRAME));

    let first = scene.frame(FRAME);
    assert_eq!(first.passes.len(), 2);
    assert_eq!(first.passes[0].target, Target::Capture(SLOT));
    let mask = first.passes[0].quads[1];
    assert_eq!(
        (mask.source, mask.program, mask.blend),
        (
            Source::Texture(MASK.texture),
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
        mask.corners, area,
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

/// The PC truncates the fade's alpha byte from 255 x (1 - elapsed / time) on the mask's clock (layer-camera-13, 119 of
/// 119 frames of an unmasked 1000 ms change): 51 ms in, 241.995 draws as 241.
#[test]
fn without_a_mask_the_old_picture_s_alpha_is_the_pc_s_truncated_byte() {
    let mut scene = change();
    let overlap = scene.overlap.as_mut().unwrap();
    overlap.mask = None;
    overlap.progress.duration = 1_000_000;
    let start = overlap.progress.start;
    let quad = scene.frame(start + 51_000).passes[0].quads[2];
    assert_eq!(quad.colour[3], 241.0 / 255.0);
}

/// The texel a PC pixel's centre samples along one axis of the picture area, from a quad's uv edges.
fn texel(uv: [f32; 2], texels: f32, pc_pixels: f32, pixel: f32) -> f32 {
    let at = (pixel + 0.5) / pc_pixels;
    (uv[1] - uv[0]).mul_add(at, uv[0]) * texels
}

#[test]
fn the_mask_is_sampled_where_the_pc_samples_it() {
    let scene = change();
    let mask = scene.frame(FRAME).passes[0].quads[1];
    // mask-fix-13 run 1, frame 681: the PC's overlap quad spans its 1280x720 back buffer with uv 0.5/1024..640.5/1024
    // x 0.5/512..480.5/512 on a 640x480 mask, and D3D9 samples pixel j at j.
    let pc = |pixel: f32, pc_pixels: f32, size: f32| 0.5 + pixel * size / pc_pixels;
    for (uv, texels, pc_pixels, size) in [
        ([mask.uv[0], mask.uv[2]], 641.0, 1280.0, 640.0),
        ([mask.uv[1], mask.uv[3]], 481.0, 720.0, 480.0),
    ] {
        for pixel in [0.0, 1.0, pc_pixels - 1.0] {
            let ours = texel(uv, texels, pc_pixels, pixel);
            let theirs = pc(pixel, pc_pixels, size);
            assert!(
                (ours - theirs).abs() < 1e-3,
                "PC pixel {pixel} of {pc_pixels}: texel {ours}, the PC's {theirs}"
            );
        }
    }
}

#[test]
fn a_padded_mask_repeats_its_last_column_over_a_transparent_row() {
    let pitch = 4 * 4;
    let mut texels = vec![0xaa; pitch * 3];
    for (texel, value) in texels.as_chunks_mut::<4>().0.iter_mut().zip(1..) {
        texel.fill(value);
    }
    scene::pad_mask(&mut texels, pitch, [2, 2]);
    let rows: Vec<Vec<u8>> = texels
        .chunks_exact(pitch)
        .map(|row| {
            row.as_chunks::<4>()
                .0
                .iter()
                .map(|texel| texel[0])
                .collect()
        })
        .collect();
    assert_eq!(
        rows,
        [vec![1, 2, 2, 4], vec![5, 6, 6, 8], vec![0, 0, 0, 12]],
        "the column past the mask repeats its last one, the row below is clear, the pitch's spare texels untouched"
    );
}
