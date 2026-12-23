//! A page reveals one segment per `_ms_out`, up to its next click pause, at 25 ms per glyph slot, once the window's
//! 0.3 s show has run. A key wait resumes one frame after the segment shows whole, and a click during the reveal shows
//! it whole at once, as on the PC.

use engine::{Engine, Input, MaskError, Mode, Pictures};
use format::exec::{Exec, Function, Label};
use gfx::TextureId;
use scene::Layer;
use scene::text::{Align, Boxes, MESSAGE, Reveal};
use trace::{Event, Sink};

/// The boxes text lays out in when no frame SVG was read: the `novel` message box.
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

fn send(code: &mut Vec<u8>, args: &[u32]) {
    // The VM's stack grows down, so the last argument is pushed first.
    for arg in args.iter().rev() {
        code.push(0x0D);
        code.extend(arg.to_le_bytes());
    }
    code.extend([0x04, 0, u8::try_from(args.len()).unwrap(), 0x0E]);
}

/// `main`: message 0 (4 glyphs, a click pause, 6 glyphs) joins the page; `_ms_out` and a key wait, twice; `_ms_clear`.
fn exec() -> Exec {
    exec_with_pauses(1)
}

/// `main`: message 0 (4 glyphs, `pauses` click pauses, 6 glyphs) joins the page; `_ms_out` and a key wait, once per
/// segment; `_ms_clear`.
fn exec_with_pauses(pauses: usize) -> Exec {
    let mut text: Vec<u16> = "xxxx".encode_utf16().collect();
    for _ in 0..pauses {
        text.extend([0x07, 0x06]);
    }
    text.extend("yyyyyy\0".encode_utf16());
    let messages: Vec<u8> = text.iter().flat_map(|unit| unit.to_le_bytes()).collect();
    let mut code = Vec::new();
    send(&mut code, &[0, 224, 0, 0]);
    for _ in 0..=pauses {
        send(&mut code, &[0, 223]);
        send(&mut code, &[0, 221]);
    }
    send(&mut code, &[0, 222]);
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
        data: Vec::new(),
        code,
        message_index: std::iter::once(0..u32::try_from(messages.len()).unwrap()).collect(),
        messages,
    }
}

/// Steps until the page clears; returns the frame that cleared it.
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

    // The window's 0.3 s show holds the reveal: nothing shows through frame 9 (300 ms), the first glyph on frame 10.
    for _ in 1..=9 {
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
        assert!(engine.reveal().progress.abs() < f32::EPSILON);
    }
    engine.step(&mut Ignore, &mut NoPictures).unwrap();
    assert!(engine.reveal().progress > 0.0);

    // Frame 11 (367 ms) is inside the first segment's 125 ms reveal from 300 ms: the click shows it whole on that frame.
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

    // The next segment starts on frame 12 (400 ms) instead of frame 14, the frame after the reveal ends at 425 ms.
    // The window is shown already, so nothing holds it.
    engine.step(&mut Ignore, &mut NoPictures).unwrap();
    assert_eq!(
        engine.reveal(),
        Reveal {
            from: 4,
            to: 10,
            progress: 0.0
        }
    );

    // Unclicked, the second segment's 175 ms reveal ends at 575 ms, shown whole on frame 18; the advance comes on 19.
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

/// Measured under Wine (click-in-fade, 10 of 10): a click during the window's 0.3 s show fade neither cuts the fade
/// nor shows text inside it; the segment shows whole on the frame the fade ends, and the key wait still holds.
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

    // The tenth step draws 300 ms, where the fade ends: the PC's text_range and a whole text_fade on one frame.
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

/// `main`: message 0 (segments of 4, 6 and 6 glyphs) twice. Message 104 types the first segment at once and the next
/// two at 20 ms per glyph; after `104(0)` the second page types at the player's speed. Message 105 sets the first
/// page's font size to 15 and `105(0)` the second's back to the configured one.
fn speed_exec() -> Exec {
    let mut text: Vec<u16> = "xxxx".encode_utf16().collect();
    text.extend([0x07, 0x06]);
    text.extend("yyyyyy".encode_utf16());
    text.extend([0x07, 0x06]);
    text.extend("zzzzzz\0".encode_utf16());
    let messages: Vec<u8> = text.iter().flat_map(|unit| unit.to_le_bytes()).collect();
    let mut code = Vec::new();
    for speed in [[1, 0], [0, 0]] {
        send(&mut code, &[0, 104, speed[0], speed[1]]);
        send(&mut code, &[0, 105, 15 * speed[0], 0]);
        send(&mut code, &[0, 224, 0, 0]);
        for segment in 0..3 {
            if speed[0] == 1 && segment == 1 {
                send(&mut code, &[0, 104, 1, 20]);
            }
            send(&mut code, &[0, 223]);
            send(&mut code, &[0, 221]);
        }
        send(&mut code, &[0, 222]);
    }
    code.push(0x05);
    Exec {
        code,
        message_index: std::iter::once(0..u32::try_from(messages.len()).unwrap()).collect(),
        messages,
        ..exec()
    }
}

/// Steps `engine` until its second page clears: per segment in order, the frames it showed partly typed.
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
    // 0 ms: whole at once. 20 ms x (1 + 0.5 x 5) = 70 ms: two frames part-typed. 50 ms x (1 + 0.5 x 3) = 125 ms: three,
    // and 50 ms x 3.5 = 175 ms: five.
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

/// `main`: message 0's first segment and its key wait, a 200 ms `MALIE_WAIT` (message 106), then its second segment.
fn waiting_exec() -> Exec {
    let mut code = Vec::new();
    send(&mut code, &[0, 224, 0, 0]);
    send(&mut code, &[0, 223]);
    send(&mut code, &[0, 221]);
    send(&mut code, &[0, 106, 200]);
    send(&mut code, &[0, 223]);
    send(&mut code, &[0, 221]);
    send(&mut code, &[0, 222]);
    code.push(0x05);
    Exec { code, ..exec() }
}

/// The second segment's reveal on the frame it starts, after a click at the first segment's key wait and, when
/// `second` is given, one more of `second` while the script waits between the segments.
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

/// Measured under Wine (reader-4 `hide4`): a second click 50, 150 or 300 ms after the one that ended a key wait came
/// before the next segment, and that segment's first reveal record was its last. The click is held, not dropped, by
/// a click and a tap alike.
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

/// Measured under Wine (reader-4 `hide4`): a Space 80 ms after a page-turning click was held, hid the window at the
/// next `_ms_out` with `check`, and that segment's reveal ran on hidden.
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

/// The frame the second segment starts on when the script waits 3 s between the segments and the reader clicks once
/// in that wait, the label read once before when `read`, under Config's `skip_mode`.
fn second_segment_after_a_press_in_a_wait(read: bool, skip_mode: &str, press: Input) -> u64 {
    let mut code = Vec::new();
    send(&mut code, &[0, 224, 0, 0]);
    send(&mut code, &[0, 223]);
    send(&mut code, &[0, 221]);
    send(&mut code, &[0, 106, 3000]);
    send(&mut code, &[0, 223]);
    send(&mut code, &[0, 221]);
    send(&mut code, &[0, 222]);
    code.push(0x05);
    let exec = Exec { code, ..exec() };
    let mut store = saves::slot::Memory::default();
    if read {
        let mut first = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
        first.run.mode = Mode::Play;
        first.load_system(&mut store).unwrap();
        for frame in 0..300 {
            if frame % 10 == 0 {
                first.input(Input::Confirm, &mut Ignore).unwrap();
            }
            first.step(&mut Ignore, &mut NoPictures).unwrap();
        }
        assert!(
            first.read_mark().is_some(),
            "the first pass marks its text read"
        );
        first.store_system(&mut store).unwrap();
    }
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = Mode::Play;
    engine.load_system(&mut store).unwrap();
    engine.set_config("SkipMode", skip_mode.to_owned());
    for _ in 0..20 {
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
    }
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

/// The PC's cancel (Escape, `0x3f2`) ends a `<wait>` on read text or under `SkipMode` `all` (its gate `0x61ebf0`, at
/// `0x53c5f0`), and on unread text the wait runs out. A click ends none: main-10 run `esc`,
/// `ma_8_8_i`'s 2 s `<wait>` under `SkipMode` `all`: eight clicks 214 to 914 ms in ended nothing, an Escape ended it 4 ms
/// on; no caller of `0x50ed80` but cancel, a load and the held skip key.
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

/// Measured under Wine (reader-6 `d`): three clicks 80 ms apart at a key wait. The first ended it, the second showed the
/// next segment whole as it started, and the third was dropped: the script then waited at that segment's click pause
/// for the rest of the run (30 s). Ours holds one input, so the third is dropped too; this test pins the first two (the
/// drop has no observable here: the second segment ends the script).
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

/// The frame the second segment starts on and its reveal then, when the script waits `wait_ms` between the segments
/// and the reader clicks at the first segment's key wait and once more before the script runs on, under `SkipMode` all.
fn second_segment_after_a_held_click_and_a_wait(wait_ms: u32) -> (u64, Reveal) {
    let mut code = Vec::new();
    send(&mut code, &[0, 224, 0, 0]);
    send(&mut code, &[0, 223]);
    send(&mut code, &[0, 221]);
    send(&mut code, &[0, 106, wait_ms]);
    send(&mut code, &[0, 223]);
    send(&mut code, &[0, 221]);
    send(&mut code, &[0, 222]);
    code.push(0x05);
    let exec = Exec { code, ..exec() };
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

/// Measured under Wine (reader-7 `c`, `SkipMode` all, unread text): a click 80 ms after the one that ended a key wait came
/// in the frame after it (Wine's frames ran 80 to 330 ms), before the script ran on to its 1.5 s `<wait>` two frames
/// later. It did not end that wait (1,559 ms of `timeGetTime` from the tag to its end) and showed the next segment
/// whole as it started; reader-6 `d` saw the same over a 1 s `<wait>` after a page. A cancel once the wait runs ends it
/// (`a_cancel_ends_a_wait_on_read_text_or_when_skip_passes_all_and_a_click_never`).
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

/// Measured under Wine (reader-7 `c`, `SkipMode` all, unread text): two clicks 80 ms apart at a page wait whose page is
/// followed by a 1 s `<cg>`. The first turned the page, the second was held: the `<cg>` ran its whole second (1,522 ms
/// of `timeGetTime`, 1,008 ms unclicked) and the next page's first segment showed whole on its reveal's first frame.
#[test]
fn a_click_held_before_a_cg_leaves_the_cg_whole_and_shows_the_next_segment_whole() {
    let mut data = Vec::new();
    data.extend(
        "<cg src='black' time='1000ms'>"
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes),
    );
    let mut code = Vec::new();
    send(&mut code, &[0, 224, 0, 0]);
    send(&mut code, &[0, 223]);
    send(&mut code, &[0, 221]);
    code.extend([0x09, 0, 0x04, 1, 1, 0x0E]);
    send(&mut code, &[0, 223]);
    send(&mut code, &[0, 221]);
    send(&mut code, &[0, 222]);
    code.push(0x05);
    let mut exec = exec();
    exec.functions.push(Function {
        name: "tag".into(),
        id: 1,
        offset: 0,
    });
    let exec = Exec { code, data, ..exec };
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
    // The `<cg>` hid the window; the reveal starts once its show fade has run, as the PC's text range did (317 ms).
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

/// Two click pauses with no glyph between end two segments, the second empty: the `_ms_out` after it shows nothing
/// new, and the next one the glyphs after the pauses (pages-12, PC run of `ma_11_11_h` 26143: four `text_range`s for
/// five `_ms_out`s, the third empty, the fourth from the pauses' record).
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
