use std::sync::Arc;

use engine::{Audio, Engine, Input, MaskError, Mode, Pictures, config};
use format::exec::{Exec, Variable};
use gfx::TextureId;
use scene::Layer;
use test_script::Script;
use trace::{Event, Sink};

struct None_;

const YES_NO_SVG: &str = "<svg width='640px' height='360px'><g transform='scale(0.8)'>
    <image id='frame' x='0' y='0' width='1280' height='720' xlink:href='./frame.png'/>
    <ui:button tabstop='true' id='yes_btn' x='325' y='295' width='310' height='69' off='#yes'/>
    <ui:button tabstop='true' id='no_btn' x='647' y='295' width='310' height='69' off='#no'/>
    <image id='yes' x='324' y='292' width='312' height='72' xlink:href='./yes_n.png'/>
    <image id='no' x='644' y='292' width='316' height='72' xlink:href='./no_n.png'/>
    </g></svg>";

impl Pictures for None_ {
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

fn exec() -> Exec {
    exec_waiting(None)
}

fn exec_waiting(ms: Option<u32>) -> Exec {
    let mut script = Script::new();
    script.page(7);
    if let Some(ms) = ms {
        script.wait(ms);
    }
    script.page(8).page(9).choice(&[("a", true)]).build()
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
    assert_eq!(first.page, [8]);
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
    assert_eq!(engine.page, [9]);
    assert_eq!(engine.read_mark(), Some(8));
    engine.load(older, &mut None_).unwrap();
    assert_eq!(engine.page, [7]);
    assert_eq!(engine.read_mark(), Some(8));
}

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
    while engine.page != [9] && frames < 30 {
        steps(&mut engine, 1);
        frames += 1;
    }
    assert_eq!(engine.page, [9], "two read pages turned");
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
    assert_ne!(engine.page, [9], "the read page 8 waits for a click");
}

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
    assert_eq!(engine.read_mark(), Some(9), "the unread pages turned");
    assert!(engine.skip.on);
}

#[test]
fn shift_with_the_held_skip_turns_unread_pages() {
    let exec = exec();
    let mut engine = boot(&exec, &mut saves::slot::Memory::default());
    engine.skip.held = true;
    steps(&mut engine, 30);
    assert_eq!(engine.page, [7], "unread text holds Ctrl's skip");
    engine.skip.unread = true;
    steps(&mut engine, 30);
    assert_eq!(engine.read_mark(), Some(9));
}

#[test]
fn skip_ends_a_timed_wait_at_both_speeds() {
    let exec = exec_waiting(Some(1000));
    for high in ["FALSE", "TRUE"] {
        let mut store = saves::slot::Memory::default();
        let mut first = boot(&exec, &mut store);
        first.set_config("SkipMode", "all".to_owned());
        first.set_config("SkipSpeedHigh", high.to_owned());
        first.store_system(&mut store).unwrap();

        let mut engine = boot(&exec, &mut store);
        engine.skip.held = true;
        steps(&mut engine, 10);
        assert_eq!(
            engine.read_mark(),
            Some(9),
            "SkipSpeedHigh {high}, a third of the wait gone"
        );
        steps(&mut engine, 30);
        assert_eq!(
            engine.read_mark(),
            Some(9),
            "SkipSpeedHigh {high}, the wait over"
        );
    }
}

fn exec_typed() -> Exec {
    let mut script = Script::new();
    for _ in 0..10 {
        script.text("abcdefgh");
    }
    script.page(7).page(8).page(9).build()
}

/// The second page turns two frames after the first, and the third at 83.2 ms, one frame on.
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
        let shown = engine.page.clone();
        steps(&mut engine, 1);
        if engine.page != shown {
            turns.push((frame, shown));
        }
    }
    let each_41_6_ms = [(0, vec![7]), (2, vec![8]), (3, vec![9])];
    assert_eq!(turns, each_41_6_ms);
}

fn exec_tags(tags: &[&str]) -> Exec {
    Script::new()
        .page(7)
        .tags(tags)
        .page(8)
        .page(9)
        .choice(&[("a", true)])
        .build()
}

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
    assert_eq!(engine.read_mark(), Some(9), "the 2 s layer wait passed");
}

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
    assert_eq!(engine.read_mark(), Some(9), "the 1 s effect passed");
}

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
        [8],
        "the page turned and the wait after it passed in one frame"
    );
}

fn exec_out(choice: bool) -> Exec {
    exec_pages(9, choice)
}

fn exec_pages(last: u32, choice: bool) -> Exec {
    pages(&mut Script::new(), last, choice, |_| {}).build()
}

fn pages(
    script: &mut Script,
    last: u32,
    choice: bool,
    before_8: impl Fn(&mut Script),
) -> &mut Script {
    for message in 7..=last {
        if message == 8 {
            before_8(script);
        }
        script.page(message);
        if choice && message == 8 {
            script.choice(&[("a", true), ("b", true)]);
        }
    }
    script
}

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

/// The PC asks at the label, before the first `_ms_out`.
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

#[test]
fn skip_mode_auto_does_not_ask_at_an_unread_label() {
    let exec = exec_out(true);
    let mut store = read_pages(&exec, 0, "auto");
    let mut engine = boot_unchecked(&exec, &mut store);
    steps(&mut engine, 30);
    assert!(engine.yes_no.is_none());
    assert_eq!(engine.page, [7]);
}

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

#[test]
fn open_face_off_takes_the_edge() {
    let exec = exec_out(false);
    let mut engine = boot_unchecked(&exec, &mut saves::slot::Memory::default());
    assert!(engine.open_face());
    engine.set_config("OpenFace", "FALSE".to_owned());
    assert!(!engine.open_face());
}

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

#[test]
fn skip_mode_autos_jump_runs_to_the_scenarios_end() {
    let exec = exec_out(false);
    let mut store = read_pages(&exec, 3, "auto");
    let mut engine = boot_unchecked(&exec, &mut store);
    answer(&mut engine, Input::Confirm);
    steps(&mut engine, 30);
    assert!(engine.end.is_some(), "the script ended inside the jump");
}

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

/// The music is track 7 (message 140) and the looping effect 5 (messages 182 and 143). Track 9 starts inside the jump.
fn exec_sounding() -> Exec {
    let mut script = Script::behind(|_| {});
    script.send(140, 7, 0).send(182, 1, 0).send(143, 5, 0);
    script.label(test_script::STORY);
    let track_9 = |script: &mut Script| {
        script.send(140, 9, 0);
    };
    pages(&mut script, 9, true, track_9).build()
}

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

#[test]
fn the_jump_to_the_next_choice_shows_no_effect() {
    let pages_alone = exec_out(true);
    let effect = |script: &mut Script| {
        script.tag("<ef src='effect2'>");
    };
    let exec = pages(&mut Script::new(), 9, true, effect).build();
    // The marks are read on the pages alone: a click does not pass the running effect.
    let mut store = read_pages(&pages_alone, 2, "auto");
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

/// The music's 300 ms fade starts on the cover's first frame.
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
    let mut skips = Vec::new();
    for _ in 0..40 {
        steps(&mut engine, 1);
        skips.push(engine.running().eq([engine::marks::Running::Skip]));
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
    assert!(skips[start..end].iter().all(|&skips| skips), "{skips:?}");
    assert!(!skips[end], "the choice waits");
}

/// A label may open on a wait with no message on its page.
#[test]
fn skip_passes_a_wait_without_a_message_in_read_text_alone() {
    let mut script = Script::new();
    script.page(7).label("next").turn().page(8).page(9);
    let exec = script.choice(&[("a", true)]).build();
    for read in [false, true] {
        let mut store = saves::slot::Memory::default();
        let mut first = boot(&exec, &mut store);
        turn(&mut first);
        if read {
            for _ in 0..4 {
                turn(&mut first);
                steps(&mut first, 12);
            }
            assert_eq!(first.read_mark(), Some(9));
        }
        first.store_system(&mut store).unwrap();

        let mut engine = boot(&exec, &mut store);
        engine.skip.held = true;
        steps(&mut engine, 40);
        assert_eq!(engine.choice().is_some(), read);
        assert_eq!(engine.read_mark(), read.then_some(9));
    }
}
