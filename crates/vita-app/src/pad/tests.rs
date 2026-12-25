use engine::{Engine, MaskError, Mode, Pictures};
use format::exec::{Exec, Function, Label};
use gfx::TextureId;
use scene::Layer;
use trace::{Event, Sink};

use super::*;

const FRAME_MS: u64 = 33;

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

/// `main` appends 2,000 messages to one page, a page wait after each.
fn exec() -> Exec {
    let mut code = Vec::new();
    let mut call = |args: &[u32]| {
        for arg in args.iter().rev() {
            code.push(0x0D);
            code.extend(arg.to_le_bytes());
        }
        code.extend([0x04, 0, u8::try_from(args.len()).unwrap(), 0x0E]);
    };
    for message in 0..2000 {
        call(&[0, 224, 0, message]);
        call(&[0, 221]);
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
        data: Vec::new(),
        code,
        message_index: Vec::new(),
        messages: Vec::new(),
    }
}

/// The app's frame: the pad's inputs, the skip button's level, a step.
struct Play<'a> {
    engine: Engine<'a>,
    pad: Pad,
    now_ms: u64,
}

impl<'a> Play<'a> {
    fn start(exec: &'a Exec, high: &str) -> Self {
        let mut engine = Engine::new(exec, Vec::new(), TextureId(0)).unwrap();
        engine.run.mode = Mode::Play;
        engine.pad = engine::Pad::Vita;
        engine.set_config("SkipMode", "all".to_owned());
        engine.set_config("SkipSpeedHigh", high.to_owned());
        let mut play = Self {
            engine,
            pad: Pad::new(false),
            now_ms: 0,
        };
        play.hold(Sample::default(), 20);
        play
    }

    fn hold(&mut self, sample: Sample, frames: u32) {
        for _ in 0..frames {
            let reading = self.engine.reading();
            for input in self.pad.inputs(self.now_ms, sample, reading) {
                self.engine.input(input, &mut Ignore).unwrap();
            }
            self.engine.skip.held = sample.buttons & R != 0;
            self.engine.step(&mut Ignore, &mut NoPictures).unwrap();
            self.now_ms += FRAME_MS;
        }
    }

    fn press(&mut self, buttons: u32, frames: u32) {
        self.hold(
            Sample {
                buttons,
                ..Sample::default()
            },
            frames,
        );
        self.hold(Sample::default(), 2);
    }

    fn touch(&mut self, from: [f32; 2], to: [f32; 2]) {
        for touch in [from, to] {
            self.hold(
                Sample {
                    touch: Some(touch),
                    fingers: 1,
                    ..Sample::default()
                },
                2,
            );
        }
        self.hold(Sample::default(), 2);
    }

    /// Whether pages pass with nothing pressed.
    fn runs(&mut self) -> bool {
        let before = self.engine.page.len();
        self.hold(Sample::default(), 10);
        self.engine.page.len() > before
    }
}

#[test]
fn a_tap_on_r_starts_the_skip_and_the_next_stops_it() {
    let exec = exec();
    for high in ["FALSE", "TRUE"] {
        let mut play = Play::start(&exec, high);
        for tap in 0..4 {
            play.press(R, 3);
            assert_eq!(play.engine.skip.on, tap % 2 == 0, "high {high} tap {tap}");
            assert_eq!(play.runs(), tap % 2 == 0, "high {high} tap {tap}");
        }
    }
}

#[test]
fn r_held_half_a_second_skips_until_let_go() {
    let exec = exec();
    let mut play = Play::start(&exec, "FALSE");
    play.press(R, 20);
    assert!(!play.engine.skip.on, "let go");

    play.press(R, 3);
    let long = Sample {
        buttons: R,
        ..Sample::default()
    };
    play.hold(long, 5);
    assert!(!play.engine.skip.on, "the press stops a running skip");
    play.hold(long, 15);
    assert!(play.engine.skip.on, "held on, it skips again");
    play.hold(Sample::default(), 1);
    assert!(!play.engine.skip.on, "until let go");
}

#[test]
fn right_held_switches_the_skip_once() {
    let exec = exec();
    let mut play = Play::start(&exec, "FALSE");
    for on in [true, false] {
        for _ in 0..60 {
            play.hold(
                Sample {
                    buttons: RIGHT,
                    ..Sample::default()
                },
                1,
            );
            assert_eq!(play.engine.skip.on, on, "at {} ms", play.now_ms);
        }
        play.hold(Sample::default(), 2);
    }
}

#[test]
fn a_touch_that_stops_the_skip_does_nothing_more() {
    let exec = exec();
    let mut play = Play::start(&exec, "FALSE");
    for to in [[400.0, 200.0], [500.0, 200.0], [300.0, 200.0]] {
        play.press(R, 3);
        assert!(play.engine.skip.on);
        play.hold(
            Sample {
                touch: Some([400.0, 200.0]),
                fingers: 1,
                ..Sample::default()
            },
            1,
        );
        let page = play.engine.page.len();
        play.touch([400.0, 200.0], to);
        assert!(!play.engine.skip.on, "lifted at {to:?}");
        assert!(!play.engine.auto.on, "lifted at {to:?}");
        assert_eq!(play.engine.page.len(), page, "lifted at {to:?}");
    }
    play.touch([400.0, 200.0], [500.0, 200.0]);
    assert!(play.engine.skip.on, "a flick right starts it");
}

/// The samples of one frame, from the buttons alone.
fn held(buttons: &[u32]) -> Vec<Sample> {
    samples(Sample::default(), buttons, &[])
}

/// A pad past its first frame, which counts nothing.
fn started() -> Pad {
    let mut pad = Pad::new(false);
    assert_eq!(pad.frame(0, &held(&[0]), true), []);
    pad
}

#[test]
fn circle_confirms_and_cross_cancels_where_the_system_confirms_on_circle() {
    let mut pad = Pad::new(true);
    assert_eq!(pad.frame(0, &held(&[0]), true), []);
    assert_eq!(
        pad.frame(33, &held(&[CIRCLE, 0, CROSS, 0]), true),
        [Input::Confirm, Input::Cancel]
    );
}

#[test]
fn presses_inside_one_slow_frame_count_once_each_and_in_order() {
    let mut pad = started();
    let slow = held(&[0, CROSS, CROSS, 0, TRIANGLE, 0, CROSS, CROSS]);
    assert_eq!(
        pad.frame(33, &slow, true),
        [Input::Confirm, Input::Menu, Input::Confirm]
    );
    assert_eq!(pad.frame(66, &held(&[CROSS, CROSS]), true), []);
    assert_eq!(pad.frame(99, &[], true), [], "a frame with no new sample");
}

#[test]
fn a_tap_inside_one_frame_presses_and_taps_where_it_was() {
    let mut pad = started();
    let finger = (Some([10.0, 20.0]), 1);
    let frame = samples(Sample::default(), &[0, 0, 0], &[finger, (None, 0)]);
    let (x, y) = (10.0, 20.0);
    assert_eq!(
        pad.frame(33, &frame, true),
        [
            Input::Hover { x, y },
            Input::Press { x, y },
            Input::Tap { x, y },
            Input::Hover { x: -1.0, y: -1.0 }
        ]
    );
}

#[test]
fn r_let_go_inside_the_frame_was_down_that_frame_alone() {
    let mut pad = started();
    assert_eq!(pad.frame(33, &held(&[0, R, 0]), true), R_PRESS);
    assert!(pad.r_down());
    assert_eq!(pad.frame(66, &held(&[0, 0]), true), []);
    assert!(!pad.r_down());
    assert_eq!(pad.frame(99, &held(&[R]), true), R_PRESS);
    assert_eq!(pad.frame(132, &[], true), []);
    assert!(pad.r_down(), "held through a frame with no new sample");
    assert_eq!(pad.frame(165, &held(&[0]), true), []);
    assert!(!pad.r_down());
}

#[test]
fn presses_from_the_background_do_not_count_until_they_are_let_go() {
    let mut pad = started();
    let finger = (Some([10.0, 20.0]), 1);
    let down = samples(Sample::default(), &[0], &[finger]);
    assert_eq!(pad.frame(33, &down, true).len(), 2);
    pad.forget();
    assert_eq!(pad.frame(50, &[], true), []);
    let away = samples(Sample::default(), &[CROSS, 0, R | CROSS], &[finger]);
    assert_eq!(
        pad.frame(66, &away, true),
        [Input::Hover { x: -1.0, y: -1.0 }],
        "the finger from before is gone without a tap"
    );
    assert!(!pad.r_down());
    let still = samples(away[2], &[R | CROSS, 0], &[finger, (None, 0)]);
    assert_eq!(pad.frame(99, &still, true), []);
    assert_eq!(
        pad.frame(132, &held(&[CROSS]), true),
        [Input::Confirm],
        "the next press counts"
    );
}
