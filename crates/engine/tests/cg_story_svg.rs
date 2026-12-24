//! A `<cg>` whose picture is a story SVG draws as a `<layer>` of it does: the image the filled template names draws
//! through `story_picture` every frame, its group opacity animating from the time the picture showed, through a masked
//! change and a plain one, the `<cg>` filter and the camera. The lookahead requests its image before the change, its
//! `<a:audio>` plays a frame after it shows, once its clock passes `begin`, and a save at the key wait after it restores it by name.

use engine::{Audio, Engine, Found, MaskError, Pictures};
use format::exec::{Exec, Function, Label};
use gfx::{DrawList, Program, Quad, Source, TextureId};
use scene::{Content, Layer, Tile, Tween};
use trace::{Event, Sink};

const WHITE: TextureId = TextureId(0);
const STORY: TextureId = TextureId(1);
const MASK: TextureId = TextureId(2);

const SVG: &str = "<svg width='640px' height='360px'>
  <g>
    <animate attributeName='opacity' begin='0' dur='1' keyTimes='0;1' values='0;1' fill='freeze'/>
    <image x='0' y='0' width='640' height='360' xlink:href='./{$id}.png'/>
  </g>
  <a:audio xlink:href='./{$id}.wav' begin='0.02'/>
</svg>";

/// The story pictures it is asked for while a lookahead runs.
#[derive(Default)]
struct Fixed {
    ahead: bool,
    requested_ahead: Vec<String>,
}

impl Pictures for Fixed {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        Err(format!("{name} is drawn through its SVG"))
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        assert_eq!(name, "m");
        Ok(Some(scene::Mask {
            texture: MASK,
            size: [640, 480],
            aspect: format::tf::Aspect::Wide,
        }))
    }

    fn screen(&mut self, _: &str) -> Result<Option<String>, String> {
        Ok(Some("<svg width='1280px' height='720px'></svg>".to_owned()))
    }

    fn story_svg(&mut self, name: &str) -> Result<Option<Found>, String> {
        if name == "black" {
            return Ok(Some(Found::Flat));
        }
        assert_eq!(name, "anim", "the query is not part of the name");
        Ok(Some(Found::Svg {
            dir: "event".into(),
            text: SVG.into(),
            standard: None,
        }))
    }

    fn story_picture(&mut self, path: &str) -> Result<Option<Layer>, String> {
        assert_eq!(path, "event/7.png", "the query fills the template");
        if self.ahead {
            self.requested_ahead.push(path.to_owned());
        }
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

    fn look_ahead(&mut self, on: bool) {
        self.ahead = on;
    }
}

struct Quiet;

impl Sink for Quiet {
    fn event(&mut self, _: &Event<'_>) {}
}

const TAG: u8 = 0;
const SEND_MESSAGE: u8 = 1;

enum Step {
    Tag(&'static str),
    /// Message 190 with its string: the `<cg>` filter.
    CgFilter(&'static str),
    /// Message 221: a key wait.
    Pause,
}

/// `main`: a masked `<cg>` of the story SVG, the `<cg>` filter and a zoom; a key wait; a black `<cg>`; a key wait; a
/// plain `<cg>` of the story SVG; a key wait.
const SCRIPT: [Step; 9] = [
    Step::Tag("<cg src='anim?id=7' mask='m' time='100ms'>"),
    Step::CgFilter("inv 100"),
    Step::Tag("<layercamera zoom='2' time='0'>"),
    Step::Pause,
    Step::Tag("<cg src='black' time='0'>"),
    Step::Pause,
    Step::Tag("<cg src='anim?id=7' time='0'>"),
    Step::Pause,
    Step::Pause,
];

fn call(code: &mut Vec<u8>, function: u8, args: &[u32]) {
    // The VM's stack grows down, so the last argument is pushed first.
    for arg in args.iter().rev() {
        code.push(0x0D);
        code.extend(arg.to_le_bytes());
    }
    code.extend([0x04, function, u8::try_from(args.len()).unwrap(), 0x0E]);
}

fn exec() -> Exec {
    let mut data = Vec::new();
    let mut code = Vec::new();
    for step in &SCRIPT {
        let mut string = |text: &str| {
            let at = u32::try_from(data.len()).unwrap();
            data.extend(text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
            at
        };
        match *step {
            Step::Tag(tag) => {
                let offset = u16::try_from(string(tag)).unwrap();
                code.push(0x0A);
                code.extend(offset.to_le_bytes());
                code.extend([0x04, TAG, 1, 0x0E]);
            }
            Step::CgFilter(text) => {
                let at = string(text) + vm::DATA_BASE;
                call(&mut code, SEND_MESSAGE, &[0, 190, 0, at]);
            }
            Step::Pause => call(&mut code, SEND_MESSAGE, &[0, 221]),
        }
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
        message_index: Vec::new(),
        messages: Vec::new(),
    }
}

/// The story picture's quad, in any pass: inside a change it draws into the change's capture.
fn story(list: &DrawList) -> Option<&Quad> {
    list.passes
        .iter()
        .flat_map(|pass| &pass.quads)
        .find(|quad| quad.source == Source::Texture(STORY))
}

fn width(quad: &Quad) -> f32 {
    quad.corners[2][0] - quad.corners[0][0]
}

#[test]
fn a_story_svg_cg_draws_each_frame_through_changes_the_filter_the_camera_and_a_load() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut pictures = Fixed::default();
    engine.step(&mut Quiet, &mut pictures).unwrap();
    assert_eq!(engine.run.missing, []);
    assert_eq!(
        std::mem::take(&mut engine.audio),
        [],
        "the picture's clock reads 0 on its show frame, short of the sound's begin"
    );
    engine.step(&mut Quiet, &mut pictures).unwrap();
    assert_eq!(
        std::mem::take(&mut engine.audio),
        [Audio::Picture {
            path: "event/7.ogg".into()
        }],
        "the picture's sound plays on the first frame its clock passes begin"
    );
    let mut opacities = Vec::new();
    let (save, zoomed) = loop {
        let list = engine.step(&mut Quiet, &mut pictures).unwrap();
        let quad = story(&list).expect("the picture draws every frame, the masked change's too");
        opacities.push(quad.colour[3]);
        if let Ok(save) = engine.save() {
            assert!(
                matches!(quad.program, Program::Filtered { .. }),
                "the <cg> filter takes the picture: {:?}",
                quad.program
            );
            break (save, width(quad));
        }
        assert!(engine.frame < 60, "no key wait reached");
    };
    assert!(
        opacities.windows(2).all(|pair| pair[0] <= pair[1]) && opacities[0] < 1.0,
        "the group fades in from when the picture showed: {opacities:?}"
    );
    assert!(
        pictures.requested_ahead.contains(&"event/7.png".to_owned()),
        "the lookahead requests the image of the plain change ahead"
    );

    let mut plain = None;
    for _ in 0..120 {
        let list = engine.step(&mut Quiet, &mut pictures).unwrap();
        if engine.save().is_ok()
            && let Some(quad) = story(&list)
        {
            plain = Some(width(quad));
            break;
        }
    }
    assert_eq!(engine.run.missing, []);
    let plain = plain.expect("the plain change draws the picture");
    assert_eq!(
        zoomed,
        2.0 * plain,
        "the camera's zoom takes the picture, and the next <cg> resets it"
    );

    let mut loaded = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    loaded
        .load(
            saves::Save::from_bytes(&save.to_bytes().unwrap()).unwrap(),
            &mut Fixed::default(),
        )
        .unwrap();
    let mut restored = Vec::new();
    for _ in 0..15 {
        let list = loaded.step(&mut Quiet, &mut Fixed::default()).unwrap();
        restored.push(story(&list).map(|quad| quad.colour[3]));
    }
    assert_eq!(loaded.run.missing, []);
    assert!(
        restored
            .iter()
            .flatten()
            .any(|&opacity| opacity > 0.0 && opacity < 1.0),
        "the load restores the picture by name, its clock restarting: {restored:?}"
    );
}
