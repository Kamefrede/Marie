//! Message 173 sets where the window places its text block, through the PC's position table, for every page until
//! the next message 173.

use engine::{Engine, MaskError, Pictures};
use format::exec::{Exec, Function, Label};
use gfx::TextureId;
use scene::Layer;
use scene::text::{Align, Boxes, MESSAGE};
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

/// `main`: message 173 centres the block, message 0 joins the page, a key wait, `_ms_clear`, message 173 puts the
/// block at the top again, message 0, a key wait, the end.
fn exec() -> Exec {
    let mut code = Vec::new();
    send(&mut code, &[0, 173, 1, 0]);
    send(&mut code, &[0, 224, 0, 0]);
    send(&mut code, &[0, 221]);
    send(&mut code, &[0, 222]);
    send(&mut code, &[0, 173, 0, 0]);
    send(&mut code, &[0, 224, 0, 0]);
    send(&mut code, &[0, 221]);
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
        message_index: std::iter::once(0..2).collect(),
        messages: vec![b'x', 0],
    }
}

#[test]
fn message_173_places_the_pages_after_it_until_the_next_one() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();

    engine.step(&mut Ignore, &mut NoPictures).unwrap();
    assert_eq!(engine.page, [0]);
    assert_eq!(engine.align, Align::from_flags(0x10));

    engine.step(&mut Ignore, &mut NoPictures).unwrap();
    assert_eq!(engine.pages, [(vec![0], Align::from_flags(0x10), NOVEL)]);
    assert_eq!(engine.page, [0]);
    assert_eq!(engine.align, Align::TOP);
    assert!(engine.natives.unknown.is_empty());
}
