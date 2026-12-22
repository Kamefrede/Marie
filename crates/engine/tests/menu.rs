//! The menu over a page wait in play mode: it opens only there, the script waits under it, and its buttons, Escape and
//! a click under the bar close it without turning the page.

use engine::{Audio, Engine, Input, MaskError, Mode, Pictures, SystemSe};
use format::exec::{Exec, Function, Label};
use gfx::{Blend, TextureId};
use scene::{Content, Layer, Tile, Tween};
use trace::{Event, Sink};

const SEND_MESSAGE: u8 = 0;
const FRAME_TEXTURE: u32 = 50;
const SAVE_FOCUS_TEXTURE: u32 = 51;

/// A made-up bar of two buttons with the PC's shape: a focused button draws its `_o` picture, which pulses.
const MENU_SVG: &str = "<svg width='640px' height='360px'><g transform='scale(0.8)'>
    <image id='frame' x='0' y='0' width='1282' height='79' xlink:href='./frame.png' opacity='1'/>
    <defs>
    <image id='save_o' x='176' y='36' width='56' height='20' xlink:href='./save_o.png' opacity='1'/>
    <image id='title_o' x='1036' y='36' width='68' height='20' xlink:href='./title_o.png' opacity='1'/>
    </defs>
    <g id='save'><defs><g id='save_f'><use xlink:href='#save_o'>
      <animate attributeName='opacity' begin='0' dur='1' keyTimes='0;0.5;1' values='1;0;1' repeatDur='indefinite'/>
    </use></g></defs>
    <g id='save_normal'/><g id='save_focus'><use xlink:href='#save_f'/></g>
    <ui:button tabstop='true' id='save_btn' x='171' y='0' width='65' height='77' off='#save_normal' off_focus='#save_focus'/></g>
    <g id='title'><g id='title_normal'/><g id='title_focus'><use xlink:href='#title_o'/></g>
    <ui:button tabstop='true' id='title_btn' x='1031' y='0' width='76' height='77' off='#title_normal' off_focus='#title_focus'/></g>
    <ui:button tabstop='' id='close_btn' x='0' y='77' width='1280' height='643'/>
    </g></svg>";

const YES_NO_SVG: &str = "<svg width='640px' height='360px'><g transform='scale(0.8)'>
    <ui:button tabstop='true' id='yes_btn' x='325' y='295' width='310' height='69'/>
    <ui:button tabstop='true' id='no_btn' x='647' y='295' width='310' height='69'/>
    </g></svg>";

struct Menu;

impl Pictures for Menu {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        Err(format!("no picture {name}"))
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Err(MaskError::Failed(format!("no mask {name}")))
    }

    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        match path {
            engine::menu::SVG => Ok(Some(MENU_SVG.to_owned())),
            engine::yes_no::SVG => Ok(Some(YES_NO_SVG.to_owned())),
            _ => Err(format!("no screen {path}")),
        }
    }

    fn screen_picture(&mut self, path: &str) -> Result<Option<Layer>, String> {
        let texture = match path {
            "screen/menu/frame.dzi" => FRAME_TEXTURE,
            "screen/menu/save_o.dzi" => SAVE_FOCUS_TEXTURE,
            "screen/menu/title_o.dzi" => 52,
            _ => return Err(format!("no screen picture {path}")),
        };
        Ok(Some(Layer {
            content: Content::Picture(vec![Tile {
                texture: TextureId(texture),
                x: 0,
                y: 0,
                width: 64,
                height: 64,
                shown: [64, 64],
                border: 0,
            }]),
            scale: [1.0; 2],
            turn: 0.0,
            offset: [0.0; 2],
            opacity: Tween::constant(1.0),
            blend: Blend::Alpha,
            filter: None,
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

/// `main` appends message 7 and waits for a key, then message 8 and waits again.
fn exec() -> Exec {
    let mut code = Vec::new();
    for message in [7, 8] {
        call(&mut code, SEND_MESSAGE, &[0, 224, 0, message]);
        call(&mut code, SEND_MESSAGE, &[0, 221]);
    }
    code.push(0x05);
    Exec {
        variables: Vec::new(),
        memory_size: 16,
        functions: vec![Function {
            name: "FrameLayer_SendMessage".into(),
            id: SEND_MESSAGE.into(),
            offset: 0,
        }],
        labels: vec![Label {
            name: "main".into(),
            offset: 0,
        }],
        data: Vec::new(),
        code,
        message_index: Vec::new(),
        messages: Vec::new(),
    }
}

fn steps(engine: &mut Engine<'_>, frames: u32) -> Vec<Audio> {
    let mut played = Vec::new();
    for _ in 0..frames {
        engine.step(&mut Ignore, &mut Menu).unwrap();
        played.append(&mut engine.audio);
    }
    played
}

fn input(engine: &mut Engine<'_>, input: Input) -> Vec<Audio> {
    engine.input(input, &mut Ignore).unwrap();
    std::mem::take(&mut engine.audio)
}

fn system(sound: SystemSe) -> Vec<Audio> {
    vec![Audio::System(sound)]
}

fn shows(engine: &Engine<'_>, texture: u32) -> bool {
    engine.scene.layers.iter().any(|layer| {
        matches!(&layer.content, Content::Picture(tiles) if tiles[0].texture == TextureId(texture))
    })
}

const NONE: Vec<Audio> = Vec::new();

/// The 300 ms close and the frame that acts on it.
const CLOSE_FRAMES: u32 = 10;

fn at_page_wait(exec: &Exec) -> Engine<'_> {
    let mut engine = Engine::new(exec, Vec::new(), TextureId(0)).unwrap();
    engine.mode = Mode::Play;
    steps(&mut engine, 10);
    assert_eq!(engine.page, [7]);
    engine
}

#[test]
fn the_menu_opens_at_a_page_wait_on_the_menu_button_and_on_escape() {
    let exec = exec();
    for press in [Input::Menu, Input::Cancel] {
        let mut engine = at_page_wait(&exec);
        assert_eq!(input(&mut engine, press), system(SystemSe::Check));
        assert!(engine.menu.is_some());
        assert_eq!(
            steps(&mut engine, 1),
            system(SystemSe::Focus),
            "the focus sound plays as it first shows"
        );
        assert!(shows(&engine, FRAME_TEXTURE), "the bar shows");
        assert!(
            shows(&engine, SAVE_FOCUS_TEXTURE),
            "Save is focused at open"
        );
    }
}

#[test]
fn the_menu_refuses_before_the_page_wait_and_while_the_script_disables_it() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.mode = Mode::Play;
    assert_eq!(input(&mut engine, Input::Menu), NONE);
    assert!(engine.menu.is_none(), "no page wait yet");
    steps(&mut engine, 10);
    engine.natives.menu_disabled = true;
    assert_eq!(input(&mut engine, Input::Menu), NONE);
    assert!(engine.menu.is_none(), "the script's lock refuses it");
    engine.natives.menu_disabled = false;
    steps(&mut engine, 5);
    assert!(
        engine.menu.is_none(),
        "a refused press is dropped, not kept"
    );
}

#[test]
fn the_script_waits_under_the_menu_and_escape_closes_it_without_turning_the_page() {
    let exec = exec();
    let mut engine = at_page_wait(&exec);
    input(&mut engine, Input::Menu);
    steps(&mut engine, 2);
    assert_eq!(input(&mut engine, Input::Cancel), system(SystemSe::Check));
    assert!(
        input(&mut engine, Input::Confirm).is_empty(),
        "the close takes no input"
    );
    steps(&mut engine, CLOSE_FRAMES);
    assert!(engine.menu.is_none());
    assert!(!shows(&engine, FRAME_TEXTURE), "gone after the close");
    assert_eq!(engine.page, [7], "the page stands");
    input(&mut engine, Input::Confirm);
    steps(&mut engine, 3);
    assert_eq!(engine.page, [7, 8], "the next advance turns it");
}

#[test]
fn a_click_under_the_bar_closes_and_a_click_on_the_bar_between_buttons_does_nothing() {
    let exec = exec();
    let mut engine = at_page_wait(&exec);
    input(&mut engine, Input::Menu);
    steps(&mut engine, 1);
    assert_eq!(input(&mut engine, Input::Tap { x: 10.0, y: 20.0 }), NONE);
    assert_eq!(
        input(&mut engine, Input::Tap { x: 400.0, y: 300.0 }),
        system(SystemSe::Check)
    );
    steps(&mut engine, CLOSE_FRAMES);
    assert!(engine.menu.is_none());
    assert_eq!(engine.page, [7]);
}

#[test]
fn the_arrows_move_the_focus_and_a_button_not_built_says_not_yet() {
    let exec = exec();
    let mut engine = at_page_wait(&exec);
    input(&mut engine, Input::Menu);
    steps(&mut engine, 1);
    assert_eq!(input(&mut engine, Input::Forward), system(SystemSe::Focus));
    assert_eq!(input(&mut engine, Input::Back), system(SystemSe::Focus));
    assert!(
        input(&mut engine, Input::Hover { x: 180.0, y: 20.0 }).is_empty(),
        "no hover sound"
    );
    assert_eq!(input(&mut engine, Input::Confirm), system(SystemSe::Ok));
    steps(&mut engine, CLOSE_FRAMES);
    assert!(engine.menu.is_none());
    assert!(
        engine
            .missing
            .iter()
            .any(|(_, said)| said == "menu: save_btn not yet")
    );
    assert_eq!(engine.page, [7]);
}

#[test]
fn title_asks_yes_or_no_and_no_gives_the_page_back() {
    let exec = exec();
    let mut engine = at_page_wait(&exec);
    input(&mut engine, Input::Menu);
    steps(&mut engine, 1);
    input(&mut engine, Input::Forward);
    assert_eq!(input(&mut engine, Input::Confirm), system(SystemSe::Ok));
    steps(&mut engine, CLOSE_FRAMES);
    assert!(engine.yes_no.is_some(), "the box opens after the close");
    steps(&mut engine, 16);
    assert_eq!(input(&mut engine, Input::Cancel), system(SystemSe::Cancel));
    steps(&mut engine, 16);
    assert!(engine.yes_no.is_none());
    assert_eq!(engine.page, [7]);
    input(&mut engine, Input::Confirm);
    steps(&mut engine, 3);
    assert_eq!(engine.page, [7, 8]);
}

#[test]
fn a_save_under_the_menu_loads_as_the_page_without_it() {
    let exec = exec();
    let mut engine = at_page_wait(&exec);
    input(&mut engine, Input::Menu);
    steps(&mut engine, 2);
    let save = engine.save().unwrap();
    engine.load(save, &mut Menu).unwrap();
    assert!(engine.menu.is_none(), "a load opens no menu");
    // The window fades in over the load's first frames before the page takes an advance.
    steps(&mut engine, 15);
    assert_eq!(engine.page, [7], "the page stands");
    input(&mut engine, Input::Confirm);
    steps(&mut engine, 3);
    assert_eq!(engine.page, [7, 8]);
}

/// Every box asks from the platform's prompt table, set once at boot: a load must not empty it.
#[test]
fn a_box_still_asks_after_a_load() {
    let exec = exec();
    let mut engine = at_page_wait(&exec);
    engine.translation = b"key,text".to_vec();
    let save = engine.save().unwrap();
    engine.load(save, &mut Menu).unwrap();
    assert_eq!(engine.translation, b"key,text");
}
