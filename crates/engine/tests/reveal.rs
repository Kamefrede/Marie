use engine::{Engine, Input, MaskError, Mode, Pictures};
use format::exec::Exec;
use gfx::TextureId;
use scene::Layer;
use scene::text::{Align, Boxes, MESSAGE, Reveal};
use test_script::Script;
use trace::{Event, Sink};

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

fn exec() -> Exec {
    exec_with_pauses(1)
}

fn exec_with_pauses(pauses: usize) -> Exec {
    let text = format!("xxxx{}yyyyyy", "\u{7}\u{6}".repeat(pauses));
    Script::new().text(&text).segments(0, pauses + 1).build()
}

fn exec_between(between: impl FnOnce(&mut Script)) -> Exec {
    let mut script = Script::new();
    script.text("xxxx\u{7}\u{6}yyyyyy").message(0).out().pause();
    between(&mut script);
    script.out().turn().build()
}

fn frame_cleared(engine: &mut Engine<'_>) -> u64 {
    while engine.pages.is_empty() {
        assert!(engine.frame < 100, "the page never clears");
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
    }
    engine.frame - 1
}

#[test]
fn a_page_reveals_up_to_each_click_pause_and_a_click_completes_the_segment() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();

    engine.step(&mut Ignore, &mut NoPictures).unwrap();
    let first = engine.reveal();
    assert_eq!(
        (first.from, first.to),
        (0, 4),
        "the first segment ends at the click pause"
    );
    assert!(first.progress.abs() < f32::EPSILON);

    // The window's 0.3 s show holds the reveal until frame 9.
    for _ in 1..=9 {
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
        assert!(engine.reveal().progress.abs() < f32::EPSILON);
    }
    engine.step(&mut Ignore, &mut NoPictures).unwrap();
    assert!(engine.reveal().progress > 0.0);

    // Frame 11 (367 ms) is inside the first segment's reveal, which ends at 425 ms.
    engine.input(Input::Confirm, &mut Ignore).unwrap();
    engine.step(&mut Ignore, &mut NoPictures).unwrap();
    assert_eq!(
        engine.reveal(),
        Reveal {
            from: 0,
            to: 4,
            progress: 1.0
        }
    );

    engine.step(&mut Ignore, &mut NoPictures).unwrap();
    assert_eq!(
        engine.reveal(),
        Reveal {
            from: 4,
            to: 10,
            progress: 0.0
        }
    );

    // The second segment's reveal ends at 575 ms, whole on frame 18; the advance comes on 19.
    assert_eq!(frame_cleared(&mut engine), 19);
    assert_eq!(engine.pages, [(vec![0], Align::TOP, NOVEL)]);
    assert!(engine.natives.unknown.is_empty());
}

#[test]
fn in_play_mode_a_click_during_a_reveal_completes_it_and_the_next_one_advances() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = Mode::Play;

    engine.step(&mut Ignore, &mut NoPictures).unwrap();
    engine.step(&mut Ignore, &mut NoPictures).unwrap();
    engine.input(Input::Confirm, &mut Ignore).unwrap();
    for _ in 0..10 {
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
    }
    assert_eq!(
        engine.reveal(),
        Reveal {
            from: 0,
            to: 4,
            progress: 1.0
        },
        "the click shows the segment whole and the key wait holds"
    );

    engine.input(Input::Confirm, &mut Ignore).unwrap();
    engine.step(&mut Ignore, &mut NoPictures).unwrap();
    assert_eq!(
        engine.reveal(),
        Reveal {
            from: 4,
            to: 10,
            progress: 0.0
        },
        "the next click advances"
    );

    engine.step(&mut Ignore, &mut NoPictures).unwrap();
    engine
        .input(Input::Tap { x: 0.0, y: 0.0 }, &mut Ignore)
        .unwrap();
    engine.step(&mut Ignore, &mut NoPictures).unwrap();
    assert_eq!(
        (engine.reveal().to, engine.reveal().progress),
        (10, 1.0),
        "a tap completes the reveal too"
    );
    assert!(engine.pages.is_empty(), "and the key wait holds");

    engine
        .input(Input::Tap { x: 0.0, y: 0.0 }, &mut Ignore)
        .unwrap();
    engine.step(&mut Ignore, &mut NoPictures).unwrap();
    assert_eq!(engine.pages, [(vec![0], Align::TOP, NOVEL)]);
}

/// On the PC a click during the window's show fade neither cuts the fade nor shows text inside it.
#[test]
fn a_click_during_the_window_show_fade_shows_the_segment_whole_when_the_fade_ends() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = Mode::Play;

    engine.step(&mut Ignore, &mut NoPictures).unwrap();
    engine.step(&mut Ignore, &mut NoPictures).unwrap();
    engine.input(Input::Confirm, &mut Ignore).unwrap();
    for _ in 2..9 {
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
        assert!(
            engine.reveal().progress.abs() < f32::EPSILON,
            "nothing shows while the window fades in"
        );
    }

    engine.step(&mut Ignore, &mut NoPictures).unwrap();
    let whole = Reveal {
        from: 0,
        to: 4,
        progress: 1.0,
    };
    assert_eq!(engine.reveal(), whole, "whole on the frame the fade ends");

    for _ in 0..30 {
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
    }
    assert_eq!(engine.reveal(), whole, "the key wait holds");
}

/// Message 104 sets the typing speed, `104(0)` back to the player's. Message 105 sets the font size, `105(0)` back to
/// the configured one.
fn speed_exec() -> Exec {
    let mut script = Script::new();
    script.text("xxxx\u{7}\u{6}yyyyyy\u{7}\u{6}zzzzzz");
    script.send(104, 1, 0).send(105, 15, 0).message(0);
    script.out().pause().send(104, 1, 20).out().pause();
    script.out().turn();
    script.send(104, 0, 0).send(105, 0, 0);
    script.segments(0, 3).build()
}

fn typing_frames(engine: &mut Engine<'_>) -> Vec<((usize, usize), u32)> {
    let mut segments: Vec<((usize, usize), u32)> = Vec::new();
    while engine.pages.len() < 2 {
        assert!(engine.frame < 200, "the pages never clear");
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
        let reveal = engine.reveal();
        if segments
            .last()
            .is_none_or(|&(span, _)| span != (reveal.from, reveal.to))
        {
            segments.push(((reveal.from, reveal.to), 0));
        }
        if reveal.progress > 0.0
            && reveal.progress < 1.0
            && let Some((_, frames)) = segments.last_mut()
        {
            *frames += 1;
        }
    }
    segments
}

#[test]
fn message_104_types_at_its_ms_per_glyph_until_104_0_restores_the_players_speed() {
    let exec = speed_exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    // 0 ms: whole at once. 20 ms x (1 + 0.5 x 5) = 70 ms: two frames part-typed. 50 ms x (1 + 0.5 x 3) = 125 ms:
    // three. 50 ms x 3.5 = 175 ms: five.
    assert_eq!(
        typing_frames(&mut engine),
        [
            ((0, 4), 0),
            ((4, 10), 2),
            ((10, 16), 2),
            ((0, 4), 3),
            ((4, 10), 5),
            ((10, 16), 5),
            ((0, 0), 0),
        ]
    );
    assert!(engine.natives.unknown.is_empty());
}

#[test]
fn a_load_keeps_message_104s_speed_and_105s_size() {
    let exec = speed_exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    let save = loop {
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
        let reveal = engine.reveal();
        if (reveal.from, reveal.to) == (4, 10)
            && let Ok(save) = engine.save()
        {
            break save;
        }
        assert!(engine.frame < 100, "no save at the second segment");
    };
    let mut loaded = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    loaded
        .load(
            saves::Save::from_bytes(&save.to_bytes().unwrap()).unwrap(),
            &mut NoPictures,
        )
        .unwrap();
    loaded.step(&mut Ignore, &mut NoPictures).unwrap();
    assert_eq!(loaded.font_size, 15, "the load keeps message 105's size");
    let typed = typing_frames(&mut loaded);
    assert_eq!(
        typed.iter().find(|&&(span, _)| span == (10, 16)),
        Some(&((10, 16), 2)),
        "the third segment types at 20 ms per glyph: {typed:?}"
    );
}

#[test]
fn message_105_sets_the_font_size_until_105_0_restores_the_configured_one() {
    let exec = speed_exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    let mut sizes = Vec::new();
    while engine.pages.len() < 2 {
        assert!(engine.frame < 200, "the pages never clear");
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
        if sizes.last() != Some(&engine.font_size) {
            sizes.push(engine.font_size);
        }
    }
    assert_eq!(sizes, [15, scene::text::FONT_SIZE]);
}

fn waiting_exec() -> Exec {
    exec_waiting(200)
}

fn exec_waiting(ms: u32) -> Exec {
    exec_between(|script| {
        script.wait(ms);
    })
}

fn second_segment_start(second: Option<Input>) -> Reveal {
    let exec = waiting_exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = Mode::Play;
    for _ in 0..20 {
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
    }
    assert_eq!(engine.reveal().to, 4, "the first segment waits whole");
    engine.input(Input::Confirm, &mut Ignore).unwrap();
    engine.step(&mut Ignore, &mut NoPictures).unwrap();
    engine.step(&mut Ignore, &mut NoPictures).unwrap();
    assert_eq!(
        engine.reveal().to,
        4,
        "the script waits between the segments"
    );
    if let Some(input) = second {
        engine.input(input, &mut Ignore).unwrap();
    }
    while engine.reveal().to == 4 {
        assert!(engine.frame < 60, "the second segment never starts");
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
    }
    engine.reveal()
}

/// As on the PC, a click between two segments is held, not dropped.
#[test]
fn a_click_between_segments_shows_the_next_segment_whole_as_it_starts() {
    assert!(
        second_segment_start(None).progress < 1.0,
        "without it the segment types"
    );
    for input in [Input::Confirm, Input::Tap { x: 0.0, y: 0.0 }] {
        let reveal = second_segment_start(Some(input));
        assert_eq!(
            (reveal.from, reveal.to, reveal.progress),
            (4, 10, 1.0),
            "{input:?}"
        );
    }
}

/// As on the PC, a hide between two segments takes effect at the next `_ms_out`.
#[test]
fn a_hide_between_segments_hides_at_the_next_segment_and_its_reveal_runs_on() {
    let exec = waiting_exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = Mode::Play;
    for _ in 0..20 {
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
    }
    engine.input(Input::Confirm, &mut Ignore).unwrap();
    engine.step(&mut Ignore, &mut NoPictures).unwrap();
    engine.step(&mut Ignore, &mut NoPictures).unwrap();
    assert_eq!(
        engine.reveal().to,
        4,
        "the script waits between the segments"
    );
    engine.audio.clear();
    engine.input(Input::Hide, &mut Ignore).unwrap();
    assert!(engine.audio.is_empty(), "held, not acted on yet");
    while engine.reveal().to == 4 {
        assert!(engine.frame < 60, "the second segment never starts");
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
    }
    assert_eq!(
        engine.audio,
        [engine::Audio::System(engine::SystemSe::Check)],
        "hides with check at the segment's show"
    );
    assert!(!engine.message_window.shown(), "hidden");
    assert!(engine.reveal().progress < 1.0, "the reveal is not cut");
    for _ in 0..400 {
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
    }
    assert!(engine.reveal().progress >= 1.0, "the reveal ended");
    assert!(!engine.message_window.shown(), "it ran on hidden");
}

fn second_segment_after_a_press_in_a_wait(read: bool, skip_mode: &str, press: Input) -> u64 {
    let exec = exec_waiting(3000);
    let mut store = saves::slot::Memory::default();
    if read {
        let mut first = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
        first.run.mode = Mode::Play;
        first.load_system(&mut store).unwrap();
        for frame in 0..300 {
            if first.end.is_some() {
                break;
            }
            if frame % 10 == 0 {
                first.input(Input::Confirm, &mut Ignore).unwrap();
            }
            first.step(&mut Ignore, &mut NoPictures).unwrap();
        }
        assert!(first.end.is_some(), "the first pass reads the page whole");
        first.store_system(&mut store).unwrap();
    }
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = Mode::Play;
    engine.load_system(&mut store).unwrap();
    engine.set_config("SkipMode", skip_mode.to_owned());
    for _ in 0..20 {
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
    }
    assert_eq!(engine.read_mark(), read.then_some(0));
    engine.input(Input::Confirm, &mut Ignore).unwrap();
    for _ in 0..5 {
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
    }
    engine.input(press, &mut Ignore).unwrap();
    while engine.reveal().to == 4 {
        assert!(engine.frame < 300, "the second segment never starts");
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
    }
    engine.frame
}

/// On the PC only a cancel ends a `<wait>`, on read text or under `SkipMode` `all`.
#[test]
fn a_cancel_ends_a_wait_on_read_text_or_when_skip_passes_all_and_a_click_never() {
    for (read, skip_mode, press, ends) in [
        (false, "readonly", Input::Cancel, false),
        (false, "auto", Input::Cancel, false),
        (true, "readonly", Input::Cancel, true),
        (false, "all", Input::Cancel, true),
        (true, "readonly", Input::Confirm, false),
        (false, "all", Input::Confirm, false),
    ] {
        let frame = second_segment_after_a_press_in_a_wait(read, skip_mode, press);
        let early = frame < 25 + 20;
        let late = frame > 25 + 80;
        assert!(early || late, "frame {frame}");
        assert_eq!(
            early, ends,
            "read {read}, {skip_mode}, {press:?}: frame {frame}"
        );
    }
}

/// The PC holds one click and drops the rest.
#[test]
fn of_more_clicks_between_segments_only_one_is_held() {
    let exec = waiting_exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = Mode::Play;
    for _ in 0..20 {
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
    }
    engine.input(Input::Confirm, &mut Ignore).unwrap();
    engine.step(&mut Ignore, &mut NoPictures).unwrap();
    engine.step(&mut Ignore, &mut NoPictures).unwrap();
    assert_eq!(
        engine.reveal().to,
        4,
        "the script waits between the segments"
    );
    engine.input(Input::Confirm, &mut Ignore).unwrap();
    engine.input(Input::Confirm, &mut Ignore).unwrap();
    while engine.reveal().to == 4 {
        assert!(engine.frame < 60, "the second segment never starts");
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
    }
    let reveal = engine.reveal();
    assert_eq!(
        (reveal.from, reveal.to, reveal.progress),
        (4, 10, 1.0),
        "shown whole"
    );
}

fn second_segment_after_a_held_click_and_a_wait(wait_ms: u32) -> (u64, Reveal) {
    let exec = exec_waiting(wait_ms);
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = Mode::Play;
    engine.set_config("SkipMode", "all".to_owned());
    for _ in 0..20 {
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
    }
    assert_eq!(engine.reveal().to, 4, "the first segment waits whole");
    engine.input(Input::Confirm, &mut Ignore).unwrap();
    let turned = engine.frame;
    engine.input(Input::Confirm, &mut Ignore).unwrap();
    while engine.reveal().to == 4 {
        assert!(engine.frame < 200, "the second segment never starts");
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
    }
    (engine.frame - turned, engine.reveal())
}

/// The held click does not end the `<wait>`, on the PC either.
#[test]
fn a_click_held_before_a_wait_leaves_the_wait_whole_and_shows_the_next_segment_whole() {
    let (frames, reveal) = second_segment_after_a_held_click_and_a_wait(1500);
    assert!(frames >= 45, "the wait ran its 1.5 s: {frames} frames");
    assert_eq!(
        (reveal.from, reveal.to, reveal.progress),
        (4, 10, 1.0),
        "shown whole"
    );
}

#[test]
fn a_click_held_before_a_cg_leaves_the_cg_whole_and_shows_the_next_segment_whole() {
    let exec = exec_between(|script| {
        script.tag("<cg src='black' time='1000ms'>");
    });
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = Mode::Play;
    engine.set_config("SkipMode", "all".to_owned());
    for _ in 0..20 {
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
    }
    assert_eq!(engine.reveal().to, 4, "the first segment waits whole");
    engine.input(Input::Confirm, &mut Ignore).unwrap();
    let turned = engine.frame;
    engine.input(Input::Confirm, &mut Ignore).unwrap();
    while engine.reveal().to == 4 {
        assert!(engine.frame < 200, "the second segment never starts");
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
    }
    let frames = engine.frame - turned;
    assert!(frames >= 30, "the cg ran its 1 s: {frames} frames");
    // The `<cg>` hid the window, so the reveal starts once the window's show fade has run.
    let reveal = loop {
        let reveal = engine.reveal();
        if reveal.progress > 0.0 {
            break reveal;
        }
        assert!(engine.frame < 300, "the reveal never starts");
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
    };
    assert_eq!(
        (reveal.from, reveal.to, reveal.progress),
        (4, 10, 1.0),
        "shown whole"
    );
}

#[test]
fn two_pauses_together_make_an_empty_segment() {
    let exec = exec_with_pauses(2);
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    let mut segments = Vec::new();
    while engine.pages.is_empty() {
        assert!(engine.frame < 200, "the page never clears");
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
        let reveal = engine.reveal();
        if segments.last() != Some(&(reveal.from, reveal.to)) {
            segments.push((reveal.from, reveal.to));
        }
    }
    assert_eq!(segments[..3], [(0, 4), (4, 4), (4, 10)]);
}
