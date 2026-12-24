//! A page too long for its frame's box shows a screen at a time once the story text's fonts are set, and stays one
//! page: to the reader's clicks at its pauses, skip, auto, the read marks, the backlog and the saves.

use std::sync::Arc;

use engine::voice_pauses::{self, VoicePauses};
use engine::{Audio, Engine, Input, MaskError, Mode, Pictures, VoiceClock};
use format::exec::{Exec, Function, Label};
use gfx::TextureId;
use scene::Layer;
use scene::story::Fonts;
use trace::{Event, Sink};

const LITERATA: &[u8] = include_bytes!("../../glyph/fonts/Literata-24.ttf");
/// 32 letters. The short box holds 4 lines of some 60, so 12 of these take two screens.
const SENTENCE: &str = "The jolly fjord keeps going by. ";
const VOICE: &str = "v_aa0001";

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
    for arg in args.iter().rev() {
        code.push(0x0D);
        code.extend(arg.to_le_bytes());
    }
    code.extend([0x04, 0, u8::try_from(args.len()).unwrap(), 0x0E]);
}

/// `main` shows each of `pages`: its message, an `_ms_out` and a page wait a segment, then `_ms_clear`. In a page's text `|`
/// is a click pause and `~` starts [`VOICE`], which the script plays before the page's
/// first `_ms_out`.
fn exec(pages: &[String]) -> Exec {
    let mut code = Vec::new();
    let mut messages = Vec::new();
    let mut message_index = Vec::new();
    for (page, text) in (0..).zip(pages) {
        let mut units = Vec::new();
        for unit in text.encode_utf16() {
            match char::from_u32(unit.into()) {
                Some('|') => units.extend([0x07, 0x06]),
                Some('~') => {
                    units.extend([0x07, 0x08]);
                    units.extend(VOICE.encode_utf16());
                    units.push(0);
                }
                _ => units.push(unit),
            }
        }
        units.push(0);
        let start = u32::try_from(messages.len()).unwrap();
        messages.extend(units.iter().flat_map(|unit| unit.to_le_bytes()));
        message_index.push(start..u32::try_from(messages.len()).unwrap());

        send(&mut code, &[0, 224, 0, page]);
        for _ in text.matches('~') {
            send(&mut code, &[0, 142, 0, vm::DATA_BASE]);
        }
        for _ in 0..=text.matches('|').count() {
            send(&mut code, &[0, 223]);
            send(&mut code, &[0, 221]);
        }
        send(&mut code, &[0, 222]);
    }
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
        data: format!("{VOICE}\0")
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect(),
        code,
        message_index,
        messages,
    }
}

/// One page of two screens, cut after a sentence, and a short page after it.
fn long_and_short() -> Exec {
    exec(&[SENTENCE.repeat(12), "Short.".to_owned()])
}

fn fonts() -> Fonts {
    Fonts::new(LITERATA, Arc::new([])).unwrap()
}

fn steps(engine: &mut Engine<'_>, frames: u32) {
    for _ in 0..frames {
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
    }
}

fn input(engine: &mut Engine<'_>, input: Input) {
    engine.input(input, &mut Ignore).unwrap();
}

/// A run in play mode at its first page wait, the text's reveal ended.
fn boot(exec: &Exec) -> Engine<'_> {
    let mut engine = Engine::new(exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = Mode::Play;
    engine.run.fonts = Some(fonts());
    whole(&mut engine);
    engine
}

/// Steps until what is on show shows whole.
fn whole(engine: &mut Engine<'_>) {
    steps(engine, 1);
    for _ in 0..600 {
        if engine.reveal().progress >= 1.0 && engine.save().is_ok() {
            return;
        }
        steps(engine, 1);
    }
    panic!("the text never shows whole");
}

/// The screen's first letter and one past its last.
fn screen(engine: &Engine<'_>) -> (usize, usize) {
    let screen = engine.screen().expect("the page is split");
    (screen.start, screen.end)
}

fn voice_stops(engine: &mut Engine<'_>) -> usize {
    std::mem::take(&mut engine.audio)
        .iter()
        .filter(|audio| matches!(audio, Audio::VoiceStop { .. }))
        .count()
}

#[test]
fn a_cut_inside_a_segment_waits_for_one_more_click_and_the_page_stays_one_entry() {
    let exec = long_and_short();
    let mut engine = boot(&exec);
    let (start, cut) = screen(&engine);
    assert_eq!(start, 0);
    assert_eq!(cut % SENTENCE.len(), 0, "the first screen ends a sentence");
    assert!(cut > 0 && cut < 12 * SENTENCE.len());
    assert_eq!((engine.reveal().from, engine.reveal().to), (0, cut));
    steps(&mut engine, 60);
    assert_eq!(screen(&engine), (0, cut), "the screen waits for its click");

    input(&mut engine, Input::Confirm);
    steps(&mut engine, 1);
    assert_eq!(screen(&engine), (cut, 12 * SENTENCE.len()));
    let reveal = engine.reveal();
    assert_eq!((reveal.from, reveal.to), (cut, 12 * SENTENCE.len()));
    assert!(reveal.progress < 1.0, "the next screen types");
    assert_eq!(engine.page, [0]);
    assert_eq!(engine.run.backlog.entries().len(), 0);

    whole(&mut engine);
    input(&mut engine, Input::Confirm);
    steps(&mut engine, 2);
    assert_eq!(engine.page, [1]);
    let filed: Vec<_> = engine.run.backlog.entries().collect();
    assert_eq!(filed.len(), 1, "one page, one entry");
    assert_eq!(filed[0].messages, [0]);
}

#[test]
fn a_click_during_a_screens_reveal_shows_that_screen_whole_and_no_more() {
    let exec = long_and_short();
    let mut engine = boot(&exec);
    let cut = screen(&engine).1;
    for _ in 0..2 {
        input(&mut engine, Input::Confirm);
        steps(&mut engine, 1);
    }
    assert_eq!(screen(&engine).0, cut);
    assert!(engine.reveal().progress >= 1.0);
    assert_eq!(engine.page, [0]);
}

#[test]
fn a_cut_at_a_click_pause_adds_no_click() {
    let exec = exec(&[
        format!("{}|{}", SENTENCE.repeat(6), SENTENCE.repeat(6)),
        "Short.".to_owned(),
    ]);
    let mut engine = boot(&exec);
    let pause = 6 * SENTENCE.len();
    assert_eq!(screen(&engine), (0, pause));
    input(&mut engine, Input::Confirm);
    steps(&mut engine, 1);
    assert_eq!(screen(&engine), (pause, 2 * pause));
    whole(&mut engine);
    input(&mut engine, Input::Confirm);
    steps(&mut engine, 2);
    assert_eq!(engine.page, [1], "two segments, two clicks");
}

#[test]
fn without_the_fonts_a_long_page_is_one_screen() {
    let exec = long_and_short();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = Mode::Play;
    whole(&mut engine);
    assert_eq!(engine.screen(), None);
    assert_eq!(engine.reveal().to, 12 * SENTENCE.len());
    input(&mut engine, Input::Confirm);
    steps(&mut engine, 2);
    assert_eq!(engine.page, [1]);
}

#[test]
fn a_voice_plays_on_over_a_cut_inside_its_segment_and_a_click_pauses_cut_ends_it() {
    let half = SENTENCE.repeat(6);
    for (text, stops_at_cut) in [
        (format!("~{half}{half}"), 0),
        (format!("~{half}|{half}"), 1),
    ] {
        let exec = exec(&[text, "Short.".to_owned()]);
        let mut engine = boot(&exec);
        assert_eq!(voice_stops(&mut engine), 0);
        input(&mut engine, Input::Confirm);
        whole(&mut engine);
        assert!(screen(&engine).0 > 0);
        assert_eq!(voice_stops(&mut engine), stops_at_cut, "Config's VoiceCut");
        input(&mut engine, Input::Confirm);
        steps(&mut engine, 2);
        assert_eq!(voice_stops(&mut engine), 1 - stops_at_cut, "once a voice");
    }
}

#[test]
fn a_page_is_read_once_its_last_screen_is_passed() {
    let exec = long_and_short();
    let mut engine = boot(&exec);
    input(&mut engine, Input::Confirm);
    whole(&mut engine);
    assert_eq!(engine.read_mark(), None, "its first screen alone is not it");
    input(&mut engine, Input::Confirm);
    steps(&mut engine, 2);
    assert_eq!(engine.read_mark(), Some(0));
}

/// Skip over a read page of two screens stops at the unread page after it, at both speeds.
#[test]
fn skip_passes_the_screens_of_a_read_page() {
    let exec = long_and_short();
    for high in ["FALSE", "TRUE"] {
        let mut store = saves::slot::Memory::default();
        let mut engine = boot(&exec);
        for _ in 0..2 {
            input(&mut engine, Input::Confirm);
            whole(&mut engine);
        }
        assert_eq!(engine.page, [1]);
        engine.store_system(&mut store).unwrap();

        let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
        engine.run.mode = Mode::Play;
        engine.run.fonts = Some(fonts());
        engine.load_system(&mut store).unwrap();
        engine.set_config("SkipSpeedHigh", high.to_owned());
        whole(&mut engine);
        assert_eq!(engine.page, [0]);
        let cut = screen(&engine).1;
        engine.skip.on = true;
        for _ in 0..10 {
            steps(&mut engine, 1);
            assert!(
                engine.page == [1] || screen(&engine).1 == cut,
                "its second screen shows"
            );
        }
        assert_eq!(engine.page, [1], "SkipSpeedHigh {high}");
        assert!(!engine.skip.on, "the unread page stops it");
    }
}

/// A frame that ends a skip on a page of two screens shows its first, whole.
#[test]
fn a_page_of_two_screens_costs_a_skip_what_a_short_one_does() {
    const PAGES: usize = 40;
    let passed = |text: &str, high: &str| {
        let exec = exec(&vec![text.to_owned(); PAGES]);
        let mut engine = boot(&exec);
        engine.set_config("SkipMode", "all".to_owned());
        engine.set_config("SkipSpeedHigh", high.to_owned());
        let first = screen(&engine);
        engine.skip.on = true;
        let mut pages = Vec::new();
        for _ in 0..PAGES {
            steps(&mut engine, 1);
            if engine.page != [0] && engine.screen().is_some() {
                assert_eq!(engine.reveal().progress.to_bits(), 1.0_f32.to_bits());
                assert_eq!(screen(&engine), first, "its first screen");
            }
            pages.push(engine.page.clone());
        }
        pages
    };
    for high in ["FALSE", "TRUE"] {
        assert_eq!(passed(&SENTENCE.repeat(12), high), passed("Short.", high));
    }
}

/// Auto's frames from a screen's turn to its own turn, by the letters it reveals at speed 50: `15` ms each and 2,500 ms.
fn auto_frames(letters: usize) -> u32 {
    u32::try_from((15 * letters + 2500) * 30 / 1000).unwrap()
}

#[test]
fn auto_with_no_voice_gives_each_screen_its_own_letters_time() {
    let exec = long_and_short();
    let mut engine = boot(&exec);
    let cut = screen(&engine).1;
    // Auto's switch turns the first screen at once, as it turns a page.
    input(&mut engine, Input::Auto);
    steps(&mut engine, 1);
    assert_eq!(screen(&engine).0, cut);
    // The second screen's reveal outlasts no wait: 25 ms a letter types slower than 15 ms and 2.5 s only past 250.
    let waits = auto_frames(12 * SENTENCE.len() - cut);
    steps(&mut engine, waits - 2);
    assert_eq!(engine.page, [0], "its own letters are not out yet");
    steps(&mut engine, 5);
    assert_eq!(engine.page, [1]);
}

/// Auto at the first screen's cut under a voice of 10 s, whose clock the test sets.
fn auto_under_a_voice(text: String, pause: Option<u32>, played: [u64; 2]) {
    let exec = exec(&[text, "Short.".to_owned()]);
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = Mode::Play;
    engine.run.fonts = Some(fonts());
    engine.auto.on = true;
    engine.sounding.voice = true;
    engine.sounding.voice_clock = Some(ten_seconds(0));
    whole(&mut engine);
    let cut = screen(&engine).1;
    if let Some(ms) = pause {
        engine.run.voice_pauses.insert(0, cut, ms);
    }
    let [before, after] = played;
    engine.sounding.voice_clock = Some(ten_seconds(before));
    steps(&mut engine, 300);
    assert_eq!(screen(&engine), (0, cut), "the voice still reads it");
    engine.sounding.voice_clock = Some(ten_seconds(after));
    steps(&mut engine, 1);
    assert_eq!(screen(&engine).0, cut, "the voice has read it out");
    engine.sounding.voice_clock = Some(ten_seconds(9_990));
    steps(&mut engine, 600);
    assert_eq!(
        engine.page,
        [0],
        "the last screen waits for the voice's end"
    );
    engine.sounding.voice = false;
    steps(&mut engine, 2);
    assert_eq!(engine.page, [1]);
}

const fn ten_seconds(played_ms: u64) -> VoiceClock {
    VoiceClock {
        played_ms,
        length_ms: 10_000,
    }
}

#[test]
fn auto_leaves_a_screen_once_the_voice_has_played_its_share() {
    // 14 sentences: the first screen's share of the voice is its sentences over 14.
    let text = SENTENCE.repeat(14);
    let probe = exec(std::slice::from_ref(&text));
    let sentences = u64::try_from(screen(&boot(&probe)).1 / SENTENCE.len()).unwrap();
    let share = 10_000 * sentences / 14;
    auto_under_a_voice(format!("~{text}"), None, [share - 20, share + 20]);
    // A voice that starts two sentences in covers the 12 after them.
    let share = 10_000 * (sentences - 2) / 12;
    auto_under_a_voice(
        format!("{}~{}", SENTENCE.repeat(2), SENTENCE.repeat(12)),
        None,
        [share - 20, share + 20],
    );
}

#[test]
fn auto_leaves_a_screen_in_the_pause_the_install_found_on_a_page_of_one_voice() {
    let text = SENTENCE.repeat(14);
    auto_under_a_voice(format!("~{text}"), Some(1_234), [1_233, 1_234]);
    // Two voices, the second two sentences in: its share, whatever the table says.
    let text = format!("~{}~{}", SENTENCE.repeat(2), SENTENCE.repeat(12));
    let probe = exec(std::slice::from_ref(&text));
    let sentences = u64::try_from(screen(&boot(&probe)).1 / SENTENCE.len()).unwrap();
    let share = 10_000 * (sentences - 2) / 12;
    auto_under_a_voice(text, Some(1_234), [share - 20, share + 20]);
}

/// The install lists the cuts by the records the engine asks for.
#[test]
fn the_cuts_listed_are_those_the_engine_makes_in_a_page_of_one_voice() {
    let cuts = |text: String| {
        let exec = exec(&[text]);
        let style = scene::story::Style::new(None);
        let cuts = voice_pauses::cuts(&exec, &mut fonts(), &[0], scene::story::SHORT, style);
        let shown = screen(&boot(&exec)).1;
        (cuts, shown)
    };
    let (found, shown) = cuts(format!("~{}", SENTENCE.repeat(14)));
    assert_eq!(found[0].record, shown);
    let sentences = f32::from(u8::try_from(shown / SENTENCE.len()).unwrap());
    assert!((found[0].share - sentences / 14.0).abs() < 0.01);
    let half = SENTENCE.repeat(6);
    assert_eq!(cuts(format!("~{half}|{half}")).0, [], "a click pause's cut");
    assert_eq!(cuts(format!("~{half}~{half}")).0, [], "two voices");
}

#[test]
fn a_table_of_pauses_reads_back_only_with_its_script_and_version() {
    let script = exec(&["One.".to_owned(), "Two.".to_owned()]);
    let mut table = VoicePauses::default();
    table.insert(1, 300, 4_567);
    table.insert(1, 600, 9_000);
    let mut bytes = table.to_bytes(&script);
    let read = VoicePauses::from_bytes(&bytes, &script).unwrap();
    assert_eq!(read, table);
    assert_eq!(read.leaves_ms(1, 300), Some(4_567));
    assert_eq!(read.leaves_ms(1, 301), None, "another cut");
    let other = exec(&["One.".to_owned(), "Too.".to_owned()]);
    assert_eq!(VoicePauses::from_bytes(&bytes, &other), None);
    assert_eq!(VoicePauses::from_bytes(&bytes[..20], &script), None);
    bytes[7] += 1;
    assert_eq!(VoicePauses::from_bytes(&bytes, &script), None);
}

#[test]
fn auto_falls_back_on_the_letters_under_a_voice_of_unknown_length() {
    let exec = exec(&[format!("~{}", SENTENCE.repeat(12))]);
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = Mode::Play;
    engine.run.fonts = Some(fonts());
    engine.auto.on = true;
    engine.sounding.voice = true;
    whole(&mut engine);
    let cut = screen(&engine).1;
    steps(&mut engine, auto_frames(cut));
    assert_eq!(screen(&engine).0, cut);
}

#[test]
fn a_save_on_a_second_screen_loads_there_whole() {
    let exec = exec(&[
        format!("{}|{}", SENTENCE.repeat(12), SENTENCE),
        "Short.".to_owned(),
    ]);
    let mut engine = boot(&exec);
    let cut = screen(&engine).1;
    for at in [0, 1] {
        let bytes = engine.save().unwrap().to_bytes().unwrap();
        let mut loaded = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
        loaded.run.mode = Mode::Play;
        loaded.run.fonts = Some(fonts());
        let save = saves::Save::from_bytes(&bytes).unwrap();
        loaded.load(save, &mut NoPictures).unwrap();
        steps(&mut loaded, 30);
        assert_eq!(screen(&loaded), screen(&engine), "screen {at}");
        assert_eq!(loaded.reveal().to, engine.reveal().to);
        assert!(loaded.reveal().progress >= 1.0);
        // The clicks left to the next page are the unbroken run's.
        for click in at..3 {
            assert_eq!(loaded.page, [0], "click {click} from screen {at}");
            input(&mut loaded, Input::Confirm);
            whole(&mut loaded);
        }
        assert_eq!(loaded.page, [1]);

        input(&mut engine, Input::Confirm);
        whole(&mut engine);
        assert!(screen(&engine).0 >= cut);
    }
}

#[test]
fn a_hide_a_menu_and_a_replayed_voice_leave_the_second_screen_as_it_was() {
    let exec = exec(&[format!("~{}", SENTENCE.repeat(12)), "Short.".to_owned()]);
    let mut engine = boot(&exec);
    input(&mut engine, Input::Confirm);
    whole(&mut engine);
    let stood = (screen(&engine), engine.reveal());
    assert!(stood.0.0 > 0);
    for pair in [
        [Input::Hide, Input::Confirm],
        [Input::Menu, Input::Menu],
        [Input::Voice, Input::Voice],
    ] {
        for one in pair {
            input(&mut engine, one);
            steps(&mut engine, 30);
            assert_eq!((screen(&engine), engine.reveal()), stood, "{one:?}");
        }
        assert!(engine.menu.is_none());
    }
    input(&mut engine, Input::Confirm);
    steps(&mut engine, 2);
    assert_eq!(engine.page, [1]);
}
