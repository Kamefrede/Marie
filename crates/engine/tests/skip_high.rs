//! High skip (`SkipSpeedHigh`) turns several read pages a frame, as the PC turns its 239 pages from New Game to the
//! first choice in 1.4 s of its 60 Hz frames (dialog-26 `align-after.txt`): up to 8 a frame, nothing of a passed page
//! drawn. Normal skip turns one a frame.

use engine::{Audio, Engine, Input, MaskError, Mode, Pictures};
use format::exec::{Exec, Function, Label};
use gfx::TextureId;
use scene::Layer;
use trace::{Event, Sink};

const SEND_MESSAGE: u8 = 0;
const TAG: u8 = 1;
const GET_RESULT: u8 = 2;
const PAGES: u32 = 30;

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

/// `main` appends messages 0 to [`PAGES`] - 1 to one page, a page wait after each.
fn exec() -> Exec {
    let mut code = Vec::new();
    for message in 0..PAGES {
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

/// [`exec`] with an `<se>` and message 142's voice `v` before each message.
fn voiced_exec() -> Exec {
    let mut exec = exec();
    let mut data = Vec::new();
    let mut string = |text: &str| {
        let offset = u8::try_from(data.len()).unwrap();
        data.extend(text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
        offset
    };
    let se = string("<se src='s'>");
    let voice = string("v");
    let mut code = Vec::new();
    for message in 0..PAGES {
        // 0x09 pushes a data string, 0x0F a zero, 0x11 a byte.
        code.extend([0x09, se, 0x04, TAG, 1, 0x0E]);
        code.extend([
            0x09,
            voice,
            0x0F,
            0x11,
            142,
            0x0F,
            0x04,
            SEND_MESSAGE,
            4,
            0x0E,
        ]);
        call(&mut code, SEND_MESSAGE, &[0, 224, 0, message]);
        call(&mut code, SEND_MESSAGE, &[0, 221]);
    }
    code.push(0x05);
    exec.code = code;
    exec.data = data;
    exec.functions.push(Function {
        name: "tag".into(),
        id: TAG.into(),
        offset: 0,
    });
    exec
}

/// [`exec`] with a timed `<wait>` before each message.
fn waiting_exec() -> Exec {
    let mut exec = exec();
    let wait: Vec<u8> = "<wait time='0.01'>"
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    let mut code = Vec::new();
    for message in 0..PAGES {
        // 0x09 pushes a data string.
        code.extend([0x09, 0, 0x04, TAG, 1, 0x0E]);
        call(&mut code, SEND_MESSAGE, &[0, 224, 0, message]);
        call(&mut code, SEND_MESSAGE, &[0, 221]);
    }
    code.push(0x05);
    exec.code = code;
    exec.data = wait;
    exec.functions.push(Function {
        name: "tag".into(),
        id: TAG.into(),
        offset: 0,
    });
    exec
}

/// The voices and `<se>`s the engine started.
fn sounds(engine: &Engine<'_>) -> usize {
    engine
        .audio
        .iter()
        .filter(|audio| matches!(audio, Audio::Voice { .. } | Audio::Se { .. }))
        .count()
}

/// An engine at message 0's page wait with `SkipSpeedHigh` `high` and `SkipMode` `mode`, whose store read up to
/// message `read` when given.
fn boot<'a>(exec: &'a Exec, high: &str, mode: &str, read: Option<u32>) -> Engine<'a> {
    let mut store = saves::slot::Memory::default();
    let mut first = Engine::new(exec, Vec::new(), TextureId(0)).unwrap();
    first.run.mode = Mode::Play;
    first.load_system(&mut store).unwrap();
    if let Some(read) = read {
        first.set_config("SkipMode", "all".to_owned());
        first.skip.held = true;
        while first.page.len() <= usize::try_from(read).unwrap() + 1 {
            first.step(&mut Ignore, &mut None_).unwrap();
        }
    }
    first.set_config("SkipMode", mode.to_owned());
    first.set_config("SkipSpeedHigh", high.to_owned());
    first.store_system(&mut store).unwrap();

    let mut engine = Engine::new(exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = Mode::Play;
    engine.load_system(&mut store).unwrap();
    for _ in 0..10 {
        engine.step(&mut Ignore, &mut None_).unwrap();
    }
    assert_eq!(engine.page, [0]);
    engine
}

/// The pages each of the first `frames` frames turned with skip held.
fn turns(engine: &mut Engine<'_>, frames: usize) -> Vec<usize> {
    engine.skip.held = true;
    (0..frames)
        .map(|_| {
            let shown = engine.page.len();
            engine.step(&mut Ignore, &mut None_).unwrap();
            engine.page.len() - shown
        })
        .collect()
}

#[test]
fn high_skip_turns_eight_pages_a_frame_and_normal_one() {
    let exec = exec();
    let mut high = boot(&exec, "TRUE", "all", None);
    assert_eq!(turns(&mut high, 4), [8, 8, 8, 5]);
    let mut normal = boot(&exec, "FALSE", "all", None);
    assert_eq!(turns(&mut normal, 4).iter().max(), Some(&1));
}

/// Normal skip turns a page each 41.6 ms, as the PC's page costs 2 to 3 of its 60 Hz frames: at 30 fps, pages take one
/// frame and two by turns, 4 pages in 5 frames.
#[test]
fn normal_skip_turns_a_page_each_41_ms() {
    let exec = exec();
    let mut engine = boot(&exec, "FALSE", "all", None);
    let turned = turns(&mut engine, 25);
    assert!(turned.iter().all(|&pages| pages <= 1));
    assert_eq!(turned.iter().sum::<usize>(), 20);
}

/// Under normal skip a page costs its script steps at one per PC frame (16.7 ms): a timed wait adds 4 to the page's
/// 2.5, so 25 frames at 30 fps (833 ms) turn 8 or 9 of these pages, not 20 (main-3, `ma_11_11_d` and dialog-26).
#[test]
fn normal_skip_pays_a_timed_wait_four_pc_steps() {
    let exec = waiting_exec();
    let mut engine = boot(&exec, "FALSE", "all", None);
    let turned: usize = turns(&mut engine, 25).iter().sum();
    assert!((8..=9).contains(&turned), "{turned} pages in 25 frames");
}

/// The passed pages are marked read although none was drawn.
#[test]
fn high_skip_marks_the_pages_it_passes_read() {
    let exec = exec();
    let mut engine = boot(&exec, "TRUE", "all", None);
    turns(&mut engine, 2);
    assert_eq!(engine.page.len(), 17);
    assert_eq!(engine.read_mark(), Some(15));
}

/// The first unread page stops the run within the frame, and the skip with it.
#[test]
fn high_skip_stops_at_the_first_unread_page() {
    let exec = exec();
    let mut engine = boot(&exec, "TRUE", "readonly", Some(4));
    assert_eq!(engine.read_mark(), Some(4));
    turns(&mut engine, 1);
    assert_eq!(engine.page.len(), 6, "messages 0 to 4 read, 5 shown");
    turns(&mut engine, 3);
    assert!(!engine.skip.on, "the unread page stopped the skip");
    assert_eq!(engine.page.len(), 6);
}

/// A press stops the skip, and no page turns after it.
#[test]
fn a_press_stops_a_high_skip() {
    let exec = exec();
    let mut engine = boot(&exec, "TRUE", "all", None);
    turns(&mut engine, 1);
    engine.input(engine::Input::Back, &mut Ignore).unwrap();
    assert!(!engine.skip.on);
    let at_press = engine.page.len();
    engine.skip.held = false;
    for _ in 0..10 {
        engine.step(&mut Ignore, &mut None_).unwrap();
    }
    assert_eq!(engine.page.len(), at_press);
}

/// A page a skip passes starts neither its voice nor its `<se>`, at either speed, as the PC's 239 skipped pages
/// create no sound buffer but music's (dialog-29 `voices.txt`).
#[test]
fn a_skip_starts_no_voice_or_se_of_the_pages_it_passes() {
    let exec = voiced_exec();
    for high in ["TRUE", "FALSE"] {
        let mut engine = boot(&exec, high, "all", None);
        assert_eq!(
            sounds(&engine),
            2,
            "message 0's page, before the skip, sounds"
        );
        turns(&mut engine, 8);
        assert!(engine.page.len() > 4);
        assert_eq!(sounds(&engine), 2, "{high}: no passed page sounds");
    }
}

/// A passed `<se>` starts nothing and still stops the effect playing, so a looping one does not sound on through the
/// skip, as on the PC (main-11 run `pro`).
#[test]
fn a_passed_se_stops_the_effect_playing() {
    let exec = voiced_exec();
    for high in ["TRUE", "FALSE"] {
        let mut engine = boot(&exec, high, "all", None);
        engine.audio.clear();
        turns(&mut engine, 8);
        assert!(
            engine.audio.contains(&Audio::SeStop { ms: 0 }),
            "{high}: {:?}",
            engine.audio
        );
    }
}

/// The unread page a skip stops on starts its voice and its `<se>`; the read pages before it start none.
#[test]
fn the_unread_page_a_skip_stops_on_sounds() {
    let exec = voiced_exec();
    for high in ["TRUE", "FALSE"] {
        let mut engine = boot(&exec, high, "readonly", Some(4));
        engine.audio.clear();
        turns(&mut engine, 8);
        assert!(!engine.skip.on);
        assert_eq!(engine.page.len(), 6, "messages 0 to 4 read, 5 shown");
        assert_eq!(
            sounds(&engine),
            2,
            "{high}: message 5's voice and <se> only"
        );
    }
}

/// [`exec`] with `before` run ahead of message `at`.
fn exec_breaking(at: u32, before: impl Fn(&mut Vec<u8>, &mut Vec<u8>)) -> Exec {
    let mut exec = exec();
    let mut code = Vec::new();
    let mut data = Vec::new();
    for message in 0..PAGES {
        if message == at {
            before(&mut code, &mut data);
        }
        call(&mut code, SEND_MESSAGE, &[0, 224, 0, message]);
        call(&mut code, SEND_MESSAGE, &[0, 221]);
    }
    code.push(0x05);
    exec.code = code;
    exec.data = data;
    exec.functions.push(Function {
        name: "tag".into(),
        id: TAG.into(),
        offset: 0,
    });
    exec.functions.push(Function {
        name: "System_GetResult".into(),
        id: GET_RESULT.into(),
        offset: 0,
    });
    exec
}

fn tag(code: &mut Vec<u8>, data: &mut Vec<u8>, text: &str) {
    let offset = u16::try_from(data.len()).unwrap();
    data.extend(text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
    code.push(0x0A);
    code.extend(offset.to_le_bytes());
    code.extend([0x04, TAG, 1, 0x0E]);
}

/// A choice (messages 115, 116, 117) stops a high skip's run within the frame; the skip stays on to run past the answer
/// (leftovers-10 run f, `SkipSpeedHigh` TRUE, F8 once: the options fade in, no page turns until the answer, 521 pages
/// after it).
#[test]
fn a_choice_stops_a_high_skip() {
    let exec = exec_breaking(3, |code, data| {
        call(code, SEND_MESSAGE, &[0, 115, 0]);
        let offset = u32::try_from(data.len()).unwrap() + vm::DATA_BASE;
        data.extend("a".encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
        call(code, SEND_MESSAGE, &[0, 116, 0x1_0001, offset]);
        call(code, SEND_MESSAGE, &[0, 117, 0]);
        call(code, GET_RESULT, &[]);
    });
    let mut engine = boot(&exec, "TRUE", "all", None);
    assert_eq!(turns(&mut engine, 3), [2, 0, 0]);
    assert!(engine.choice().is_some());
    assert!(engine.skip.on);
}

/// Pictures that are still loading: `p` never becomes resident.
struct Loading;

impl Pictures for Loading {
    fn picture(&mut self, _: &str) -> Result<Option<Layer>, String> {
        Ok(None)
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Err(MaskError::Failed(format!("no mask {name}")))
    }
}

/// A picture still loading does not hold a high skip: the pages after it run on.
#[test]
fn a_high_skip_runs_past_a_picture_still_loading() {
    let exec = exec_breaking(3, |code, data| tag(code, data, "<cg src='p'>"));
    let mut instant = boot(&exec, "TRUE", "all", None);
    let mut engine = boot(&exec, "TRUE", "all", None);
    engine.skip.held = true;
    let turned: Vec<usize> = (0..3)
        .map(|_| {
            let shown = engine.page.len();
            engine.step(&mut Ignore, &mut Loading).unwrap();
            engine.page.len() - shown
        })
        .collect();
    assert_eq!(turned, turns(&mut instant, 3));
    assert!(engine.skip.on, "the skip runs on");
}

/// Counts the lookaheads the engine runs.
#[derive(Default)]
struct Aheads(usize);

impl Pictures for Aheads {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        Err(format!("no picture {name}"))
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Err(MaskError::Failed(format!("no mask {name}")))
    }

    fn look_ahead(&mut self, on: bool) {
        self.0 += usize::from(on);
    }
}

/// A high skip looks ahead once, from the page it stops on: the card works for the page it stands on until then.
#[test]
fn a_high_skip_looks_ahead_from_the_page_it_stops_on() {
    let exec = exec();
    let mut engine = boot(&exec, "TRUE", "all", None);
    engine.skip.held = true;
    for _ in 0..3 {
        let mut aheads = Aheads::default();
        let shown = engine.page.len();
        engine.step(&mut Ignore, &mut aheads).unwrap();
        assert_eq!(engine.page.len() - shown, 8);
        assert_eq!(aheads.0, 0);
    }
    engine.skip.on = false;
    let mut aheads = Aheads::default();
    engine.step(&mut Ignore, &mut aheads).unwrap();
    engine.step(&mut Ignore, &mut aheads).unwrap();
    assert_eq!(aheads.0, 1);
}

/// Presses the skip button for `frames` steps, releases it for one, and says whether the skip is on.
fn press(engine: &mut Engine<'_>, frames: usize) -> bool {
    engine.input(engine::Input::Skip, &mut Ignore).unwrap();
    engine.skip.held = true;
    for _ in 0..frames {
        engine.step(&mut Ignore, &mut None_).unwrap();
    }
    engine.skip.held = false;
    engine.step(&mut Ignore, &mut None_).unwrap();
    engine.skip.on
}

/// R toggles the skip (research/controls.md): a short press leaves it on, the next press turns it off although that
/// press also sends [`engine::Input::Skip`], and the release of a press held half a second turns it off.
#[test]
fn the_skip_button_toggles_the_skip_and_a_long_hold_skips_only_while_held() {
    let exec = exec();
    let mut engine = boot(&exec, "FALSE", "all", None);
    assert!(press(&mut engine, 2), "a short press starts the skip");
    let turned = engine.page.len();
    assert!(!press(&mut engine, 2), "the next short press stops it");
    let stopped = engine.page.len();
    engine.step(&mut Ignore, &mut None_).unwrap();
    assert!(turned > 1 && engine.page.len() == stopped);
    assert!(
        !press(&mut engine, 15),
        "a held press skips only while held"
    );
}

/// Pictures with one movie, `m`, ten frames long.
struct OneMovie;

impl Pictures for OneMovie {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        assert_eq!(name, "m");
        Ok(Some(Layer {
            content: scene::Content::Movie {
                tile: scene::Tile {
                    texture: TextureId(1),
                    x: 0,
                    y: 0,
                    width: 800,
                    height: 600,
                    shown: [800, 600],
                    border: 0,
                },
                start: 0,
                length: 333_333,
                once: false,
            },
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
}

/// A movie (message 240) ends a high skip's run within its frame, as a timed wait does not: the skip ends the movie on
/// the next frame and runs on. **Assumed**, as the PC's skip over a movie is unread.
#[test]
fn a_movie_ends_a_high_skip_run() {
    let exec = exec_breaking(3, |code, data| {
        let offset = u32::try_from(data.len()).unwrap() + vm::DATA_BASE;
        data.extend("m".encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
        call(code, SEND_MESSAGE, &[0, 240, 0, offset]);
    });
    let mut engine = boot(&exec, "TRUE", "all", None);
    engine.skip.held = true;
    let turned: Vec<usize> = (0..3)
        .map(|_| {
            let shown = engine.page.len();
            engine.step(&mut Ignore, &mut OneMovie).unwrap();
            engine.page.len() - shown
        })
        .collect();
    assert_eq!(
        turned,
        [2, 8, 8],
        "the run stops at the movie, the next frame skips it"
    );
    assert!(engine.skip.on);
}

/// A skip started while the page's voice sounds fades it out over 300 ms, as a click does under `VoiceCut`: on the PC
/// Ctrl held 418 ms into a voice set it to play 100 -> 0 over 300 ms 43 ms on, with the first skipped wait (leftovers-7
/// run h3, `ke_12_ke_12m`, `SkipSpeedHigh` on).
#[test]
fn a_skip_started_on_a_sounding_voice_fades_it_over_300_ms() {
    let exec = voiced_exec();
    for high in ["TRUE", "FALSE"] {
        let mut engine = boot(&exec, high, "all", None);
        assert!(
            engine
                .audio
                .iter()
                .any(|audio| matches!(audio, Audio::Voice { .. })),
            "message 0's voice sounds"
        );
        engine.audio.clear();
        turns(&mut engine, 1);
        assert_eq!(
            engine.audio.first(),
            Some(&Audio::VoiceStop { ms: 300 }),
            "{high}: {:?}",
            engine.audio
        );
    }
}

/// The skip switched on while the page's voice sounds fades it over 500 ms at once, by the menu's button on the PC
/// (leftovers-21 r3: 490 ms, begun before the page turned) and by the Vita's R and Right, the same switch; the turn's own
/// 300 ms stop then has no voice to fade.
#[test]
fn the_skip_switched_on_over_a_voice_fades_it_over_500_ms_at_once() {
    let exec = voiced_exec();
    for right in [true, false] {
        let mut engine = boot(&exec, "FALSE", "all", None);
        engine.pad = engine::Pad::Vita;
        engine.audio.clear();
        if right {
            engine.input(Input::Right, &mut Ignore).unwrap();
        } else {
            engine.skip.held = true;
        }
        for _ in 0..30 {
            engine.step(&mut Ignore, &mut None_).unwrap();
        }
        let stops: Vec<_> = engine
            .audio
            .iter()
            .filter(|audio| matches!(audio, Audio::VoiceStop { .. }))
            .collect();
        assert_eq!(stops, [&Audio::VoiceStop { ms: 500 }], "right {right}");
    }
}
