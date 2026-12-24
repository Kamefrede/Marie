//! A story layer whose picture is an animated SVG template: the `?query` fills the template, the image it names
//! draws through `story_picture`, its group opacity animates from the time the layer showed, and a save at the key
//! wait that follows restores the layer by name at the cell it showed at the save, standing there as on the PC
//! (saves-6). Its `<a:audio>` plays on the first frame whose clock passes its `begin` (`0x633121`).

use engine::{Audio, Engine, Found, MaskError, Pictures};
use format::exec::{Exec, Function, Label};
use gfx::{Source, TextureId};
use scene::{Content, Layer, Tile, Tween};
use trace::{Event, Sink};

/// The engine start's `normal` message frame, read before the first page; no boxes, so pages keep the default box.
const NORMAL_FRAME: &str = "<svg width='1280px' height='720px'></svg>";

const WHITE: TextureId = TextureId(0);
const STORY: TextureId = TextureId(1);

const SVG: &str = "<svg width='640px' height='360px'>
  <g>
    <animate attributeName='opacity' begin='0' dur='1' keyTimes='0;1' values='0;1' fill='freeze'/>
    <image x='0' y='0' width='1280' height='720' xlink:href='./{$id}.png'/>
  </g>
  <a:audio xlink:href='./{$id}.wav' begin='0.05'/>
</svg>";

/// `dead3`'s frame: a full-page rect whose fill is empty.
const BLANK: &str = "<svg width='800px' height='600px'>
  <rect id='' x='0' y='0' width='800' height='600' fill='' opacity='1'/>
</svg>";

/// The `noise` SVG's step: a 15 fps cell whose discrete key is written to six decimals, shown from 1/3 of 0.2 s.
const CELLS: &str = "<svg width='640px' height='360px'>
  <g>
    <animate attributeName='opacity' begin='0' dur='0.2' repeatCount='indefinite' calcMode='discrete' keyTimes='0;0.333333' values='0;1'/>
    <image x='0' y='0' width='1280' height='720' xlink:href='./{$id}.png'/>
  </g>
</svg>";

struct Fixed;

impl Pictures for Fixed {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        Err(format!("{name} is drawn through its SVG"))
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Err(MaskError::Failed(format!("no mask {name}")))
    }

    fn chara(&mut self, name: &str, _: &str, _: &str) -> Result<Option<Layer>, String> {
        Err(format!("no character {name}"))
    }

    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        assert_eq!(path, "screen/messageframe/normal.svg");
        Ok(Some(NORMAL_FRAME.to_owned()))
    }

    fn story_svg(&mut self, name: &str) -> Result<Option<Found>, String> {
        // `slow`: the same picture fading in over 3 s, still fading at the first key wait.
        let text = match name {
            "anim" => SVG.to_owned(),
            "slow" => SVG.replace("dur='1'", "dur='3'"),
            "blank" => BLANK.to_owned(),
            "cells" => CELLS.to_owned(),
            _ => panic!("the query is not part of the name: {name}"),
        };
        Ok(Some(Found::Svg {
            dir: "event".into(),
            text,
            standard: None,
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
                shown: [1, 1],
                border: 0,
            }]),
            scale: [1.0; 2],
            turn: 0.0,
            offset: [0.0; 2],
            opacity: Tween::constant(1.0),
            blend: gfx::Blend::Alpha,
            filter: None,
            standard: None,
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

/// `main`: the story layer `anim?id=7`, then message 0 revealed by `_ms_out` and a key wait, then the end; with
/// `layer_last`, the layer comes after the key wait.
fn exec(layer_last: bool) -> Exec {
    exec_tag("<layer id='1' src='anim?id=7'>", layer_last)
}

fn exec_tag(tag: &str, layer_last: bool) -> Exec {
    let messages: Vec<u8> = "xx\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let data: Vec<u8> = tag
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    let layer = [0x0A, 0, 0, 0x04, TAG, 1, 0x0E];
    let mut code = Vec::new();
    if !layer_last {
        code.extend(layer);
    }
    call(&mut code, SEND_MESSAGE, &[0, 224, 0, 0]);
    call(&mut code, SEND_MESSAGE, &[0, 223]);
    call(&mut code, SEND_MESSAGE, &[0, 221]);
    if layer_last {
        code.extend(layer);
    }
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
fn a_story_svg_layer_animates_from_when_it_shows_and_stands_after_a_load() {
    let exec = exec(false);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut log = Log::default();
    let first = engine.step(&mut log, &mut Fixed).unwrap();
    assert_eq!(engine.run.missing, []);
    assert_eq!(story_opacity(&first), 0.0);
    let mut heard = Vec::new();
    for _ in 0..3 {
        heard.push(std::mem::take(&mut engine.audio));
        engine.step(&mut log, &mut Fixed).unwrap();
    }
    heard.push(std::mem::take(&mut engine.audio));
    assert_eq!(
        heard,
        [
            Vec::new(),
            Vec::new(),
            vec![Audio::Picture {
                path: "event/7.ogg".into()
            }],
            Vec::new()
        ],
        "the sound waits for the frame whose clock passes its 0.05 s begin (show + 66.7 ms), its .wav href standing \
         for the .ogg"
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
    let after_save = story_opacity(&engine.step(&mut log, &mut Fixed).unwrap());
    for _ in 0..29 {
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
    assert_eq!(loaded.run.missing, []);
    assert_eq!(
        story_opacity(&restored),
        after_save,
        "the layer is re-issued by name at the cell of the save"
    );
    for _ in 0..30 {
        loaded.step(&mut Log::default(), &mut Fixed).unwrap();
    }
    let later = loaded.step(&mut Log::default(), &mut Fixed).unwrap();
    let heard = |audio: &Audio| matches!(audio, Audio::Picture { .. });
    assert!(
        !loaded.audio.iter().any(heard),
        "its clock stands after the load, so it passes no begin: {:?}",
        loaded.audio
    );
    assert_eq!(
        story_opacity(&later),
        after_save,
        "the animation stands after the load, as the PC's `noise` held its flip (saves-6)"
    );
}

/// main-30: the `noise` cells on ours' frames. The story clock read in whole ms put show + 66.7 ms at 66 ms, short of
/// the 1/3 step, so every cell drew a frame late and a five-frame `noise` never reached its third cell.
#[test]
fn a_story_svg_cell_steps_on_the_frame_that_reaches_its_key() {
    let exec = exec_tag("<layer id='1' src='cells?id=7'>", false);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut log = Log::default();
    let opacities: Vec<f32> = (0..7)
        .map(|_| story_opacity(&engine.step(&mut log, &mut Fixed).unwrap()))
        .collect();
    // On at 66,666 us (1/3 of 0.2 s less the frame clock's rounding), off again at 200,000 us.
    assert_eq!(opacities, [0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 0.0]);
}

/// Records the story pictures requested while a lookahead runs.
#[derive(Default)]
struct Ahead {
    on: bool,
    requested: Vec<String>,
}

impl Pictures for Ahead {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        Fixed.picture(name)
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Fixed.mask(name)
    }

    fn chara(
        &mut self,
        name: &str,
        dress: &str,
        expression: &str,
    ) -> Result<Option<Layer>, String> {
        Fixed.chara(name, dress, expression)
    }

    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        Fixed.screen(path)
    }

    fn story_svg(&mut self, name: &str) -> Result<Option<Found>, String> {
        Fixed.story_svg(name)
    }

    fn story_picture(&mut self, path: &str) -> Result<Option<Layer>, String> {
        if self.on {
            self.requested.push(path.to_owned());
        }
        Ok(None)
    }

    fn look_ahead(&mut self, on: bool) {
        self.on = on;
    }
}

#[test]
fn the_lookahead_requests_a_story_svg_layers_pictures_before_the_layer_shows() {
    let exec = exec(true);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut pictures = Ahead::default();
    engine.step(&mut Log::default(), &mut pictures).unwrap();
    assert_eq!(
        pictures.requested,
        ["event/7.png"],
        "the picture the filled template names is requested ahead of the layer"
    );
}

/// `main`: the story layer `anim?id=7`, `<layerwait>`, then `<layerclear>`.
fn exec_layerwait() -> Exec {
    let tags = [
        "<layer id='1' src='anim?id=7'>",
        "<layerwait>",
        "<layerclear>",
    ];
    let mut data = Vec::new();
    let mut code = Vec::new();
    for tag in tags {
        let at = u32::try_from(data.len()).unwrap();
        data.extend(tag.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
        code.push(0x0A);
        code.extend(&at.to_le_bytes()[..2]);
        code.extend([0x04, TAG, 1, 0x0E]);
    }
    code.push(0x05);
    let mut exec = exec(false);
    exec.data = data;
    exec.code = code;
    exec
}

/// The PC's `<layerwait>` held `r_1_1_j`'s group until its last fade ended (pictures-6: 838 ms): a story SVG's
/// animations count as the layer's tweens do.
#[test]
fn layerwait_holds_the_script_until_a_story_svg_s_animations_end() {
    let exec = exec_layerwait();
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut log = Log::default();
    while !log.0.iter().any(|event| event.contains("layerclear")) {
        engine.step(&mut log, &mut Fixed).unwrap();
        assert!(engine.frame < 90, "the layerwait never ended");
    }
    assert_eq!(engine.run.missing, []);
    assert!(
        (30..=32).contains(&engine.frame),
        "the 1 s fade holds the script 30 frames: {}",
        engine.frame
    );
}

/// A story SVG shown by `<cg>` stands at the cell of the save after a load, as a layer's does: on the PC
/// `re_12_12_e`'s `noise` `<cg>`, saved 3 s into its first `_ms_pause`, drew the save run's last cell (mirror y) in
/// all 253 draws over the 20 s after `loadgame` (leftovers-7).
#[test]
fn a_story_svg_cg_stands_at_its_saved_cell_after_a_load() {
    let mut exec = exec(false);
    exec.data = "<cg src='slow?id=7' ms='0' msg-hide='false'>"
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut log = Log::default();
    let save = loop {
        engine.step(&mut log, &mut Fixed).unwrap();
        if let Ok(save) = engine.save() {
            break save;
        }
        assert!(engine.frame < 60, "no key wait reached");
    };
    let after_save = story_opacity(&engine.step(&mut log, &mut Fixed).unwrap());
    assert!(
        after_save < 1.0,
        "the 3 s fade still runs at the key wait: {after_save}"
    );

    let mut loaded = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    loaded
        .load(
            saves::Save::from_bytes(&save.to_bytes().unwrap()).unwrap(),
            &mut Fixed,
        )
        .unwrap();
    let restored = loaded.step(&mut Log::default(), &mut Fixed).unwrap();
    assert_eq!(loaded.run.missing, []);
    assert_eq!(
        story_opacity(&restored),
        after_save,
        "the <cg> is shown again at the cell of the save"
    );
    for _ in 0..30 {
        loaded.step(&mut Log::default(), &mut Fixed).unwrap();
    }
    let later = loaded.step(&mut Log::default(), &mut Fixed).unwrap();
    assert_eq!(
        story_opacity(&later),
        after_save,
        "the animation stands after the load"
    );
}

/// A story SVG's `<rect fill=''>` draws opaque black: on the PC's page record of `r_3_3_x_x` 4893.0 (moving-2, l-061)
/// `dead3`'s full-page rect is a second opaque black quad over the `<cg>` black.
#[test]
fn a_story_svgs_empty_fill_draws_black() {
    let exec = exec_tag("<layer id='0' src='blank'>", false);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut log = Log::default();
    let mut fills = Vec::new();
    for _ in 0..10 {
        engine.step(&mut log, &mut Fixed).unwrap();
        let time = engine::frame_time(engine.frame);
        fills = engine
            .scene_at(time, time, time)
            .layers
            .iter()
            .filter_map(|layer| match layer.content {
                Content::Fill { colour, .. } => Some((colour, layer.opacity.at(time))),
                _ => None,
            })
            .collect();
        if !fills.is_empty() {
            break;
        }
    }
    assert_eq!(fills, [([0, 0, 0, 255], 1.0)]);
}
