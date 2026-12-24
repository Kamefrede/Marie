//! The message frame's `close_btn` (both `screen/messageframe` SVGs: 1016,679, 70x41 in their `scale(0.8)` group, its
//! `close_o` image at 1024,692, 56x28, as the `.dzi` is). A
//! move onto it plays `mouseover` and fades `close_o` in; a click on it at the page wait turns the page and hides the
//! window at the next `_ms_out` with `check` (reader-4 `hide4`).

use std::sync::Arc;

use engine::{Audio, Engine, Input, MaskError, Mode, Pictures, SystemSe};
use format::exec::{Exec, Function, Label};
use gfx::{Blend, TextureId};
use scene::{Content, Layer, Tile, Tween};
use trace::{Event, Sink};

const CLOSE_N: u32 = 1;
const CLOSE_O: u32 = 2;
/// The button's middle in display px: 1051,699.5 SVG px at 0.8 and 960/1024, 2 px down.
const ON_CLOSE: Input = Input::Tap {
    x: 788.25,
    y: 526.6,
};

struct Frame;

impl Pictures for Frame {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        Err(format!("no picture {name}"))
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Err(MaskError::Failed(format!("no mask {name}")))
    }

    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        if path != "screen/messageframe/normal.svg" {
            return Err(format!("no screen {path}"));
        }
        Ok(Some(
            "<svg width='640px' height='360px'><g transform='scale(0.8)'>
            <ui:custom id='message' x='203' y='485' width='868' height='160'/>
            <defs>
            <image id='close_n' x='1016' y='679' width='70' height='41' xlink:href='./close_n.png'/>
            <image id='close_o' x='1024' y='692' width='56' height='28' xlink:href='./close_o.png'/>
            <g id='close_normal'><use xlink:href='#close_n'/></g>
            <g id='close_over'><use xlink:href='#close_n'/><use xlink:href='#close_o'>
            <animate attributeName='opacity' begin='0' dur='0.2' keyTimes='0;1' values='0;1' fill='freeze'/>
            </use></g>
            </defs>
            <ui:button tabstop='false' id='close_btn' x='1016' y='679' width='70' height='41' off='#close_normal'
             off_over='#close_over'/>
            </g></svg>"
                .to_owned(),
        ))
    }

    fn screen_picture(&mut self, path: &str) -> Result<Option<Layer>, String> {
        let texture = match path {
            "screen/messageframe/close_n.dzi" => CLOSE_N,
            "screen/messageframe/close_o.dzi" => CLOSE_O,
            _ => return Err(format!("no screen picture {path}")),
        };
        Ok(Some(Layer {
            content: Content::Picture(vec![Tile {
                texture: TextureId(texture),
                x: 0,
                y: 0,
                width: 56,
                height: 28,
                shown: [56, 28],
                border: 0,
            }]),
            scale: [1.0 / 56.0; 2],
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

/// `main`: message 0 joins the page, `_ms_out`, a click pause, `_ms_out` again, a click pause, the end.
fn exec() -> Exec {
    exec_of("Hi")
}

/// [`exec`] with `text` as its message.
fn exec_of(text: &str) -> Exec {
    let mut code = Vec::new();
    code.extend([0x0F, 0x0F, 0x11, 224, 0x0F, 0x04, 1, 4, 0x0E]);
    for _ in 0..2 {
        code.extend([0x11, 223, 0x0F, 0x04, 1, 2, 0x0E]);
        code.extend([0x11, 221, 0x0F, 0x04, 1, 2, 0x0E]);
    }
    code.push(0x05);
    let message: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let message_len = u32::try_from(message.len()).unwrap();
    Exec {
        variables: Vec::new(),
        memory_size: 16,
        functions: vec![
            Function {
                name: "tag".into(),
                id: 0,
                offset: 0,
            },
            Function {
                name: "FrameLayer_SendMessage".into(),
                id: 1,
                offset: 0,
            },
        ],
        labels: vec![Label {
            name: "main".into(),
            offset: 0,
        }],
        data: Vec::new(),
        code,
        message_index: std::iter::once(0..message_len).collect(),
        messages: message,
    }
}

/// `close_o`'s opacity in the drawn frame, `None` while it is not drawn.
fn close_o(engine: &Engine<'_>) -> Option<f32> {
    engine
        .scene
        .window
        .iter()
        .find_map(|layer| match &layer.content {
            Content::Picture(tiles) if tiles[0].texture == TextureId(CLOSE_O) => {
                Some(layer.opacity.to)
            }
            _ => None,
        })
}

/// `close_o`'s drawn rect in display px: left, top, width, height.
fn close_o_rect(engine: &Engine<'_>) -> Option<[f32; 4]> {
    engine
        .scene
        .window
        .iter()
        .find_map(|layer| match &layer.content {
            Content::Picture(tiles) if tiles[0].texture == TextureId(CLOSE_O) => Some([
                layer.offset[0],
                layer.offset[1],
                layer.scale[0] * 56.0,
                layer.scale[1] * 28.0,
            ]),
            _ => None,
        })
}

fn steps(engine: &mut Engine<'_>, frames: usize) {
    for _ in 0..frames {
        engine.step(&mut Ignore, &mut Frame).unwrap();
    }
}

fn at_page_wait(exec: &Exec) -> Engine<'_> {
    let mut engine = Engine::new(exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = Mode::Play;
    steps(&mut engine, 40);
    assert!(engine.message_window.shown());
    engine
}

#[test]
fn a_move_onto_the_close_button_plays_mouseover_and_fades_close_o_in() {
    let exec = exec();
    let mut engine = at_page_wait(&exec);
    assert_eq!(close_o(&engine), None, "at rest close_o is not drawn");
    engine
        .input(Input::Hover { x: 400.0, y: 300.0 }, &mut Ignore)
        .unwrap();
    assert!(engine.audio.is_empty(), "off the button");
    let Input::Tap { x, y } = ON_CLOSE else {
        unreachable!()
    };
    engine.input(Input::Hover { x, y }, &mut Ignore).unwrap();
    assert_eq!(engine.audio, [Audio::System(SystemSe::Mouseover)]);
    steps(&mut engine, 2);
    let early = close_o(&engine).expect("close_o drawn once over");
    assert!(early < 0.7, "fading in: {early}");
    steps(&mut engine, 10);
    assert_eq!(
        close_o(&engine),
        Some(0.7),
        "0.2 s on, at the frame's opacity"
    );
    engine.audio.clear();
    engine
        .input(Input::Hover { x: x + 1.0, y }, &mut Ignore)
        .unwrap();
    assert!(engine.audio.is_empty(), "a move on the button is silent");
    engine
        .input(Input::Hover { x: 400.0, y: 300.0 }, &mut Ignore)
        .unwrap();
    steps(&mut engine, 2);
    assert_eq!(close_o(&engine), None, "off again, at rest");
}

#[test]
fn a_click_on_the_close_button_turns_the_page_and_hides_at_the_next_segment() {
    let exec = exec();
    let mut engine = at_page_wait(&exec);
    engine.audio.clear();
    engine.input(ON_CLOSE, &mut Ignore).unwrap();
    assert!(engine.audio.is_empty(), "nothing hides yet");
    steps(&mut engine, 40);
    assert_eq!(
        engine.audio,
        [Audio::System(SystemSe::Check)],
        "check at the next `_ms_out`"
    );
    assert!(!engine.message_window.shown(), "hidden");
}

/// At a cut inside a segment the button turns to the page's next screen, which it hides: the script stands.
#[test]
fn a_click_on_the_close_button_at_a_screens_cut_hides_the_next_screen() {
    let exec = exec_of(&"The jolly fjord keeps going by. ".repeat(12));
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = Mode::Play;
    let literata: &[u8] = include_bytes!("../../glyph/fonts/Literata-24.ttf");
    engine.run.fonts = Some(scene::story::Fonts::new(literata, Arc::new([])).unwrap());
    steps(&mut engine, 300);
    assert_eq!(engine.reveal().progress.to_bits(), 1.0f32.to_bits());
    let first = engine.screen().expect("the page is split");
    engine.audio.clear();

    engine.input(ON_CLOSE, &mut Ignore).unwrap();
    steps(&mut engine, 40);

    assert_eq!(engine.audio, [Audio::System(SystemSe::Check)]);
    assert!(!engine.message_window.shown(), "hidden");
    let second = engine.screen().expect("the page is split");
    assert_eq!(second.start, first.end);

    engine.input(Input::Confirm, &mut Ignore).unwrap();
    steps(&mut engine, 40);
    assert!(engine.message_window.shown(), "a click brings it back");
    assert_eq!(engine.screen(), Some(second), "on the same screen");
}

/// Any press stops a running skip and does nothing more, the close button's click too.
#[test]
fn a_click_on_the_close_button_under_skip_only_stops_the_skip() {
    let exec = exec();
    let mut engine = at_page_wait(&exec);
    engine.audio.clear();
    engine.skip.on = true;
    engine.input(ON_CLOSE, &mut Ignore).unwrap();
    assert!(!engine.skip.on);
    steps(&mut engine, 40);
    assert!(engine.message_window.shown(), "no hide was held");
}

/// `close_o` draws where the PC's draw list has it (reader-4 `hide4`, frame 4138: the quad 1024,692 to 1080,720 on the
/// 1280x720 back buffer), at 0.75 to the display and 2 px down: 0 px apart.
#[test]
fn close_o_draws_at_the_pcs_place() {
    let exec = exec();
    let mut engine = at_page_wait(&exec);
    let Input::Tap { x, y } = ON_CLOSE else {
        unreachable!()
    };
    engine.input(Input::Hover { x, y }, &mut Ignore).unwrap();
    steps(&mut engine, 12);
    let pc: [f32; 4] = [1024.0, 692.0, 56.0, 28.0];
    let expected = [
        pc[0] * 0.75,
        pc[1].mul_add(0.75, 2.0),
        pc[2] * 0.75,
        pc[3] * 0.75,
    ];
    let drawn = close_o_rect(&engine).expect("close_o drawn once over");
    for (ours, pc) in drawn.iter().zip(expected) {
        assert!((ours - pc).abs() < 0.01, "{drawn:?} against {expected:?}");
    }
}
