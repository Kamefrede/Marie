//! The read marks: per label, the highest message the reader passed shown whole, kept in the system file by the label's
//! name across boots and never lowered by a load.

use std::sync::Arc;

use engine::{Audio, Engine, Input, MaskError, Mode, Pictures, config};
use format::exec::{Exec, Function, Label, Variable};
use gfx::TextureId;
use scene::Layer;
use trace::{Event, Sink};

const SEND_MESSAGE: u8 = 0;

struct None_;

const YES_NO_SVG: &str = "<svg width='640px' height='360px'><g transform='scale(0.8)'>
    <image id='frame' x='0' y='0' width='1280' height='720' xlink:href='./frame.png'/>
    <ui:button tabstop='true' id='yes_btn' x='325' y='295' width='310' height='69' off='#yes'/>
    <ui:button tabstop='true' id='no_btn' x='647' y='295' width='310' height='69' off='#no'/>
    <image id='yes' x='324' y='292' width='312' height='72' xlink:href='./yes_n.png'/>
    <image id='no' x='644' y='292' width='316' height='72' xlink:href='./no_n.png'/>
    </g></svg>";

impl Pictures for None_ {
    /// Picture `p`, the layer-wait test's, is one 100 px tile; any other is missing.
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        if name != "p" {
            return Err(format!("no picture {name}"));
        }
        Ok(Some(Layer {
            content: scene::Content::Picture(vec![scene::Tile {
                texture: TextureId(1),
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
            opacity: scene::Tween::constant(1.0),
            blend: gfx::Blend::Alpha,
            filter: None,
            standard: None,
        }))
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Err(MaskError::Failed(format!("no mask {name}")))
    }

    /// The yes/no box `SkipMode` `auto` asks with: `mb_yesno.svg`'s two buttons, as title.rs has them.
    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        if path != engine::yes_no::SVG {
            return Err(format!("no screen {path}"));
        }
        Ok(Some(YES_NO_SVG.to_owned()))
    }

    fn screen_picture(&mut self, path: &str) -> Result<Option<Layer>, String> {
        if !path.starts_with("screen/messagebox/") {
            return Err(format!("no screen picture {path}"));
        }
        self.picture("p")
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
    exec_waiting(None)
}

/// [`exec`], with a timed wait of `ms` (`MALIE_WAIT`, message 106) after message 7's page wait when given.
fn exec_waiting(ms: Option<u32>) -> Exec {
    let mut code = Vec::new();
    for message in [7, 8, 9] {
        call(&mut code, SEND_MESSAGE, &[0, 224, 0, message]);
        call(&mut code, SEND_MESSAGE, &[0, 221]);
        if let Some(ms) = ms.filter(|_| message == 7) {
            call(&mut code, SEND_MESSAGE, &[0, 106, ms]);
        }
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

/// The PC's Shift joining a held Ctrl whose skip stopped at unread text passes that text too.
#[test]
fn shift_with_the_held_skip_turns_unread_pages() {
    let exec = exec();
    let mut engine = boot(&exec, &mut saves::slot::Memory::default());
    engine.skip.held = true;
    steps(&mut engine, 30);
    assert_eq!(engine.page, [7], "unread text holds Ctrl's skip");
    engine.skip.unread = true;
    steps(&mut engine, 30);
    assert_eq!(engine.page, [7, 8, 9]);
}

/// Skip ends a timed wait at once at both speeds, as the PC's does (dialog-26: its `MALIE_WAIT`s take 20 ms).
#[test]
fn skip_ends_a_timed_wait_at_both_speeds() {
    let exec = exec_waiting(Some(1000));
    for (high, after_ten_frames) in [("FALSE", &[7, 8, 9][..]), ("TRUE", &[7, 8, 9][..])] {
        let mut store = saves::slot::Memory::default();
        let mut first = boot(&exec, &mut store);
        first.set_config("SkipMode", "all".to_owned());
        first.set_config("SkipSpeedHigh", high.to_owned());
        first.store_system(&mut store).unwrap();

        let mut engine = boot(&exec, &mut store);
        engine.skip.held = true;
        steps(&mut engine, 10);
        assert_eq!(
            engine.page, after_ten_frames,
            "SkipSpeedHigh {high}, a third of the wait gone"
        );
        steps(&mut engine, 30);
        assert_eq!(
            engine.page,
            [7, 8, 9],
            "SkipSpeedHigh {high}, the wait over"
        );
    }
}

/// `main` showing messages 7, 8 and 9 of eight letters each, a `_ms_out` and a click pause after each.
fn exec_typed() -> Exec {
    let mut text: Vec<u16> = Vec::new();
    let mut message_index = Vec::new();
    for _ in 0..10 {
        let start = u32::try_from(text.len() * 2).unwrap();
        text.extend("abcdefgh\0".encode_utf16());
        message_index.push(start..u32::try_from(text.len() * 2).unwrap());
    }
    let mut code = Vec::new();
    for message in [7, 8, 9] {
        call(&mut code, SEND_MESSAGE, &[0, 224, 0, message]);
        call(&mut code, SEND_MESSAGE, &[0, 223]);
        call(&mut code, SEND_MESSAGE, &[0, 221]);
    }
    code.push(0x05);
    Exec {
        message_index,
        messages: text.iter().flat_map(|unit| unit.to_le_bytes()).collect(),
        code,
        ..exec()
    }
}

/// Skip turns a typed page once its page wait comes and normal skip's 41.6 ms are due: the second page turns two frames
/// after the first, not held a frame more to show whole first.
#[test]
fn skip_turns_a_typed_page_a_frame() {
    let exec = exec_typed();
    let mut store = saves::slot::Memory::default();
    let mut first = boot(&exec, &mut store);
    first.set_config("SkipMode", "all".to_owned());
    first.store_system(&mut store).unwrap();

    let mut engine = boot(&exec, &mut store);
    steps(&mut engine, 30);
    engine.skip.held = true;
    let mut turns = Vec::new();
    for frame in 0..6 {
        let shown = engine.page.len();
        steps(&mut engine, 1);
        if engine.page.len() != shown {
            turns.push(frame);
        }
    }
    assert_eq!(turns, [0, 2], "a page each 41.6 ms");
    assert_eq!(engine.page, [7, 8, 9]);
}

/// The script function the tags go through.
const TAG: u8 = 1;

/// `main`: message 7, a story layer fading in over 2 s and `<layerwait>`, then messages 8 and 9.
/// Pages 7, 8 and 9, the first with tags `tags` after its message.
fn exec_tags(tags: &[&str]) -> Exec {
    let mut code = Vec::new();
    let mut data = Vec::new();
    for message in [7, 8, 9] {
        call(&mut code, SEND_MESSAGE, &[0, 224, 0, message]);
        call(&mut code, SEND_MESSAGE, &[0, 221]);
        if message != 7 {
            continue;
        }
        for text in tags {
            let offset = u16::try_from(data.len()).unwrap();
            data.extend(text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
            code.push(0x0A);
            code.extend(offset.to_le_bytes());
            code.extend([0x04, TAG, 1, 0x0E]);
        }
    }
    code.push(0x05);
    let mut exec = exec_waiting(None);
    exec.functions.push(Function {
        name: "tag".into(),
        id: TAG.into(),
        offset: 0,
    });
    Exec { data, code, ..exec }
}

/// Skip ends a `<layerwait>` at once, as the PC's does (leftovers-3, `ma_11_11_d`: 25 of them in 0.72 s of its frames,
/// ours 12.53 s, each waiting out its tween).
#[test]
fn skip_ends_a_layer_wait_at_once() {
    let exec = exec_tags(&[
        "<layer id='1' src='p' opacity='0'>",
        "<layer id='1' opacity='1' time='2000ms'>",
        "<layerwait>",
    ]);
    let mut store = saves::slot::Memory::default();
    let mut first = boot(&exec, &mut store);
    first.set_config("SkipMode", "all".to_owned());
    first.store_system(&mut store).unwrap();

    let mut engine = boot(&exec, &mut store);
    engine.skip.held = true;
    steps(&mut engine, 20);
    assert_eq!(engine.page, [7, 8, 9], "the 2 s layer wait passed");
}

/// Skip ends an `<ef>` at once: the effect's update (`0x5420d0`) ends it when its done flag is set or the skip check
/// `0x5096f0` holds (leftovers-3, `ma_11_11_d`: 2 of them in 0.00 s of the PC's frames, ours 2.13 s).
#[test]
fn skip_ends_an_effect_at_once() {
    let exec = exec_tags(&["<ef src='effect1'>"]);
    let mut store = saves::slot::Memory::default();
    let mut first = boot(&exec, &mut store);
    first.set_config("SkipMode", "all".to_owned());
    first.store_system(&mut store).unwrap();

    let mut engine = boot(&exec, &mut store);
    engine.skip.held = true;
    steps(&mut engine, 20);
    assert_eq!(engine.page, [7, 8, 9], "the 1 s effect passed");
}

/// Skip passes a timed wait within the frame it starts in: the PC passes 44 `MALIE_WAIT`s in 0.33 s of its 60 Hz
/// frames (leftovers-5, `ma_11_11_d`), where ours had paid a 30 fps frame for each.
#[test]
fn skip_passes_a_timed_wait_within_its_frame() {
    let exec = exec_waiting(Some(1000));
    let mut store = saves::slot::Memory::default();
    let mut first = boot(&exec, &mut store);
    first.set_config("SkipMode", "all".to_owned());
    first.set_config("SkipSpeedHigh", "FALSE".to_owned());
    first.store_system(&mut store).unwrap();

    let mut engine = boot(&exec, &mut store);
    engine.skip.held = true;
    steps(&mut engine, 1);
    assert_eq!(
        engine.page,
        [7, 8],
        "the page turned and the wait after it passed in one frame"
    );
}

const GET_RESULT: u8 = 1;
const ENABLED: u32 = 0x1_0000;

/// `main` shows messages 7 and 8, each its own page with its `_ms_out`, then with `choice` a two-option choice, then
/// message 9's page.
fn exec_out(choice: bool) -> Exec {
    exec_pages(9, choice)
}

/// [`exec_out`] with its pages from message 7 up to message `last`.
fn exec_pages(last: u32, choice: bool) -> Exec {
    let mut code = Vec::new();
    // `MALIE_LABLE` for `main`, its name at `VM_DATA` 0.
    call(&mut code, SEND_MESSAGE, &[0, 250, 0, vm::DATA_BASE]);
    for message in 7..=last {
        call(&mut code, SEND_MESSAGE, &[0, 224, 0, message]);
        call(&mut code, SEND_MESSAGE, &[0, 223]);
        call(&mut code, SEND_MESSAGE, &[0, 221]);
        call(&mut code, SEND_MESSAGE, &[0, 222]);
        if choice && message == 8 {
            call(&mut code, SEND_MESSAGE, &[0, 115]);
            call(&mut code, SEND_MESSAGE, &[0, 116, ENABLED]);
            call(&mut code, SEND_MESSAGE, &[0, 116, ENABLED | 1]);
            call(&mut code, SEND_MESSAGE, &[0, 117]);
            call(&mut code, GET_RESULT, &[]);
        }
    }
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
        data: "main\0".encode_utf16().flat_map(u16::to_le_bytes).collect(),
        code,
        message_index: Vec::new(),
        messages: Vec::new(),
    }
}

/// A store whose run passed `pages` page waits with clicks, under `SkipMode` `mode` from then on.
fn read_pages(exec: &Exec, pages: usize, mode: &str) -> saves::slot::Memory {
    let mut store = saves::slot::Memory::default();
    let mut engine = boot_unchecked(exec, &mut store);
    for _ in 0..pages {
        turn(&mut engine);
    }
    engine.set_config("SkipMode", mode.to_owned());
    engine.store_system(&mut store).unwrap();
    store
}

fn boot_unchecked<'a>(exec: &'a Exec, store: &mut saves::slot::Memory) -> Engine<'a> {
    let mut engine = Engine::new(exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = Mode::Play;
    engine.load_system(store).unwrap();
    steps(&mut engine, 10);
    engine
}

/// Steps until `SkipMode` `auto` asks, then answers with `input`, the box closing.
fn answer(engine: &mut Engine<'_>, input: Input) {
    let mut frames = 0;
    while engine.yes_no.is_none() {
        steps(engine, 1);
        frames += 1;
        assert!(frames < 30, "auto asked to jump");
    }
    steps(engine, 16);
    engine.input(input, &mut Ignore).unwrap();
    steps(engine, 16);
    assert!(engine.yes_no.is_none());
}

/// `SkipMode` `auto`: reaching read text asks (run auto-2: `ok` and `mb_yesno.svg` 0.54 s into New Game), and Yes
/// jumps to the next choice (`0x64f4e0`, 40041).
#[test]
fn skip_mode_auto_asks_on_read_text_and_yes_jumps_to_the_choice() {
    let exec = exec_out(true);
    let mut store = read_pages(&exec, 2, "auto");
    let mut engine = boot_unchecked(&exec, &mut store);
    answer(&mut engine, Input::Confirm);
    steps(&mut engine, 20);
    assert!(engine.choice().is_some(), "the jump stopped at the choice");
    assert!(!engine.skip.on);
}

/// In the first boot's prologue, `g_pro` clear, `SkipMode` `auto` asks nothing at read text: the PC posts 40041, whose
/// gate wants the flag (`0x64f6a2`).
#[test]
fn skip_mode_auto_asks_nothing_while_g_pro_is_clear() {
    let mut exec = exec_out(true);
    exec.variables.push(Variable {
        name: "g_pro".into(),
        class: 3,
        address: 0,
        size: 4,
        convention: 0,
    });
    let mut store = read_pages(&exec, 2, "auto");
    let mut engine = boot_unchecked(&exec, &mut store);
    steps(&mut engine, 30);
    assert!(engine.yes_no.is_none());
    assert_eq!(engine.page, [7]);
}

/// `exec` with every message a text of two screens, and that text.
fn exec_split(mut exec: Exec) -> (Exec, String) {
    let page = "The jolly fjord keeps going by. ".repeat(12);
    exec.messages = page
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    exec.message_index = vec![0..u32::try_from(exec.messages.len()).unwrap(); 10];
    (exec, page)
}

fn split_fonts() -> scene::story::Fonts {
    let literata = include_bytes!("../../glyph/fonts/Literata-24.ttf").as_slice();
    scene::story::Fonts::new(literata, Arc::new([])).unwrap()
}

/// A skip let go stands on the page's first screen, shown whole, and the reader goes on from there. The page counts as
/// read once its last screen is passed.
#[test]
fn a_skip_let_go_stops_on_a_split_pages_first_screen() {
    let (exec, page) = exec_split(exec_pages(9, false));
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = Mode::Play;
    engine.run.fonts = Some(split_fonts());
    engine.set_config("SkipMode", "all".to_owned());
    steps(&mut engine, 10);
    let first = engine.screen().expect("the page has screens");
    let filed = engine.run.backlog.entries().count();
    engine.skip.held = true;
    while engine.run.backlog.entries().count() == filed {
        assert!(engine.frame < 200, "the skip turns no page");
        steps(&mut engine, 1);
    }
    engine.skip.on = false;
    engine.skip.held = false;
    steps(&mut engine, 5);
    let filed = engine.run.backlog.entries().count();
    assert_eq!(engine.screen(), Some(first.clone()), "the first screen");
    let marked = engine.read_mark();

    turn(&mut engine);
    steps(&mut engine, 300);
    let second = engine.screen().expect("the page has screens");
    assert_eq!(
        second,
        first.end..page.len(),
        "one press, shown whole before"
    );
    assert_eq!(engine.run.backlog.entries().count(), filed, "the same page");
    assert_eq!(engine.read_mark(), marked, "not read yet");
    turn(&mut engine);
    steps(&mut engine, 1);
    assert_ne!(engine.read_mark(), marked, "read");
}

/// The jump passes both screens of each split page on its way, and files each page once.
#[test]
fn the_jump_to_the_next_choice_passes_the_screens_of_split_pages() {
    let (exec, page) = exec_split(exec_out(true));
    let mut reading = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    reading.run.mode = Mode::Play;
    reading.run.fonts = Some(split_fonts());
    steps(&mut reading, 10);
    let first = reading.screen().expect("the page has screens");
    assert!(first.end < page.len(), "the page takes a second screen");

    // A click shows a page's text whole and the next one turns it.
    let mut store = read_pages(&exec, 2 * 2, "auto");
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = Mode::Play;
    engine.run.fonts = Some(split_fonts());
    engine.load_system(&mut store).unwrap();
    answer(&mut engine, Input::Confirm);
    steps(&mut engine, 20);

    assert!(engine.choice().is_some(), "the jump stopped at the choice");
    assert_eq!(engine.run.backlog.entries().count(), 2);
}

/// The PC asks at the label (`0x6202e0` -> `0x620130`), before the first `_ms_out`: the box opens over the picture
/// with none of the page begun, and the script stands until the answer (reader-8 run 2: `ok` and the box 0.54 s in,
/// no page message after).
#[test]
fn skip_mode_auto_asks_at_the_label_before_any_text() {
    let exec = exec_out(true);
    let mut store = read_pages(&exec, 2, "auto");
    let mut engine = boot_unchecked(&exec, &mut store);
    let mut frames = 0;
    while engine.yes_no.is_none() {
        steps(&mut engine, 1);
        frames += 1;
        assert!(frames < 30, "auto asked to jump");
    }
    assert!(engine.page.is_empty(), "no message joined the page");
    steps(&mut engine, 60);
    assert!(engine.page.is_empty(), "the script stood under the box");
}

/// A label with no read segment does not ask: its first segment is unread.
#[test]
fn skip_mode_auto_does_not_ask_at_an_unread_label() {
    let exec = exec_out(true);
    let mut store = read_pages(&exec, 0, "auto");
    let mut engine = boot_unchecked(&exec, &mut store);
    steps(&mut engine, 30);
    assert!(engine.yes_no.is_none());
    assert_eq!(engine.page, [7]);
}

/// No leaves the read page waiting for a click.
#[test]
fn no_leaves_skip_mode_autos_page_waiting() {
    let exec = exec_out(true);
    let mut store = read_pages(&exec, 2, "auto");
    let mut engine = boot_unchecked(&exec, &mut store);
    answer(&mut engine, Input::Cancel);
    steps(&mut engine, 30);
    assert_eq!(engine.page, [7]);
    assert!(!engine.skip.on && engine.choice().is_none());
}

/// Config's read colour fills a page read before, not one passed just now, and a load's page once it was passed since
/// (config-3 `read`, PC: pages 3 to 6 white as first read, all `#ae1dac` from the quick load of page 3 on).
#[test]
fn read_text_takes_configs_read_colour() {
    let exec = exec_out(false);
    let mut store = read_pages(&exec, 1, "readonly");
    let mut engine = boot_unchecked(&exec, &mut store);
    let script = engine.text_colour();
    assert_ne!(script, config::READ_COLOUR, "off by default");
    engine.set_config("EnableReadColor", "TRUE".to_owned());
    assert_eq!(engine.text_colour(), config::READ_COLOUR, "page 7 was read");
    turn(&mut engine);
    assert_eq!(engine.page, [8]);
    assert_eq!(engine.text_colour(), script, "page 8 was not");
    let slot = engine.save().unwrap();
    turn(&mut engine);
    engine.load(slot, &mut None_).unwrap();
    assert_eq!(engine.page, [8]);
    assert_eq!(engine.text_colour(), config::READ_COLOUR, "read since");
}

/// Config's `OpenFace` off takes the page text's edge at once.
#[test]
fn open_face_off_takes_the_edge() {
    let exec = exec_out(false);
    let mut engine = boot_unchecked(&exec, &mut saves::slot::Memory::default());
    assert!(engine.open_face());
    engine.set_config("OpenFace", "FALSE".to_owned());
    assert!(!engine.open_face());
}

/// The jump stops at the first unread page short of the choice (reader-11 `yes`: on a tree read to page 95 of the 167
/// before the choice, Yes ran pages 1 to 95 in 0.7 s and stood on 95 for the run's last 120 s).
#[test]
fn skip_mode_autos_jump_stops_at_the_first_unread_page() {
    let exec = exec_out(true);
    let mut store = read_pages(&exec, 1, "auto");
    let mut engine = boot_unchecked(&exec, &mut store);
    answer(&mut engine, Input::Confirm);
    steps(&mut engine, 30);
    assert!(engine.choice().is_none(), "unread page 8 not passed");
    assert_eq!(engine.page, [8]);
}

/// No choice ahead: the jump runs to the scenario's end.
#[test]
fn skip_mode_autos_jump_runs_to_the_scenarios_end() {
    let exec = exec_out(false);
    let mut store = read_pages(&exec, 3, "auto");
    let mut engine = boot_unchecked(&exec, &mut store);
    answer(&mut engine, Input::Confirm);
    steps(&mut engine, 30);
    assert!(engine.end.is_some(), "the script ended inside the jump");
}

/// The jump turns several pages a frame at `SkipSpeedHigh`'s default, off (run auto-3: 167 pages in 0.85 s).
#[test]
fn skip_mode_autos_jump_turns_several_pages_a_frame() {
    let exec = exec_pages(106, false);
    let mut store = read_pages(&exec, 100, "auto");
    let mut engine = boot_unchecked(&exec, &mut store);
    answer(&mut engine, Input::Confirm);
    let mut frames = 0;
    while engine.end.is_none() {
        steps(&mut engine, 1);
        frames += 1;
        assert!(frames < 200, "the jump never ended");
    }
    assert!(frames <= 20, "100 pages in {frames} frames after the box");
}

/// No press inside the jump stops it (reader-12 `press`: a click on page 85 of the 95 read, and the jump still ran to its
/// end).
#[test]
fn a_press_inside_skip_mode_autos_jump_does_not_stop_it() {
    for press in [Input::Confirm, Input::Cancel, Input::Back, Input::Hide] {
        let exec = exec_pages(500, false);
        let mut store = read_pages(&exec, 300, "auto");
        let mut engine = boot_unchecked(&exec, &mut store);
        answer(&mut engine, Input::Confirm);
        assert!(engine.skip.on, "the jump runs");
        let at_press = engine.page.clone();
        engine.input(press, &mut Ignore).unwrap();
        steps(&mut engine, 60);
        assert_ne!(engine.page, at_press, "{press:?}: pages turned after it");
        assert_eq!(engine.page, [307], "{press:?}: the first unread page");
        assert!(!engine.skip.on);
    }
}

/// `auto` set in Config while reading read text: the next read segment asks, as the PC keeps the last gate only
/// while the mode is `auto`.
#[test]
fn skip_mode_auto_set_while_reading_asks_at_the_next_segment() {
    let exec = exec_out(true);
    let mut store = read_pages(&exec, 2, "readonly");
    let mut engine = boot_unchecked(&exec, &mut store);
    assert_eq!(engine.page, [7], "readonly waits on read text");
    engine.set_config("SkipMode", "auto".to_owned());
    steps(&mut engine, 10);
    assert!(engine.yes_no.is_none(), "the shown segment does not ask");
    turn(&mut engine);
    answer(&mut engine, Input::Confirm);
    steps(&mut engine, 20);
    assert!(
        engine.choice().is_some(),
        "the next read segment jumped to the choice"
    );
}

/// Under `SkipMode` `auto`, after No, a held skip turns the read pages and stands on the first unread one however long
/// it is held (reader-12 `skip`: the menu's Skip, then Ctrl, ran a tree read to page 95 up to 95 and no further; Ctrl
/// held 15 s on 95 turned no page).
#[test]
fn skip_mode_autos_held_skip_after_no_stops_at_the_first_unread_page() {
    let exec = exec_out(true);
    let mut store = read_pages(&exec, 1, "auto");
    let mut engine = boot_unchecked(&exec, &mut store);
    answer(&mut engine, Input::Cancel);
    engine.skip.held = true;
    steps(&mut engine, 60);
    assert_eq!(engine.page, [8], "the unread page stands");
    assert!(engine.choice().is_none());
}

/// [`exec_out`] with the music and a looping effect started before the label (track 7 by message 140, effect 5 by
/// messages 182 and 143) and track 9 started before message 8, inside the jump.
fn exec_sounding() -> Exec {
    let mut code = Vec::new();
    for args in [[0, 140, 7, 0], [0, 182, 1, 0], [0, 143, 5, 0]] {
        call(&mut code, SEND_MESSAGE, &args);
    }
    let pages = exec_out(true);
    let page_8 = pages
        .code
        .windows(5)
        .position(|window| window == [0x0D, 8, 0, 0, 0])
        .expect("message 8's push");
    let mut rest = pages.code.clone();
    let mut track_9 = Vec::new();
    call(&mut track_9, SEND_MESSAGE, &[0, 140, 9, 0]);
    // A call pushes its last argument first: message 8's push starts its call.
    rest.splice(page_8..page_8, track_9);
    code.extend(rest);
    Exec { code, ..pages }
}

/// The jump's sounds from `SkipMode` auto's Yes on: what `engine.audio` gained after the answer, up to the choice.
fn jump_sounds() -> Vec<Audio> {
    let exec = exec_sounding();
    let mut store = read_pages(&exec, 2, "auto");
    let mut engine = boot_unchecked(&exec, &mut store);
    let mut frames = 0;
    while engine.yes_no.is_none() {
        steps(&mut engine, 1);
        frames += 1;
        assert!(frames < 30, "auto asked to jump");
    }
    steps(&mut engine, 16);
    let before = engine.audio.len();
    engine.input(Input::Confirm, &mut Ignore).unwrap();
    steps(&mut engine, 40);
    assert!(engine.choice().is_some(), "the jump stopped at the choice");
    engine.audio.split_off(before)
}

/// The jump's start fades the voice over 500 ms and the music and the effect over 300 ms (`0x64f620` -> `0x626f50`).
#[test]
fn the_jump_to_the_next_choice_fades_what_plays_as_it_starts() {
    let sounds = jump_sounds();
    for stop in [
        Audio::VoiceStop { ms: 500 },
        Audio::MusicStop { fade: 0.3 },
        Audio::SeStop { ms: 300 },
    ] {
        assert!(sounds.contains(&stop), "{stop:?} in {sounds:?}");
    }
}

/// A `<sound>` the jump passes starts nothing (`0x6277d0` starts no buffer while `0x64f560` holds); the jump's end
/// starts the track standing then, the one changed inside the jump, and the looping effect, each rising over 1,000 ms
/// (`0x64f570` -> `0x627070`).
#[test]
fn the_jump_to_the_next_choice_restarts_the_standing_track_and_loop_at_its_end() {
    let sounds = jump_sounds();
    let started: Vec<_> = sounds
        .iter()
        .filter(|sound| matches!(sound, Audio::Music { .. } | Audio::Se { .. }))
        .collect();
    assert_eq!(
        started,
        [
            &Audio::Se {
                src: "05".into(),
                volume: 1.0,
                looping: true,
                cut_ms: 300,
                rise_ms: 1000,
            },
            &Audio::Music {
                src: Some("09".into()),
                volume: Some(1.0),
                fade: 0.0,
                rise_ms: 1000,
                looping: true,
            },
        ]
    );
}

/// An `<ef>` the jump passes never shows: the jump's flag `0x64f560` makes the skip check `0x5096f0` hold, and the
/// effect's update `0x5420d0` ends it then. Its frame sits under layer 300 (`0x51b490`: frame 300's child 201),
/// whose alpha the jump's cover sets to 0.
#[test]
fn the_jump_to_the_next_choice_shows_no_effect() {
    // `System_GetResult` holds id 1, so the tag function takes the next one.
    const EF_TAG: u8 = 2;
    let pages = exec_out(true);
    let text = "<ef src='effect2'>";
    let offset = u16::try_from(pages.data.len()).unwrap();
    let mut data = pages.data.clone();
    data.extend(text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
    let mut tag = vec![0x0A];
    tag.extend(offset.to_le_bytes());
    tag.extend([0x04, EF_TAG, 1, 0x0E]);
    let page_8 = pages
        .code
        .windows(5)
        .position(|window| window == [0x0D, 8, 0, 0, 0])
        .expect("message 8's push");
    let mut code = pages.code.clone();
    code.splice(page_8..page_8, tag);
    let mut functions = pages.functions.clone();
    functions.push(Function {
        name: "tag".into(),
        id: EF_TAG.into(),
        offset: 0,
    });
    // The marks are read on the pages alone: a click does not pass the running effect.
    let mut store = read_pages(&pages, 2, "auto");
    let exec = Exec {
        data,
        code,
        functions,
        ..pages
    };
    let mut engine = boot_unchecked(&exec, &mut store);
    while engine.yes_no.is_none() {
        steps(&mut engine, 1);
    }
    steps(&mut engine, 16);
    engine.input(Input::Confirm, &mut Ignore).unwrap();
    let mut drawn = Vec::new();
    for _ in 0..40 {
        steps(&mut engine, 1);
        drawn.push(engine.scene.effect.is_some());
    }
    assert!(engine.choice().is_some(), "the jump stopped at the choice");
    assert!(drawn.iter().all(|&drawn| !drawn), "{drawn:?}");
}

/// The jump to the next choice covers the screen with black from its start, the frame Yes's box has faded out, to
/// its end: the PC sets layer 300's alpha to 0 there and back to 1 in the call that restarts the standing sound
/// (`0x64f620` -> `0x64ee60`, `0x64f570` -> `0x64ee00`; leftovers-23: only its black clear from then to the jump's
/// end, the choice page's pictures whole on the next frame). The music's 300 ms fade starts on the cover's first frame,
/// in the same call.
#[test]
fn the_jump_to_the_next_choice_covers_the_screen_from_its_start_to_its_end() {
    let exec = exec_sounding();
    let mut store = read_pages(&exec, 2, "auto");
    let mut engine = boot_unchecked(&exec, &mut store);
    while engine.yes_no.is_none() {
        steps(&mut engine, 1);
    }
    steps(&mut engine, 16);
    engine.input(Input::Confirm, &mut Ignore).unwrap();
    let mut shown = Vec::new();
    let mut faded = Vec::new();
    for _ in 0..40 {
        steps(&mut engine, 1);
        let restarted = engine
            .audio
            .iter()
            .any(|sound| matches!(sound, Audio::Music { rise_ms: 1000, .. }));
        shown.push((
            engine.yes_no.is_some(),
            engine.text_alpha() > 0.0,
            restarted,
        ));
        faded.push(engine.audio.contains(&Audio::MusicStop { fade: 0.3 }));
    }
    assert!(engine.choice().is_some(), "the jump stopped at the choice");
    let start = shown.iter().position(|&(asking, ..)| !asking).unwrap();
    let end = shown.iter().position(|&(.., restarted)| restarted).unwrap();
    assert!(start < end, "{shown:?}");
    assert_eq!(faded.iter().position(|&faded| faded), Some(start));
    assert!(
        shown[start..end].iter().all(|&(_, text, _)| !text),
        "{shown:?}"
    );
    assert!(shown[end].1, "{shown:?}");
}
