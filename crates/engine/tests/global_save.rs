//! The PC global save fills the script's global variables before `main` runs, so a choice gated on a finished game
//! (`g_ex`) opens only when the save says the game was finished. A first boot without a save runs as before.

use engine::config_screen::{ConfigScreen, Page};
use engine::{Engine, Input, MaskError, Pad, Pictures};
use format::exec::{Exec, Function, Label, Variable};
use gfx::TextureId;
use scene::Layer;
use trace::{Event, Sink};

const SEND_MESSAGE: u8 = 1;
const GET_RESULT: u8 = 2;
const OPTION_ENABLED: u32 = 0x1_0000;
const G_EX: u32 = 0;
const S_SCENE: u32 = 4;
const COUNT: u32 = 8;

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
        if let Event::Tag { name, .. } = event {
            self.0.push(format!("tag {name}"));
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

/// `main`: with `g_ex` set a two-option choice, then `<after>` either way.
fn exec() -> Exec {
    let mut code = Vec::new();
    let mut data = Vec::new();
    code.push(0x0D);
    code.extend(G_EX.to_le_bytes());
    code.extend([0x06, 0x02]);
    let skip = code.len();
    code.extend([0; 4]);
    send(&mut code, 115, 0);
    option(&mut code, &mut data, OPTION_ENABLED, "a");
    option(&mut code, &mut data, OPTION_ENABLED | 1, "b");
    send(&mut code, 117, 0);
    code.extend([0x04, GET_RESULT, 0, 0x0E]);
    let after = u32::try_from(code.len()).unwrap();
    code[skip..skip + 4].copy_from_slice(&after.to_le_bytes());
    tag(&mut code, &mut data, "<after>");
    code.push(0x05);
    let global = |name: &str, address| Variable {
        name: name.into(),
        class: 3,
        address,
        size: 4,
        convention: 0,
    };
    let function = |name: &str, id| Function {
        name: name.into(),
        id,
        offset: 0,
    };
    Exec {
        variables: vec![global("g_ex", G_EX), global("s_scene", S_SCENE)],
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

/// A global save as the PC writes it: UTF-16 names, each value with its size.
fn save(records: &[(&str, &[u8])]) -> Vec<u8> {
    let mut bytes = u32::try_from(records.len()).unwrap().to_le_bytes().to_vec();
    for (name, value) in records {
        let name: Vec<u8> = name
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect();
        bytes.extend((u32::try_from(name.len()).unwrap() | 0x8000_0000).to_le_bytes());
        bytes.extend(name);
        bytes.extend(u32::try_from(value.len()).unwrap().to_le_bytes());
        bytes.extend(*value);
    }
    bytes
}

/// Steps until a choice opens or the script ends; the tags logged on the way.
fn run(engine: &mut Engine<'_>) -> Vec<String> {
    let mut log = Log::default();
    while engine.choice().is_none() && engine.end.is_none() {
        engine.step(&mut log, &mut None_).unwrap();
        assert!(engine.frame < 10, "the script stops");
    }
    log.0
}

#[test]
fn a_global_save_with_g_ex_opens_the_choice_a_first_boot_skips() {
    let exec = exec();

    let mut first_boot = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    assert_eq!(run(&mut first_boot), ["tag after"]);
    assert_eq!(first_boot.choice(), None);

    let mut unfinished = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    unfinished
        .load_global(&save(&[("g_ex", &0u32.to_le_bytes())]))
        .unwrap();
    assert_eq!(run(&mut unfinished), ["tag after"]);

    let mut finished = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    let records: [(&str, &[u8]); 3] = [
        ("g_unknown", &[9; 4]),
        ("s_scene", &7u32.to_le_bytes()),
        // A record longer than its variable fills only the variable.
        ("g_ex", &[1, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF]),
    ];
    finished.load_global(&save(&records)).unwrap();
    assert_eq!(run(&mut finished), Vec::<String>::new());
    assert_eq!(finished.choice(), Some(&[0, 1][..]));
    let memory = finished.save().unwrap().vm.memory;
    assert_eq!(
        memory[..8],
        [1, 0, 0, 0, 0, 0, 0, 0],
        "s_scene is not loaded, and g_ex's extra bytes stay out"
    );
}

#[test]
fn a_global_save_cut_short_is_an_error() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    let bytes = save(&[("g_ex", &1u32.to_le_bytes())]);
    assert!(engine.load_global(&bytes[..bytes.len() - 1]).is_err());
}

#[test]
fn a_slot_load_keeps_the_globals_and_rolls_back_the_rest() {
    let mut exec = exec();
    exec.variables.push(Variable {
        name: "count".into(),
        class: 0,
        address: COUNT,
        size: 4,
        convention: 0,
    });
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine
        .load_global(&save(&[("g_ex", &1u32.to_le_bytes())]))
        .unwrap();
    run(&mut engine);
    // An older save: made before g_ex was set, with count at 7.
    let mut older = engine.save().unwrap();
    older.vm.memory[G_EX as usize..][..4].copy_from_slice(&0u32.to_le_bytes());
    older.vm.memory[COUNT as usize..][..4].copy_from_slice(&7u32.to_le_bytes());

    engine.load(older, &mut None_).unwrap();

    let saved = loop {
        if let Ok(saved) = engine.save() {
            break saved;
        }
        engine.step(&mut Log::default(), &mut None_).unwrap();
        assert!(engine.frame < 100, "the loaded page settles");
    };
    let memory = saved.vm.memory;
    assert_eq!(
        memory[G_EX as usize..][..4],
        1u32.to_le_bytes(),
        "g_ex stays"
    );
    assert_eq!(
        memory[COUNT as usize..][..4],
        7u32.to_le_bytes(),
        "count goes back"
    );
}

/// A flag the last run set comes back from our system file at the next boot, as `global.dat` brings it on the PC; a
/// global the script no longer has is passed over.
#[test]
fn a_boot_after_the_flag_was_set_takes_it_from_the_system_file() {
    let exec = exec();
    let mut store = saves::slot::Memory::default();

    let mut first_run = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    assert!(
        first_run.load_system(&mut store).unwrap(),
        "no system file yet: global.dat may load"
    );
    first_run
        .load_global(&save(&[("g_ex", &1u32.to_le_bytes())]))
        .unwrap();
    first_run.store_system(&mut store).unwrap();

    let mut next_boot = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    assert!(!next_boot.load_system(&mut store).unwrap());
    run(&mut next_boot);
    assert_eq!(next_boot.choice(), Some(&[0, 1][..]), "g_ex came back");
}

/// A damaged system file is set aside whole and the game starts as new.
#[test]
fn a_damaged_system_file_is_set_aside_and_the_game_starts_as_new() {
    use saves::slot::Store;

    let exec = exec();
    let mut store = saves::slot::Memory::default();
    store.write(saves::system::FILE_NAME, b"MSYS").unwrap();

    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    assert!(
        !engine.load_system(&mut store).unwrap(),
        "global.dat does not load over it"
    );
    assert_eq!(run(&mut engine), ["tag after"], "a first boot's run");
    engine.store_system(&mut store).unwrap();
    assert_eq!(
        store.read("system-damaged-1.msy", usize::MAX).unwrap(),
        b"MSYS"
    );
}

/// Loading a slot builds a fresh engine: what a newer build kept in the system file must still be written back.
#[test]
fn a_slot_load_keeps_the_system_files_unknown_sections() {
    let exec = exec();
    let mut store = saves::slot::Memory::default();
    let kept = saves::system::System {
        globals: vec![("g_ex".to_owned(), 1u32.to_le_bytes().to_vec())],
        read: Vec::new(),
        picked: Vec::new(),
        config: Vec::new(),
        seen: Vec::new(),
        scenes: Vec::new(),
        unknown: vec![("later".to_owned(), b"kept".to_vec())],
    };
    saves::system::store(&mut store, &kept).unwrap();

    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.load_system(&mut store).unwrap();
    run(&mut engine);
    let save = engine.save().unwrap();
    engine.load(save, &mut None_).unwrap();
    engine.store_system(&mut store).unwrap();
    let saves::system::Found::Read(written) = saves::system::load(&mut store).unwrap() else {
        panic!("the system file reads")
    };
    assert_eq!(written.unknown, kept.unknown);
}

/// A store whose files cannot be listed or read for now, as a card error or a locked folder gives; writes still land.
struct Locked(saves::slot::Memory);

impl saves::slot::Store for Locked {
    fn now(&self) -> u64 {
        self.0.now()
    }

    fn list(&self) -> Result<Vec<String>, String> {
        Err("locked".to_owned())
    }

    fn read(&self, _: &str, _: usize) -> Result<Vec<u8>, String> {
        Err("locked".to_owned())
    }

    fn write(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.0.write(name, bytes)
    }

    fn write_over(&mut self, name: &str, previous: &str, bytes: &[u8]) -> Result<(), String> {
        self.0.write_over(name, previous, bytes)
    }

    fn thumbnail(&mut self) -> Result<saves::slot::Thumbnail, String> {
        self.0.thumbnail()
    }
}

/// A system file the boot cannot read starts the game as new, says so, and is not written over during the run.
#[test]
fn an_unreadable_system_file_starts_the_game_as_new_and_stands() {
    use saves::slot::Store;

    let exec = exec();
    let kept = saves::system::System {
        globals: vec![("g_ex".to_owned(), 1u32.to_le_bytes().to_vec())],
        read: Vec::new(),
        picked: Vec::new(),
        config: Vec::new(),
        seen: Vec::new(),
        scenes: Vec::new(),
        unknown: Vec::new(),
    };
    let mut memory = saves::slot::Memory::default();
    saves::system::store(&mut memory, &kept).unwrap();
    let before = memory.read(saves::system::FILE_NAME, usize::MAX).unwrap();
    let mut store = Locked(memory);

    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    assert!(
        !engine.load_system(&mut store).unwrap(),
        "global.dat does not load over it"
    );
    assert_eq!(engine.run.missing.len(), 1, "the boot says so");
    assert_eq!(run(&mut engine), ["tag after"], "a first boot's run");
    engine.store_system(&mut store).unwrap();
    assert_eq!(
        store.0.read(saves::system::FILE_NAME, usize::MAX).unwrap(),
        before
    );
}

/// A damaged system file that cannot be set aside is not written over either.
#[test]
fn a_damaged_system_file_that_cannot_be_set_aside_stands() {
    use saves::slot::Store;

    let exec = exec();
    let mut store = saves::slot::Memory::default();
    store.write(saves::system::FILE_NAME, b"MSYS").unwrap();
    store.full = true;

    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    assert!(!engine.load_system(&mut store).unwrap());
    run(&mut engine);
    engine.store_system(&mut store).unwrap();
    assert_eq!(
        store.read(saves::system::FILE_NAME, usize::MAX).unwrap(),
        b"MSYS"
    );
}

/// Config's frame, and a made-up game page with its Window Mode row where the real one has it.
struct GamePage;

impl Pictures for GamePage {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        None_.picture(name)
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        None_.mask(name)
    }

    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        let body = match path {
            "screen/config/config.svg" => "",
            "screen/config/game.svg" => {
                "<ui:button id='screen_window_opt' tabstop='true' x='101' y='221' width='238' height='55'/>\
                 <ui:button id='screen_full_opt' tabstop='true' x='353' y='221' width='238' height='55'/>"
            }
            _ => return Err(format!("no screen {path}")),
        };
        Ok(Some(format!(
            "<svg width='640px' height='360px'><g transform='scale(0.8)'>{body}</g></svg>"
        )))
    }
}

/// Config's switch sets `g_hint`, which the script reads at its branch: off, the default, goes past it, and on enters it
/// at the next boot too, until the switch turns it off.
#[test]
fn configs_switch_opens_the_scripts_extra_branch_from_then_on() {
    let mut exec = exec();
    exec.variables[0].name = "g_hint".into();
    let mut store = saves::slot::Memory::default();
    // The centres of Yes and No on the display.
    let (yes, no) = ((165.0, 188.0), (354.0, 188.0));
    for (press, open) in [
        (None, false),
        (Some(yes), true),
        (None, true),
        (Some(no), false),
    ] {
        let mut boot = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
        boot.load_system(&mut store).unwrap();
        boot.config = Some(ConfigScreen::new(Page::Game, Pad::Pc));
        boot.step(&mut Log::default(), &mut GamePage).unwrap();
        if let Some((x, y)) = press {
            boot.input(Input::Tap { x, y }, &mut Log::default())
                .unwrap();
        }
        boot.step(&mut Log::default(), &mut GamePage).unwrap();
        assert_eq!(boot.script_variable("g_hint"), Some(open.into()));
        let screen = boot.config.as_ref().unwrap();
        let system = saves::system::System::default();
        assert_eq!(screen.checked(&system, "branch_yes_opt"), open);
        assert_eq!(screen.checked(&system, "branch_no_opt"), !open);
        boot.store_system(&mut store).unwrap();

        let mut next = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
        next.load_system(&mut store).unwrap();
        let tags = run(&mut next);
        if open {
            assert_eq!(next.choice(), Some(&[0, 1][..]), "the branch opens");
        } else {
            assert_eq!(tags, ["tag after"], "the script goes past the branch");
        }
    }
}

/// The script reads the switch only where the branch starts. A save made inside the branch goes on inside it with the
/// switch off, and loading that save does not turn the switch on again.
#[test]
fn a_save_inside_the_extra_branch_loads_there_with_the_switch_off() {
    let mut exec = exec();
    exec.variables[0].name = "g_hint".into();
    let mut store = saves::slot::Memory::default();
    let set = |store: &mut saves::slot::Memory, place: (f32, f32)| {
        let (x, y) = place;
        let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
        engine.load_system(store).unwrap();
        engine.config = Some(ConfigScreen::new(Page::Game, Pad::Pc));
        engine.step(&mut Log::default(), &mut GamePage).unwrap();
        engine
            .input(Input::Tap { x, y }, &mut Log::default())
            .unwrap();
        engine.step(&mut Log::default(), &mut GamePage).unwrap();
        engine.store_system(store).unwrap();
    };
    set(&mut store, (165.0, 188.0));
    let mut inside = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    inside.load_system(&mut store).unwrap();
    run(&mut inside);
    assert!(inside.choice().is_some(), "the branch is open");
    let save = inside.save().unwrap().to_bytes().unwrap();

    set(&mut store, (354.0, 188.0));
    let mut next = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    next.load_system(&mut store).unwrap();
    next.load(saves::Save::from_bytes(&save).unwrap(), &mut None_)
        .unwrap();
    run(&mut next);
    assert_eq!(next.choice(), inside.choice(), "still inside the branch");
    assert_eq!(next.script_variable("g_hint"), Some(0), "still off");
}
