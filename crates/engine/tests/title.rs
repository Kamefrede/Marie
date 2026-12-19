//! With the prologue seen (`g_pro`), the title dialog waits and draws `title.svg` instead of starting the scenario.

use engine::{Engine, Input, MaskError, Pictures};
use format::exec::{Exec, Function, Label};
use gfx::{Blend, TextureId};
use scene::{Content, Layer, Tile, Tween};
use trace::{Event, Sink};

const OPEN_DIALOG: u8 = 0;
const SEND_MESSAGE: u8 = 1;

/// A frame, then New Game's button: its focus shows the normal art and a blinking glow.
const SVG: &str = "<svg width='640px' height='360px'>
    <g transform='scale(0.8)'>
    <image id='frame' x='0' y='0' width='1280' height='720' xlink:href='./frame.png'/>
    <defs>
      <image id='newgame_n' x='524' y='408' width='232' height='44' xlink:href='./newgame_n.png'/>
      <image id='newgame_o' x='524' y='408' width='232' height='44' xlink:href='./end_o.png' filter='url(#Add)'/>
    </defs>
    <g id='newgame'>
      <defs><g id='newgame_f'><use xlink:href='#newgame_o'>
        <animate attributeName='opacity' begin='0' dur='1' keyTimes='0;0.5;1' values='1;0;1' repeatDur='indefinite'/>
      </use></g></defs>
      <g id='newgame_normal'><use xlink:href='#newgame_n'/></g>
      <g id='newgame_focus'><use xlink:href='#newgame_n'/><use xlink:href='#newgame_f'/></g>
      <ui:button id='newgame_btn' x='527' y='410' width='226' height='41' off='#newgame_normal' off_focus='#newgame_focus'/>
    </g>";

struct Title;

impl Pictures for Title {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        Err(format!("no picture {name}"))
    }

    fn mask(&mut self, name: &str) -> Result<Option<TextureId>, MaskError> {
        Err(MaskError::Failed(format!("no mask {name}")))
    }

    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        if path.starts_with("screen/messageframe/") {
            return Ok(None);
        }
        assert_eq!(path, "screen/title/title.svg");
        Ok(Some(SVG.to_owned()))
    }

    fn screen_picture(&mut self, path: &str) -> Result<Option<Layer>, String> {
        let texture = match path {
            "screen/title/frame.dzi" => 1,
            "screen/title/newgame_n.dzi" => 2,
            "screen/title/end_o.dzi" => 3,
            _ => return Err(format!("no screen picture {path}")),
        };
        Ok(Some(Layer {
            content: Content::Picture(vec![Tile {
                texture: TextureId(texture),
                x: 0,
                y: 0,
                width: 256,
                height: 256,
            }]),
            scale: [1.0 / 232.0; 2],
            offset: [0.0, 0.0],
            opacity: Tween::constant(1.0),
            blend: Blend::Alpha,
        }))
    }
}

struct Ignore;

impl Sink for Ignore {
    fn event(&mut self, _: &Event<'_>) {}
}

fn call(code: &mut Vec<u8>, function: u8, args: &[u32]) {
    // The VM's stack grows down, so the last argument is pushed first.
    for arg in args.iter().rev() {
        code.push(0x0D);
        code.extend(arg.to_le_bytes());
    }
    code.extend([0x04, function, u8::try_from(args.len()).unwrap(), 0x0E]);
}

/// `main` opens the title dialog; `maliescenario` appends one message to the page and waits for a key.
fn exec() -> Exec {
    let mut code = Vec::new();
    call(&mut code, OPEN_DIALOG, &[441]);
    code.push(0x05);
    let scenario = u32::try_from(code.len()).unwrap();
    call(&mut code, SEND_MESSAGE, &[0, 224, 0, 7]);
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
            function("MalieSystem_OpenDialog", OPEN_DIALOG),
            function("FrameLayer_SendMessage", SEND_MESSAGE),
        ],
        labels: vec![
            Label {
                name: "main".into(),
                offset: 0,
            },
            Label {
                name: "maliescenario".into(),
                offset: scenario,
            },
        ],
        data: Vec::new(),
        code,
        message_index: Vec::new(),
        messages: Vec::new(),
    }
}

#[test]
fn a_seen_prologue_draws_the_title_and_blinks_the_focused_glow() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.g_pro = true;

    // Frame 15 is half the 1 s blink: the glow is out.
    let mut glows = Vec::new();
    for _ in 0..=30 {
        engine.step(&mut Ignore, &mut Title).unwrap();
        let glow = engine
            .scene
            .layers
            .iter()
            .find(|layer| layer.blend == Blend::Screen)
            .map(|layer| layer.opacity.at(0));
        glows.push(glow);
    }

    assert!(engine.title.is_some());
    assert_eq!(engine.page, [], "the scenario has not started");
    assert_eq!(engine.missing, []);
    assert_eq!(engine.scene.layers.len(), 3);
    let frame = &engine.scene.layers[0];
    assert_eq!(frame.offset, [0.0, 2.0]);
    let newgame = &engine.scene.layers[1];
    // x 524, y 408 of 1280x720 under scale(0.8), times 960/1024 to the display, y 2 px down; 232 art units over the
    // 232-pixel picture.
    assert_eq!(newgame.offset, [393.0, 308.0]);
    assert!((newgame.scale[0] - 0.75).abs() < 1e-6);
    assert_eq!(glows[0], Some(1.0));
    assert_eq!(glows[15], Some(0.0));
    assert_eq!(glows[30], Some(1.0));
}

#[test]
fn a_tap_on_load_is_not_yet_and_confirm_starts_new_game() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.g_pro = true;
    engine.step(&mut Ignore, &mut Title).unwrap();

    // Data Load's hit box centre (640, 480.5 of 1280x720) on the display.
    engine
        .input(
            Input::Tap {
                x: 640.0 * 0.75,
                y: 480.5f32.mul_add(0.75, 2.0),
            },
            &mut Ignore,
        )
        .unwrap();
    engine.step(&mut Ignore, &mut Title).unwrap();
    assert!(engine.title.is_some());
    assert_eq!(engine.missing, [(1, "title: load not yet".to_owned())]);

    engine.input(Input::Forward, &mut Ignore).unwrap();
    engine.input(Input::Back, &mut Ignore).unwrap();
    assert_eq!(
        engine.title.as_ref().map(|title| title.focus),
        Some(title::Button::NewGame)
    );
    engine.input(Input::Confirm, &mut Ignore).unwrap();
    for _ in 0..3 {
        engine.step(&mut Ignore, &mut Title).unwrap();
    }
    assert!(engine.title.is_none());
    assert_eq!(engine.page, [7], "the scenario's first message");
}
