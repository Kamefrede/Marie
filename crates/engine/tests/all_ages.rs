//! Read marks with the 18+ scenes on and off: a page of one way never marks a page of the other read, and the pages
//! both ways show count for both. The labels and message numbers are the splice's own.

use engine::config_screen::Switch;
use engine::{Engine, Input, MaskError, Mode, Pictures};
use format::exec::{Exec, Function, Label, Variable};
use format::splice::ALL_AGES;
use gfx::TextureId;
use scene::Layer;
use trace::{Event, Sink};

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

/// A label the splice cuts, with a page before the cut, two inside each way of it, and two after.
const LABEL: &str = "ka_7_kk_7m";
const BEFORE: u32 = 10_049;
const ADULT: [u32; 2] = [10_050, 10_051];
const AFTER: [u32; 2] = [10_300, 10_301];
const MESSAGES: u32 = 11_000;
const ALL_AGES_PAGES: [u32; 2] = [MESSAGES - 2, MESSAGES - 1];

fn say(code: &mut Vec<u8>, messages: &[u32]) {
    let mut call = |args: &[u32]| {
        for arg in args.iter().rev() {
            code.push(0x0D);
            code.extend(arg.to_le_bytes());
        }
        code.extend([0x04, 0, u8::try_from(args.len()).unwrap(), 0x0E]);
    };
    for &message in messages {
        call(&[0, 224, 0, message]);
        call(&[0, 221]);
    }
}

fn jump(code: &mut Vec<u8>, opcode: u8) -> usize {
    code.push(opcode);
    code.extend([0; 4]);
    code.len() - 4
}

fn land(code: &mut [u8], operand: usize, at: usize) {
    code[operand..operand + 4].copy_from_slice(&u32::try_from(at).unwrap().to_le_bytes());
}

fn exec() -> Exec {
    exec_labelled(false)
}

/// [`exec`], whose label starts at the cut itself when `at_cut`.
fn exec_labelled(at_cut: bool) -> Exec {
    let mut code = Vec::new();
    say(&mut code, &[BEFORE]);
    let cut = if at_cut { code.len() } else { 0 };
    if at_cut {
        // `MALIE_LABLE`, its name at `VM_DATA` 0.
        for arg in [vm::DATA_BASE, 0, 250, 0] {
            code.push(0x0D);
            code.extend(arg.to_le_bytes());
        }
        code.extend([0x04, 0, 4, 0x0E]);
    }
    // Pushes the switch's address, 0, and loads it.
    code.extend([0x0D, 0, 0, 0, 0, 0x06]);
    let to_copy = jump(&mut code, 0x01);
    say(&mut code, &ADULT);
    let after = code.len();
    say(&mut code, &AFTER);
    code.push(0x05);
    let copy = code.len();
    land(&mut code, to_copy, copy);
    say(&mut code, &ALL_AGES_PAGES);
    let back = jump(&mut code, 0x00);
    land(&mut code, back, after);
    let label = |name: &str, offset: usize| Label {
        name: name.to_owned(),
        offset: u32::try_from(offset).unwrap(),
    };
    Exec {
        variables: vec![Variable {
            name: ALL_AGES.to_owned(),
            class: 3,
            address: 0,
            size: 4,
            convention: 1,
        }],
        memory_size: 16,
        functions: vec![Function {
            name: "FrameLayer_SendMessage".into(),
            id: 0,
            offset: 0,
        }],
        labels: vec![label("main", 0), label(LABEL, cut), label(LABEL, copy)],
        data: format!("{LABEL}\0")
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect(),
        code,
        message_index: vec![0..0; MESSAGES as usize],
        messages: Vec::new(),
    }
}

fn steps(engine: &mut Engine<'_>, frames: usize) {
    for _ in 0..frames {
        engine.step(&mut Ignore, &mut None_).unwrap();
    }
}

fn boot<'a>(
    exec: &'a Exec,
    store: &mut saves::slot::Memory,
    adult_scenes: bool,
    high: bool,
) -> Engine<'a> {
    let mut engine = Engine::new(exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = Mode::Play;
    engine.load_system(store).unwrap();
    engine.turn_switch(Switch::AdultScenes, adult_scenes);
    engine.set_config(
        "SkipSpeedHigh",
        if high { "TRUE" } else { "FALSE" }.to_owned(),
    );
    steps(&mut engine, 10);
    engine
}

/// Reads the first `pages` pages of the switch's way and leaves the system file.
fn read(exec: &Exec, store: &mut saves::slot::Memory, adult_scenes: bool, pages: usize) {
    let mut engine = boot(exec, store, adult_scenes, false);
    for _ in 0..pages {
        engine.input(Input::Confirm, &mut Ignore).unwrap();
        steps(&mut engine, 3);
    }
    engine.store_system(store).unwrap();
}

/// The page a skip through read text stops on.
fn skipped_to(exec: &Exec, store: &mut saves::slot::Memory, adult: bool, high: bool) -> u32 {
    let mut engine = boot(exec, store, adult, high);
    engine.skip.held = true;
    steps(&mut engine, 60);
    *engine.page.last().unwrap()
}

#[test]
fn a_page_of_one_way_never_counts_as_read_in_the_other() {
    let exec = exec();
    for high in [false, true] {
        for (first, own, other) in [
            (false, ALL_AGES_PAGES, ADULT),
            (true, ADULT, ALL_AGES_PAGES),
        ] {
            let mut store = saves::slot::Memory::default();
            // Every page but the last one after the cut.
            read(&exec, &mut store, first, 4);
            assert_eq!(skipped_to(&exec, &mut store, first, high), AFTER[1]);
            assert_eq!(
                skipped_to(&exec, &mut store, !first, high),
                other[0],
                "the page before the cut is read, {own:?} read is not {other:?} read"
            );
        }
    }
}

#[test]
fn pages_after_a_cut_count_for_both_ways() {
    let exec = exec();
    let mut store = saves::slot::Memory::default();
    read(&exec, &mut store, false, 4);
    read(&exec, &mut store, true, 3);
    for adult_scenes in [false, true] {
        assert_eq!(
            skipped_to(&exec, &mut store, adult_scenes, false),
            AFTER[1],
            "the first page after the cut was read the other way"
        );
    }
}

/// Extra's scene tab opens a tile by its label's own mark, which only an 18+ page raises.
#[test]
fn an_all_ages_read_opens_no_scene_tile() {
    let exec = exec();
    let mut store = saves::slot::Memory::default();
    read(&exec, &mut store, false, 4);
    let open = |store: &mut saves::slot::Memory| {
        let saves::system::Found::Read(system) = saves::system::load(store).unwrap() else {
            panic!("no system file");
        };
        engine::extra::scene_open(&system, LABEL)
    };
    assert!(!open(&mut store));
    read(&exec, &mut store, true, 2);
    assert!(open(&mut store));
}

/// A system file from before the switch has one mark a label: it still counts for its shared and 18+ pages.
#[test]
fn an_older_system_file_keeps_its_marks() {
    let exec = exec();
    let mut store = saves::slot::Memory::default();
    let system = saves::system::System {
        read: vec![(LABEL.to_owned(), AFTER[0])],
        ..Default::default()
    };
    saves::system::store(&mut store, &system).unwrap();
    assert_eq!(skipped_to(&exec, &mut store, true, false), AFTER[1]);
    assert_eq!(
        skipped_to(&exec, &mut store, false, false),
        ALL_AGES_PAGES[0]
    );
}

/// `SkipMode` `auto` at a label that starts with its cut asks to jump only when the page about to show was read, not when
/// the pages after the cut alone were, read the other way.
#[test]
fn auto_asks_no_jump_at_a_cut_read_the_other_way_only() {
    let exec = exec_labelled(true);
    let shared = (format!("{LABEL}#shared"), AFTER[0]);
    for (read, asks) in [
        (vec![shared.clone()], false),
        (vec![shared, (LABEL.to_owned(), ADULT[1])], true),
    ] {
        let mut store = saves::slot::Memory::default();
        let mut system = saves::system::System {
            read,
            ..Default::default()
        };
        engine::config::set(&mut system, "SkipMode", "auto".to_owned());
        saves::system::store(&mut store, &system).unwrap();
        let mut engine = boot(&exec, &mut store, true, false);
        assert_eq!(engine.page, [BEFORE]);
        engine.input(Input::Confirm, &mut Ignore).unwrap();
        steps(&mut engine, 5);
        assert_eq!(engine.yes_no.is_some(), asks);
    }
}

/// A page waits inside a function the story calls, as the script's `_ms_page` does. Its read mark, and the label its
/// slot is covered by, are the story's label and not the function's.
#[test]
fn a_page_that_waits_in_a_function_counts_under_the_storys_label() {
    let mut exec = exec();
    let mut code = Vec::new();
    let native = |code: &mut Vec<u8>, args: &[u32]| {
        for arg in args.iter().rev() {
            code.push(0x0D);
            code.extend(arg.to_le_bytes());
        }
        code.extend([0x04, 0, u8::try_from(args.len()).unwrap(), 0x0E]);
    };
    for message in ADULT {
        native(&mut code, &[0, 224, 0, message]);
        code.extend([0x2D, 1, 0, 0, 0, 0, 0x0E]);
    }
    code.push(0x05);
    let helper = u32::try_from(code.len()).unwrap();
    code.extend([0x31, 0, 0, 0, 0]);
    native(&mut code, &[0, 221]);
    code.extend([0x0D, 0, 0, 0, 0, 0x32]);
    exec.code = code;
    exec.functions.push(Function {
        name: "_ms_page".into(),
        id: 1,
        offset: helper,
    });
    exec.labels[2] = Label {
        name: "_ms_page".to_owned(),
        offset: helper,
    };

    let mut store = saves::slot::Memory::default();
    let mut engine = boot(&exec, &mut store, true, false);
    engine.input(Input::Confirm, &mut Ignore).unwrap();
    steps(&mut engine, 3);
    engine.store_system(&mut store).unwrap();
    let saves::system::Found::Read(system) = saves::system::load(&mut store).unwrap() else {
        panic!("no system file");
    };
    let marked: Vec<&str> = system.read.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(marked, [LABEL]);

    let slot = saves::slot::Slot {
        kind: saves::slot::Kind::Save,
        number: 1,
    };
    store.frame = Some(saves::slot::Thumbnail(vec![0; 213 * 160 * 4]));
    engine.save_slot(&mut store, slot, String::new()).unwrap();
    let (head, _) = saves::slot::load(&store, slot).unwrap();
    assert_eq!(exec.labels[head.label as usize].name, LABEL);
}

/// The compiler's own labels (`$L...`) stand inside a story label, after a choice's arms: a page past one still counts
/// under the story's, and the slot names it.
#[test]
fn a_page_past_a_compilers_label_counts_under_the_storys_label() {
    let mut exec = exec();
    let mut code = Vec::new();
    say(&mut code, &[BEFORE]);
    let inside = u32::try_from(code.len()).unwrap();
    say(&mut code, &ADULT);
    code.push(0x05);
    exec.code = code;
    exec.labels[2] = Label {
        name: "$L00000168".to_owned(),
        offset: inside,
    };

    let mut store = saves::slot::Memory::default();
    let mut engine = boot(&exec, &mut store, true, false);
    for _ in 0..2 {
        engine.input(Input::Confirm, &mut Ignore).unwrap();
        steps(&mut engine, 3);
    }
    engine.store_system(&mut store).unwrap();
    let saves::system::Found::Read(system) = saves::system::load(&mut store).unwrap() else {
        panic!("no system file");
    };
    let marked: Vec<&str> = system.read.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(marked, [&format!("{LABEL}#shared"), LABEL]);
}

/// Builds before 2026-12-24 filed every page and pick under a function or a compiler's label. A load drops those and
/// keeps the story's.
#[test]
fn marks_under_no_story_label_are_dropped_at_the_load() {
    let mut exec = exec();
    exec.functions.push(Function {
        name: "_ms_page".into(),
        id: 1,
        offset: 0,
    });
    exec.labels.push(Label {
        name: "_ms_page".to_owned(),
        offset: 0,
    });
    exec.labels.push(Label {
        name: "$L00000168".to_owned(),
        offset: 0,
    });
    let mark = |name: &str| (name.to_owned(), BEFORE);
    let kept = [
        mark(LABEL),
        mark(&format!("{LABEL}#shared")),
        mark(&format!("{LABEL}#all-ages")),
    ];
    let lost = ["_ms_page", "_ms_page#shared", "$L00000168", "no_label"].map(mark);
    let mut store = saves::slot::Memory::default();
    let system = saves::system::System {
        read: [kept.as_slice(), &lost].concat(),
        picked: vec![(LABEL.to_owned(), 4, 1), ("_ms_page".to_owned(), 4, 1)],
        ..Default::default()
    };
    saves::system::store(&mut store, &system).unwrap();

    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.load_system(&mut store).unwrap();
    engine.store_system(&mut store).unwrap();
    let saves::system::Found::Read(system) = saves::system::load(&mut store).unwrap() else {
        panic!("no system file");
    };
    assert_eq!(system.read, kept);
    assert_eq!(system.picked, [(LABEL.to_owned(), 4, 1)]);
}
