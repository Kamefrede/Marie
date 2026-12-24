//! Chapter 1's window, screen and sound tags end to end: `<wait>` holds the script for its time in seconds,
//! `<sestop>` fades the sound effect out, `<msgframe visibility>` hides the page, `<message color>` and `<shake>` set
//! the window's colour and the screen's shake (blocking the script for its time), and a centred `<layercamera>` is taken. None is counted as unknown.

mod common;

use engine::{Audio, Engine, Input, MaskError, Pictures, Shake, frame_time};
use format::exec::{Exec, Function, Label};
use gfx::TextureId;
use scene::Layer;
use trace::{Event, Sink};

struct NoPictures;

impl Pictures for NoPictures {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        Err(format!("no picture {name}"))
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Err(MaskError::Failed(format!("no mask {name}")))
    }
}

struct Quiet;

impl Sink for Quiet {
    fn event(&mut self, _: &Event<'_>) {}
}

/// `main`: each of `tags` in turn, message 0 joins the page, a key wait, then the end.
fn exec(tags: &[&str]) -> Exec {
    let mut data = Vec::new();
    let mut code = Vec::new();
    for tag in tags {
        let offset = u8::try_from(data.len()).unwrap();
        data.extend(tag.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
        code.extend([0x09, offset, 0x04, 0, 1, 0x0E]);
    }
    code.extend([0x0F, 0x0F, 0x11, 224, 0x0F, 0x04, 1, 4, 0x0E]);
    code.extend([0x11, 220, 0x0F, 0x04, 1, 2, 0x0E, 0x05]);
    let message: Vec<u8> = "Hi".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let message_len = u32::try_from(message.len()).unwrap();
    Exec {
        variables: Vec::new(),
        memory_size: 16,
        functions: vec![
            Function {
                name: "tag".into(),
                id: 0,
                offset: 0,
            },
            Function {
                name: "FrameLayer_SendMessage".into(),
                id: 1,
                offset: 0,
            },
        ],
        labels: vec![Label {
            name: "main".into(),
            offset: 0,
        }],
        data,
        code,
        message_index: std::iter::once(0..message_len).collect(),
        messages: message,
    }
}

#[test]
fn wait_holds_the_script_for_its_time_in_seconds() {
    let exec = exec(&["<wait time='0.2'>", "<se src='after'>"]);
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();

    let mut frames = 0;
    while engine.audio.is_empty() {
        engine.step(&mut Quiet, &mut NoPictures).unwrap();
        frames += 1;
        assert!(frames < 30, "the wait never ended");
    }

    assert_eq!(
        frame_time(frames - 1),
        200_000,
        "resumed on the frame shown at 200 ms"
    );
    assert!(engine.natives.unknown.is_empty());
}

#[test]
fn a_one_second_wait_resumes_at_one_second_not_a_frame_late() {
    let exec = exec(&["<wait time='1'>", "<se src='after'>"]);
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();

    let mut frames = 0;
    while engine.audio.is_empty() {
        engine.step(&mut Quiet, &mut NoPictures).unwrap();
        frames += 1;
        assert!(frames < 60, "the wait never ended");
    }

    assert_eq!(
        frame_time(frames - 1),
        1_000_000,
        "30 frames, not 31 frames of a truncated 33 ms"
    );
}

#[test]
fn sestop_fades_the_sound_effect_out_over_its_time() {
    let exec = exec(&[
        "<se src='s1'>",
        "<sestop time='250ms'>",
        "<sestop time='0.5'>",
    ]);
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();

    engine.step(&mut Quiet, &mut NoPictures).unwrap();

    assert_eq!(
        engine.audio,
        [
            Audio::Se {
                src: "s1".into(),
                volume: 1.0,
                looping: false,
                cut_ms: 0,
                rise_ms: 0,
            },
            Audio::SeStop { ms: 250 },
            Audio::SeStop { ms: 500 },
        ]
    );
    assert!(engine.natives.unknown.is_empty());
}

#[test]
fn a_hidden_window_shows_none_of_its_page_until_shown_again() {
    let exec = exec(&["<msgframe visibility='false'>", "<msgframe src='novel'>"]);
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();

    engine.step(&mut Quiet, &mut NoPictures).unwrap();

    assert!(engine.window.hidden);
    assert_eq!(engine.window.frame.as_deref(), Some("novel"));
    assert_eq!(engine.page, [0]);
    assert_eq!(engine.reveal().to, 0, "no record of the page shows");
    assert!(engine.natives.unknown.is_empty());
}

#[test]
fn message_colour_shake_and_a_centred_camera_are_taken() {
    let exec = exec(&[
        "<message color='red'>",
        "<layercamera position='400,300' zoom='1' time='0'>",
        "<shake src='shake?amp=20&time=0.2'>",
    ]);
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();

    engine.step(&mut Quiet, &mut NoPictures).unwrap();

    assert_eq!(engine.window.color.as_deref(), Some("red"));
    assert_eq!(
        engine.shake,
        Some(Shake {
            start: frame_time(0),
            duration: 200_000,
            amplitude: 20.0,
            vertical: true,
            looping: false,
        })
    );
    assert!(engine.natives.unknown.is_empty());
}

#[test]
fn shake_holds_the_script_for_its_time_as_a_wait_does() {
    let exec = exec(&["<shake src='shake?amp=8&time=0.2'>", "<se src='after'>"]);
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();

    engine.step(&mut Quiet, &mut NoPictures).unwrap();
    assert_eq!(engine.shake.map(|shake| shake.vertical), Some(true));
    let mut frames = 1;
    while engine.audio.is_empty() {
        engine.step(&mut Quiet, &mut NoPictures).unwrap();
        frames += 1;
        assert!(frames < 30, "the shake never ended");
    }

    assert_eq!(frames, 7, "the same 200 ms as <wait time='0.2'>");
    assert!(engine.natives.unknown.is_empty());
}

/// The PC's `hshake` branch (`0x55d2fb`) builds the shake and returns without the `<wait time>` `shake` runs.
#[test]
fn an_hshake_shakes_on_x_and_lets_the_script_go_on() {
    let exec = exec(&["<shake src='hshake?amp=8&time=0.2'>", "<se src='after'>"]);
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();

    engine.step(&mut Quiet, &mut NoPictures).unwrap();

    assert_eq!(engine.shake.map(|shake| shake.vertical), Some(false));
    assert!(
        !engine.audio.is_empty(),
        "the effect after it plays on the same frame"
    );
    assert!(engine.natives.unknown.is_empty());
}

#[test]
fn a_shake_without_amplitude_or_time_neither_shakes_nor_waits() {
    let exec = exec(&[
        "<shake src='shake?amp=0&time=0.2'>",
        "<shake src='shake?amp=20&time=0'>",
        "<se src='after'>",
    ]);
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();

    engine.step(&mut Quiet, &mut NoPictures).unwrap();

    assert_eq!(engine.shake, None);
    assert_eq!(engine.audio.len(), 1);
    assert!(engine.natives.unknown.is_empty());
}

/// `y` every 5 ms of `shake?amp=20&time=0.2` from `recorder-wine-10`'s `curve-amp20-time0.2.tsv`, the three tweens
/// as read from `0x5605c0`.
const CURVE_AMP20_TIME02: [f32; 41] = [
    -0.000, -3.129, -6.180, -9.080, -11.756, -14.142, -16.180, -17.820, -19.021, -19.754, -20.000,
    -19.754, -19.021, -17.820, -16.180, -14.142, -11.756, -9.080, -6.180, -3.129, -0.000, 3.129,
    6.180, 9.080, 11.756, 14.142, 16.180, 17.820, 19.021, 19.754, 20.000, 19.754, 19.021, 17.820,
    16.180, 14.142, 11.756, 9.080, 6.180, 3.129, 0.000,
];

#[test]
fn the_shake_follows_the_pcs_three_sine_tweens() {
    let shake = Shake {
        start: 0,
        duration: 200_000,
        amplitude: 20.0,
        vertical: true,
        looping: false,
    };
    for (step, expected) in (0u64..).zip(CURVE_AMP20_TIME02) {
        let got = shake.displacement(step * 5_000);
        assert!(
            (got - expected).abs() < 0.001,
            "{} ms: {got} against {expected}",
            step * 5
        );
    }
}

#[test]
fn a_looping_shake_lets_the_script_go_on_and_outlives_the_page() {
    let exec = exec(&["<shake src='shakeloop?amp=5&time=0.5'>", "<se src='after'>"]);
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();

    engine.step(&mut Quiet, &mut NoPictures).unwrap();
    assert_eq!(engine.shake.map(|shake| shake.looping), Some(true));
    assert!(
        !engine.audio.is_empty(),
        "the effect after it plays on the same frame"
    );
    for _ in 0..40 {
        engine.step(&mut Quiet, &mut NoPictures).unwrap();
    }
    engine.input(Input::Confirm, &mut Quiet).unwrap();
    for _ in 0..3 {
        engine.step(&mut Quiet, &mut NoPictures).unwrap();
    }
    assert_eq!(
        engine.shake.map(|shake| shake.looping),
        Some(true),
        "three periods and a page turn later the loop still runs"
    );
    assert!(engine.natives.unknown.is_empty());
}

#[test]
fn a_stop_or_the_next_shake_ends_a_looping_one_at_once() {
    let stopped = exec(&[
        "<shake src='shakeloop?amp=5&time=0.5'>",
        "<shake src='stop'>",
    ]);
    let mut engine = Engine::new(&stopped, Vec::new(), TextureId(0)).unwrap();
    engine.step(&mut Quiet, &mut NoPictures).unwrap();
    assert_eq!(engine.shake, None);
    assert!(engine.natives.unknown.is_empty());

    let replaced = exec(&[
        "<shake src='shakeloop?amp=5&time=0.5'>",
        "<shake src='hshake?amp=8&time=0.2'>",
    ]);
    let mut engine = Engine::new(&replaced, Vec::new(), TextureId(0)).unwrap();
    engine.step(&mut Quiet, &mut NoPictures).unwrap();
    assert_eq!(
        engine.shake.map(|shake| (shake.looping, shake.vertical)),
        Some((false, false))
    );
    for _ in 0..10 {
        engine.step(&mut Quiet, &mut NoPictures).unwrap();
    }
    assert_eq!(
        engine.shake, None,
        "the one-shot that replaced the loop ends"
    );

    let blank = exec(&[
        "<shake src='shakeloop?amp=5&time=0.5'>",
        "<shake src='shake?amp=0&time=0.2'>",
    ]);
    let mut engine = Engine::new(&blank, Vec::new(), TextureId(0)).unwrap();
    engine.step(&mut Quiet, &mut NoPictures).unwrap();
    assert_eq!(
        engine.shake, None,
        "a shake that builds nothing still ends the loop"
    );
}

#[test]
fn a_looping_shake_runs_the_same_period_again() {
    let looping = Shake {
        start: 0,
        duration: 200_000,
        amplitude: 20.0,
        vertical: true,
        looping: true,
    };
    for period in 0u64..3 {
        for (step, expected) in (0u64..40).zip(CURVE_AMP20_TIME02) {
            let elapsed = period * 200_000 + step * 5_000;
            let got = looping.displacement(elapsed);
            assert!(
                (got - expected).abs() < 0.001,
                "{} ms: {got} against {expected}",
                elapsed / 1000
            );
        }
    }
}

/// `(tween clock ms, stage view y)` on the PC's frames over `shakeloop?amp=5&time=0.5`'s first two periods
/// (pictures-4, `r_6_6_i`, `scripts/shake_y.py`): the PC builds the second period's three tweens at 502 ms.
const PC_LOOP_AMP5_TIME05: [(u64, f32); 19] = [
    (5, -0.314),
    (91, -4.55),
    (155, -4.649),
    (221, -1.782),
    (285, 2.129),
    (355, 4.843),
    (425, 4.045),
    (495, 0.314),
    (498, 0.126),
    (502, 0.0),
    (505, -0.188),
    (508, -0.377),
    (512, -0.627),
    (560, -3.33),
    (628, -5.0),
    (694, -3.33),
    (762, 0.627),
    (839, 4.441),
    (912, 4.524),
];

#[test]
fn a_looping_shake_draws_as_the_pcs_within_a_fraction_of_a_pixel() {
    let looping = Shake {
        start: 0,
        duration: 500_000,
        amplitude: 5.0,
        vertical: true,
        looping: true,
    };
    for (ms, pc) in PC_LOOP_AMP5_TIME05 {
        let got = looping.displacement(ms * 1000);
        assert!((got - pc).abs() < 0.15, "{ms} ms: {got} against {pc}");
    }
}

#[test]
fn a_turned_camera_and_layer_are_taken() {
    let exec = exec(&[
        "<layercamera position='200,300' rotate='15' time='0.5'>",
        "<layer id='a' rotate='180' time='1'>",
    ]);
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();

    engine.step(&mut Quiet, &mut NoPictures).unwrap();

    assert!(
        engine.natives.unknown.is_empty(),
        "{:?}",
        engine.natives.unknown
    );
}

#[test]
fn the_next_segment_shows_a_window_hidden_by_msgframe_with_a_fade() {
    let mut exec = exec(&["<msgframe visibility='false'>"]);
    let message_call = [0x0F, 0x0F, 0x11, 224, 0x0F, 0x04, 1, 4, 0x0E];
    let out_call = [0x0F, 0x0F, 0x11, 223, 0x0F, 0x04, 1, 4, 0x0E];
    let at = exec
        .code
        .windows(message_call.len())
        .position(|window| window == message_call)
        .unwrap()
        + message_call.len();
    exec.code.splice(at..at, out_call);
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();

    engine.step(&mut Quiet, &mut NoPictures).unwrap();

    assert!(
        !engine.window.hidden,
        "_ms_out sets the window's flag again"
    );
    assert!(engine.message_window.shown());
    assert!(engine.natives.unknown.is_empty());
}

/// A page and its key wait before [`exec`]'s tags, the save point a later load returns to.
fn paged(tags: &[&str]) -> Exec {
    let mut exec = exec(tags);
    let page_end = exec.code.len() - 1;
    let page_start = page_end - 16;
    let page = exec.code[page_start..page_end].to_vec();
    exec.code.splice(0..0, page);
    exec
}

/// A single full-screen picture for `<cg src='p'>`, so a shake moves something drawn.
struct OnePicture;

impl Pictures for OnePicture {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        assert_eq!(name, "p");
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
        NoPictures.mask(name)
    }
}

/// The first page's save loaded into an engine that went on into a shake.
#[test]
fn a_load_mid_shake_starts_as_in_a_fresh_engine() {
    let exec = paged(&[
        "<cg src='p' time='0'>",
        "<wait time='1'>",
        "<shake src='shake?amp=20&time=3'>",
        "<se src='after'>",
    ]);
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    let save = loop {
        if let Ok(save) = engine.save() {
            break save.to_bytes().unwrap();
        }
        assert!(engine.frame < 60, "a save point comes");
        engine.step(&mut Quiet, &mut OnePicture).unwrap();
    };
    while engine.shake.is_none() {
        assert!(engine.frame < 120, "the shake starts");
        engine.step(&mut Quiet, &mut OnePicture).unwrap();
    }
    for _ in 0..5 {
        engine.step(&mut Quiet, &mut OnePicture).unwrap();
    }
    common::a_load_starts_clean(&exec, engine, &save, 150, &mut OnePicture);
}
