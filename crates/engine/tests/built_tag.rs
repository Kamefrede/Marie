//! Messages 230, 231 and 232 build a tag a piece at a time and run it, as the PC does (`0x64af30`): the script uses them
//! for `<novel enable='false'>` and `<novel enable='true'>`, which change nothing on the PC's screen.

use engine::{Engine, MaskError, Pictures};
use format::exec::{Exec, Function, Label};
use gfx::TextureId;
use scene::Layer;
use trace::{Event, Sink};
use vm::DATA_BASE;

struct NoPictures;

impl Pictures for NoPictures {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        Err(format!("no picture {name}"))
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Err(MaskError::Failed(format!("no mask {name}")))
    }
}

#[derive(Default)]
struct Tags(Vec<String>);

impl Sink for Tags {
    fn event(&mut self, event: &Event<'_>) {
        if let Event::Tag { name, attrs } = event {
            let attrs: Vec<String> = attrs
                .iter()
                .map(|(key, value)| format!("{key}={value}"))
                .collect();
            self.0.push(format!("{name} {}", attrs.join(" ")));
        }
    }
}

fn send(code: &mut Vec<u8>, args: &[u32]) {
    // The VM's stack grows down, so the last argument is pushed first.
    for arg in args.iter().rev() {
        code.push(0x0D);
        code.extend(arg.to_le_bytes());
    }
    code.extend([0x04, 0, u8::try_from(args.len()).unwrap(), 0x0E]);
}

/// `main`: `<novel enable='false'>`, `<novel enable='true'>`, a key wait, the end.
fn exec() -> Exec {
    let mut data = Vec::new();
    let mut string = |text: &str| {
        let at = DATA_BASE + u32::try_from(data.len()).unwrap();
        data.extend(text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
        at
    };
    let (novel, enable, off, on) = (
        string("novel"),
        string("enable"),
        string("false"),
        string("true"),
    );
    let mut code = Vec::new();
    for value in [off, on] {
        send(&mut code, &[0, 230, novel, 0]);
        send(&mut code, &[0, 231, enable, value]);
        send(&mut code, &[0, 232, 0, 0]);
    }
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
        data,
        code,
        message_index: Vec::new(),
        messages: Vec::new(),
    }
}

#[test]
fn messages_230_to_232_run_the_novel_tag_they_build_and_it_changes_nothing() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    let mut tags = Tags::default();

    engine.step(&mut tags, &mut NoPictures).unwrap();

    assert_eq!(tags.0, ["novel enable=false", "novel enable=true"]);
    assert!(
        engine.natives.unknown.is_empty(),
        "{:?}",
        engine.natives.unknown
    );
}
