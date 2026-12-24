//! A picture taller than 4:3 as a story layer, panned by `center` (chapter 1's `01_a`, 1600x2400): the PC places it
//! top-first and tweens `center` linearly, so panning it 400,300 -> 400,900 over 13 s moves at a flat speed and ends
//! with the picture covering the whole page (frame-cut-2).

use engine::{Engine, MaskError, Pictures};
use format::exec::{Exec, Function, Label};
use gfx::{Source, TextureId};
use scene::{Content, Layer, Tile, Tween};
use trace::{Event, Sink};

const WHITE: TextureId = TextureId(0);
const TALL: TextureId = TextureId(1);
/// The page's top and bottom on the display: 800x600 fit to 960 wide, centred in the 540 px area 2 px down.
const PAGE_TOP: f32 = -88.0;
const PAGE_BOTTOM: f32 = 632.0;

struct Tall;

impl Pictures for Tall {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        assert_eq!(name, "01_a");
        let (scale, offset) = engine::place_picture(1600.0);
        Ok(Some(Layer {
            content: Content::Picture(vec![Tile {
                texture: TALL,
                x: 0,
                y: 0,
                width: 1600,
                height: 2400,
                shown: [1600, 2400],
                border: 0,
            }]),
            scale,
            turn: 0.0,
            offset,
            opacity: Tween::constant(1.0),
            blend: gfx::Blend::Alpha,
            filter: None,
            standard: None,
        }))
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Err(MaskError::Failed(format!("no mask {name}")))
    }
}

struct Quiet;

impl Sink for Quiet {
    fn event(&mut self, _: &Event<'_>) {}
}

/// `main`: the tall picture as layer 01 centred on page point 400,300, then its `center` panned to 400,900 over 13 s.
const CENTER_PAN: [&str; 3] = [
    "<layer id='01' src='01_a' center='400,300'>",
    "<layer id='01' center='400,900' time='13000ms'>",
    "<layerwait>",
];

/// `main`: `re_13_13_e`'s pan of `250_a`, on the tall picture: its top-left at page 0,-600, then moved to 0,0 over 2 s
/// with `accel='-1'`.
const EASED_PAN: [&str; 3] = [
    "<layer id='01' src='01_a' position='0,-600' scale='1'>",
    "<layer id='01' position='0,0' accel='-1' time='2000ms'>",
    "<layerwait>",
];

/// The same pan with `accel='1'`, which the PC reads as easeInSine (`0x6577b0` maps 1 to transition 0x1f).
const EASED_IN_PAN: [&str; 3] = [
    "<layer id='01' src='01_a' position='0,-600' scale='1'>",
    "<layer id='01' position='0,0' accel='1' time='2000ms'>",
    "<layerwait>",
];

fn exec(tags: &[&str]) -> Exec {
    let mut data = Vec::new();
    let mut code = Vec::new();
    for tag in tags {
        let offset = u16::try_from(data.len()).unwrap();
        data.extend(tag.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
        code.push(0x0A);
        code.extend(offset.to_le_bytes());
        code.extend([0x04, 0, 1, 0x0E]);
    }
    code.push(0x05);
    Exec {
        variables: Vec::new(),
        memory_size: 16,
        functions: vec![Function {
            name: "tag".into(),
            id: 0,
            offset: 0,
        }],
        labels: vec![Label {
            name: "main".into(),
            offset: 0,
        }],
        data,
        code,
        message_index: Vec::new(),
        messages: Vec::new(),
    }
}

/// The tall picture's top and bottom on the display.
fn span(list: &gfx::DrawList) -> [f32; 2] {
    let ys: Vec<f32> = list.passes[0]
        .quads
        .iter()
        .filter(|quad| matches!(quad.source, Source::Texture(TALL)))
        .flat_map(|quad| quad.corners.map(|corner| corner[1]))
        .collect();
    assert!(!ys.is_empty(), "the tall picture is drawn");
    [
        ys.iter().copied().fold(f32::MAX, f32::min),
        ys.iter().copied().fold(f32::MIN, f32::max),
    ]
}

#[test]
fn a_tall_story_layer_pans_linearly_and_ends_covering_the_page() {
    let exec = exec(&CENTER_PAN);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();

    let frames: Vec<gfx::DrawList> = std::iter::from_fn(|| {
        engine
            .end
            .is_none()
            .then(|| engine.step(&mut Quiet, &mut Tall).unwrap())
    })
    .collect();

    let [top, bottom] = span(&frames[0]);
    assert!((top - PAGE_TOP).abs() < 1e-3, "starts top-first: top {top}");
    assert!(
        (bottom - (PAGE_TOP + 1440.0)).abs() < 1e-3,
        "bottom {bottom}"
    );

    // Frame 195 is 6.5 s, half of 13 s: a linear pan has moved `center` 300 of its 600 page units.
    let [top, _] = span(&frames[195]);
    assert!(
        (top - 1.2f32.mul_add(-300.0, PAGE_TOP)).abs() < 1e-2,
        "halfway: top {top}"
    );
    assert!(
        frames.len() > 13 * 30,
        "<layerwait> holds the script for the pan"
    );

    let [top, bottom] = span(frames.last().unwrap());
    assert!(
        (bottom - PAGE_BOTTOM).abs() < 1e-3,
        "ends at the page's bottom: {bottom}"
    );
    assert!(top <= PAGE_TOP, "covers the page: top {top}");
}

#[test]
fn an_accel_minus_one_pan_slows_towards_its_end_as_the_pc_does() {
    let exec = exec(&EASED_PAN);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();

    let frames: Vec<gfx::DrawList> = std::iter::from_fn(|| {
        engine
            .end
            .is_none()
            .then(|| engine.step(&mut Quiet, &mut Tall).unwrap())
    })
    .collect();

    let [top, _] = span(&frames[0]);
    assert!(
        (top - 1.2f32.mul_add(-600.0, PAGE_TOP)).abs() < 1e-2,
        "starts 600 page units up: top {top}"
    );
    // Frame 30 is 1 s, half of 2 s: easeOutSine has covered sin(pi/4) of the way, where linear covers half.
    let left = 600.0 * (1.0 - core::f32::consts::FRAC_PI_4.sin());
    let [top, _] = span(&frames[30]);
    assert!(
        (top - 1.2f32.mul_add(-left, PAGE_TOP)).abs() < 1e-2,
        "halfway: top {top}"
    );
    let [top, _] = span(frames.last().unwrap());
    assert!((top - PAGE_TOP).abs() < 1e-3, "ends top-first: top {top}");
}

#[test]
fn an_accel_one_pan_starts_slow_as_the_pc_does() {
    let exec = exec(&EASED_IN_PAN);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();

    let frames: Vec<gfx::DrawList> = std::iter::from_fn(|| {
        engine
            .end
            .is_none()
            .then(|| engine.step(&mut Quiet, &mut Tall).unwrap())
    })
    .collect();

    // Frame 30 is 1 s, half of 2 s: easeInSine has covered 1 - cos(pi/4) of the way, where linear covers half.
    let left = 600.0 * core::f32::consts::FRAC_PI_4.cos();
    let [top, _] = span(&frames[30]);
    assert!(
        (top - 1.2f32.mul_add(-left, PAGE_TOP)).abs() < 1e-2,
        "halfway: top {top}"
    );
    let [top, _] = span(frames.last().unwrap());
    assert!((top - PAGE_TOP).abs() < 1e-3, "ends top-first: top {top}");
}
