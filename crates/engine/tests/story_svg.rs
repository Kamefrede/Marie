//! A story layer whose picture is an animated SVG template: the `?query` fills the template, the image it names
//! draws through `story_picture`, its group opacity animates from the time the layer showed, and a save at the key
//! wait that follows restores the layer by name with its clock restarting at the load. Its `<a:audio>` plays when it
//! shows.

use engine::{Audio, Engine, Found, Pictures};
use format::exec::{Exec, Function, Label};
use gfx::{Source, TextureId};
use scene::{Content, Layer, Tile, Tween};
use trace::{Event, Sink};

const WHITE: TextureId = TextureId(0);
const STORY: TextureId = TextureId(1);

const SVG: &str = "<svg width='640px' height='360px'>
  <g>
    <animate attributeName='opacity' begin='0' dur='1' keyTimes='0;1' values='0;1' fill='freeze'/>
    <image x='0' y='0' width='1280' height='720' xlink:href='./{$id}.png'/>
  </g>
  <a:audio xlink:href='./{$id}.wav'/>
</svg>";

struct Fixed;

impl Pictures for Fixed {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        Err(format!("{name} is drawn through its SVG"))
    }

    fn mask(&mut self, name: &str) -> Result<Option<TextureId>, String> {
        Err(format!("no mask {name}"))
    }

    fn chara(&mut self, name: &str, _: &str, _: &str) -> Result<Option<Layer>, String> {
        Err(format!("no character {name}"))
    }

    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        assert!(path.starts_with("screen/messageframe/"), "no screen {path}");
        Ok(None)
    }

    fn story_svg(&mut self, name: &str) -> Result<Option<Found>, String> {
        assert_eq!(name, "anim", "the query is not part of the name");
        Ok(Some(Found::Svg {
            dir: "event".into(),
            text: SVG.into(),
        }))
    }

    fn story_picture(&mut self, path: &str) -> Result<Option<Layer>, String> {
        assert_eq!(path, "event/7.png", "the query fills the template");
        Ok(Some(Layer {
            content: Content::Picture(vec![Tile {
                texture: STORY,
                x: 0,
                y: 0,
                width: 1,
                height: 1,
            }]),
            scale: [1.0; 2],
            offset: [0.0; 2],
            opacity: Tween::constant(1.0),
            blend: gfx::Blend::Alpha,
        }))
    }
}

#[derive(Default)]
struct Log(Vec<String>);

impl Sink for Log {
    fn event(&mut self, event: &Event<'_>) {
        self.0.push(format!("{event:?}"));
    }
}

const TAG: u8 = 0;
const SEND_MESSAGE: u8 = 1;

fn call(code: &mut Vec<u8>, function: u8, args: &[u32]) {
    // The VM's stack grows down, so the last argument is pushed first.
    for arg in args.iter().rev() {
        code.push(0x0D);
        code.extend(arg.to_le_bytes());
    }
    code.extend([0x04, function, u8::try_from(args.len()).unwrap(), 0x0E]);
}

/// `main`: the story layer `anim?id=7`, then message 0 revealed by `_ms_out` and a key wait, then the end.
fn exec() -> Exec {
    let messages: Vec<u8> = "xx\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let tag = "<layer id='1' src='anim?id=7'>";
    let data: Vec<u8> = tag
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    let mut code = vec![0x0A, 0, 0, 0x04, TAG, 1, 0x0E];
    call(&mut code, SEND_MESSAGE, &[0, 224, 0, 0]);
    call(&mut code, SEND_MESSAGE, &[0, 223]);
    call(&mut code, SEND_MESSAGE, &[0, 221]);
    code.push(0x05);
    let function = |name: &str, id: u8| Function {
        name: name.into(),
        id: id.into(),
        offset: 0,
    };
    Exec {
        variables: Vec::new(),
        memory_size: 16,
        functions: vec![
            function("tag", TAG),
            function("FrameLayer_SendMessage", SEND_MESSAGE),
        ],
        labels: vec![Label {
            name: "main".into(),
            offset: 0,
        }],
        data,
        code,
        message_index: std::iter::once(0..u32::try_from(messages.len()).unwrap()).collect(),
        messages,
    }
}

/// The story picture's opacity in `list`: 0 when it does not draw.
fn story_opacity(list: &gfx::DrawList) -> f32 {
    list.passes[0]
        .quads
        .iter()
        .find(|quad| quad.source == Source::Texture(STORY))
        .map_or(0.0, |quad| quad.colour[3])
}

#[test]
fn a_story_svg_layer_animates_from_when_it_shows_and_restarts_on_a_load() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut log = Log::default();
    let first = engine.step(&mut log, &mut Fixed).unwrap();
    assert_eq!(engine.missing, []);
    assert_eq!(story_opacity(&first), 0.0);
    assert_eq!(
        std::mem::take(&mut engine.audio),
        [Audio::Picture {
            path: "event/7.ogg".into()
        }],
        "the sound plays when the picture shows, its .wav href standing for the .ogg"
    );
    let mut opacities = Vec::new();
    let save = loop {
        let list = engine.step(&mut log, &mut Fixed).unwrap();
        opacities.push(story_opacity(&list));
        if let Ok(save) = engine.save() {
            break save;
        }
        assert!(engine.frame < 60, "no key wait reached");
    };
    assert!(
        opacities.windows(2).all(|pair| pair[0] <= pair[1]),
        "the group fades in: {opacities:?}"
    );
    assert!(
        opacities.last() > Some(&0.0),
        "the picture draws once it fades in"
    );
    for _ in 0..30 {
        engine.step(&mut log, &mut Fixed).unwrap();
    }
    let shown = engine.step(&mut log, &mut Fixed).unwrap();
    assert_eq!(story_opacity(&shown), 1.0, "the fade holds at its end");

    let mut loaded = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    loaded
        .load(
            saves::Save::from_bytes(&save.to_bytes().unwrap()).unwrap(),
            &mut Fixed,
        )
        .unwrap();
    let restored = loaded.step(&mut Log::default(), &mut Fixed).unwrap();
    assert_eq!(loaded.missing, []);
    assert_eq!(
        story_opacity(&restored),
        0.0,
        "the layer is re-issued by name and its clock restarts at the load"
    );
    for _ in 0..14 {
        loaded.step(&mut Log::default(), &mut Fixed).unwrap();
    }
    let halfway = story_opacity(&loaded.step(&mut Log::default(), &mut Fixed).unwrap());
    assert!(
        halfway > 0.0 && halfway < 1.0,
        "the restored layer fades in again: {halfway}"
    );
}
