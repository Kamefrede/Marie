//! The 4:3 stage: the whole page at 0.9 between two bars, a mask over it alone, and the 16:9 stage left as it is.

use format::tf::Aspect;
use gfx::{CaptureSlot, Program, TextureId};
use scene::{Content, Layer, Mask, Micros, Scene, Tween};

const MS: Micros = 1000;

/// A page-sized fill as the 16:9 stage places the 800x600 page: 1.2 times, its top 88 px above the display.
const fn page() -> Layer {
    Layer {
        content: Content::Fill {
            colour: [255; 4],
            rect: [0.0, 0.0, 800.0, 600.0],
        },
        scale: [1.2; 2],
        turn: 0.0,
        offset: [0.0, -88.0],
        opacity: Tween::constant(1.0),
        blend: gfx::Blend::Alpha,
        filter: None,
    }
}

fn boxes(layers: Vec<Layer>) -> Vec<[f32; 4]> {
    let mut scene = Scene::new(TextureId(0));
    scene.layers = layers;
    let list = scene.frame(0);
    let quads = &list.passes[0].quads;
    quads
        .iter()
        .map(|quad| {
            let [[left, top], _, _, [right, bottom]] = quad.corners;
            [left, top, right, bottom]
        })
        .collect()
}

#[test]
fn the_whole_page_shows_between_two_bars_in_4_3_and_16_9_is_untouched() {
    let mut wide = vec![page()];
    scene::fit_stage(&mut wide, Aspect::Wide);
    assert_eq!(wide, [page()]);

    let mut standard = vec![page()];
    scene::fit_stage(&mut standard, Aspect::Standard);
    let drawn = boxes(standard);
    let expected = [
        [120.0, 2.0, 840.0, 542.0],
        [0.0, 0.0, 120.0, 544.0],
        [840.0, 0.0, 960.0, 544.0],
    ];
    assert_eq!(drawn.len(), 3);
    for (drawn, expected) in drawn.iter().zip(expected) {
        for (drawn, expected) in drawn.iter().zip(expected) {
            assert!(
                (drawn - expected).abs() < 1e-3,
                "{drawn} against {expected}"
            );
        }
    }
}

/// The blur mixes the captured bars and the stage, so the bars go over it again, last.
#[test]
fn a_shade_leaves_the_bars_beside_the_4_3_stage_black() {
    let last_quads = |stage| {
        let mut scene = Scene::new(TextureId(0));
        scene.begin_shade(0, 0, 1000 * MS, CaptureSlot(0), CaptureSlot(2), stage);
        let mut list = scene.frame(500 * MS);
        list.passes.pop().unwrap().quads
    };
    let wide = last_quads(Aspect::Wide);
    let shown = last_quads(Aspect::Standard);
    let (stage, bars) = shown.split_at(wide.len());
    assert_eq!(stage, wide);
    assert_eq!(bars.len(), 2);
    for (bar, [left, right]) in bars.iter().zip([[0.0, 120.0], [840.0, 960.0]]) {
        assert!((bar.corners[0][0] - left).abs() < 1e-3);
        assert!((bar.corners[3][0] - right).abs() < 1e-3);
        assert_eq!(
            bar.colour.map(f32::to_bits),
            [0.0, 0.0, 0.0, 1.0_f32].map(f32::to_bits)
        );
    }
}

/// The mask's own left and right edges fall on the stage's, 120 px inside the display's.
#[test]
fn a_mask_covers_the_4_3_stage_as_it_covers_the_16_9_one() {
    let uv = |aspect| {
        let mut scene = Scene::new(TextureId(0));
        let mask = Mask {
            texture: TextureId(9),
            size: [800, 600],
            aspect,
        };
        scene.begin_overlap(0, 0, 1000 * MS, CaptureSlot(0), Some(mask));
        let list = scene.frame(0);
        let quads = list.passes.iter().flat_map(|pass| &pass.quads);
        let mut masks = quads.filter(|quad| quad.program == Program::RedAsAlpha);
        masks.next().unwrap().uv
    };
    let [left, top, right, bottom] = uv(Aspect::Wide);
    let shown = uv(Aspect::Standard);
    let at = |x: f32| (shown[2] - shown[0]).mul_add(x / 960.0, shown[0]);
    assert!((at(120.0) - left).abs() < 1e-5);
    assert!((at(840.0) - right).abs() < 1e-5);
    assert_eq!([shown[1], shown[3]], [top, bottom]);
}
