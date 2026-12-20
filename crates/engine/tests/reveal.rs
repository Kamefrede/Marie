//! A page reveals one segment per `_ms_out`, up to its next click pause, at 25 ms per glyph slot, once the window's
//! 0.3 s show has run. A key wait resumes one frame after the segment shows whole, and a click during the reveal shows
//! it whole at once, as on the PC.

use engine::{Engine, Input, MaskError, Mode, Pictures};
use format::exec::{Exec, Function, Label};
use gfx::TextureId;
use scene::Layer;
use scene::text::{Align, Boxes, MESSAGE, Reveal};
use trace::{Event, Sink};

/// The boxes text lays out in when no frame SVG was read: the `novel` message box.
const NOVEL: Boxes = Boxes {
    message: MESSAGE,
    name: None,
};

struct NoPictures;

impl Pictures for NoPictures {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        Err(format!("no picture {name}"))
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Err(MaskError::Failed(format!("no mask {name}")))
    }
}

struct Ignore;

impl Sink for Ignore {
    fn event(&mut self, _: &Event<'_>) {}
}

fn send(code: &mut Vec<u8>, args: &[u32]) {
    // The VM's stack grows down, so the last argument is pushed first.
    for arg in args.iter().rev() {
        code.push(0x0D);
        code.extend(arg.to_le_bytes());
    }
    code.extend([0x04, 0, u8::try_from(args.len()).unwrap(), 0x0E]);
}

/// `main`: message 0 (4 glyphs, a click pause, 6 glyphs) joins the page; `_ms_out` and a key wait, twice; `_ms_clear`.
fn exec() -> Exec {
    let mut text: Vec<u16> = "xxxx".encode_utf16().collect();
    text.extend([0x07, 0x06]);
    text.extend("yyyyyy\0".encode_utf16());
    let messages: Vec<u8> = text.iter().flat_map(|unit| unit.to_le_bytes()).collect();
    let mut code = Vec::new();
    send(&mut code, &[0, 224, 0, 0]);
    send(&mut code, &[0, 223]);
    send(&mut code, &[0, 221]);
    send(&mut code, &[0, 223]);
    send(&mut code, &[0, 221]);
    send(&mut code, &[0, 222]);
    code.push(0x05);
    Exec {
        variables: Vec::new(),
        memory_size: 16,
        functions: vec![Function {
            name: "FrameLayer_SendMessage".into(),
            id: 0,
            offset: 0,
        }],
        labels: vec![Label {
            name: "main".into(),
            offset: 0,
        }],
        data: Vec::new(),
        code,
        message_index: std::iter::once(0..u32::try_from(messages.len()).unwrap()).collect(),
        messages,
    }
}

/// Steps until the page clears; returns the frame that cleared it.
fn frame_cleared(engine: &mut Engine<'_>) -> u64 {
    while engine.pages.is_empty() {
        assert!(engine.frame < 100, "the page never clears");
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
    }
    engine.frame - 1
}

#[test]
fn a_page_reveals_up_to_each_click_pause_and_a_click_completes_the_segment() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();

    engine.step(&mut Ignore, &mut NoPictures).unwrap();
    let first = engine.reveal();
    assert_eq!(
        (first.from, first.to),
        (0, 4),
        "the first segment ends at the click pause"
    );
    assert!(first.progress.abs() < f32::EPSILON);

    // The window's 0.3 s show holds the reveal: nothing shows through frame 9 (300 ms), the first glyph on frame 10.
    for _ in 1..=9 {
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
        assert!(engine.reveal().progress.abs() < f32::EPSILON);
    }
    engine.step(&mut Ignore, &mut NoPictures).unwrap();
    assert!(engine.reveal().progress > 0.0);

    // Frame 11 (367 ms) is inside the first segment's 125 ms reveal from 300 ms: the click shows it whole on that frame.
    engine.input(Input::Confirm, &mut Ignore).unwrap();
    engine.step(&mut Ignore, &mut NoPictures).unwrap();
    assert_eq!(
        engine.reveal(),
        Reveal {
            from: 0,
            to: 4,
            progress: 1.0
        }
    );

    // The next segment starts on frame 12 (400 ms) instead of frame 14, the frame after the reveal ends at 425 ms.
    // The window is shown already, so nothing holds it.
    engine.step(&mut Ignore, &mut NoPictures).unwrap();
    assert_eq!(
        engine.reveal(),
        Reveal {
            from: 4,
            to: 10,
            progress: 0.0
        }
    );

    // Unclicked, the second segment's 175 ms reveal ends at 575 ms, shown whole on frame 18; the advance comes on 19.
    assert_eq!(frame_cleared(&mut engine), 19);
    assert_eq!(engine.pages, [(vec![0], Align::Top, NOVEL)]);
    assert!(engine.natives.unknown.is_empty());
}

#[test]
fn in_play_mode_a_click_during_a_reveal_completes_it_and_the_next_one_advances() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.mode = Mode::Play;

    engine.step(&mut Ignore, &mut NoPictures).unwrap();
    engine.step(&mut Ignore, &mut NoPictures).unwrap();
    engine.input(Input::Confirm, &mut Ignore).unwrap();
    for _ in 0..10 {
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
    }
    assert_eq!(
        engine.reveal(),
        Reveal {
            from: 0,
            to: 4,
            progress: 1.0
        },
        "the click shows the segment whole and the key wait holds"
    );

    engine.input(Input::Confirm, &mut Ignore).unwrap();
    engine.step(&mut Ignore, &mut NoPictures).unwrap();
    assert_eq!(
        engine.reveal(),
        Reveal {
            from: 4,
            to: 10,
            progress: 0.0
        },
        "the next click advances"
    );

    engine.step(&mut Ignore, &mut NoPictures).unwrap();
    engine
        .input(Input::Tap { x: 0.0, y: 0.0 }, &mut Ignore)
        .unwrap();
    engine.step(&mut Ignore, &mut NoPictures).unwrap();
    assert_eq!(
        (engine.reveal().to, engine.reveal().progress),
        (10, 1.0),
        "a tap completes the reveal too"
    );
    assert!(engine.pages.is_empty(), "and the key wait holds");

    engine
        .input(Input::Tap { x: 0.0, y: 0.0 }, &mut Ignore)
        .unwrap();
    engine.step(&mut Ignore, &mut NoPictures).unwrap();
    assert_eq!(engine.pages, [(vec![0], Align::Top, NOVEL)]);
}

/// Measured under Wine (click-in-fade, 10 of 10): a click during the window's 0.3 s show fade neither cuts the fade
/// nor shows text inside it; the segment shows whole on the frame the fade ends, and the key wait still holds.
#[test]
fn a_click_during_the_window_show_fade_shows_the_segment_whole_when_the_fade_ends() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.mode = Mode::Play;

    engine.step(&mut Ignore, &mut NoPictures).unwrap();
    engine.step(&mut Ignore, &mut NoPictures).unwrap();
    engine.input(Input::Confirm, &mut Ignore).unwrap();
    for _ in 2..9 {
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
        assert!(
            engine.reveal().progress.abs() < f32::EPSILON,
            "nothing shows while the window fades in"
        );
    }

    // The tenth step draws 300 ms, where the fade ends: the PC's text_range and a whole text_fade on one frame.
    engine.step(&mut Ignore, &mut NoPictures).unwrap();
    let whole = Reveal {
        from: 0,
        to: 4,
        progress: 1.0,
    };
    assert_eq!(engine.reveal(), whole, "whole on the frame the fade ends");

    for _ in 0..30 {
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
    }
    assert_eq!(engine.reveal(), whole, "the key wait holds");
}
