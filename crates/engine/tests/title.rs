//! The title dialog first shows the brand logo for 6 s, every time it opens. Then, with the prologue seen (`g_pro`), it
//! waits and draws `title.svg`; on a first boot the scenario starts once the dialog closes.

mod common;

use std::collections::{BTreeMap, BTreeSet};

use engine::title_screen::{Sweep, TitleScreen};
use engine::{Audio, Camera, Engine, Input, MaskError, Pictures, SystemSe};
use format::exec::{Exec, Function, Label, Variable};
use gfx::{Blend, TextureId};
use natives::Curve;
use scene::{Content, Layer, Tile, Tween};
use trace::{Event, Sink};

/// The engine start's `normal` message frame, read before the first page; no boxes, so pages keep the default box.
const NORMAL_FRAME: &str = "<svg width='1280px' height='720px'></svg>";

const OPEN_DIALOG: u8 = 0;
const SEND_MESSAGE: u8 = 1;
const GET_RESULT: u8 = 2;
const TAG: u8 = 3;

const STORY_CG: &str = "<cg src='p' time='0'>";
const STORY_CHARA: &str = "<char na='a' dr='d' ex='e' pl='c' tm='0'>";
const CG_TEXTURE: u32 = 50;
const CHARA_TEXTURE: u32 = 51;
/// The script variables `title.nut` and the prologue set.
const F: u32 = 0;
const G_PRO: u32 = 4;
const G_EX: u32 = 8;
const S_SCENE: u32 = 12;
/// A global save of one record, `g_pro` = 1.
const PROLOGUE_SEEN: [u8; 28] = [
    1, 0, 0, 0, // one record
    12, 0, 0, 0x80, b'g', 0, b'_', 0, b'p', 0, b'r', 0, b'o', 0, 0, 0, // "g_pro\0" in UTF-16
    4, 0, 0, 0, 1, 0, 0, 0, // g_pro = 1
];
/// A global save with `g_pro` = 1, then `g_ex` = 1.
const ROUTE_CLEARED: [u8; 50] = [
    2, 0, 0, 0, // two records
    12, 0, 0, 0x80, b'g', 0, b'_', 0, b'p', 0, b'r', 0, b'o', 0, 0, 0, // "g_pro\0"
    4, 0, 0, 0, 1, 0, 0, 0, // g_pro = 1
    10, 0, 0, 0x80, b'g', 0, b'_', 0, b'e', 0, b'x', 0, 0, 0, // "g_ex\0"
    4, 0, 0, 0, 1, 0, 0, 0, // g_ex = 1
];

/// `title.svg`'s layout: the frame, the brand logo, the title, then six buttons, each focus showing its normal art and a
/// blinking glow.
const SVG: &str = "<svg width='640px' height='360px'>
    <defs><image id='light' x='564' y='328' width='152' height='64' xlink:href='./light.png'/></defs>
    <g transform='scale(0.8)'>
    <image id='frame' x='0' y='0' width='1280' height='720' xlink:href='./frame.png'/>
    <use id='brand_logo' xlink:href='#light'/>
    <image id='title' x='264' y='12' width='756' height='340' xlink:href='./title.png'/>
    <defs>
      <image id='prologue_n' x='524' y='360' width='232' height='44' xlink:href='./prologue_n.png'/>
      <image id='prologue_o' x='524' y='360' width='232' height='44' xlink:href='./end_o.png' filter='url(#Add)'/>
      <image id='newgame_n' x='524' y='408' width='232' height='44' xlink:href='./newgame_n.png'/>
      <image id='newgame_o' x='524' y='408' width='232' height='44' xlink:href='./end_o.png' filter='url(#Add)'/>
      <image id='load_n' x='524' y='460' width='232' height='44' xlink:href='./load_n.png'/>
      <image id='load_o' x='524' y='460' width='232' height='44' xlink:href='./end_o.png' filter='url(#Add)'/>
      <image id='config_n' x='524' y='508' width='232' height='44' xlink:href='./config_n.png'/>
      <image id='config_o' x='524' y='508' width='232' height='44' xlink:href='./end_o.png' filter='url(#Add)'/>
      <image id='extra_n' x='524' y='560' width='232' height='44' xlink:href='./extra_n.png'/>
      <image id='extra_o' x='524' y='560' width='232' height='44' xlink:href='./end_o.png' filter='url(#Add)'/>
      <image id='end_n' x='524' y='608' width='232' height='44' xlink:href='./end_n.png'/>
      <image id='end_o' x='524' y='608' width='232' height='44' xlink:href='./end_o.png' filter='url(#Add)'/>
    </defs>
    <g id='prologue'>
      <defs><g id='prologue_f'><use xlink:href='#prologue_o'>
        <animate attributeName='opacity' begin='0' dur='1' keyTimes='0;0.5;1' values='1;0;1' repeatDur='indefinite'/>
      </use></g></defs>
      <g id='prologue_normal'><use xlink:href='#prologue_n'/></g>
      <g id='prologue_focus'><use xlink:href='#prologue_n'/><use xlink:href='#prologue_f'/></g>
      <ui:button tabstop='true' id='prologue_btn' x='527' y='360' width='226' height='41' off='#prologue_normal' off_focus='#prologue_focus'/>
    </g>
    <g id='newgame'>
      <defs><g id='newgame_f'><use xlink:href='#newgame_o'>
        <animate attributeName='opacity' begin='0' dur='1' keyTimes='0;0.5;1' values='1;0;1' repeatDur='indefinite'/>
      </use></g></defs>
      <g id='newgame_normal'><use xlink:href='#newgame_n'/></g>
      <g id='newgame_focus'><use xlink:href='#newgame_n'/><use xlink:href='#newgame_f'/></g>
      <ui:button tabstop='true' id='newgame_btn' x='527' y='410' width='226' height='41' off='#newgame_normal' off_focus='#newgame_focus'/>
    </g>
    <g id='load'>
      <defs><g id='load_f'><use xlink:href='#load_o'>
        <animate attributeName='opacity' begin='0' dur='1' keyTimes='0;0.5;1' values='1;0;1' repeatDur='indefinite'/>
      </use></g></defs>
      <g id='load_normal'><use xlink:href='#load_n'/></g>
      <g id='load_focus'><use xlink:href='#load_n'/><use xlink:href='#load_f'/></g>
      <ui:button tabstop='true' id='load_btn' x='527' y='460' width='226' height='41' off='#load_normal' off_focus='#load_focus'/>
    </g>
    <g id='config'>
      <defs><g id='config_f'><use xlink:href='#config_o'>
        <animate attributeName='opacity' begin='0' dur='1' keyTimes='0;0.5;1' values='1;0;1' repeatDur='indefinite'/>
      </use></g></defs>
      <g id='config_normal'><use xlink:href='#config_n'/></g>
      <g id='config_focus'><use xlink:href='#config_n'/><use xlink:href='#config_f'/></g>
      <ui:button tabstop='true' id='config_btn' x='527' y='510' width='226' height='41' off='#config_normal' off_focus='#config_focus'/>
    </g>
    <g id='extra'>
      <defs><g id='extra_f'><use xlink:href='#extra_o'>
        <animate attributeName='opacity' begin='0' dur='1' keyTimes='0;0.5;1' values='1;0;1' repeatDur='indefinite'/>
      </use></g></defs>
      <g id='extra_normal'><use xlink:href='#extra_n'/></g>
      <g id='extra_focus'><use xlink:href='#extra_n'/><use xlink:href='#extra_f'/></g>
      <ui:button tabstop='true' id='extra_btn' x='527' y='560' width='226' height='41' off='#extra_normal' off_focus='#extra_focus'/>
    </g>
    <g id='end'>
      <defs><g id='end_f'><use xlink:href='#end_o'>
        <animate attributeName='opacity' begin='0' dur='1' keyTimes='0;0.5;1' values='1;0;1' repeatDur='indefinite'/>
      </use></g></defs>
      <g id='end_normal'><use xlink:href='#end_n'/></g>
      <g id='end_focus'><use xlink:href='#end_n'/><use xlink:href='#end_f'/></g>
      <ui:button tabstop='true' id='end_btn' x='527' y='610' width='226' height='41' off='#end_normal' off_focus='#end_focus'/>
    </g>
    </g>";

struct Title;

fn still(texture: u32) -> Layer {
    Layer {
        content: Content::Picture(vec![Tile {
            texture: TextureId(texture),
            x: 0,
            y: 0,
            width: 100,
            height: 100,
            shown: [100, 100],
            border: 0,
        }]),
        scale: [1.0; 2],
        turn: 0.0,
        offset: [0.0; 2],
        opacity: Tween::constant(1.0),
        blend: Blend::Alpha,
        filter: None,
        standard: None,
    }
}

const LOGO_TEXTURE: u32 = 4;
/// The PC's steps at 60 Hz from the dialog's open on frame 0: the 1 s opening's last at 60, `showLogo` at 61, its 6 s
/// end at 421 (7,016.7 ms), the close from 422 (7,033.3 ms), its 500 ms end at 452 and the scenario at 453
/// (7,550 ms). Frame 211 is the first at or after the logo's end, and its time is the close's start.
const LOGO_END_FRAME: u64 = 211;
/// The first frame at or after the scenario's step.
const SCENARIO_FRAME: u64 = 227;
/// The dialog's sweep masks.
const CENTER1: u32 = 20;
const CENTER2: u32 = 21;
/// The movie a scenario that opens with message 240 plays.
const MOVIE: &str = "m";
const MOVIE_TEXTURE: u32 = 30;
/// From a start button's press to the scenario's first frame: the 500 ms close's 30 PC steps and one more, 516.7 ms.
const CLOSE_FRAMES: usize = 16;

/// `mb_yesno.svg`'s two buttons and their pictures, under its root scale.
/// A made-up menu bar of the Title button alone.
const MENU_SVG: &str = "<svg width='640px' height='360px'><g transform='scale(0.8)'>
    <ui:button tabstop='true' id='title_btn' x='1031' y='0' width='76' height='77'/>
    </g></svg>";

const YES_NO_SVG: &str = "<svg width='640px' height='360px'><g transform='scale(0.8)'>
    <image id='frame' x='0' y='0' width='1280' height='720' xlink:href='./frame.png'/>
    <ui:button tabstop='true' id='yes_btn' x='325' y='295' width='310' height='69' off='#yes'/>
    <ui:button tabstop='true' id='no_btn' x='647' y='295' width='310' height='69' off='#no'/>
    <image id='yes' x='324' y='292' width='312' height='72' xlink:href='./yes_n.png'/>
    <image id='no' x='644' y='292' width='316' height='72' xlink:href='./no_n.png'/>
    </g></svg>";
const BOX_FRAME_TEXTURE: u32 = 40;

/// [`Title`]'s pictures with every button but New Game still loading, so New Game's layers follow the title's.
struct NewGameOnly;

impl Pictures for NewGameOnly {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        Title.picture(name)
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Title.mask(name)
    }

    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        Title.screen(path)
    }

    fn screen_picture(&mut self, path: &str) -> Result<Option<Layer>, String> {
        let other_button = ["prologue", "load", "config", "extra", "end"]
            .iter()
            .any(|stem| path == format!("screen/title/{stem}_n.dzi"));
        if other_button {
            return Ok(None);
        }
        Title.screen_picture(path)
    }
}

impl Pictures for Title {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        if name == "p" {
            return Ok(Some(still(CG_TEXTURE)));
        }
        if name != MOVIE {
            return Err(format!("no picture {name}"));
        }
        Ok(Some(Layer {
            content: Content::Movie {
                tile: Tile {
                    texture: TextureId(MOVIE_TEXTURE),
                    x: 0,
                    y: 0,
                    width: 800,
                    height: 600,
                    shown: [800, 600],
                    border: 0,
                },
                start: 0,
                length: 1_000_000,
                once: false,
            },
            scale: [1.0; 2],
            turn: 0.0,
            offset: [0.0; 2],
            opacity: Tween::constant(1.0),
            blend: Blend::Alpha,
            filter: None,
            standard: None,
        }))
    }

    fn chara(
        &mut self,
        _name: &str,
        _dress: &str,
        _expression: &str,
    ) -> Result<Option<Layer>, String> {
        Ok(Some(still(CHARA_TEXTURE)))
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        let texture = match name {
            "center1" => CENTER1,
            "center2" => CENTER2,
            _ => return Err(MaskError::Failed(format!("no mask {name}"))),
        };
        Ok(Some(scene::Mask {
            texture: TextureId(texture),
            size: [640, 480],
            aspect: format::tf::Aspect::Wide,
        }))
    }

    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        if path == "screen/messageframe/normal.svg" {
            return Ok(Some(NORMAL_FRAME.to_owned()));
        }
        if path == engine::yes_no::SVG || path == engine::yes_no::NOTICE_SVG {
            return Ok(Some(YES_NO_SVG.to_owned()));
        }
        if path == engine::menu::SVG {
            return Ok(Some(MENU_SVG.to_owned()));
        }
        if path == engine::extra_screen::SVG
            || path == engine::extra_screen::GRID_SVG
            || path.starts_with("screen/config/")
        {
            return Ok(Some("<svg width='640px' height='360px'></svg>".to_owned()));
        }
        assert_eq!(path, "screen/title/title.svg");
        Ok(Some(SVG.to_owned()))
    }

    fn screen_picture(&mut self, path: &str) -> Result<Option<Layer>, String> {
        let texture = match path {
            "screen/title/frame.dzi" => 1,
            "screen/title/newgame_n.dzi" => 2,
            "screen/title/end_o.dzi" => 3,
            "screen/title/light.dzi" => LOGO_TEXTURE,
            "screen/title/title.dzi" => 5,
            "screen/title/prologue_n.dzi" => 6,
            "screen/title/load_n.dzi" => 7,
            "screen/title/config_n.dzi" => 8,
            "screen/title/extra_n.dzi" => 9,
            "screen/title/end_n.dzi" => 10,
            "screen/messagebox/frame.dzi" => BOX_FRAME_TEXTURE,
            "screen/messagebox/yes_n.dzi" => 41,
            "screen/messagebox/no_n.dzi" => 42,
            _ if path.starts_with("screen/extra/") => 1,
            _ => return Err(format!("no screen picture {path}")),
        };
        Ok(Some(Layer {
            content: Content::Picture(vec![Tile {
                texture: TextureId(texture),
                x: 0,
                y: 0,
                width: 256,
                height: 256,
                shown: [256, 256],
                border: 0,
            }]),
            scale: [1.0 / 232.0; 2],
            turn: 0.0,
            offset: [0.0, 0.0],
            opacity: Tween::constant(1.0),
            blend: Blend::Alpha,
            filter: None,
            standard: None,
        }))
    }
}

struct Ignore;

impl Sink for Ignore {
    fn event(&mut self, _: &Event<'_>) {}
}

/// The dialog calls a step traced.
#[derive(Default)]
struct DialogCalls(Vec<String>);

impl Sink for DialogCalls {
    fn event(&mut self, event: &Event<'_>) {
        if let Event::DialogCall { name, .. } = event {
            self.0.push((*name).to_owned());
        }
    }
}

/// The sweep starts a step traced.
#[derive(Default)]
struct Sweeps(Vec<u64>);

impl Sink for Sweeps {
    fn event(&mut self, event: &Event<'_>) {
        if let Event::Sweep { start } = event {
            self.0.push(*start);
        }
    }
}

fn call(code: &mut Vec<u8>, function: u8, args: &[u32]) {
    // The VM's stack grows down, so the last argument is pushed first.
    for arg in args.iter().rev() {
        code.push(0x0D);
        code.extend(arg.to_le_bytes());
    }
    code.extend([0x04, function, u8::try_from(args.len()).unwrap(), 0x0E]);
}

fn jump_if_set(code: &mut Vec<u8>, target: u32) {
    code.push(0x01);
    code.extend(target.to_le_bytes());
}

/// A story label past `r_0`: message 9.
const LATER: &str = "re_later";

fn exec() -> Exec {
    scenario(false, false)
}

const MESSAGE: &str = "xxxx";

/// `main` as `data4`'s: message 157, then the title dialog unless `System_GetResult` is set. `maliescenario`'s `r_0`
/// tests `f`: 0 runs the prologue (message 7, `g_pro` set, `MALIE_END`), else the story (message 8). With `movie`,
/// `maliescenario` first plays a message 240 movie. With `overrides`, the prologue sets both picture filters (messages
/// 190 and 191) and types at once (message 104), the story shows a `<cg>` and a character before its message, and
/// every message is [`MESSAGE`], revealed by `_ms_out` (message 223).
fn scenario(movie: bool, overrides: bool) -> Exec {
    let mut data = Vec::new();
    let mut string = |text: &str| {
        let at = u32::try_from(data.len()).unwrap();
        data.extend(text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
        at
    };
    // The movie's name is the data's first string.
    string(MOVIE);
    let filter = string("inv 100") + vm::DATA_BASE;
    let tags = [STORY_CG, STORY_CHARA].map(|tag| u16::try_from(string(tag)).unwrap());
    let mut code = Vec::new();
    call(&mut code, SEND_MESSAGE, &[0, 157, 0, 0]);
    code.extend([0x04, GET_RESULT, 0]);
    jump_if_set(&mut code, 0);
    call(&mut code, OPEN_DIALOG, &[441]);
    code.push(0x05);
    let scenario = u32::try_from(code.len()).unwrap();
    if movie {
        // The movie's name is the data's first string, pushed as the last argument.
        code.extend([0x0A, 0, 0]);
        for arg in [0_u32, 240, 0] {
            code.push(0x0D);
            code.extend(arg.to_le_bytes());
        }
        code.extend([0x04, SEND_MESSAGE, 4, 0x0E]);
    }
    code.push(0x0D);
    code.extend(F.to_le_bytes());
    code.push(0x06);
    let branch = code.len();
    jump_if_set(&mut code, 0);
    code.extend([0x11, 1, 0x0D]);
    code.extend(G_PRO.to_le_bytes());
    code.extend([0x07, 0x0E]);
    if overrides {
        call(&mut code, SEND_MESSAGE, &[0, 190, 0, filter]);
        call(&mut code, SEND_MESSAGE, &[0, 191, 0, filter]);
        call(&mut code, SEND_MESSAGE, &[0, 104, 1, 0]);
    }
    show_message(&mut code, 7, overrides);
    call(&mut code, SEND_MESSAGE, &[0, 1000, 0, 0]);
    code.push(0x05);
    let story = u32::try_from(code.len()).unwrap();
    code[branch + 1..branch + 5].copy_from_slice(&story.to_le_bytes());
    if overrides {
        for [low, high] in tags.map(u16::to_le_bytes) {
            code.extend([0x0A, low, high, 0x04, TAG, 1, 0x0E]);
        }
    }
    show_message(&mut code, 8, overrides);
    code.push(0x05);
    let later = u32::try_from(code.len()).unwrap();
    call(&mut code, SEND_MESSAGE, &[0, 224, 0, 9]);
    call(&mut code, SEND_MESSAGE, &[0, 221]);
    code.push(0x05);
    let variable = |name: &str, class: u32, address: u32| Variable {
        name: name.into(),
        class,
        address,
        size: 4,
        convention: 0,
    };
    let function = |name: &str, id: u8| Function {
        name: name.into(),
        id: id.into(),
        offset: 0,
    };
    Exec {
        variables: vec![
            variable("f", 0, F),
            variable("g_pro", 3, G_PRO),
            variable("g_ex", 3, G_EX),
            variable("s_scene", 3, S_SCENE),
        ],
        memory_size: 16,
        functions: vec![
            function("MalieSystem_OpenDialog", OPEN_DIALOG),
            function("FrameLayer_SendMessage", SEND_MESSAGE),
            function("System_GetResult", GET_RESULT),
            function("tag", TAG),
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
            Label {
                name: LATER.into(),
                offset: later,
            },
        ],
        data,
        code,
        message_index: vec![0..message().len().try_into().unwrap(); usize::from(overrides) * 10],
        messages: message(),
    }
}

/// [`MESSAGE`] as the messages' UTF-16 with its end.
fn message() -> Vec<u8> {
    MESSAGE
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}

/// Message `id` joins the page, shown by `_ms_out` (message 223) when `reveal`, then a key wait.
fn show_message(code: &mut Vec<u8>, id: u32, reveal: bool) {
    call(code, SEND_MESSAGE, &[0, 224, 0, id]);
    if reveal {
        call(code, SEND_MESSAGE, &[0, 223]);
    }
    call(code, SEND_MESSAGE, &[0, 221]);
}

fn logo_opacity(engine: &Engine<'_>) -> Option<f32> {
    engine
        .scene
        .layers
        .iter()
        .find(|layer| {
            layer.tiles().first().map(|tile| tile.texture) == Some(TextureId(LOGO_TEXTURE))
        })
        .map(|layer| layer.opacity.at(engine::frame_time(engine.frame - 1)))
}

fn past_logo(engine: &mut Engine<'_>) {
    while engine.frame < LOGO_END_FRAME {
        engine.step(&mut Ignore, &mut Title).unwrap();
        assert!(
            engine.title.is_none(),
            "frame {}: the logo still shows",
            engine.frame
        );
    }
}

/// Steps until `onComplete`, when the title takes input.
fn until_ready(engine: &mut Engine<'_>, pictures: &mut impl Pictures) {
    while !engine
        .title
        .as_ref()
        .is_some_and(|title| title.ready(engine::frame_time(engine.frame)))
    {
        assert!(
            engine.frame < 4 * SCENARIO_FRAME,
            "the title never takes input"
        );
        engine.step(&mut Ignore, pictures).unwrap();
    }
}

/// `showTitle`'s `<sound type='system' src='title'>`: `malie.ini` `[SYSTEMBGM] TITLE=14`, play volume 100, no fade-in.
fn title_music() -> Audio {
    Audio::Music {
        src: Some("14".into()),
        volume: Some(1.0),
        fade: 0.0,
        rise_ms: 0,
        looping: true,
    }
}

/// `showTitle` runs at the logo's end, PC step 421 from the dialog's open on frame 0.
const SHOW_TITLE: u64 = 421 * 1_000_000 / 60;
/// `onComplete`, 8.2 s into `showTitle`.
const COMPLETE: u64 = SHOW_TITLE + 8_200_000;

#[test]
fn a_seen_prologue_draws_the_title_and_blinks_the_focused_glow() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.load_global(&PROLOGUE_SEEN).unwrap();
    // New Game is in 1.6 s after `onComplete`.
    while engine::frame_time(engine.frame) < COMPLETE + 1_600_000 {
        engine.step(&mut Ignore, &mut NewGameOnly).unwrap();
    }

    // The 1 s blink runs from `onComplete`, when New Game took the focus: out at half a second.
    let mut glows = Vec::new();
    for _ in 0..=30 {
        let time = engine::frame_time(engine.frame);
        engine.step(&mut Ignore, &mut NewGameOnly).unwrap();
        let glow = engine
            .scene
            .layers
            .iter()
            .find(|layer| layer.blend == Blend::Screen)
            .map(|layer| layer.opacity.at(0));
        let since = f64::from(u32::try_from(time - COMPLETE).unwrap()) / 1e6;
        let expected = 2.0f64.mul_add(-since.fract(), 1.0).abs();
        glows.push((glow.unwrap(), expected));
    }

    assert!(engine.title.is_some());
    assert_eq!(engine.page, [], "the scenario has not started");
    assert_eq!(engine.run.missing, []);
    assert_eq!(
        engine.scene.layers.len(),
        5,
        "the window's place, then the title's four"
    );
    assert_eq!(engine.scene.layers[0].content, Content::Window);
    let frame = &engine.scene.layers[1];
    assert_eq!(frame.offset, [0.0, 2.0]);
    let newgame = &engine.scene.layers[3];
    // x 524, y 408 of 1280x720 under scale(0.8), times 960/1024 to the display, y 2 px down; 232 art units over the
    // 232-pixel picture.
    assert_eq!(newgame.offset, [393.0, 308.0]);
    assert!((newgame.scale[0] - 0.75).abs() < 1e-6);
    for (glow, expected) in glows {
        assert!(
            (f64::from(glow) - expected).abs() < 1e-4,
            "{glow} against {expected}"
        );
    }
}

/// A title layer's alpha and its centre and width in the 1280x720 space: the fixture's pictures are 232 px wide.
fn placed(layer: &Layer) -> (f32, [f32; 2], f32) {
    let width = layer.scale[0] * 232.0;
    let height = layer.scale[1] * 232.0 * 340.0 / 756.0;
    let centre = [
        (layer.offset[0] + width / 2.0) / 0.75,
        (layer.offset[1] - 2.0 + height / 2.0) / 0.75,
    ];
    (layer.opacity.at(0), centre, width / 0.75)
}

#[test]
fn the_title_enters_on_show_titles_times_at_each_records_own_time() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.load_global(&PROLOGUE_SEEN).unwrap();
    // Each record is resolved at its own time, a time the last step's frame shows.
    let mut at = |ms: u64| {
        let time = SHOW_TITLE + ms * 1000;
        while engine::frame_time(engine.frame) <= time {
            engine.step(&mut Ignore, &mut NewGameOnly).unwrap();
        }
        let scene = engine.scene_at(time, time, time);
        let shown = engine.title.as_ref().map_or(0, |title| title.layers.len());
        scene.layers[scene.layers.len() - shown..].to_vec()
    };
    let close = |a: f32, b: f32| (a - b).abs() < 0.01;
    // `showTitle` sets the title at the screen's centre at scale 1.1; it fades in and shrinks over 1-2 s.
    let [frame, title, ..] = &at(500)[..] else {
        panic!("the title's layers")
    };
    let (alpha, centre, width) = placed(title);
    assert!(close(alpha, title::HIDDEN) && close(frame.opacity.at(0), title::HIDDEN));
    assert!(
        close(centre[0], 640.0) && close(centre[1], 360.0),
        "{centre:?}"
    );
    assert!(close(width, 756.0 * 1.1), "{width}");
    let (alpha, _, width) = placed(&at(2000)[1]);
    assert!(close(alpha, 1.0) && close(width, 756.0));
    // Then it slides to its own centre while the frame fades in, both linear over 2-7 s.
    let halfway = at(4500);
    let (_, centre, _) = placed(&halfway[1]);
    assert!(
        close(centre[0], 641.0) && close(centre[1], 271.0),
        "{centre:?}"
    );
    assert!(close(halfway[0].opacity.at(0), 0.505));
    let (_, centre, _) = placed(&at(7000)[1]);
    assert!(
        close(centre[0], 642.0) && close(centre[1], 182.0),
        "{centre:?}"
    );
    // New Game, the second button, fades in from 9.3 s over 0.5 s (easeOutSine).
    let mut newgame = |ms| at(ms)[2].opacity.at(0);
    assert!(close(newgame(9300), title::HIDDEN));
    assert!(close(
        newgame(9550),
        0.99f32.mul_add(std::f32::consts::FRAC_1_SQRT_2, 0.01)
    ));
    assert!(close(newgame(9800), 1.0));
}

#[test]
fn input_before_on_complete_does_nothing() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.load_global(&PROLOGUE_SEEN).unwrap();
    // New Game's hit box centre (640, 430.5 of 1280x720) on the display.
    let tap = Input::Tap {
        x: 640.0 * 0.75,
        y: 430.5f32.mul_add(0.75, 2.0),
    };
    past_logo(&mut engine);
    while engine::frame_time(engine.frame + 1) <= COMPLETE {
        engine.step(&mut Ignore, &mut Title).unwrap();
        for input in [Input::Confirm, tap, Input::Forward] {
            engine.input(input, &mut Ignore).unwrap();
        }
        assert!(
            engine.dialog_sweep.is_none(),
            "frame {}: a press closed the title",
            engine.frame
        );
    }
    assert_eq!(
        engine.title.as_ref().map(TitleScreen::focus),
        Some(title::Button::NewGame),
        "the arrows did not move the focus"
    );
    engine.step(&mut Ignore, &mut Title).unwrap();
    engine.input(tap, &mut Ignore).unwrap();
    assert!(
        engine.dialog_sweep.is_some(),
        "from onComplete the tap starts New Game"
    );
}

#[test]
fn a_tap_on_load_opens_the_load_screen_and_back_gives_the_title_load_focused() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.load_global(&PROLOGUE_SEEN).unwrap();
    until_ready(&mut engine, &mut WithFile::default());
    tap_load(&mut engine);
    assert!(engine.file.is_some());
    through_open_sweep(&mut engine);
    let mut store = saves::slot::Memory::default();
    engine.file_io(&mut store, &mut WithFile::default());
    engine.input(Input::Cancel, &mut Ignore).unwrap();
    for _ in 0..=MASK_FRAMES {
        engine.step(&mut Ignore, &mut WithFile::default()).unwrap();
        engine.file_io(&mut store, &mut WithFile::default());
    }
    assert!(engine.file.is_none());
    assert_eq!(
        engine.title.as_ref().map(TitleScreen::focus),
        Some(title::Button::Load)
    );
}

/// The PC drops a click in the Load screen's 500 ms open (row 49): a tap and a Back inside the sweep leave the screen
/// open and its sweep running to its end.
#[test]
fn a_click_in_the_load_screens_open_is_dropped() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.load_global(&PROLOGUE_SEEN).unwrap();
    until_ready(&mut engine, &mut WithFile::default());
    tap_load(&mut engine);
    engine.step(&mut Ignore, &mut WithFile::default()).unwrap();
    assert!(engine.dialog_sweep.is_some(), "inside the open's sweep");
    let quarter = MASK_FRAMES / 4;
    for _ in 0..quarter {
        engine.step(&mut Ignore, &mut WithFile::default()).unwrap();
    }
    assert!(
        engine.dialog_sweep.is_some(),
        "still inside the open's sweep"
    );
    engine
        .input(Input::Tap { x: 20.0, y: 20.0 }, &mut Ignore)
        .unwrap();
    engine.input(Input::Cancel, &mut Ignore).unwrap();
    through_open_sweep(&mut engine);
    let mut store = saves::slot::Memory::default();
    for _ in 0..=MASK_FRAMES {
        engine.step(&mut Ignore, &mut WithFile::default()).unwrap();
        engine.file_io(&mut store, &mut WithFile::default());
    }
    assert!(engine.file.is_some(), "the screen stands after its open");
    assert!(engine.dialog_sweep.is_none(), "no close was started");
}

/// A boot whose system file and the one before it are both damaged says so in a box over the title, once: a press
/// closes it, and the title then answers.
#[test]
fn a_boot_that_lost_both_system_files_says_so_and_goes_on() {
    use saves::slot::Store as _;

    let exec = exec();
    let mut store = saves::slot::Memory::default();
    for name in [saves::system::FILE_NAME, saves::system::PREVIOUS_NAME] {
        store.write(name, b"MSYS").unwrap();
    }
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.load_system(&mut store).unwrap();
    let prompt = |engine: &Engine<'_>| {
        engine
            .yes_no
            .as_ref()
            .map(|yes_no| yes_no.prompt().to_owned())
    };
    let mut pictures = WithFile::default();
    for _ in 0..60 {
        engine.step(&mut Ignore, &mut pictures).unwrap();
    }
    assert_eq!(prompt(&engine).as_deref(), Some(engine::UNREAD_SYSTEM));
    engine.input(Input::Confirm, &mut Ignore).unwrap();
    for _ in 0..60 {
        engine.step(&mut Ignore, &mut pictures).unwrap();
    }
    assert_eq!(prompt(&engine), None, "one press closes it");
    engine.store_system(&mut store).unwrap();

    let mut next = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    next.load_system(&mut store).unwrap();
    assert_eq!(prompt(&next), None, "the next boot reads the new file");
    assert_eq!(next.run.missing.len(), 0);
}

/// A store that cannot list (no folder, a locked card) shows an empty page and logs a line; the system file's failed
/// write opens our notice once; Back still closes the screen.
#[test]
fn a_failing_store_logs_and_back_still_closes_the_screen() {
    struct Broken;
    impl saves::slot::Store for Broken {
        fn now(&self) -> u64 {
            0
        }
        fn list(&self) -> Result<Vec<String>, String> {
            Err("locked".into())
        }
        fn read(&self, _: &str, _: usize) -> Result<Vec<u8>, String> {
            Err("locked".into())
        }
        fn write(&mut self, _: &str, _: &[u8]) -> Result<(), String> {
            Err("locked".into())
        }
        fn write_over(&mut self, _: &str, _: &str, _: &[u8]) -> Result<(), String> {
            Err("locked".into())
        }
        fn thumbnail(&mut self) -> Result<saves::slot::Thumbnail, String> {
            Err("locked".into())
        }
    }
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.load_global(&PROLOGUE_SEEN).unwrap();
    until_ready(&mut engine, &mut WithFile::default());
    tap_load(&mut engine);
    through_open_sweep(&mut engine);
    engine.file_io(&mut Broken, &mut WithFile::default());
    assert!(
        engine
            .run
            .missing
            .iter()
            .any(|(_, line)| line.contains("locked"))
    );
    assert_eq!(
        engine.yes_no.as_ref().map(engine::yes_no::YesNo::prompt),
        Some(engine::UNWRITTEN),
        "the system file's failed write says so, once"
    );
    assert_eq!(engine.run.store_errors.len(), 2, "the list and the write");
    for _ in 0..16 {
        engine.step(&mut Ignore, &mut WithFile::default()).unwrap();
    }
    engine.input(Input::Cancel, &mut Ignore).unwrap();
    for _ in 0..16 {
        engine.step(&mut Ignore, &mut WithFile::default()).unwrap();
        engine.file_io(&mut Broken, &mut WithFile::default());
    }
    assert!(engine.yes_no.is_none(), "{:?}", engine.run.missing);
    engine.input(Input::Cancel, &mut Ignore).unwrap();
    for _ in 0..=MASK_FRAMES {
        engine.step(&mut Ignore, &mut WithFile::default()).unwrap();
        engine.file_io(&mut Broken, &mut WithFile::default());
    }
    assert!(engine.file.is_none());
}

/// Save in the saving, go back to the title, Load: the slot's 500 ms black over everything, then the page whole,
/// as it stood at the save.
#[test]
fn a_slot_saved_in_the_story_loads_from_the_titles_load() {
    use saves::slot::{Memory, Slot, THUMB_HEIGHT, THUMB_WIDTH, Thumbnail};

    let exec = exec();
    let mut saving = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    saving.load_global(&PROLOGUE_SEEN).unwrap();
    until_ready(&mut saving, &mut Title);
    saving.input(Input::Confirm, &mut Ignore).unwrap();
    let mut store = Memory {
        frame: Some(Thumbnail(vec![
            7;
            usize::from(THUMB_WIDTH)
                * usize::from(THUMB_HEIGHT)
                * 4
        ])),
        ..Memory::default()
    };
    while saving
        .save_slot(&mut store, Slot::save(1), String::new())
        .is_err()
    {
        assert!(saving.frame < 8 * SCENARIO_FRAME, "no key wait to save at");
        saving.step(&mut Ignore, &mut Title).unwrap();
    }
    let page = saving.page.clone();
    let track = saving.natives.state().track;
    assert_eq!(page, [8]);

    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.load_global(&PROLOGUE_SEEN).unwrap();
    let mut pictures = WithFile::default();
    until_ready(&mut engine, &mut pictures);
    tap_load(&mut engine);
    through_open_sweep(&mut engine);
    engine.file_io(&mut store, &mut pictures);
    engine.step(&mut Ignore, &mut pictures).unwrap();
    assert_eq!(pictures.uploads, 1, "the filled slot's thumbnail");
    engine.input(Input::Confirm, &mut Ignore).unwrap();
    let mut stepped = 0;
    while engine.file.is_some() {
        assert!(stepped <= LOAD_BLACK_FRAMES, "the black runs 500 ms");
        engine.step(&mut Ignore, &mut pictures).unwrap();
        stepped += 1;
        let black = engine.scene.layers.last().unwrap();
        // The click's own frame draws no black, as the PC's frame 2074 (screens-11).
        assert!(
            stepped == 1
                || matches!(
                    black.content,
                    Content::Fill {
                        colour: [0, 0, 0, 255],
                        ..
                    }
                ),
            "the black is the frame's last layer"
        );
        engine.file_io(&mut store, &mut pictures);
    }
    // The load sets the frame counter to the save's: count the black's frames in steps.
    assert!(stepped >= LOAD_BLACK_FRAMES - 1);
    assert_eq!(pictures.freed, 1, "the thumbnail freed at the close");
    assert!(engine.title.is_none());
    assert_eq!(engine.page, page);
    assert_eq!(engine.natives.state().track, track);
}

/// The title's Load page holds a save of another script, a newer version's and a damaged one: each shows as unreadable,
/// a press on it says so in a box, no file changes, and the page's good save then loads.
#[test]
fn a_press_on_a_save_this_game_cannot_load_says_so_and_the_game_goes_on() {
    use saves::slot::{Memory, Slot, State, THUMB_HEIGHT, THUMB_WIDTH, Thumbnail};

    let exec = exec();
    let mut other = exec.clone();
    other.code.push(0x05);
    let mut store = Memory {
        frame: Some(Thumbnail(vec![
            7;
            usize::from(THUMB_WIDTH)
                * usize::from(THUMB_HEIGHT)
                * 4
        ])),
        ..Memory::default()
    };
    for (exec, slots) in [(&other, 1..2), (&exec, 2..5)] {
        let mut saving = Engine::new(exec, Vec::new(), TextureId(0)).unwrap();
        saving.load_global(&PROLOGUE_SEEN).unwrap();
        until_ready(&mut saving, &mut Title);
        saving.input(Input::Confirm, &mut Ignore).unwrap();
        for slot in slots {
            while saving
                .save_slot(&mut store, Slot::save(slot), String::new())
                .is_err()
            {
                assert!(saving.frame < 8 * SCENARIO_FRAME, "no key wait to save at");
                saving.step(&mut Ignore, &mut Title).unwrap();
            }
        }
    }
    for (name, bytes) in &mut store.files {
        if *name == Slot::save(2).file_name() {
            bytes[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
        } else if *name == Slot::save(3).file_name() {
            *bytes.last_mut().unwrap() ^= 1;
        }
    }
    let files = store.files.clone();

    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.load_global(&PROLOGUE_SEEN).unwrap();
    let mut pictures = WithFile::default();
    until_ready(&mut engine, &mut pictures);
    tap_load(&mut engine);
    through_open_sweep(&mut engine);
    engine.file_io(&mut store, &mut pictures);
    engine.step(&mut Ignore, &mut pictures).unwrap();
    let (file, _) = engine.file.as_ref().unwrap();
    assert!(
        matches!(
            file.slots[..4],
            [
                State::Unreadable(_),
                State::Newer(u32::MAX),
                State::Unreadable(_),
                State::Filled { .. }
            ]
        ),
        "{:?}",
        file.slots
    );
    let mut run = |engine: &mut Engine<'_>, input: Input, frames: u64| {
        engine.input(input, &mut Ignore).unwrap();
        for _ in 0..=frames {
            engine.file_io(&mut store, &mut pictures);
            engine.step(&mut Ignore, &mut pictures).unwrap();
        }
    };
    for slot in 1..=3 {
        run(&mut engine, Input::Confirm, 1);
        assert_eq!(
            engine.yes_no.as_ref().map(engine::yes_no::YesNo::prompt),
            Some(engine::UNREAD_SAVE),
            "slot {slot}"
        );
        run(&mut engine, Input::Confirm, MASK_FRAMES + 2);
        assert!(engine.yes_no.is_none() && engine.file.is_some());
        run(&mut engine, Input::Forward, 1);
    }
    run(&mut engine, Input::Confirm, LOAD_BLACK_FRAMES + 2);
    assert!(engine.file.is_none() && engine.title.is_none());
    assert_eq!(engine.page, [8], "the good save loads");
    assert!(
        files.iter().all(|file| store.files.contains(file)),
        "every save is left alone"
    );
}

/// A slot that went bad after its page was read: the load says so in a box, the Load screen stays and shows the slot as
/// unreadable, and Back still leaves it.
#[test]
fn a_load_of_a_damaged_save_says_so_and_stays_on_the_load_screen() {
    use saves::slot::{Memory, Slot, State, THUMB_HEIGHT, THUMB_WIDTH, Thumbnail};

    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.load_global(&PROLOGUE_SEEN).unwrap();
    let mut pictures = WithFile::default();
    until_ready(&mut engine, &mut pictures);
    let mut store = Memory {
        frame: Some(Thumbnail(vec![
            7;
            usize::from(THUMB_WIDTH)
                * usize::from(THUMB_HEIGHT)
                * 4
        ])),
        ..Memory::default()
    };
    let mut saving = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    saving.load_global(&PROLOGUE_SEEN).unwrap();
    until_ready(&mut saving, &mut Title);
    saving.input(Input::Confirm, &mut Ignore).unwrap();
    while saving
        .save_slot(&mut store, Slot::save(1), String::new())
        .is_err()
    {
        assert!(saving.frame < 8 * SCENARIO_FRAME, "no key wait to save at");
        saving.step(&mut Ignore, &mut Title).unwrap();
    }

    tap_load(&mut engine);
    through_open_sweep(&mut engine);
    engine.file_io(&mut store, &mut pictures);
    engine.step(&mut Ignore, &mut pictures).unwrap();
    *store.files[0].1.last_mut().unwrap() ^= 1;
    engine.input(Input::Confirm, &mut Ignore).unwrap();
    for _ in 0..=LOAD_BLACK_FRAMES {
        engine.step(&mut Ignore, &mut pictures).unwrap();
        engine.file_io(&mut store, &mut pictures);
    }
    assert_eq!(
        engine.yes_no.as_ref().map(engine::yes_no::YesNo::prompt),
        Some(engine::UNREAD_SAVE)
    );
    let (file, _) = engine.file.as_ref().expect("the Load screen stays");
    assert!(matches!(file.slots[0], State::Unreadable(_)));
    let name = Slot::save(1).file_name();
    let told = &engine.run.store_errors;
    assert!(
        told.len() == 2 && told.iter().all(|error| error.contains(&name)),
        "the load and the page read again each name the file: {told:?}"
    );
    assert!(engine.title.is_some());

    for input in [Input::Confirm, Input::Cancel] {
        engine.input(input, &mut Ignore).unwrap();
        for _ in 0..MASK_FRAMES + 2 {
            engine.step(&mut Ignore, &mut pictures).unwrap();
            engine.file_io(&mut store, &mut pictures);
        }
        assert!(engine.yes_no.is_none());
    }
    assert!(engine.file.is_none(), "Back leaves the screen");
}

/// The 500 ms of the load's black and of the screen's mask, in 30 fps frames.
const LOAD_BLACK_FRAMES: u64 = 15;
const MASK_FRAMES: u64 = 15;

/// Taps Load's hit box centre (640, 480.5 of 1280x720) on the display.
fn tap_load(engine: &mut Engine<'_>) {
    engine
        .input(
            Input::Tap {
                x: 640.0 * 0.75,
                y: 480.5f32.mul_add(0.75, 2.0),
            },
            &mut Ignore,
        )
        .unwrap();
}

/// Steps through the Save and Load screen's opening mask sweep, which holds input until it ends.
fn through_open_sweep(engine: &mut Engine<'_>) {
    assert!(
        engine.dialog_sweep.is_some(),
        "the screen opens whole under one mask sweep"
    );
    while engine.dialog_sweep.is_some() {
        let list = engine.step(&mut Ignore, &mut WithFile::default()).unwrap();
        let display = list.passes.len() - 1;
        let swept = list.passes[display]
            .quads
            .iter()
            .position(|quad| matches!(quad.source, gfx::Source::Capture(_)));
        let mut labels = engine
            .marks
            .iter()
            .filter(|mark| matches!(mark.text, scene::Text::Labels(_)));
        assert!(
            swept
                .is_none_or(|swept| labels.all(|mark| mark.pass == display && mark.index <= swept)),
            "the slot labels draw under the sweep's mask, with the screen"
        );
    }
}

/// `file.svg`'s hit rect and the template's rects, under its root scale.
const FILE_SVG: &str = "<svg width='640px' height='360px'><g transform='scale(0.8)'>
    <image id='hit' x='124' y='172' width='508' height='148' xlink:href='./cursor.png'/>
    <defs><rect id='item_thumbnl' x='143' y='190' width='197' height='111' fill=''/>
    <rect id='item_num' x='355' y='186' width='264' height='27' fill=''/></defs>
    </g></svg>";

/// [`Title`] with `file.svg`, its pictures and thumbnail uploads.
#[derive(Default)]
struct WithFile {
    uploads: u32,
    freed: u32,
}

impl Pictures for WithFile {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        Title.picture(name)
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Title.mask(name)
    }

    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        if path == engine::file_screen::SVG {
            return Ok(Some(FILE_SVG.to_owned()));
        }
        Title.screen(path)
    }

    fn screen_picture(&mut self, path: &str) -> Result<Option<Layer>, String> {
        if path.starts_with("screen/file/") {
            return Title.screen_picture("screen/title/frame.dzi");
        }
        Title.screen_picture(path)
    }

    fn upload(&mut self, _width: u32, _height: u32, _rgba: &[u8]) -> Result<TextureId, String> {
        self.uploads += 1;
        Ok(TextureId(90 + self.uploads))
    }

    fn free(&mut self, _texture: TextureId) {
        self.freed += 1;
    }
}

/// The arrows wrap at both ends of the button column, as on the PC (logo-fix-24 run 1: Up from Prologue focused End,
/// Down from End focused Prologue).
#[test]
fn the_focus_wraps_at_both_ends_of_the_buttons() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.load_global(&PROLOGUE_SEEN).unwrap();
    until_ready(&mut engine, &mut Title);
    let focus = |engine: &Engine| engine.title.as_ref().map(TitleScreen::focus);

    engine.input(Input::Back, &mut Ignore).unwrap();
    assert_eq!(focus(&engine), Some(title::Button::Prologue));
    engine.input(Input::Back, &mut Ignore).unwrap();
    assert_eq!(focus(&engine), Some(title::Button::End), "Up from the top");
    engine.input(Input::Forward, &mut Ignore).unwrap();
    assert_eq!(
        focus(&engine),
        Some(title::Button::Prologue),
        "Down from the bottom"
    );
}

#[test]
fn extra_takes_a_tap_only_once_the_global_save_has_g_ex() {
    let exec = exec();
    // Extra's hit box centre (640, 580.5 of 1280x720) on the display.
    let tap = Input::Tap {
        x: 640.0 * 0.75,
        y: 580.5f32.mul_add(0.75, 2.0),
    };
    for (save, opens) in [(&PROLOGUE_SEEN[..], false), (&ROUTE_CLEARED[..], true)] {
        let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
        engine.load_global(save).unwrap();
        until_ready(&mut engine, &mut Title);
        engine.input(tap, &mut Ignore).unwrap();
        assert!(
            !engine.audio.contains(&Audio::System(SystemSe::Ok)),
            "the PC's press on Extra is silent"
        );
        engine.step(&mut Ignore, &mut Title).unwrap();
        assert!(engine.title.is_some());
        assert_eq!(engine.extra.is_some(), opens);
        assert_eq!(engine.run.missing, []);
    }
}

/// A tap on Extra's first tile, its row seen, opens the CG viewer with `ok`; Escape inside the viewer's 0.5 s sweep
/// is dropped; after it, Escape closes the viewer with `cancel` and Extra stays open.
#[test]
fn an_unlocked_cg_tile_opens_the_viewer_and_escape_closes_it() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.load_global(&ROUTE_CLEARED).unwrap();
    engine.run.gallery = engine::extra::Gallery {
        all_ages_cgs: Vec::new(),
        cgs: vec![vec!["c0_a".to_owned(), "c0_b".to_owned()]],
        movies: Vec::new(),
        music: Vec::new(),
        scenes: Vec::new(),
        stories: Vec::new(),
    };
    assert!(engine.mark_gallery_seen("c0_a"));
    until_ready(&mut engine, &mut Title);
    let extra = Input::Tap {
        x: 640.0 * 0.75,
        y: 580.5f32.mul_add(0.75, 2.0),
    };
    engine.input(extra, &mut Ignore).unwrap();
    for _ in 0..30 {
        engine.step(&mut Ignore, &mut Title).unwrap();
    }
    engine.audio.clear();
    // Tile 0's middle (223.5, 226.5 of 1280x720) on the display.
    let tile = Input::Tap {
        x: 223.5 * 0.75,
        y: 226.5f32.mul_add(0.75, 2.0),
    };
    engine.input(tile, &mut Ignore).unwrap();
    assert_eq!(engine.audio, [Audio::System(SystemSe::Ok)]);
    engine.audio.clear();
    engine.input(Input::Cancel, &mut Ignore).unwrap();
    assert_eq!(engine.audio, [], "inside the sweep");
    for _ in 0..40 {
        engine.step(&mut Ignore, &mut Title).unwrap();
    }
    engine.audio.clear();
    engine.input(Input::Cancel, &mut Ignore).unwrap();
    assert_eq!(engine.audio, [Audio::System(SystemSe::Cancel)]);
    assert!(engine.extra.is_some());
}

/// A seen movie's tile plays it with `ok`; its own end closes it silent, back to the grid, where Circle closes Extra.
#[test]
fn a_seen_movie_tile_plays_it_and_its_end_returns_to_the_grid() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.load_global(&ROUTE_CLEARED).unwrap();
    engine.run.gallery = engine::extra::Gallery {
        all_ages_cgs: Vec::new(),
        cgs: Vec::new(),
        movies: vec![MOVIE.to_owned()],
        music: Vec::new(),
        scenes: Vec::new(),
        stories: Vec::new(),
    };
    assert!(engine.mark_gallery_seen(MOVIE));
    until_ready(&mut engine, &mut Title);
    let extra = Input::Tap {
        x: 640.0 * 0.75,
        y: 580.5f32.mul_add(0.75, 2.0),
    };
    engine.input(extra, &mut Ignore).unwrap();
    for _ in 0..30 {
        engine.step(&mut Ignore, &mut Title).unwrap();
    }
    engine.extra.as_mut().unwrap().tab = engine::extra_screen::Tab::Movie;
    engine.audio.clear();
    let tile = Input::Tap {
        x: 223.5 * 0.75,
        y: 226.5f32.mul_add(0.75, 2.0),
    };
    engine.input(tile, &mut Ignore).unwrap();
    assert_eq!(engine.audio, [Audio::System(SystemSe::Ok)]);
    engine.audio.clear();
    engine
        .input(Input::Hover { x: 10.0, y: 10.0 }, &mut Ignore)
        .unwrap();
    let movie_drawn = |engine: &Engine| {
        engine
            .scene
            .layers
            .iter()
            .any(|layer| matches!(layer.content, Content::Movie { .. }))
    };
    for _ in 0..20 {
        engine.step(&mut Ignore, &mut Title).unwrap();
    }
    assert!(movie_drawn(&engine), "the pointer's move leaves it playing");
    for _ in 0..70 {
        engine.step(&mut Ignore, &mut Title).unwrap();
    }
    assert!(!movie_drawn(&engine), "its end closes it");
    assert_eq!(engine.audio, [], "the movie's end is silent");
    engine.input(Input::Cancel, &mut Ignore).unwrap();
    assert_eq!(
        engine.audio.first(),
        Some(&Audio::System(SystemSe::Cancel)),
        "Extra closes"
    );
}

/// The scene tab: a locked tile plays `error`; an open one plays `ok`, closes Extra and the title, sets `s_scene` and
/// replays its label (here the prologue, `f` 0). At the label's end the title stands at once with no logo, Extra open
/// on the scene tab with the picked tile focused; `s_scene` is 0 again and no gallery name was marked.
#[test]
fn a_scene_replays_its_label_and_its_end_returns_to_the_scene_tab() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.load_global(&ROUTE_CLEARED).unwrap();
    engine.run.gallery.scenes = ["s0", "maliescenario"]
        .map(|label| engine::extra::Scene {
            label: label.to_owned(),
            picture: "p_a".to_owned(),
        })
        .to_vec();
    let mut store = saves::slot::Memory::default();
    let system = saves::system::System {
        read: vec![("maliescenario".to_owned(), 0)],
        ..saves::system::System::default()
    };
    saves::system::store(&mut store, &system).unwrap();
    engine.load_system(&mut store).unwrap();
    until_ready(&mut engine, &mut Title);
    let extra = Input::Tap {
        x: 640.0 * 0.75,
        y: 580.5f32.mul_add(0.75, 2.0),
    };
    engine.input(extra, &mut Ignore).unwrap();
    for _ in 0..30 {
        engine.step(&mut Ignore, &mut Title).unwrap();
    }
    engine.extra.as_mut().unwrap().tab = engine::extra_screen::Tab::Scene;
    engine.audio.clear();
    // Tiles 0 and 1's middles (223.5 and 432.5, 226.5 of 1280x720) on the display.
    let tile = |x: f32| Input::Tap {
        x: x * 0.75,
        y: 226.5f32.mul_add(0.75, 2.0),
    };
    engine.input(tile(223.5), &mut Ignore).unwrap();
    assert_eq!(engine.audio, [Audio::System(SystemSe::Error)], "locked");
    assert!(engine.extra.is_some());
    engine.audio.clear();
    engine.input(tile(432.5), &mut Ignore).unwrap();
    assert_eq!(engine.audio.first(), Some(&Audio::System(SystemSe::Ok)));
    assert!(engine.extra.is_none() && engine.title.is_none());
    assert_eq!(engine.replaying, Some(1));
    assert_eq!(engine.script_variable("s_scene"), Some(1));
    let seen = stored_seen(&mut engine);

    let mut pages = Vec::new();
    while engine.extra.is_none() {
        assert!(engine.frame < 6 * SCENARIO_FRAME, "the replay never ends");
        engine.step(&mut Ignore, &mut Title).unwrap();
        pages.push(engine.page.clone());
    }
    assert!(pages.contains(&vec![7]), "the label's message");
    assert_eq!(engine.replaying, None);
    assert_eq!(engine.script_variable("s_scene"), Some(0));
    assert!(engine.logo.is_none(), "restoreScene shows no logo");
    let now = engine::frame_time(engine.frame);
    assert!(
        engine.title.as_ref().is_some_and(|title| title.ready(now)),
        "the title stands at once"
    );
    assert_eq!(
        engine.extra.as_ref().map(|extra| extra.tab),
        Some(engine::extra_screen::Tab::Scene)
    );
    assert_eq!(stored_seen(&mut engine), seen, "no gallery mark");

    // Back on the title, New Game starts the story with `s_scene` still 0.
    for _ in 0..40 {
        engine.step(&mut Ignore, &mut Title).unwrap();
    }
    engine.input(Input::Cancel, &mut Ignore).unwrap();
    for _ in 0..30 {
        engine.step(&mut Ignore, &mut Title).unwrap();
    }
    assert!(engine.extra.is_none(), "Circle closes Extra");
    for _ in 0..6 {
        if engine.title.as_ref().map(TitleScreen::focus) == Some(title::Button::NewGame) {
            break;
        }
        engine.input(Input::Back, &mut Ignore).unwrap();
        engine.step(&mut Ignore, &mut Title).unwrap();
    }
    assert_eq!(
        engine.title.as_ref().map(TitleScreen::focus),
        Some(title::Button::NewGame)
    );
    engine.input(Input::Confirm, &mut Ignore).unwrap();
    for _ in 0..=CLOSE_FRAMES {
        engine.step(&mut Ignore, &mut Title).unwrap();
    }
    assert_eq!(engine.page, [8], "New Game runs the story on an empty page");
    assert_eq!(engine.replaying, None);
    assert_eq!(engine.script_variable("s_scene"), Some(0));
    // [`Title`] serves no story picture: the open tile's thumbnail is all that is missing.
    assert!(
        engine
            .run
            .missing
            .iter()
            .all(|(_, error)| error.contains("thumbnl/p_a")),
        "{:?}",
        engine.run.missing
    );
}

/// The menu's Title inside a replay: `ok` before the box (`0x61f4df`), and Yes goes straight to the scenario's end
/// (`0x61fbd0` skips its system voice inside a replay), so the title dialog's `restoreScene` brings Extra back on the
/// scene tab with no logo, `s_scene` 0.
#[test]
fn the_menus_title_inside_a_replay_and_yes_return_to_the_scene_tab() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.load_global(&ROUTE_CLEARED).unwrap();
    engine.run.gallery.scenes = ["s0", "maliescenario"]
        .map(|label| engine::extra::Scene {
            label: label.to_owned(),
            picture: "p_a".to_owned(),
        })
        .to_vec();
    let mut store = saves::slot::Memory::default();
    let system = saves::system::System {
        read: vec![("maliescenario".to_owned(), 0)],
        ..saves::system::System::default()
    };
    saves::system::store(&mut store, &system).unwrap();
    engine.load_system(&mut store).unwrap();
    until_ready(&mut engine, &mut Title);
    let extra = Input::Tap {
        x: 640.0 * 0.75,
        y: 580.5f32.mul_add(0.75, 2.0),
    };
    engine.input(extra, &mut Ignore).unwrap();
    for _ in 0..30 {
        engine.step(&mut Ignore, &mut Title).unwrap();
    }
    engine.extra.as_mut().unwrap().tab = engine::extra_screen::Tab::Scene;
    let tile = Input::Tap {
        x: 432.5 * 0.75,
        y: 226.5f32.mul_add(0.75, 2.0),
    };
    engine.input(tile, &mut Ignore).unwrap();
    assert_eq!(engine.replaying, Some(1));
    engine.run.mode = engine::Mode::Play;
    while engine.page != [7] {
        assert!(
            engine.frame < 6 * SCENARIO_FRAME,
            "the label's page never came"
        );
        engine.step(&mut Ignore, &mut Title).unwrap();
    }
    steps(&mut engine, 10);
    engine.input(Input::Menu, &mut Ignore).unwrap();
    steps(&mut engine, 1);
    engine.input(Input::Forward, &mut Ignore).unwrap();
    engine.input(Input::Confirm, &mut Ignore).unwrap();
    engine.audio.clear();
    let played = steps(&mut engine, 10);
    assert!(engine.yes_no.is_some(), "Title asks inside the replay");
    assert_eq!(
        played,
        [Audio::System(SystemSe::Ok)],
        "the replay's `ok` before the box"
    );
    steps(&mut engine, 2);
    let yes = Input::Tap {
        x: (325.0_f32 + 155.0) * 0.75,
        y: (295.0_f32 + 34.5).mul_add(0.75, 2.0),
    };
    engine.input(yes, &mut Ignore).unwrap();
    let mut frames = 0;
    while engine.extra.is_none() && frames < 300 {
        engine.step(&mut Ignore, &mut Title).unwrap();
        frames += 1;
    }
    assert_eq!(
        engine.extra.as_ref().map(|extra| extra.tab),
        Some(engine::extra_screen::Tab::Scene),
        "Yes returns to the scene tab"
    );
    assert_eq!(engine.replaying, None);
    assert_eq!(engine.script_variable("s_scene"), Some(0));
    assert!(engine.logo.is_none(), "restoreScene shows no logo");
}

/// `mv_301` follows `movie.csv`'s rows in the movie tab and is marked at the title once `g_pro` is set (scoreboard A2);
/// before, the prologue plays and it stays locked.
#[test]
fn the_second_opening_unlocks_at_the_title_once_the_prologue_is_seen() {
    let exec = exec();
    for (global, unlocked) in [(None, false), (Some(&PROLOGUE_SEEN[..]), true)] {
        let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
        if let Some(global) = global {
            engine.load_global(global).unwrap();
        }
        engine.run.gallery = engine::extra::Gallery::new("", "mv_101\n");
        assert_eq!(engine.run.gallery.movies, ["mv_101", "mv_301"]);
        while engine.frame < LOGO_END_FRAME + 30 {
            engine.step(&mut Ignore, &mut Title).unwrap();
        }
        assert_eq!(
            engine.title.is_some(),
            unlocked,
            "the title opens with g_pro"
        );
        let seen = stored_seen(&mut engine);
        assert_eq!(seen.contains(&"mv_301".to_owned()), unlocked, "{seen:?}");
    }
}

fn stored_seen(engine: &mut Engine<'_>) -> Vec<String> {
    let mut store = saves::slot::Memory::default();
    engine.store_system(&mut store).unwrap();
    match saves::system::load(&mut store).unwrap() {
        saves::system::Found::Read(system) => system.seen,
        other => panic!("no system file: {other:?}"),
    }
}

#[test]
fn the_prologue_returns_to_the_title_and_new_game_runs_the_story() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();

    while engine.frame < SCENARIO_FRAME {
        engine.step(&mut Ignore, &mut Title).unwrap();
    }
    assert!(engine.title.is_none(), "a first boot plays the prologue");
    // As the prologue's own `<msgframe src='novel'>` leaves it.
    engine.window.frame = Some("novel".into());
    // As a message 140 playing track 5 leaves it.
    engine.natives.restore(natives::State {
        track: 5,
        ..engine.natives.state()
    });
    let mut pages = Vec::new();
    let mut played = Vec::new();
    for _ in 0..(SCENARIO_FRAME + 60) {
        engine.step(&mut Ignore, &mut Title).unwrap();
        played.append(&mut engine.audio);
        pages.push(engine.page.clone());
        if engine.title.is_some() {
            break;
        }
    }
    assert!(pages.contains(&vec![7]), "the prologue's message");
    assert!(
        engine.title.is_some(),
        "MALIE_END returns to main@title, whose logo shows again, then the title waits now that g_pro is set"
    );
    assert_eq!(
        engine.natives.state().track,
        0,
        "the clear's <soundstop> forgets the track"
    );

    assert_eq!(
        engine.page,
        Vec::<u32>::new(),
        "the return's clear empties the window's page text (0x61f090 -> 0x6509d0)"
    );

    let opened = engine.frame;
    while !engine
        .title
        .as_ref()
        .is_some_and(|title| title.ready(engine::frame_time(engine.frame)))
    {
        engine.step(&mut Ignore, &mut Title).unwrap();
        played.append(&mut engine.audio);
    }
    // The title follows the opening sweep with no logo, and takes input 8.2 s on, within a frame.
    let entrance = engine::frame_time(engine.frame - opened);
    assert!(
        (8_166_666..=8_200_000).contains(&entrance),
        "the return's entrance takes {entrance} us"
    );
    engine.input(Input::Confirm, &mut Ignore).unwrap();
    for _ in 0..=CLOSE_FRAMES {
        engine.step(&mut Ignore, &mut Title).unwrap();
        played.append(&mut engine.audio);
    }
    assert_eq!(engine.page, [8], "New Game runs the story on an empty page");
    assert_eq!(
        played,
        [
            Audio::MusicStop { fade: 0.5 },
            Audio::SeStop { ms: 500 },
            title_music(),
            Audio::System(SystemSe::Focus),
            Audio::System(SystemSe::Ok),
            Audio::MusicStop { fade: 0.3 },
        ],
        "MALIE_END fades the music and a looping effect out over 500 ms, which the clear's <soundstop> does not cut; showTitle starts the title's music; the title's first \
         focus plays focus, Return on New Game ok; New Game fades the music out over 300 ms"
    );
    assert_eq!(
        engine.window.frame.as_deref(),
        Some("normal"),
        "the return to the title runs the PC's clear, whose msgframe sets normal"
    );
}

#[test]
fn a_first_boot_shows_the_logo_then_starts_the_scenario_after_the_close() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();

    let mut opacities = Vec::new();
    let mut dialog_calls = Vec::new();
    while engine.frame < SCENARIO_FRAME {
        let mut calls = DialogCalls::default();
        engine.step(&mut calls, &mut Title).unwrap();
        dialog_calls.extend(calls.0.into_iter().map(|name| (engine.frame - 1, name)));
        assert_eq!(
            engine.page,
            [],
            "frame {}: the scenario waits out the logo",
            engine.frame
        );
        opacities.push(logo_opacity(&engine));
    }
    engine.step(&mut Ignore, &mut Title).unwrap();

    assert_eq!(engine.page, [7], "f stays 0, so r_0 runs the prologue");
    assert_eq!(engine.run.missing, []);
    assert_eq!(
        engine.audio,
        [],
        "showTitle never runs on a first boot, so the logo and the close are silent"
    );
    assert_eq!(
        dialog_calls,
        [(0, "setFocus".to_owned()), (31, "showLogo".to_owned())],
        "the dialog opens on frame 0 and showLogo starts once, on the first frame at or after 1,016.7 ms"
    );
    // Frame 0 is the dialog's open: the logo at the alpha onLoad gives it through the opening and showLogo's first
    // second, its easeOutExpo fade in from 2,016.7 ms (frame 63 is 83.3 ms in), whole, the fade out from 5,016.7 ms,
    // 0 by 6 s, drawn through frame 210 and gone from the close's first frame.
    let at = |frame: usize| opacities[frame].map(|opacity| (opacity * 1000.0).round() / 1000.0);
    assert_eq!(at(0), Some(0.01));
    assert_eq!(at(60), Some(0.01));
    assert_eq!(at(63), Some(0.445));
    assert_eq!(at(120), Some(1.0));
    assert_eq!(at(150), Some(1.0));
    assert_eq!(at(153), Some(0.561));
    assert_eq!(at(180), Some(0.0));
    assert_eq!(at(210), Some(0.0));
    assert_eq!(at(211), None);
    // The PC's draw order: frame, the logo, title, the six buttons' normal art top to bottom, every one but the logo
    // at initItem's alpha.
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.step(&mut Ignore, &mut Title).unwrap();
    let drawn: Vec<(u32, f32)> = engine
        .scene
        .layers
        .iter()
        .filter(|layer| layer.content != Content::Window)
        .map(|layer| (layer.tiles()[0].texture.0, layer.opacity.at(0)))
        .collect();
    let hidden = [1, LOGO_TEXTURE, 5, 6, 2, 7, 8, 9, 10].map(|texture| (texture, 0.01));
    assert_eq!(drawn, hidden);
    // The logo's layer: x 564, y 328 of 1280x720 under scale(0.8), times 960/1024, y 2 px down.
    let logo = &engine.scene.layers[2];
    assert_eq!(logo.offset, [423.0, 248.0]);
}

#[test]
fn a_label_jump_enters_its_label_where_the_first_boot_starts_the_scenario() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.jump = Some(LATER.to_owned());

    while engine.frame < SCENARIO_FRAME {
        engine.step(&mut Ignore, &mut Title).unwrap();
        assert_eq!(
            engine.page,
            [],
            "frame {}: the jump waits out the logo as the scenario does",
            engine.frame
        );
    }
    engine.step(&mut Ignore, &mut Title).unwrap();

    assert_eq!(engine.page, [9], "the jump plays its label instead of r_0");
    assert_eq!(engine.run.jump, None, "only the first start jumps");
    assert_eq!(engine.run.missing, []);
}

/// The sweep the last step drew: its mask texture, progress start and duration, and how many layers it covers.
fn sweep(engine: &Engine<'_>) -> Option<(u32, u64, u64, usize)> {
    engine.scene.overlap.as_ref().map(|overlap| {
        (
            overlap.mask.map_or(0, |mask| mask.texture.0),
            overlap.progress.start,
            overlap.progress.duration,
            overlap.old.len(),
        )
    })
}

#[test]
fn the_dialog_opens_and_closes_through_its_mask_sweeps_and_the_close_holds_input_and_the_scenario()
{
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();

    // The opening sweeps 1 s through center1 from the empty screen before the dialog.
    engine.step(&mut Ignore, &mut Title).unwrap();
    assert_eq!(sweep(&engine), Some((CENTER1, 0, 1_000_000, 0)));
    while engine.frame < LOGO_END_FRAME {
        engine.step(&mut Ignore, &mut Title).unwrap();
    }

    // The logo's end closes the dialog: 500 ms through center2 from its last frame, the window's place, the frame and
    // its 8 pictures.
    engine.step(&mut Ignore, &mut Title).unwrap();
    let closed = engine::frame_time(LOGO_END_FRAME);
    assert_eq!(sweep(&engine), Some((CENTER2, closed, 500_000, 10)));
    assert!(engine.logo.is_none());
    while engine.frame < SCENARIO_FRAME {
        engine.input(Input::Confirm, &mut Ignore).unwrap();
        engine.step(&mut Ignore, &mut Title).unwrap();
        assert_eq!(
            engine.page,
            [],
            "frame {}: the scenario and input wait for the close",
            engine.frame - 1
        );
    }
    engine.step(&mut Ignore, &mut Title).unwrap();
    assert_eq!(engine.page, [7], "the prologue starts on the close's end");
    assert_eq!(engine.run.missing_masks, []);
}

#[test]
fn the_dialog_sweeps_trace_their_starts_as_the_pc_logs_mask_tick() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    let mut sweeps = Sweeps::default();
    while engine.frame <= SCENARIO_FRAME {
        engine.step(&mut sweeps, &mut Title).unwrap();
    }
    assert_eq!(sweeps.0, [0, engine::frame_time(LOGO_END_FRAME)]);
}

#[test]
fn new_game_closes_the_dialog_through_center2_before_the_story() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.load_global(&PROLOGUE_SEEN).unwrap();
    until_ready(&mut engine, &mut Title);

    engine.input(Input::Confirm, &mut Ignore).unwrap();
    let pressed = engine.frame;
    for _ in 0..CLOSE_FRAMES {
        engine.step(&mut Ignore, &mut Title).unwrap();
        engine.input(Input::Back, &mut Ignore).unwrap();
        assert_eq!(
            engine.page,
            [],
            "frame {}: the story waits for the close",
            engine.frame - 1
        );
    }
    assert_eq!(
        sweep(&engine).map(|(mask, start, duration, _)| (mask, start, duration)),
        Some((CENTER2, engine::frame_time(pressed), 500_000))
    );
    engine.step(&mut Ignore, &mut Title).unwrap();
    assert_eq!(
        engine.page,
        [8],
        "New Game's story starts on the close's end"
    );
}

/// The prologue's save loaded into engines that went on from it, back to the title: one showing the logo again, one
/// waiting at the title. Each runs on from the save as a fresh engine does.
#[test]
fn a_load_with_the_logo_or_the_title_open_starts_as_in_a_fresh_engine() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    let save = loop {
        if let Ok(save) = engine.save() {
            break save.to_bytes().unwrap();
        }
        assert!(engine.frame < SCENARIO_FRAME + 60, "a save point comes");
        engine.step(&mut Ignore, &mut Title).unwrap();
    };
    let shows = |engine: &mut Engine<'_>, open: fn(&Engine<'_>) -> bool| {
        while !open(engine) {
            assert!(
                engine.frame < SCENARIO_FRAME + 600,
                "the title dialog opens again"
            );
            engine.step(&mut Ignore, &mut Title).unwrap();
        }
        for _ in 0..10 {
            engine.step(&mut Ignore, &mut Title).unwrap();
        }
    };
    let mut logo = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    shows(&mut logo, |engine| {
        engine.logo.is_some() && engine.frame > SCENARIO_FRAME
    });
    assert!(logo.logo.is_some());
    common::a_load_starts_clean(&exec, logo, &save, 40, &mut Title);
    let mut title = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    shows(&mut title, |engine| engine.title.is_some());
    assert!(title.title.is_some());
    common::a_load_starts_clean(&exec, title, &save, 40, &mut Title);
}

#[test]
fn the_scenario_after_the_close_starts_on_the_pc_step() {
    let exec = scenario(true, false);
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    while engine.frame <= SCENARIO_FRAME {
        engine.step(&mut Ignore, &mut Title).unwrap();
    }

    // The PC runs the scenario on its 7,550 ms step, 16.7 ms before frame 227's own time; pc_step truncates it.
    let step = 7_549_999;
    assert_eq!(engine.run.missing, []);
    assert!(!engine.message_window.shown());
    let starts: Vec<u64> = engine
        .scene
        .layers
        .iter()
        .filter_map(|layer| match layer.content {
            Content::Movie { start, .. } => Some(start),
            _ => None,
        })
        .collect();
    assert_eq!(starts, [step], "the movie's clock starts on the PC step");
}

/// [`Title`] whose masks load 400 ms, 12 frames, after their first request, and whose loaded masks stay only while
/// pinned, as under a full picture budget: asked for on the frame, or named by the last lookahead.
#[derive(Default)]
struct SlowMasks {
    frame: u64,
    /// Each loading or loaded mask with the frame of its first request.
    loads: BTreeMap<String, u64>,
    asked: BTreeSet<String>,
    ahead: BTreeSet<String>,
    looking_ahead: bool,
}

const MASK_LOAD_FRAMES: u64 = 12;

impl SlowMasks {
    /// Starts `frame`, dropping the masks the last frame did not pin.
    fn start(&mut self, frame: u64) {
        let pinned: BTreeSet<String> = self.asked.union(&self.ahead).cloned().collect();
        self.loads.retain(|name, _| pinned.contains(name));
        self.asked.clear();
        self.frame = frame;
    }
}

impl Pictures for SlowMasks {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        Title.picture(name)
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        if self.looking_ahead {
            self.ahead.insert(name.to_owned());
        } else {
            self.asked.insert(name.to_owned());
        }
        let asked = *self.loads.entry(name.to_owned()).or_insert(self.frame);
        if self.frame < asked + MASK_LOAD_FRAMES {
            return Ok(None);
        }
        Title.mask(name)
    }

    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        Title.screen(path)
    }

    fn screen_picture(&mut self, path: &str) -> Result<Option<Layer>, String> {
        Title.screen_picture(path)
    }

    fn look_ahead(&mut self, on: bool) {
        if on {
            self.ahead.clear();
        }
        self.looking_ahead = on;
    }
}

/// Steps once with `pictures`, returning the mask texture the frame's dialog sweep draws, 0 while the sweep waits
/// for its mask; no sweep or one not yet due, none.
fn sweep_mask(engine: &mut Engine<'_>, pictures: &mut SlowMasks) -> Option<u32> {
    pictures.start(engine.frame);
    engine.step(&mut Ignore, pictures).unwrap();
    match engine.dialog_sweep? {
        Sweep::Due { at: Some(at), .. } if at > engine::frame_time(engine.frame - 1) => None,
        Sweep::Due { .. } => Some(0),
        Sweep::Running { .. } => sweep(engine).map(|(mask, ..)| mask),
    }
}

#[test]
fn masks_that_load_slowly_are_resident_before_their_sweeps() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    let mut pictures = SlowMasks::default();
    let mut swept = Vec::new();
    // A first boot: the close after the logo, the prologue's page, its end and the title's return, whose logo opens
    // the dialog through center1 and whose title then waits.
    while engine.title.is_none() {
        assert!(
            engine.frame < 2 * SCENARIO_FRAME + 60,
            "the title never returns"
        );
        if let Some(mask) = sweep_mask(&mut engine, &mut pictures) {
            swept.push((engine.frame - 1, mask));
        }
    }
    while !engine
        .title
        .as_ref()
        .is_some_and(|title| title.ready(engine::frame_time(engine.frame)))
    {
        if let Some(mask) = sweep_mask(&mut engine, &mut pictures) {
            swept.push((engine.frame - 1, mask));
        }
    }
    engine.input(Input::Confirm, &mut Ignore).unwrap();
    while !engine.page.contains(&8) {
        assert!(
            engine.frame < 3 * SCENARIO_FRAME,
            "New Game never starts the story"
        );
        if let Some(mask) = sweep_mask(&mut engine, &mut pictures) {
            swept.push((engine.frame - 1, mask));
        }
    }

    let unswept: Vec<u64> = swept
        .iter()
        .filter(|(_, mask)| *mask == 0)
        .map(|(frame, _)| *frame)
        .collect();
    assert_eq!(
        unswept,
        Vec::from_iter(0..MASK_LOAD_FRAMES),
        "only the first boot's opening, due on the first frame, waits for its mask"
    );
    let count = |texture| swept.iter().filter(|(_, mask)| *mask == texture).count();
    // Each 1 s opening, each close and the return's wipe: their sweep frames and the step after.
    assert_eq!((count(CENTER1), count(CENTER2)), (2 * 31, 3 * CLOSE_FRAMES));
    assert_eq!(engine.run.missing_masks, []);
}

/// Pictures whose textures a budget eviction replaced since: each load of the current generation has its own texture.
struct Reloaded(u32);

impl Pictures for Reloaded {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        Title.picture(name)
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Title.mask(name)
    }

    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        Title.screen(path)
    }

    fn screen_picture(&mut self, path: &str) -> Result<Option<Layer>, String> {
        let picture = Title.screen_picture(path)?;
        Ok(picture.map(|picture| Layer {
            content: Content::Picture(vec![Tile {
                texture: TextureId(self.0),
                x: 0,
                y: 0,
                width: 256,
                height: 256,
                shown: [256, 256],
                border: 0,
            }]),
            ..picture
        }))
    }
}

#[test]
fn the_title_draws_the_textures_its_pictures_have_now() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.load_global(&PROLOGUE_SEEN).unwrap();
    let mut pictures = Reloaded(100);
    until_ready(&mut engine, &mut pictures);
    // The budget freed the pictures and they loaded again, into other textures.
    pictures.0 = 200;
    engine.step(&mut Ignore, &mut pictures).unwrap();
    let title = engine.title.as_ref().unwrap();
    assert_ne!(title.layers, []);
    for layer in &title.layers {
        let Content::Picture(tiles) = &layer.content else {
            panic!("the title draws pictures");
        };
        assert_eq!(tiles[0].texture, TextureId(200), "a freed texture draws");
    }
}

/// The title's sounds as on the PC (logo-fix-24 run 1, choice-4 run 1, sound-volume-4 runs 1-2): the music from
/// `showTitle`'s frame, focus as the title takes input and on each arrow, mouseover when the pointer enters a button,
/// ok on a click or Return that starts the game (system-se-3 PC boot 1), nothing on a move within a button or off them,
/// or on input before `onComplete`. Each sound comes on its input's frame, and a start fades the music out over 300 ms.
#[test]
fn the_title_plays_its_screen_sounds_on_the_frames_of_their_inputs() {
    let exec = exec();
    // New Game's and Prologue's hit box centres on the display (640, 430.5 and 640, 380.5 of 1280x720).
    let new_game = (640.0 * 0.75, 430.5f32.mul_add(0.75, 2.0));
    let prologue = (640.0 * 0.75, 380.5f32.mul_add(0.75, 2.0));
    let run = |confirm: bool| {
        let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
        engine.load_global(&PROLOGUE_SEEN).unwrap();
        let mut played = Vec::new();
        let step = |engine: &mut Engine, played: &mut Vec<(u64, Audio)>| {
            let frame = engine.frame;
            engine.step(&mut Ignore, &mut Title).unwrap();
            played.extend(engine.audio.drain(..).map(|audio| (frame, audio)));
        };
        while !played
            .iter()
            .any(|(_, audio)| matches!(audio, Audio::System(_)))
        {
            engine.input(Input::Forward, &mut Ignore).unwrap();
            step(&mut engine, &mut played);
        }
        let ready = engine.frame - 1;
        // The loop's last Forward came on the ready frame and focused Load; these come back to New Game.
        let inputs = [
            Input::Back,
            Input::Back,
            Input::Forward,
            Input::Hover {
                x: new_game.0,
                y: new_game.1,
            },
            Input::Hover {
                x: new_game.0 + 4.0,
                y: new_game.1,
            },
            Input::Hover { x: 0.0, y: 0.0 },
            Input::Hover {
                x: prologue.0,
                y: prologue.1,
            },
            Input::Hover {
                x: new_game.0,
                y: new_game.1,
            },
        ];
        for input in inputs {
            engine.input(input, &mut Ignore).unwrap();
            step(&mut engine, &mut played);
        }
        let press = engine.frame;
        let press_input = if confirm {
            Input::Confirm
        } else {
            Input::Tap {
                x: new_game.0,
                y: new_game.1,
            }
        };
        engine.input(press_input, &mut Ignore).unwrap();
        step(&mut engine, &mut played);
        assert!(engine.title.is_none(), "the press starts the game");
        (ready, press, played)
    };

    let (ready, press, played) = run(false);
    assert!(
        (COMPLETE..COMPLETE + 33_334).contains(&engine::frame_time(ready)),
        "the first focus at onComplete's frame, {ready}"
    );
    let after = |offset: u64| ready + 1 + offset;
    let show_title = (0..4 * SCENARIO_FRAME)
        .find(|&frame| engine::frame_time(frame) >= SHOW_TITLE)
        .unwrap();
    let fade_out = Audio::MusicStop { fade: 0.3 };
    let expected = vec![
        (show_title, title_music()),
        (ready, Audio::System(SystemSe::Focus)),
        (ready, Audio::System(SystemSe::Focus)),
        (after(0), Audio::System(SystemSe::Focus)),
        (after(1), Audio::System(SystemSe::Focus)),
        (after(2), Audio::System(SystemSe::Focus)),
        (after(3), Audio::System(SystemSe::Mouseover)),
        (after(6), Audio::System(SystemSe::Mouseover)),
        (after(7), Audio::System(SystemSe::Mouseover)),
        (press, Audio::System(SystemSe::Ok)),
        (press, fade_out),
    ];
    assert_eq!(played, expected, "a click on New Game");
    assert_eq!(
        run(false).2,
        played,
        "the same inputs give the same sounds on the same frames"
    );
    assert_eq!(
        run(true).2,
        expected,
        "Return on New Game plays ok and fades the music, as a click does"
    );
}

/// The title, ready, with End focused and pressed: the yes/no box opens over it.
fn end_pressed(engine: &mut Engine<'_>) {
    until_ready(engine, &mut Title);
    engine.input(Input::Back, &mut Ignore).unwrap();
    engine.input(Input::Back, &mut Ignore).unwrap();
    engine.audio.clear();
    engine.input(Input::Confirm, &mut Ignore).unwrap();
    assert_eq!(engine.audio, [Audio::System(SystemSe::Ok)], "End's press");
    engine.audio.clear();
    assert!(engine.yes_no.is_some());
}

fn shows(engine: &Engine<'_>, texture: u32) -> bool {
    engine.scene.layers.iter().any(|layer| {
        layer
            .tiles()
            .iter()
            .any(|tile| tile.texture == TextureId(texture))
    })
}

/// Steps `frames` frames, collecting the audio each plays.
fn steps(engine: &mut Engine<'_>, frames: u32) -> Vec<Audio> {
    let mut played = Vec::new();
    for _ in 0..frames {
        engine.step(&mut Ignore, &mut Title).unwrap();
        played.append(&mut engine.audio);
    }
    played
}

/// The box's 500 ms close fade and the frame that acts on it.
const BOX_CLOSE_FRAMES: u32 = 16;

#[test]
fn end_opens_the_box_over_the_title_which_draws_on_and_takes_no_input() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.load_global(&PROLOGUE_SEEN).unwrap();
    end_pressed(&mut engine);
    let opened = engine.frame;
    steps(&mut engine, 2);
    assert!(shows(&engine, BOX_FRAME_TEXTURE), "the box draws");
    assert!(shows(&engine, 1), "the title draws under it");
    let glow = |engine: &Engine<'_>| {
        let time = engine::frame_time(engine.frame - 1);
        engine
            .scene
            .layers
            .iter()
            .filter(|layer| layer.tiles().first().map(|tile| tile.texture) == Some(TextureId(3)))
            .map(|layer| layer.opacity.at(time))
            .fold(0.0, f32::max)
    };
    let first = glow(&engine);
    steps(&mut engine, 7);
    assert_ne!(glow(&engine), first, "End's glow pulses on under the box");

    engine.input(Input::Forward, &mut Ignore).unwrap();
    assert_eq!(
        engine.audio,
        [Audio::System(SystemSe::Focus)],
        "the box's focus moves, not the title's"
    );
    engine.audio.clear();
    assert_eq!(
        engine.title.as_ref().map(TitleScreen::focus),
        Some(title::Button::End)
    );
    assert!(engine.frame > opened);
}

#[test]
fn escape_closes_the_box_and_gives_back_the_title_with_end_focused_and_it_opens_again() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.load_global(&PROLOGUE_SEEN).unwrap();
    end_pressed(&mut engine);
    steps(&mut engine, 2);
    engine.input(Input::Cancel, &mut Ignore).unwrap();
    assert_eq!(engine.audio, [Audio::System(SystemSe::Cancel)]);
    engine.audio.clear();
    assert_eq!(
        steps(&mut engine, BOX_CLOSE_FRAMES),
        [],
        "the close plays nothing"
    );
    assert!(engine.yes_no.is_none(), "the box is gone after its close");
    assert!(!shows(&engine, BOX_FRAME_TEXTURE));
    assert_eq!(engine.end, None);
    assert_eq!(
        engine.title.as_ref().map(TitleScreen::focus),
        Some(title::Button::End)
    );

    engine.audio.clear();
    engine.input(Input::Confirm, &mut Ignore).unwrap();
    assert_eq!(engine.audio, [Audio::System(SystemSe::Ok)], "a second open");
    assert!(engine.yes_no.is_some());
}

#[test]
fn a_tap_on_no_closes_the_box_and_a_tap_on_yes_ends_the_game() {
    for (x, sound, quits) in [
        (647.0_f32, SystemSe::Cancel, false),
        (325.0, SystemSe::Ok, true),
    ] {
        let exec = exec();
        let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
        engine.load_global(&PROLOGUE_SEEN).unwrap();
        end_pressed(&mut engine);
        steps(&mut engine, 2);
        // The button's centre in 1280x720 units, on the 960x544 display.
        let tap = Input::Tap {
            x: (x + 155.0) * 0.75,
            y: (295.0_f32 + 34.5).mul_add(0.75, 2.0),
        };
        engine.input(tap, &mut Ignore).unwrap();
        assert_eq!(engine.audio, [Audio::System(sound)], "tap at {x}");
        engine.audio.clear();
        steps(&mut engine, BOX_CLOSE_FRAMES + 16);
        assert_eq!(engine.end.is_some(), quits, "tap at {x}");
    }
}

#[test]
fn yes_fades_the_box_then_the_screen_and_the_music_to_black_and_ends_the_run() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.load_global(&PROLOGUE_SEEN).unwrap();
    end_pressed(&mut engine);
    steps(&mut engine, 2);
    engine.input(Input::Confirm, &mut Ignore).unwrap();
    assert_eq!(engine.audio, [Audio::System(SystemSe::Ok)]);
    engine.audio.clear();
    let answered = engine::frame_time(engine.frame);
    engine.input(Input::Cancel, &mut Ignore).unwrap();
    assert!(engine.audio.is_empty(), "nothing is taken after the answer");

    let mut stopped = None;
    while engine.end.is_none() {
        assert!(
            engine::frame_time(engine.frame) < answered + 2_000_000,
            "the run never ends"
        );
        let frame_start = engine::frame_time(engine.frame);
        let played = steps(&mut engine, 1);
        if played.contains(&Audio::MusicStop {
            fade: title::MUSIC_OUT_S,
        }) {
            stopped = Some(frame_start);
        }
    }
    let stopped = stopped.expect("the title's music fades out");
    assert!(
        (500_000..=540_000).contains(&(stopped - answered)),
        "fade out at {}",
        stopped - answered
    );
    let ended = engine::frame_time(engine.frame - 1);
    assert!(
        (500_000..=534_000).contains(&(ended - stopped)),
        "end at {}",
        ended - stopped
    );
    assert_eq!(engine.end, Some(engine::End::Quit));
    let black = engine.scene.layers.last().unwrap();
    assert!(matches!(black.content, Content::Fill { .. }));
    assert!(
        black.opacity.at(stopped + 250_000) > 0.4,
        "the screen fades to black"
    );
}

/// The return as screens-15 timed the menu's Yes, assumed for the script's own end: the music fade and a 0.5 s center2
/// wipe start together, the window hides once the wipe ends, and the title opens through center1 1.8 s after it.
#[test]
fn a_scenario_end_wipes_to_black_hides_the_window_and_holds_before_the_title() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    while engine.frame < SCENARIO_FRAME {
        engine.step(&mut Ignore, &mut Title).unwrap();
    }
    // As the prologue's own `<msgframe>` leaves it.
    engine.window.hidden = false;
    let mut faded = None;
    for _ in 0..SCENARIO_FRAME {
        engine.step(&mut Ignore, &mut Title).unwrap();
        if engine.audio.contains(&Audio::MusicStop { fade: 0.5 }) {
            faded = Some(engine.frame - 1);
            break;
        }
        engine.audio.clear();
    }
    let faded = faded.expect("the scenario's end fades the music");
    let wipe = sweep(&engine).expect("the wipe starts with the music fade");
    assert_eq!(
        (wipe.0, wipe.1, wipe.2),
        (CENTER2, engine::frame_time(faded), 500_000)
    );
    let wiped = engine::frame_time(faded) + 500_000;
    while engine::frame_time(engine.frame) < wiped {
        assert!(!engine.window.hidden, "the window stays through the wipe");
        assert!(engine.title.is_none() && engine.logo.is_none());
        engine.step(&mut Ignore, &mut Title).unwrap();
    }
    while engine.logo.is_none() {
        engine.input(Input::Confirm, &mut Ignore).unwrap();
        engine.step(&mut Ignore, &mut Title).unwrap();
    }
    assert!(engine.window.hidden, "the window hid after the wipe");
    let opened = engine::frame_time(engine.frame - 1);
    assert!(
        (wiped + 1_800_000..wiped + 1_900_000).contains(&opened),
        "the title opens {} us after the wipe",
        opened - wiped
    );
    engine.step(&mut Ignore, &mut Title).unwrap();
    assert_eq!(
        sweep(&engine).map(|sweep| (sweep.0, sweep.2)),
        Some((CENTER1, 1_000_000))
    );
}

/// The PC's label start runs the game reset (`0x61ea00`), which rebuilds the camera list (`0x6574a0`): New Game after a
/// scenario's end starts under the default camera, not the one the ended scenario left.
#[test]
fn new_game_after_a_scenarios_end_starts_under_the_default_camera() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    while engine.frame < SCENARIO_FRAME {
        engine.step(&mut Ignore, &mut Title).unwrap();
    }
    let time = engine::frame_time(engine.frame);
    engine
        .camera
        .set(Some([100.0, 50.0]), Some(2.0), None, 0, Curve::Linear, time);
    let moved = engine.camera.clone();
    assert_ne!(moved, Camera::default());
    while engine.title.is_none() && engine.frame < SCENARIO_FRAME + 600 {
        engine.step(&mut Ignore, &mut Title).unwrap();
    }
    assert_eq!(engine.camera, moved, "the end itself keeps the camera");
    while engine.title.is_some() && engine.frame < SCENARIO_FRAME + 1200 {
        engine.input(Input::Confirm, &mut Ignore).unwrap();
        engine.step(&mut Ignore, &mut Title).unwrap();
    }
    assert!(engine.title.is_none(), "New Game closed the title");
    assert_eq!(engine.camera, Camera::default());
}

/// Presses New Game on the open title, then steps until the story draws its `<cg>` and character: their programs.
fn new_game_story_programs(engine: &mut Engine<'_>) -> Vec<gfx::Program> {
    assert!(engine.title.is_some(), "the title is open");
    let start = engine.frame;
    let mut programs = Vec::new();
    while engine.frame < start + 1200 && programs.len() < 2 {
        if engine.title.is_some() {
            engine.input(Input::Confirm, &mut Ignore).unwrap();
        }
        let list = engine.step(&mut Ignore, &mut Title).unwrap();
        programs = list
            .passes
            .iter()
            .flat_map(|pass| &pass.quads)
            .filter(|quad| {
                [CG_TEXTURE, CHARA_TEXTURE]
                    .map(|texture| gfx::Source::Texture(TextureId(texture)))
                    .contains(&quad.source)
            })
            .map(|quad| quad.program)
            .collect();
    }
    programs
}

fn until_the_prologues_end(engine: &mut Engine<'_>) {
    while engine.title.is_none() && engine.frame < SCENARIO_FRAME + 600 {
        engine.step(&mut Ignore, &mut Title).unwrap();
    }
    assert!(
        engine.title.is_some(),
        "the prologue's end opened the title"
    );
}

/// The game reset at the label start (`0x61ea00`) sets both picture filters back to none: the prologue sets them, and
/// New Game after its end draws the story's `<cg>` and character plain. The PC: script-fixes-44 run 4 (the `<cg>`
/// filter, from the menu's Title).
#[test]
fn new_game_after_a_scenarios_end_draws_the_story_pictures_unfiltered() {
    let exec = scenario(false, true);
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    until_the_prologues_end(&mut engine);
    assert_eq!(
        new_game_story_programs(&mut engine),
        [gfx::Program::Texture; 2],
        "the story's <cg> and character"
    );
    assert!(engine.run.missing.is_empty(), "{:?}", engine.run.missing);
}

/// The menu's Title and Yes reach the label start the same way: New Game after them draws the story's pictures plain,
/// though the prologue set both filters (script-fixes-44 run 4 saw the `<cg>` filter gone on the PC).
#[test]
fn new_game_after_the_menus_title_draws_the_story_pictures_unfiltered() {
    let exec = scenario(false, true);
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = engine::Mode::Play;
    while engine.page != [7] && engine.frame < SCENARIO_FRAME + 60 {
        engine.step(&mut Ignore, &mut Title).unwrap();
    }
    steps(&mut engine, 10);
    engine.input(Input::Menu, &mut Ignore).unwrap();
    steps(&mut engine, 1);
    engine.input(Input::Forward, &mut Ignore).unwrap();
    engine.input(Input::Confirm, &mut Ignore).unwrap();
    steps(&mut engine, 12);
    assert!(engine.yes_no.is_some(), "the menu's Title asks");
    let yes = Input::Tap {
        x: (325.0_f32 + 155.0) * 0.75,
        y: (295.0_f32 + 34.5).mul_add(0.75, 2.0),
    };
    engine.input(yes, &mut Ignore).unwrap();
    let mut frames = 0;
    while engine.title.is_none() && frames < 300 {
        engine.step(&mut Ignore, &mut Title).unwrap();
        frames += 1;
    }
    assert_eq!(
        new_game_story_programs(&mut engine),
        [gfx::Program::Texture; 2],
        "the story's <cg> and character"
    );
}

/// The game reset turns message 104's speed off (`0x65fd80`): the prologue types at once, and New Game's first page
/// types at the player's speed, some frames showing it part typed.
#[test]
fn new_game_after_a_scenarios_end_types_at_the_players_speed() {
    let exec = scenario(false, true);
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = engine::Mode::Play;
    let mut typing = BTreeMap::<u32, u32>::new();
    let mut titled = false;
    while engine.frame < SCENARIO_FRAME + 1800 && !engine.page.ends_with(&[8]) {
        titled |= engine.title.is_some();
        if engine.title.is_some() {
            engine.input(Input::Confirm, &mut Ignore).unwrap();
        }
        engine.step(&mut Ignore, &mut Title).unwrap();
        let progress = engine.reveal().progress;
        // The clicks after the page's last wait are held for a next segment: the title drops them.
        if engine.page == [7] && progress >= 1.0 && !titled {
            engine.input(Input::Confirm, &mut Ignore).unwrap();
        }
        if engine.page == [7] && progress > 0.0 && progress < 1.0 {
            *typing.entry(7).or_default() += 1;
        }
    }
    let start = engine.frame;
    while engine.page.ends_with(&[8]) && engine.frame < start + 600 {
        let progress = engine.reveal().progress;
        if progress > 0.0 && progress < 1.0 {
            *typing.entry(8).or_default() += 1;
        }
        if progress >= 1.0 && typing.contains_key(&8) {
            break;
        }
        engine.step(&mut Ignore, &mut Title).unwrap();
    }
    // The player's default speed, 50 ms x (1 + 0.5 x 3) = 125 ms for four glyphs. The story's `<cg time='0'>` does not
    // wait (`0x64c4c4`), so the page starts on the title sweep's PC step, between two frames: four frames part typed.
    assert_eq!(typing, BTreeMap::from([(8, 4)]), "page: part-typed frames");
}

/// A looping shake a story leaves running ends with it: New Game starts still.
#[test]
fn new_game_ends_a_looping_shake_the_last_story_left_running() {
    let exec = scenario(false, true);
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = engine::Mode::Play;
    while engine.page != [7] && engine.frame < SCENARIO_FRAME + 60 {
        engine.step(&mut Ignore, &mut Title).unwrap();
    }
    assert_eq!(engine.page, [7]);
    engine.shake = Some(engine::Shake {
        start: 0,
        duration: 500_000,
        amplitude: 5.0,
        vertical: true,
        looping: true,
    });
    while engine.frame < SCENARIO_FRAME + 1800 && !engine.page.ends_with(&[8]) {
        engine.input(Input::Confirm, &mut Ignore).unwrap();
        engine.step(&mut Ignore, &mut Title).unwrap();
    }
    assert!(engine.page.ends_with(&[8]), "New Game's first page");
    assert_eq!(engine.shake, None);
}

/// Auto turns the prologue's page, and the scenario's end that follows returns to the title with auto off.
#[test]
fn auto_over_a_scenarios_end_returns_to_the_title_with_auto_off() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = engine::Mode::Play;
    while engine.frame < SCENARIO_FRAME {
        engine.step(&mut Ignore, &mut Title).unwrap();
    }
    engine.auto.on = true;
    let mut pages = Vec::new();
    while engine.title.is_none() && engine.frame < SCENARIO_FRAME + 600 {
        engine.step(&mut Ignore, &mut Title).unwrap();
        pages.push(engine.page.clone());
    }
    assert!(pages.contains(&vec![7]), "the prologue's message");
    assert!(
        engine.title.is_some(),
        "auto turned the page to the scenario's end"
    );
    assert!(!engine.auto.on);
}

/// The menu's Title asks yes or no over the page; Yes returns to the title as a scenario's end does, auto off.
#[test]
fn the_menus_title_and_yes_return_to_the_title() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = engine::Mode::Play;
    while engine.page != [7] && engine.frame < SCENARIO_FRAME + 60 {
        engine.step(&mut Ignore, &mut Title).unwrap();
    }
    steps(&mut engine, 10);
    engine.input(Input::Menu, &mut Ignore).unwrap();
    steps(&mut engine, 1);
    engine.input(Input::Forward, &mut Ignore).unwrap();
    engine.audio.clear();
    engine.input(Input::Confirm, &mut Ignore).unwrap();
    assert_eq!(engine.audio, [Audio::System(SystemSe::Ok)], "Title's press");
    steps(&mut engine, 10);
    assert!(
        engine.yes_no.is_some(),
        "the box opens after the menu's close"
    );
    steps(&mut engine, 2);
    let yes = Input::Tap {
        x: (325.0_f32 + 155.0) * 0.75,
        y: (295.0_f32 + 34.5).mul_add(0.75, 2.0),
    };
    engine.input(yes, &mut Ignore).unwrap();
    let mut frames = 0;
    while engine.title.is_none() && frames < 300 {
        engine.step(&mut Ignore, &mut Title).unwrap();
        frames += 1;
    }
    assert!(engine.title.is_some(), "Yes returned to the title");
    assert!(engine.end.is_none(), "the run goes on");
    assert!(!engine.auto.on);
}

/// Config opens over the title, and its close gives the title back with Config focused.
#[test]
fn config_opens_over_the_title_and_its_close_gives_the_title_config_focused() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.load_global(&PROLOGUE_SEEN).unwrap();
    until_ready(&mut engine, &mut WithFile::default());
    engine
        .input(
            Input::Tap {
                x: 640.0 * 0.75,
                y: 530.0f32.mul_add(0.75, 2.0),
            },
            &mut Ignore,
        )
        .unwrap();
    assert!(engine.config.is_some(), "Config is open");
    assert!(engine.title.is_some(), "over the title");
    assert!(
        !engine.audio.contains(&Audio::System(SystemSe::Ok)),
        "silent, as the PC (leftovers-13 run w1): {:?}",
        engine.audio
    );
    assert_eq!(
        engine.dialog_sweep,
        Some(Sweep::Due {
            mask: None,
            ms: 300,
            at: None
        }),
        "a plain 0.3 s crossfade, as the PC's EFFECT$"
    );
    let mut frames = 0;
    while engine.dialog_sweep.is_some() && frames < 30 {
        engine.step(&mut Ignore, &mut WithFile::default()).unwrap();
        frames += 1;
    }
    assert!(engine.dialog_sweep.is_none(), "the crossfade ends");
    engine.input(Input::Cancel, &mut Ignore).unwrap();
    assert!(engine.config.is_none());
    assert_eq!(
        engine.title.as_ref().map(TitleScreen::focus),
        Some(title::Button::Config)
    );
}

/// A finger held on the title is no reader's gesture: auto stays off for the story.
#[test]
fn a_touch_held_on_the_title_turns_no_auto_on() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.pad = engine::Pad::Vita;
    until_ready(&mut engine, &mut Title);
    engine
        .input(Input::Press { x: 5.0, y: 5.0 }, &mut Ignore)
        .unwrap();
    for _ in 0..40 {
        engine.step(&mut Ignore, &mut Title).unwrap();
    }
    assert!(!engine.auto.on);
}

/// PC main-13 `end` (`ma_13_13_ed`): the title's `<sound type='system' src='title'>` came 3,415 ms after `MALIE_END`,
/// its 0.5 s wipe, 1,887 ms of hold, the dialog's 1,026 ms opening, then `showTitle`. Ours starts the track at the
/// same step of the same path, not at the end.
#[test]
fn a_scenario_end_starts_the_titles_track_after_the_wipe_the_hold_and_the_opening() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    while engine.frame < SCENARIO_FRAME {
        engine.step(&mut Ignore, &mut Title).unwrap();
    }
    engine.audio.clear();
    let mut ended = None;
    let mut started = None;
    for _ in 0..SCENARIO_FRAME + 600 {
        engine.step(&mut Ignore, &mut Title).unwrap();
        let time = engine::frame_time(engine.frame - 1);
        if ended.is_none() && engine.audio.contains(&Audio::MusicStop { fade: 0.5 }) {
            ended = Some(time);
        }
        let title_track = engine.audio.iter().any(|audio| {
            matches!(audio, Audio::Music { src: Some(src), .. } if src.as_str() == title::MUSIC)
        });
        if ended.is_some() && title_track {
            started = Some(time);
            break;
        }
        engine.audio.clear();
    }
    let ended = ended.expect("the scenario ends");
    let started = started.expect("the title's track starts");
    let after = started - ended;
    assert!(
        (3_350_000..3_480_000).contains(&after),
        "the title's track starts {after} us after the end"
    );
}

/// A scenario's end switches the skip off, as the PC's does (`0x61e3c0` -> `0x61ffc0(0)`): the next New Game does not
/// run through the text read before.
#[test]
fn a_scenario_end_switches_the_skip_off() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    while engine.frame < SCENARIO_FRAME {
        engine.step(&mut Ignore, &mut Title).unwrap();
    }
    engine.skip.on = true;
    engine.audio.clear();
    let ended = |engine: &Engine<'_>| engine.audio.contains(&Audio::MusicStop { fade: 0.5 });
    while !ended(&engine) {
        assert!(engine.frame < 2 * SCENARIO_FRAME, "the scenario ends");
        engine.step(&mut Ignore, &mut Title).unwrap();
    }
    assert!(!engine.skip.on);
}

/// Loads that answer none until asked `ready_after` times, then the frame's SVG and a blank mask.
struct Slow {
    asked: Vec<String>,
    ready_after: usize,
}

impl Slow {
    fn ready(&mut self, name: &str) -> bool {
        self.asked.push(name.to_owned());
        self.asked.iter().filter(|asked| *asked == name).count() > self.ready_after
    }
}

impl Pictures for Slow {
    fn picture(&mut self, _: &str) -> Result<Option<Layer>, String> {
        Ok(None)
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Ok(self.ready(name).then_some(scene::Mask {
            texture: TextureId(9),
            size: [1, 1],
            aspect: format::tf::Aspect::Wide,
        }))
    }

    fn chara(&mut self, _: &str, _: &str, _: &str) -> Result<Option<Layer>, String> {
        Ok(None)
    }

    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        Ok(self
            .ready(path)
            .then(|| "<svg width='1280px' height='720px'/>".to_owned()))
    }
}

/// The boot waits for the window frame and both title masks, each asked for until it has loaded.
#[test]
fn boot_is_ready_once_the_window_frame_and_both_title_masks_have_loaded() {
    let mut slow = Slow {
        asked: Vec::new(),
        ready_after: 2,
    };
    let mut polls = 1;
    while !engine::boot_ready(&mut slow).unwrap() {
        polls += 1;
        assert!(polls < 10, "never ready");
    }
    assert_eq!(polls, 3);
    let mut names: Vec<&str> = slow.asked.iter().map(String::as_str).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(
        names,
        [
            "center1",
            "center2",
            engine::message_window::svg_path(engine::message_window::DEFAULT_FRAME).as_str()
        ]
    );
}

/// [`Title`] with `data3`'s title and the Story screen.
struct Stories;

impl Pictures for Stories {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        Title.picture(name)
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Title.mask(name)
    }

    fn chara(&mut self, name: &str, dress: &str, face: &str) -> Result<Option<Layer>, String> {
        Title.chara(name, dress, face)
    }

    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        let button = |id: &str, y: u32| {
            format!(
                "<g id='{id}_normal'><image x='524' y='{y}' width='232' height='44' xlink:href='./end_n.png'/></g>
                <ui:button tabstop='true' id='{id}_btn' x='527' y='{y}' width='226' height='41' off='#{id}_normal'/>"
            )
        };
        let body = match path {
            "screen/title.aa/title.svg" => {
                button("story", 560) + &button("extra", 610) + &button("end", 660)
            }
            "screen/story/story.svg" => "<image id='other01_n' x='48' y='84' width='228' height='568' xlink:href='./end_n.png'/>
                <image id='other02_n' x='288' y='84' width='228' height='568' xlink:href='./end_n.png'/>
                <ui:button tabstop='' id='back_btn' x='941' y='672' width='290' height='48' off='#n'/>"
                .to_owned(),
            _ => return Title.screen(path),
        };
        Ok(Some(format!(
            "<svg width='640px' height='360px'><g transform='scale(0.8)'>{body}</g></svg>"
        )))
    }

    fn screen_picture(&mut self, path: &str) -> Result<Option<Layer>, String> {
        let name = path.rsplit('/').next().unwrap_or(path);
        Title.screen_picture(&format!("screen/title/{name}"))
    }
}

fn tap_at(x: f32, y: f32) -> Input {
    Input::Tap {
        x: x * 0.75,
        y: y.mul_add(0.75, 2.0),
    }
}

fn with_stories<'a>(exec: &'a Exec, global: &[u8]) -> Engine<'a> {
    let mut engine = Engine::new(exec, Vec::new(), TextureId(0)).unwrap();
    engine.load_global(global).unwrap();
    engine.run.gallery.stories = engine::extra::stories("maliescenario,g_ex\nr_x,g_none\n");
    until_ready(&mut engine, &mut Stories);
    // New Game's first focus sounds as the title takes input.
    engine.step(&mut Ignore, &mut Stories).unwrap();
    engine.audio.clear();
    engine
}

/// With no flag set Story takes neither a tap nor the focus; Extra and End sit where `data3` puts them.
#[test]
fn story_is_greyed_until_a_flag_is_set() {
    let exec = exec();
    let mut engine = with_stories(&exec, &PROLOGUE_SEEN);
    let title = engine.title.as_ref().unwrap();
    assert!(!title.tab_stops().contains(&title::Button::Story));
    engine.input(tap_at(640.0, 580.0), &mut Ignore).unwrap();
    assert!(engine.story_screen.is_none() && engine.audio.is_empty());
    engine.input(tap_at(640.0, 680.0), &mut Ignore).unwrap();
    assert!(engine.yes_no.is_some(), "End at data3's place");
}

/// One flag opens the screen; a locked story plays `error`, an open one runs its label, and its end brings the title
/// back with nothing of the story on it.
#[test]
fn a_story_plays_from_its_label_and_ends_at_the_title() {
    let exec = exec();
    let mut engine = with_stories(&exec, &ROUTE_CLEARED);
    let stops = engine.title.as_ref().unwrap().tab_stops();
    assert_eq!(
        stops[3..],
        [
            title::Button::Config,
            title::Button::Story,
            title::Button::Extra,
            title::Button::End
        ]
    );
    let run_frames = |engine: &mut Engine, count: u32| {
        for _ in 0..count {
            engine.step(&mut Ignore, &mut Stories).unwrap();
        }
    };
    let open = tap_at(640.0, 580.0);
    engine.input(open, &mut Ignore).unwrap();
    run_frames(&mut engine, 40);
    assert_eq!(engine.audio, [], "silent, the title's track plays on");
    engine.input(tap_at(400.0, 300.0), &mut Ignore).unwrap();
    assert_eq!(engine.audio, [Audio::System(SystemSe::Error)]);
    engine.input(tap_at(1080.0, 690.0), &mut Ignore).unwrap();
    assert!(engine.story_screen.is_none(), "Back closes");
    run_frames(&mut engine, 40);
    assert_eq!(
        engine.title.as_ref().map(TitleScreen::focus),
        Some(title::Button::Story)
    );
    engine.input(Input::Confirm, &mut Ignore).unwrap();
    run_frames(&mut engine, 40);
    engine.audio.clear();
    engine.input(Input::Confirm, &mut Ignore).unwrap();
    assert_eq!(engine.audio.first(), Some(&Audio::System(SystemSe::Ok)));
    assert!(engine.title.is_none() && engine.story_screen.is_none());
    assert_eq!(engine.replaying, None, "a story saves and loads");
    let mut pages = Vec::new();
    let limit = engine.frame + 6 * SCENARIO_FRAME;
    while engine.title.is_none() {
        assert!(engine.frame < limit, "the story never ends");
        run_frames(&mut engine, 1);
        pages.push(engine.page.clone());
    }
    assert!(pages.contains(&vec![7]), "the label's message");
    assert!(engine.page.is_empty() && engine.story_screen.is_none());
    let stops = engine
        .audio
        .iter()
        .rposition(|audio| matches!(audio, Audio::MusicStop { .. }));
    assert!(stops.is_some(), "the story's music stops");
    assert_eq!(engine.run.missing, []);
}

/// A save inside a side story, loaded over the title, stands on the story's page and runs to the same end.
#[test]
fn a_save_inside_a_story_loads_from_the_title() {
    let exec = exec();
    let mut engine = with_stories(&exec, &ROUTE_CLEARED);
    engine.run.mode = engine::Mode::Play;
    engine.input(tap_at(640.0, 580.0), &mut Ignore).unwrap();
    for _ in 0..40 {
        engine.step(&mut Ignore, &mut Stories).unwrap();
    }
    engine.input(Input::Confirm, &mut Ignore).unwrap();
    let limit = engine.frame + 6 * SCENARIO_FRAME;
    while engine.save().is_err() {
        assert!(engine.frame < limit, "the story never takes a save");
        engine.step(&mut Ignore, &mut Stories).unwrap();
    }
    let save = engine.save().unwrap();
    let page = engine.page.clone();
    assert_ne!(page, []);

    let mut loaded = with_stories(&exec, &ROUTE_CLEARED);
    loaded.run.mode = engine::Mode::Play;
    loaded.load(save, &mut Stories).unwrap();
    assert!(loaded.title.is_none() && loaded.story_screen.is_none());
    assert_eq!(loaded.page, page);
    assert_eq!(loaded.replaying, None);
    let limit = loaded.frame + 6 * SCENARIO_FRAME;
    while loaded.title.is_none() {
        assert!(loaded.frame < limit, "the loaded story never ends");
        loaded.input(Input::Confirm, &mut Ignore).unwrap();
        loaded.step(&mut Ignore, &mut Stories).unwrap();
    }
    assert_eq!(loaded.page, []);
    assert_eq!(loaded.run.missing, []);
}

/// [`Title`] with `data3`'s own title under `title.aa`, and the folders its pictures were asked from.
#[derive(Default)]
struct Editions {
    asked: std::collections::BTreeSet<String>,
}

impl Pictures for Editions {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        Title.picture(name)
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Title.mask(name)
    }

    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        if path == "screen/title.aa/title.svg" {
            return Ok(Some(SVG.to_owned()));
        }
        Title.screen(path)
    }

    fn screen_picture(&mut self, path: &str) -> Result<Option<Layer>, String> {
        let (folder, name) = path.rsplit_once('/').unwrap();
        self.asked.insert(folder.to_owned());
        Title.screen_picture(&format!("screen/title/{name}"))
    }
}

/// The last route's flag brings `data3`'s title whole, from the logo on, and its input 1.2 s sooner than `data4`'s.
#[test]
fn the_title_is_data4s_until_the_last_route_is_cleared() {
    // The script's `g_ex` under the last route's name.
    let mut cleared = exec();
    let mut variables = cleared.variables.iter_mut();
    variables.find(|flag| flag.name == "g_ex").unwrap().name = "g_ru".to_owned();
    let mut last_route = ROUTE_CLEARED;
    let name = last_route
        .windows(4)
        .rposition(|at| at == b"e\0x\0")
        .unwrap();
    last_route[name] = b'r';
    last_route[name + 2] = b'u';
    let fabula = exec();
    for (exec, save, folder, ready) in [
        (&cleared, &PROLOGUE_SEEN[..], "screen/title", 8_200_000),
        (&fabula, &ROUTE_CLEARED[..], "screen/title", 8_200_000),
        (&cleared, &last_route[..], "screen/title.aa", 7_000_000),
    ] {
        let mut engine = Engine::new(exec, Vec::new(), TextureId(0)).unwrap();
        engine.load_global(save).unwrap();
        let mut pictures = Editions::default();
        until_ready(&mut engine, &mut pictures);
        let title = engine.title.as_ref().unwrap();
        assert!(!title.ready(SHOW_TITLE + ready - 1) && title.ready(SHOW_TITLE + ready));
        assert!(engine.audio.contains(&title_music()), "both play one track");
        engine.step(&mut Ignore, &mut pictures).unwrap();
        let folders: Vec<_> = pictures.asked.iter().map(String::as_str).collect();
        assert_eq!(folders, [folder]);
        assert_eq!(engine.run.missing, []);
    }
}

/// [`Title`] with a route dialog of plain boxes: `newgame`, the four routes in the file's order, then Close.
struct Routes;

const ROUTES: [(&str, f32); 4] = [("marie", 1.0), ("kasumi", 2.0), ("kei", 3.0), ("rea", 4.0)];

impl Pictures for Routes {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        Title.picture(name)
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Title.mask(name)
    }

    fn chara(&mut self, name: &str, dress: &str, face: &str) -> Result<Option<Layer>, String> {
        Title.chara(name, dress, face)
    }

    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        if path != "screen/route/route.svg" {
            return Title.screen(path);
        }
        let ids = [
            "newgame_chk",
            "marie_chk",
            "kasumi_chk",
            "kei_chk",
            "rea_chk",
            "close_btn",
        ];
        let boxes: Vec<String> = (0..)
            .zip(ids)
            .map(|(place, id)| {
                let stop = if id == "close_btn" { "" } else { "true" };
                format!("<ui:button tabstop='{stop}' id='{id}' x='{}' y='0' width='100' height='100' on='#n' off='#n'/>", place * 100)
            })
            .collect();
        Ok(Some(format!(
            "<svg width='640px' height='360px'><g transform='scale(0.8)'>{}</g></svg>",
            boxes.concat()
        )))
    }

    fn screen_picture(&mut self, path: &str) -> Result<Option<Layer>, String> {
        Title.screen_picture(path)
    }
}

/// The title's script with the splice's `route` and `g_ma`, and a title that takes input with `flags` set.
fn with_routes<'a>(exec: &'a Exec, flags: &[&str]) -> Engine<'a> {
    let mut save = u32::try_from(flags.len()).unwrap().to_le_bytes().to_vec();
    for flag in flags {
        let name: Vec<u8> = flag
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect();
        save.extend((0x8000_0000 | u32::try_from(name.len()).unwrap()).to_le_bytes());
        save.extend(name);
        save.extend([4, 0, 0, 0, 1, 0, 0, 0]);
    }
    let mut engine = Engine::new(exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = engine::Mode::Play;
    engine.load_global(&save).unwrap();
    until_ready(&mut engine, &mut Routes);
    engine.step(&mut Ignore, &mut Routes).unwrap();
    engine.audio.clear();
    engine
}

fn route_exec() -> Exec {
    let mut exec = exec();
    for (name, class, address) in [("route", 0, 16), ("g_ma", 3, 20)] {
        let mut variable = exec.variables[0].clone();
        name.clone_into(&mut variable.name);
        variable.class = class;
        variable.address = address;
        exec.variables.push(variable);
    }
    exec.memory_size = 24;
    exec
}

fn route_of(engine: &Engine<'_>) -> Vec<u8> {
    let variables = engine.variables();
    let route = variables.into_iter().find(|(name, ..)| name == "route");
    route.unwrap().2
}

#[test]
fn new_game_starts_at_once_while_no_route_is_open() {
    let exec = route_exec();
    let mut engine = with_routes(&exec, &["g_pro"]);
    engine.input(Input::Confirm, &mut Ignore).unwrap();
    assert!(engine.title.is_none() && engine.route_screen.is_none());
}

#[test]
fn the_route_dialog_lights_what_the_locks_leave_open_and_starts_the_pick() {
    let exec = route_exec();
    for (flags, open) in [
        (&["g_pro", "g_ex"][..], 3),
        (&["g_pro", "g_ex", "g_ma"][..], 4),
    ] {
        for (value, (name, place)) in [1, 2, 3, 4].into_iter().zip(ROUTES) {
            let mut engine = with_routes(&exec, flags);
            engine.input(Input::Confirm, &mut Ignore).unwrap();
            for _ in 0..40 {
                engine.step(&mut Ignore, &mut Routes).unwrap();
            }
            assert_eq!(engine.audio, [], "silent");
            let (_, targets) = engine.tap_targets();
            assert_eq!(targets.len(), 2 + open, "New Game, the open routes, Close");
            engine
                .input(tap_at(place.mul_add(100.0, 50.0), 50.0), &mut Ignore)
                .unwrap();
            let lit = targets.iter().any(|(id, _)| *id == format!("{name}_chk"));
            assert_eq!(engine.title.is_none(), lit, "{name}");
            if !lit {
                engine.input(Input::Back, &mut Ignore).unwrap();
                assert_eq!(
                    engine.audio,
                    [Audio::System(SystemSe::Focus)],
                    "wraps past it"
                );
                engine.input(Input::Cancel, &mut Ignore).unwrap();
                assert!(engine.route_screen.is_none() && engine.title.is_some());
                continue;
            }
            assert_eq!(route_of(&engine), u32::to_le_bytes(value));
            let limit = engine.frame + 6 * SCENARIO_FRAME;
            while engine.save().is_err() {
                assert!(engine.frame < limit, "{name} never takes a save");
                engine.step(&mut Ignore, &mut Routes).unwrap();
            }
            let save = engine.save().unwrap();
            let mut loaded = with_routes(&exec, flags);
            assert_eq!(route_of(&loaded), [0; 4]);
            loaded.load(save, &mut Routes).unwrap();
            assert_eq!(route_of(&loaded), u32::to_le_bytes(value));
            assert_eq!(loaded.page, engine.page);
        }
    }
}
