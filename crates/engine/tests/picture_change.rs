//! A picture change end to end: the script's `tag` call reaches the natives, the engine changes the scene, and the
//! draw lists show the transition and then the new picture alone. The script waits inside `<cg>` until the
//! transition ends, as the PC does (research/cg-blocking.md).

use engine::{Engine, Pictures};
use format::exec::{Exec, Function, Label};
use gfx::{Program, Source, Target, TextureId};
use scene::{Content, Layer, Tile, Tween};
use trace::{Event, Sink};

const WHITE: TextureId = TextureId(0);
const TILE: TextureId = TextureId(1);
const MASK: TextureId = TextureId(2);

struct Fixed;

impl Pictures for Fixed {
    fn picture(&mut self, name: &str) -> Result<Layer, String> {
        assert_eq!(name, "pic");
        Ok(Layer {
            content: Content::Picture(vec![Tile {
                texture: TILE,
                x: 0,
                y: 0,
                width: 256,
                height: 256,
            }]),
            scale: 1.0,
            offset: [0.0, 0.0],
            opacity: Tween::constant(1.0),
        })
    }

    fn mask(&mut self, name: &str) -> Result<TextureId, String> {
        assert_eq!(name, "m");
        Ok(MASK)
    }
}

#[derive(Default)]
struct Tags(Vec<String>);

impl Sink for Tags {
    fn event(&mut self, event: &Event<'_>) {
        if let Event::Tag { name, .. } = event {
            self.0.push((*name).to_owned());
        }
    }
}

/// `main`: `tag(<cg src='pic' mask='m' time='100ms'>)`, then `<layer>` (not taken yet), then the end.
fn exec() -> Exec {
    let mut data = Vec::new();
    let mut string = |text: &str| {
        let offset = u8::try_from(data.len()).unwrap();
        data.extend(text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
        offset
    };
    let cg = string("<cg src='pic' mask='m' time='100ms'>");
    let layer = string("<layer id='01'>");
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
        code: vec![
            0x09, cg, 0x04, 0, 1, 0x0E, 0x09, layer, 0x04, 0, 1, 0x0E, 0x05,
        ],
        message_index: Vec::new(),
        messages: Vec::new(),
    }
}

#[test]
fn a_cg_tag_draws_its_transition_then_the_picture() {
    let exec = exec();
    let mut engine = Engine::new(&exec, &[], Vec::new(), WHITE).unwrap();
    let mut tags = Tags::default();

    let first = engine.step(&mut tags, &mut Fixed).unwrap();
    assert_eq!(tags.0, ["cg"], "the script blocks inside <cg>");
    assert_eq!(engine.changes.len(), 1);
    assert_eq!(engine.end, None);
    assert_eq!(
        first.passes.len(),
        2,
        "the old screen is captured on the first frame"
    );
    assert_eq!(first.passes[0].target, Target::Capture(gfx::CaptureSlot(0)));
    let shown = &first.passes[1].quads;
    assert_eq!(shown[0].source, Source::Texture(TILE));
    assert!(matches!(shown[1].program, Program::Mask { progress } if progress == 0.0));

    // 100 ms is three frames at 30 per second: frame 3 shows the picture alone.
    let mut last = first;
    for frame in 1..=3 {
        last = engine.step(&mut tags, &mut Fixed).unwrap();
        let resumed = frame == 3;
        assert_eq!(tags.0.len() == 2, resumed, "frame {frame}");
    }
    assert_eq!(tags.0, ["cg", "layer"]);
    assert_eq!(engine.end, Some(engine::End::Script));
    let unknown: Vec<_> = engine.natives.unknown.keys().collect();
    assert_eq!(unknown, [&natives::Unknown::Tag("layer".into())]);
    assert_eq!(last.passes.len(), 1);
    let sources: Vec<_> = last.passes[0]
        .quads
        .iter()
        .map(|quad| quad.source)
        .collect();
    assert_eq!(sources, [Source::Texture(TILE)]);
}

/// Pictures with no masks at all, like the PC's missing `masuk7`.
struct NoMasks;

impl Pictures for NoMasks {
    fn picture(&mut self, name: &str) -> Result<Layer, String> {
        Fixed.picture(name)
    }

    fn mask(&mut self, name: &str) -> Result<TextureId, String> {
        Err(format!("mask {name} not found"))
    }
}

#[test]
fn a_missing_mask_fades_evenly_and_is_counted() {
    let exec = exec();
    let mut engine = Engine::new(&exec, &[], Vec::new(), WHITE).unwrap();
    let mut tags = Tags::default();

    let first = engine.step(&mut tags, &mut NoMasks).unwrap();
    assert_eq!(engine.changes.len(), 1, "the change still happens");
    assert_eq!(engine.missing, []);
    assert_eq!(engine.missing_masks, [(0, "mask m not found".to_owned())]);
    assert_eq!(first.passes[0].quads.len(), 0, "no mask in the capture");
    let fade = first.passes[1].quads.last().unwrap();
    assert_eq!(fade.program, Program::Texture);
    assert!((fade.colour[3] - 1.0).abs() < f32::EPSILON);
}
