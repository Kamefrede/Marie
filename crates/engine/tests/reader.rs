//! Play mode: the reader's advance (Confirm or a tap) resumes a key wait whose page shows whole, and the pad's cursor and confirm answer a choice.

use engine::{Engine, Input, MaskError, Mode, Pictures};
use format::exec::{Exec, Function, Label};
use gfx::TextureId;
use scene::Layer;
use trace::{Event, Sink};

const SEND_MESSAGE: u8 = 0;
const GET_RESULT: u8 = 1;
const ENABLED: u32 = 0x1_0000;

struct NoPictures;

impl Pictures for NoPictures {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        Err(format!("no picture {name}"))
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Err(MaskError::Failed(format!("no mask {name}")))
    }
}

/// The picks the script was handed.
#[derive(Default)]
struct Picks(Vec<(u32, u32)>);

impl Sink for Picks {
    fn event(&mut self, event: &Event<'_>) {
        if let Event::Choice { count, picked } = event {
            self.0.push((*count, *picked));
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

/// `main` appends message 7 and waits for a key, then offers three options with the middle one hidden, then appends
/// message 8 and waits again.
fn exec() -> Exec {
    let mut code = Vec::new();
    call(&mut code, SEND_MESSAGE, &[0, 224, 0, 7]);
    call(&mut code, SEND_MESSAGE, &[0, 221]);
    call(&mut code, SEND_MESSAGE, &[0, 115]);
    call(&mut code, SEND_MESSAGE, &[0, 116, ENABLED]);
    call(&mut code, SEND_MESSAGE, &[0, 116, 1]);
    call(&mut code, SEND_MESSAGE, &[0, 116, ENABLED | 2]);
    call(&mut code, SEND_MESSAGE, &[0, 117]);
    call(&mut code, GET_RESULT, &[]);
    call(&mut code, SEND_MESSAGE, &[0, 224, 0, 8]);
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
            function("FrameLayer_SendMessage", SEND_MESSAGE),
            function("System_GetResult", GET_RESULT),
        ],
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

fn steps(engine: &mut Engine<'_>, picks: &mut Picks, frames: u32) {
    for _ in 0..frames {
        engine.step(picks, &mut NoPictures).unwrap();
    }
}

#[test]
fn play_mode_holds_a_key_wait_until_the_reader_advances_and_the_cursor_picks() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = Mode::Play;
    let mut picks = Picks::default();

    steps(&mut engine, &mut picks, 10);
    assert_eq!(engine.page, [7]);
    assert_eq!(engine.choice(), None, "the key wait holds");

    engine
        .input(Input::Hover { x: 0.0, y: 0.0 }, &mut picks)
        .unwrap();
    engine.input(Input::Forward, &mut picks).unwrap();
    steps(&mut engine, &mut picks, 3);
    assert_eq!(engine.choice(), None, "only an advance resumes it");

    engine
        .input(Input::Tap { x: 0.0, y: 0.0 }, &mut picks)
        .unwrap();
    steps(&mut engine, &mut picks, 3);
    assert_eq!(
        engine.choice(),
        Some([0, 2].as_slice()),
        "the hidden option is not offered"
    );

    assert_eq!(engine.choice_focus, None, "no option is focused at show");
    engine.input(Input::Confirm, &mut picks).unwrap();
    assert!(
        picks.0.is_empty(),
        "Confirm with nothing focused picks nothing"
    );
    engine.input(Input::Back, &mut picks).unwrap();
    assert_eq!(
        engine.choice_focus,
        Some(1),
        "the first Back focuses the last option"
    );
    engine.input(Input::Forward, &mut picks).unwrap();
    assert_eq!(
        engine.choice_focus,
        Some(0),
        "the cursor wraps past the last option"
    );
    engine.input(Input::Back, &mut picks).unwrap();
    assert_eq!(
        engine.choice_focus,
        Some(1),
        "the cursor wraps past the first option"
    );
    engine.input(Input::Confirm, &mut picks).unwrap();
    assert_eq!(picks.0, [(3, 2)]);
    steps(&mut engine, &mut picks, 15);
    assert_eq!(engine.page, [7], "the options' fade out holds the script");
    steps(&mut engine, &mut picks, 1);
    assert_eq!(engine.page, [7, 8]);
}

#[test]
fn compare_mode_resumes_a_key_wait_on_the_next_frame() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    let mut picks = Picks::default();

    steps(&mut engine, &mut picks, 3);
    assert_eq!(engine.choice(), Some([0, 2].as_slice()));
}
