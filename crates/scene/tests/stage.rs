//! The 4:3 stage: the whole page at 0.9 between two bars, a mask over it alone, and the 16:9 stage left as it is.

use format::tf::Aspect;
use gfx::{CaptureSlot, Program, Quad, Target, TextureId};
use scene::{Content, Crossfade, Layer, Mask, Micros, Reframe, Scene, Tile, Tween};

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
        standard: None,
    }
}

fn staged(layers: Vec<Layer>, aspect: Aspect) -> Scene {
    let mut scene = Scene::new(TextureId(0));
    scene.staged = layers.len();
    scene.layers = layers;
    scene.aspect = aspect;
    scene
}

fn boxes(quads: &[Quad]) -> Vec<[f32; 4]> {
    let corners = quads.iter().map(|quad| quad.corners);
    corners
        .map(|[[left, top], _, _, [right, bottom]]| [left, top, right, bottom])
        .collect()
}

fn display(scene: &Scene, time: Micros) -> Vec<Quad> {
    scene.frame(time).passes.pop().unwrap().quads
}

fn assert_boxes(quads: &[Quad], expected: &[[f32; 4]]) {
    let drawn = boxes(quads);
    assert_eq!(drawn.len(), expected.len(), "{drawn:?}");
    for (drawn, expected) in drawn.iter().flatten().zip(expected.iter().flatten()) {
        assert!(
            (drawn - expected).abs() < 1e-3,
            "{drawn} against {expected}"
        );
    }
}

const PAGE: [f32; 4] = [120.0, 2.0, 840.0, 542.0];
const LEFT_BAR: [f32; 4] = [0.0, 0.0, 120.0, 544.0];
const RIGHT_BAR: [f32; 4] = [840.0, 0.0, 960.0, 544.0];
const WIDE_PAGE: [f32; 4] = [0.0, -88.0, 960.0, 632.0];

#[test]
fn the_whole_page_shows_between_two_bars_in_4_3_and_16_9_is_untouched() {
    let wide = staged(vec![page()], Aspect::Wide);
    assert_boxes(&display(&wide, 0), &[WIDE_PAGE]);
    let standard = staged(vec![page()], Aspect::Standard);
    assert_boxes(&display(&standard, 0), &[PAGE, LEFT_BAR, RIGHT_BAR]);
}

/// The page's window and a screen keep their place and draw after the bars.
#[test]
fn the_bars_cover_the_stage_and_nothing_above_it() {
    let mut scene = staged(vec![page()], Aspect::Standard);
    scene.window = vec![page()];
    scene.layers.push(Layer {
        content: Content::Window,
        ..page()
    });
    scene.layers.push(page());
    let quads = display(&scene, 0);
    assert_boxes(&quads, &[PAGE, LEFT_BAR, RIGHT_BAR, WIDE_PAGE, WIDE_PAGE]);
}

/// The stage's pictures, alone, inside a crossfade and in a change's capture, read a quarter of their full-size level in
/// 4:3; the window's and a screen's do not, and none does in 16:9.
#[test]
fn the_4_3_stage_alone_leans_on_the_full_size_level() {
    let picture = || Layer {
        content: Content::Picture(vec![Tile {
            texture: TextureId(1),
            x: 0,
            y: 0,
            width: 800,
            height: 600,
            shown: [800, 600],
            border: 0,
        }]),
        ..page()
    };
    let crossfade = Layer {
        content: Content::Crossfade(Crossfade {
            old: vec![picture()],
            new: vec![picture()],
            progress: Tween::constant(0.5),
            slot: CaptureSlot(1),
            rule: None,
        }),
        offset: [0.0; 2],
        scale: [1.0; 2],
        ..page()
    };
    let biases = |quads: &[Quad]| -> Vec<i8> {
        let pictures = quads.iter().filter(|quad| quad.pc_texels.is_some());
        pictures.map(Quad::bias_eighths).collect()
    };
    for (aspect, stage) in [(Aspect::Wide, 0), (Aspect::Standard, -3)] {
        let mut scene = staged(vec![picture(), crossfade.clone()], aspect);
        scene.window = vec![picture()];
        scene.layers.push(picture());
        let [slot, shown] = &scene.frame(0).passes[..] else {
            panic!("a slot and the display");
        };
        assert_eq!(biases(&slot.quads), [stage; 2]);
        assert_eq!(biases(&shown.quads), [stage, 0, 0]);

        scene.begin_overlap(0, 0, 1000 * MS, CaptureSlot(0), None);
        scene.layers = vec![picture()];
        let changing = scene.frame(0);
        let old = Target::Capture(CaptureSlot(0));
        let capture = changing.passes.iter().find(|pass| pass.target == old);
        assert_eq!(biases(&capture.unwrap().quads)[0], stage);
        assert_eq!(biases(&changing.passes.last().unwrap().quads), [0, 0]);
    }
}

/// A picture whose `.tf` lines differ takes the other one at once, under the turn and the zoom it had.
#[test]
fn a_picture_takes_its_4_3_line_under_the_place_it_has() {
    let turned = |(scale, offset): ([f32; 2], [f32; 2])| Layer {
        scale: scale.map(|scale| 2.0 * scale),
        turn: std::f32::consts::FRAC_PI_2,
        offset: [
            2.0f32.mul_add(-offset[1], 100.0),
            2.0f32.mul_add(offset[0], 50.0),
        ],
        ..page()
    };
    let wide = ([1.2; 2], [30.0, -40.0]);
    let standard = ([0.9, 1.5], [70.0, -10.0]);
    let framed = Layer {
        standard: Reframe::between(wide, standard),
        ..turned(wide)
    };
    let drawn = display(&staged(vec![framed.clone()], Aspect::Standard), 0);
    let expected = display(&staged(vec![turned(standard)], Aspect::Standard), 0);
    for (drawn, expected) in drawn.iter().zip(&expected) {
        for (drawn, expected) in drawn.corners.iter().zip(&expected.corners) {
            assert!((drawn[0] - expected[0]).abs() < 1e-3);
            assert!((drawn[1] - expected[1]).abs() < 1e-3);
        }
    }
    assert_eq!(
        display(&staged(vec![framed], Aspect::Wide), 0)[0].corners,
        display(&staged(vec![turned(wide)], Aspect::Wide), 0)[0].corners
    );
}

/// Mid-change, a switch takes the capture again in the new shape on its own frame: no later frame samples the old one.
#[test]
fn a_switch_inside_a_change_captures_the_old_picture_again() {
    for aspect in [Aspect::Standard, Aspect::Wide] {
        let other = match aspect {
            Aspect::Wide => Aspect::Standard,
            Aspect::Standard => Aspect::Wide,
        };
        let mut scene = staged(vec![page()], other);
        scene.begin_overlap(0, 0, 1000 * MS, CaptureSlot(0), None);
        scene.layers = vec![page()];
        scene.staged = 1;
        assert_eq!(scene.frame(0).passes.len(), 2);
        assert_eq!(scene.frame(400 * MS).passes.len(), 1);

        scene.switch(aspect, 500 * MS);
        assert!(scene.captures(500 * MS));
        let list = scene.frame(500 * MS);
        let capture = list.passes.first().unwrap();
        assert_eq!(capture.target, Target::Capture(CaptureSlot(0)));
        let (page, bars): (_, &[_]) = match aspect {
            Aspect::Wide => (WIDE_PAGE, &[]),
            Aspect::Standard => (PAGE, &[LEFT_BAR, RIGHT_BAR]),
        };
        let shown: Vec<_> = std::iter::once(page).chain(bars.iter().copied()).collect();
        assert_boxes(&capture.quads, &shown);
        assert_boxes(&display(&scene, 500 * MS)[..shown.len()], &shown);
        assert_eq!(scene.frame(600 * MS).passes.len(), 1);
    }
}

/// The blur mixes the captured bars and the stage, so the bars go over it again, last. Its left bar holds the stage's
/// edge column at every step, so no tap at that edge takes black in; its right one stays black, as the PC's texture is.
#[test]
fn a_shade_repeats_the_stages_left_edge_and_leaves_the_bars_black() {
    let shade = |aspect| {
        let mut scene = staged(vec![page()], aspect);
        scene.begin_shade(0, 0, 1000 * MS, CaptureSlot(0), CaptureSlot(2));
        scene
    };
    let [wide, standard] = [Aspect::Wide, Aspect::Standard].map(shade);
    let old = display(&wide, 500 * MS);
    let shown = display(&standard, 500 * MS);
    assert_eq!(shown[..old.len()], old);
    assert_boxes(&shown[old.len()..], &[LEFT_BAR, RIGHT_BAR]);
    for bar in &shown[old.len()..] {
        assert_eq!(bar.colour, [0.0, 0.0, 0.0, 1.0]);
    }

    let captured = standard.frame(0).passes;
    let targets: Vec<_> = captured.iter().map(|pass| pass.target).collect();
    let [slot, blur] = [0, 2].map(|slot| Target::Capture(CaptureSlot(slot)));
    assert_eq!(targets, [blur, slot, Target::Display]);
    let list = standard.frame(500 * MS);
    let steps = list
        .passes
        .iter()
        .filter(|pass| pass.target != Target::Display);
    let mut filled = 0;
    for pass in captured[1..2].iter().chain(steps) {
        let above = [[120.0, 0.0, 840.0, 2.0], [0.0, 0.0, 120.0, 2.0]];
        let stage = [120.0, 0.0, 840.0, 544.0];
        assert_boxes(&pass.quads, &[stage, LEFT_BAR, above[0], above[1]]);
        let edge = 120.5 / 960.0;
        assert_eq!(pass.quads[1].uv, [edge, 0.0, edge, 1.0]);
        filled += 1;
    }
    assert_eq!(filled, 3);
}

/// The mask's own left and right edges fall on the stage's, 120 px inside the display's; a screen's sweep covers the
/// display in both.
#[test]
fn a_mask_covers_the_4_3_stage_as_it_covers_the_16_9_one() {
    let uv = |aspect, sweep: bool| {
        let mut scene = staged(vec![page()], aspect);
        let mask = Mask {
            texture: TextureId(9),
            size: [800, 600],
            aspect: Aspect::Wide,
        };
        if sweep {
            scene.begin_sweep(0, 0, 1000 * MS, CaptureSlot(0), Some(mask));
        } else {
            scene.begin_overlap(0, 0, 1000 * MS, CaptureSlot(0), Some(mask));
        }
        let list = scene.frame(0);
        let quads = list.passes.iter().flat_map(|pass| &pass.quads);
        let mut masks = quads.filter(|quad| quad.program == Program::RedAsAlpha);
        masks.next().unwrap().uv
    };
    let [left, top, right, bottom] = uv(Aspect::Wide, false);
    let shown = uv(Aspect::Standard, false);
    let at = |x: f32| (shown[2] - shown[0]).mul_add(x / 960.0, shown[0]);
    assert!((at(120.0) - left).abs() < 1e-5);
    assert!((at(840.0) - right).abs() < 1e-5);
    assert_eq!([shown[1], shown[3]], [top, bottom]);
    assert_eq!(uv(Aspect::Standard, true), uv(Aspect::Wide, true));
}
