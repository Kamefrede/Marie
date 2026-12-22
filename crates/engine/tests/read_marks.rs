//! The read marks: per label, the highest message the reader passed shown whole, kept in the system file by the label's
//! name across boots and never lowered by a load.

use engine::{Engine, Input, MaskError, Mode, Pictures};
use format::exec::{Exec, Function, Label};
use gfx::TextureId;
use scene::Layer;
use trace::{Event, Sink};

const SEND_MESSAGE: u8 = 0;

struct None_;

impl Pictures for None_ {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        Err(format!("no picture {name}"))
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Err(MaskError::Failed(format!("no mask {name}")))
    }

    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        Err(format!("no screen {path}"))
    }

    fn screen_picture(&mut self, path: &str) -> Result<Option<Layer>, String> {
        Err(format!("no screen picture {path}"))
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

/// `main` appends messages 7, 8 and 9 to one page, a page wait after each.
fn exec() -> Exec {
    let mut code = Vec::new();
    for message in [7, 8, 9] {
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

fn steps(engine: &mut Engine<'_>, frames: u32) {
    for _ in 0..frames {
        engine.step(&mut Ignore, &mut None_).unwrap();
    }
}

fn boot<'a>(exec: &'a Exec, store: &mut saves::slot::Memory) -> Engine<'a> {
    let mut engine = Engine::new(exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = Mode::Play;
    engine.load_system(store).unwrap();
    steps(&mut engine, 10);
    assert_eq!(engine.page, [7]);
    engine
}

fn turn(engine: &mut Engine<'_>) {
    engine.input(Input::Confirm, &mut Ignore).unwrap();
    steps(engine, 3);
}

#[test]
fn a_page_passed_stays_read_at_the_next_boot() {
    let exec = exec();
    let mut store = saves::slot::Memory::default();
    let mut first = boot(&exec, &mut store);
    assert_eq!(first.read_mark(), None, "nothing read on a first boot");
    turn(&mut first);
    assert_eq!(first.page, [7, 8]);
    assert_eq!(first.read_mark(), Some(7));
    first.store_system(&mut store).unwrap();

    let next = boot(&exec, &mut store);
    assert_eq!(
        next.read_mark(),
        Some(7),
        "the mark came back by the label's name"
    );
}

#[test]
fn a_load_of_an_older_slot_does_not_lower_a_mark() {
    let exec = exec();
    let mut engine = boot(&exec, &mut saves::slot::Memory::default());
    let older = engine.save().unwrap();
    turn(&mut engine);
    turn(&mut engine);
    assert_eq!(engine.page, [7, 8, 9]);
    assert_eq!(engine.read_mark(), Some(8));
    engine.load(older, &mut None_).unwrap();
    assert_eq!(engine.page, [7]);
    assert_eq!(engine.read_mark(), Some(8));
}

/// A store whose run read messages 7 and 8: their page waits were passed.
fn read_to_eight(exec: &Exec) -> saves::slot::Memory {
    let mut store = saves::slot::Memory::default();
    let mut engine = boot(exec, &mut store);
    turn(&mut engine);
    turn(&mut engine);
    engine.store_system(&mut store).unwrap();
    store
}

#[test]
fn skip_held_turns_the_read_pages_and_stops_at_the_first_unread_one() {
    let exec = exec();
    let mut store = read_to_eight(&exec);
    let mut engine = boot(&exec, &mut store);
    engine.skip.held = true;
    let mut frames = 0;
    while engine.page != [7, 8, 9] && frames < 30 {
        steps(&mut engine, 1);
        frames += 1;
    }
    assert_eq!(engine.page, [7, 8, 9], "two read pages turned");
    assert!(frames >= 2, "one turn a frame at most");
    steps(&mut engine, 1);
    assert!(!engine.skip.on, "the unread page stopped the skip");
    steps(&mut engine, 30);
    assert!(
        engine.end.is_none(),
        "the unread page waits although R is held"
    );
}

#[test]
fn a_press_stops_the_skip() {
    let exec = exec();
    let mut store = read_to_eight(&exec);
    let mut engine = boot(&exec, &mut store);
    engine.skip.held = true;
    steps(&mut engine, 1);
    assert!(engine.skip.on);
    engine.input(Input::Back, &mut Ignore).unwrap();
    assert!(!engine.skip.on);
    steps(&mut engine, 30);
    let at_press = engine.page.clone();
    steps(&mut engine, 30);
    assert_eq!(engine.page, at_press, "no page turned after the press");
    assert_ne!(engine.page, [7, 8, 9], "the read page 8 waits for a click");
}

/// Config's skip `all` passes unread pages too, and the setting stands at the next boot.
#[test]
fn skip_mode_all_turns_unread_pages_too() {
    let exec = exec();
    let mut store = saves::slot::Memory::default();
    let mut first = boot(&exec, &mut store);
    first.set_config("SkipMode", "all".to_owned());
    first.store_system(&mut store).unwrap();

    let mut engine = boot(&exec, &mut store);
    assert_eq!(engine.read_mark(), None, "nothing read");
    engine.skip.held = true;
    steps(&mut engine, 30);
    assert_eq!(engine.page, [7, 8, 9], "the unread pages turned");
    assert!(engine.skip.on);
}
