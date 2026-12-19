//! Chapter 1's window, screen and sound tags end to end: `<wait>` holds the script for its time in seconds,
//! `<sestop>` fades the sound effect out, `<msgframe visibility>` hides the page, `<message color>` and `<shake>` set
//! the window's colour and the screen's shake, and a centred `<layercamera>` is taken. None is counted as unknown.

use engine::{Audio, Engine, Pictures, Shake, frame_time};
use format::exec::{Exec, Function, Label};
use gfx::TextureId;
use scene::Layer;
use trace::{Event, Sink};

struct NoPictures;

impl Pictures for NoPictures {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        Err(format!("no picture {name}"))
    }

    fn mask(&mut self, name: &str) -> Result<Option<TextureId>, String> {
        Err(format!("no mask {name}"))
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

    assert!(
        frame_time(frames - 1) >= 200_000,
        "resumed after {frames} frames, before 200 ms"
    );
    assert_eq!(
        frames, 8,
        "200 ms is 7 frames of 33 ms, resumed on the next"
    );
    assert!(engine.natives.unknown.is_empty());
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
            Audio::Se { src: "s1".into() },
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
        "<shake src='shake?amp=20&time=0.2'>",
        "<layercamera position='400,300' zoom='1' time='0'>",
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
        })
    );
    assert!(engine.natives.unknown.is_empty());
}

#[test]
fn a_moved_camera_is_counted() {
    let exec = exec(&["<layercamera position='200,300' zoom='2' time='500'>"]);
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();

    engine.step(&mut Quiet, &mut NoPictures).unwrap();

    assert_eq!(engine.natives.unknown.len(), 1);
}
