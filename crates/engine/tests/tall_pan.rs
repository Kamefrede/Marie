//! A picture taller than 4:3 as a story layer, panned by `center` (chapter 1's `01_a`, 1600x2400): the PC places it
//! top-first, so panning `center` 400,300 -> 400,900 ends with the picture covering the whole page (frame-cut-2).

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
            }]),
            scale,
            offset,
            opacity: Tween::constant(1.0),
            blend: gfx::Blend::Alpha,
        }))
    }

    fn mask(&mut self, name: &str) -> Result<Option<TextureId>, MaskError> {
        Err(MaskError::Failed(format!("no mask {name}")))
    }
}

struct Quiet;

impl Sink for Quiet {
    fn event(&mut self, _: &Event<'_>) {}
}

/// `main`: the tall picture as layer 01 centred on page point 400,300, then its `center` panned to 400,900 over 13 s.
fn exec() -> Exec {
    let tags = [
        "<layer id='01' src='01_a' center='400,300'>",
        "<layer id='01' center='400,900' time='13000ms'>",
        "<layerwait>",
    ];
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
fn a_tall_story_layer_panned_to_its_bottom_covers_the_page() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();

    let mut last = None;
    while engine.end.is_none() {
        last = Some(engine.step(&mut Quiet, &mut Tall).unwrap());
    }
    let [top, bottom] = span(&last.unwrap());
    assert!(
        (bottom - PAGE_BOTTOM).abs() < 1e-3,
        "ends at the page's bottom: {bottom}"
    );
    assert!(top <= PAGE_TOP, "covers the page: top {top}");
}
