//! The scenario's first page: no message wait precedes it, so the lookahead runs when the title dialog starts the
//! scenario, and the platform can rasterise the page's glyphs before it shows.

use engine::{Engine, MaskError, Pictures};
use format::exec::{Exec, Function, Label, Variable};
use gfx::TextureId;
use scene::Layer;
use scene::page::Shown;
use scene::story::{SHORT, Style};
use scene::text::Align;
use trace::{Event, Sink};

const OPEN_DIALOG: u8 = 0;
const SEND_MESSAGE: u8 = 1;
const FIRST_MESSAGE: u32 = 7;

struct NoPictures;

impl Pictures for NoPictures {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        Err(format!("no picture {name}"))
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Err(MaskError::Failed(format!("no mask {name}")))
    }

    fn chara(&mut self, name: &str, _: &str, _: &str) -> Result<Option<Layer>, String> {
        Err(format!("no character {name}"))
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
    call(&mut code, SEND_MESSAGE, &[0, 224, 0, FIRST_MESSAGE]);
    call(&mut code, SEND_MESSAGE, &[0, 221]);
    code.push(0x05);
    let function = |name: &str, id: u8| Function {
        name: name.into(),
        id: id.into(),
        offset: 0,
    };
    Exec {
        // `title.nut` sets `f` before the scenario starts.
        variables: vec![Variable {
            name: "f".into(),
            class: 0,
            address: 0,
            size: 4,
            convention: 0,
        }],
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
fn the_title_dialog_looks_ahead_to_the_first_page() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();

    engine.step(&mut Ignore, &mut NoPictures).unwrap();

    assert_eq!(engine.page, []);
    assert_eq!(
        engine.ahead.pages,
        [Shown {
            messages: vec![FIRST_MESSAGE],
            column: SHORT,
            style: Style::new(None),
            align: Align::TOP,
            name: None,
        }]
    );
}
