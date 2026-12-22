//! A choice end to end: the script holds at an open choice until the player's pick reaches [`Engine::answer`], then
//! takes the picked branch. A disabled option or a pick with no choice open is refused.

use engine::{Engine, MaskError, Pictures};
use format::exec::{Exec, Function, Label};
use gfx::TextureId;
use scene::Layer;
use trace::{Event, Sink};

const SEND_MESSAGE: u8 = 1;
const GET_RESULT: u8 = 2;
const OPTION_ENABLED: u32 = 0x1_0000;

struct None_;

impl Pictures for None_ {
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

#[derive(Default)]
struct Log(Vec<String>);

impl Sink for Log {
    fn event(&mut self, event: &Event<'_>) {
        match event {
            Event::Tag { name, .. } => self.0.push(format!("tag {name}")),
            Event::Choice { count, picked } => self.0.push(format!("choice {picked} of {count}")),
            _ => {}
        }
    }
}

/// `FrameLayer_SendMessage(0, code, word)`: arguments are pushed last first.
fn send(code: &mut Vec<u8>, message: u8, word: u32) {
    code.push(0x0D);
    code.extend(word.to_le_bytes());
    code.extend([0x11, message, 0x0F, 0x04, SEND_MESSAGE, 3, 0x0E]);
}

/// `FrameLayer_SendMessage(0, 116, word, text)`: an option with its text as a data string.
fn option(code: &mut Vec<u8>, data: &mut Vec<u8>, word: u32, text: &str) {
    let offset = u32::try_from(data.len()).unwrap() + vm::DATA_BASE;
    data.extend(text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
    code.push(0x0D);
    code.extend(offset.to_le_bytes());
    code.push(0x0D);
    code.extend(word.to_le_bytes());
    code.extend([0x11, 116, 0x0F, 0x04, SEND_MESSAGE, 4, 0x0E]);
}

fn tag(code: &mut Vec<u8>, data: &mut Vec<u8>, text: &str) {
    let offset = u16::try_from(data.len()).unwrap();
    data.extend(text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
    code.push(0x0A);
    code.extend(offset.to_le_bytes());
    code.extend([0x04, 0, 1, 0x0E]);
}

/// `main`: a three-option choice whose first option is disabled, then `<one>` when option 1 is picked and `<two>`
/// otherwise.
fn exec() -> Exec {
    let mut code = Vec::new();
    let mut data = Vec::new();
    send(&mut code, 115, 0);
    for (word, text) in [
        (0, "a"),
        (OPTION_ENABLED | 1, "b"),
        (OPTION_ENABLED | 2, "c"),
    ] {
        option(&mut code, &mut data, word, text);
    }
    send(&mut code, 117, 0);
    code.extend([0x04, GET_RESULT, 0, 0x11, 1, 0x15, 0x02]);
    let jump = code.len();
    code.extend([0; 4]);
    tag(&mut code, &mut data, "<two>");
    code.push(0x05);
    let one = u32::try_from(code.len()).unwrap();
    code[jump..jump + 4].copy_from_slice(&one.to_le_bytes());
    tag(&mut code, &mut data, "<one>");
    code.push(0x05);
    let function = |name: &str, id| Function {
        name: name.into(),
        id,
        offset: 0,
    };
    Exec {
        variables: Vec::new(),
        memory_size: 16,
        functions: vec![
            function("tag", 0),
            function("FrameLayer_SendMessage", SEND_MESSAGE.into()),
            function("System_GetResult", GET_RESULT.into()),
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

fn run_to_end(engine: &mut Engine<'_>, log: &mut Log) {
    while engine.end.is_none() {
        engine.step(log, &mut None_).unwrap();
        assert!(engine.frame < 30, "the script ends");
    }
}

#[test]
fn the_script_waits_at_a_choice_and_takes_the_picked_branch() {
    let exec = exec();
    for (picked, tag) in [(1, "tag one"), (2, "tag two")] {
        let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
        let mut log = Log::default();
        for _ in 0..3 {
            engine.step(&mut log, &mut None_).unwrap();
        }
        assert_eq!(
            engine.choice(),
            Some(&[1, 2][..]),
            "only enabled options are offered"
        );
        assert_eq!(engine.natives.unanswered_texts(), ["b", "c"]);
        assert_eq!(engine.end, None);
        assert!(log.0.is_empty(), "the script holds at the choice");
        engine.answer(picked, &mut log).unwrap();
        assert_eq!(engine.choice(), None);
        let answered = engine.frame;
        // The PC holds the script until the options' 0.5 s fade out has run.
        while log.0.len() < 2 {
            assert!(
                engine.frame <= answered + 15,
                "the branch runs no earlier than the fade's end"
            );
            engine.step(&mut log, &mut None_).unwrap();
        }
        assert_eq!(
            engine.frame - 1,
            answered + 15,
            "the branch runs as the fade ends"
        );
        run_to_end(&mut engine, &mut log);
        assert_eq!(log.0, [format!("choice {picked} of 3"), tag.to_owned()]);
    }
}

#[test]
fn a_disabled_option_or_no_open_choice_is_refused() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    let mut log = Log::default();
    assert!(engine.answer(1, &mut log).is_err(), "no choice is open yet");
    engine.step(&mut log, &mut None_).unwrap();
    assert!(engine.answer(0, &mut log).is_err(), "option 0 is disabled");
    assert_eq!(
        engine.choice(),
        Some(&[1, 2][..]),
        "a refused pick leaves the choice open"
    );
    engine.answer(2, &mut log).unwrap();
    run_to_end(&mut engine, &mut log);
    assert_eq!(log.0, ["choice 2 of 3", "tag two"]);
}
