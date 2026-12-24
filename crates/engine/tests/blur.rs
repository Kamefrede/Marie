//! A `blur <n>` filter on the `<cg>` picture end to end: the blurred picture is a picture of its own name, which a
//! set on the shown picture cuts to at once, loaded ahead by the lookahead; a `<cg>` under the blur shows its
//! blurred copy; the clear cuts back; a save keeps it.

mod common;

use std::collections::BTreeMap;

use engine::{Engine, MaskError, Pictures};
use format::exec::{Exec, Function, Label};
use gfx::{DrawList, Source, TextureId};
use scene::{Content, Layer, Tile, Tween};
use trace::{Event, Sink};

const WHITE: TextureId = TextureId(0);
const P: TextureId = TextureId(1);
const P1: TextureId = TextureId(2);
const P2: TextureId = TextureId(3);
const Q: TextureId = TextureId(4);
const Q2: TextureId = TextureId(5);

fn picture(texture: TextureId) -> Layer {
    Layer {
        content: Content::Picture(vec![Tile {
            texture,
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
        opacity: Tween::constant(1.0),
        blend: gfx::Blend::Alpha,
        filter: None,
        standard: None,
    }
}

/// Pictures that turn resident the frame after their first request, unless `ready`; `requests` holds each name's
/// first one: its frame and whether the lookahead made it.
#[derive(Default)]
struct Lazy {
    /// Every picture resident at its first request.
    ready: bool,
    /// A blurred picture the platform does not have.
    absent: Option<&'static str>,
    frame: u64,
    ahead: bool,
    requests: BTreeMap<String, (u64, bool)>,
}

impl Pictures for Lazy {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        if self.absent == Some(name) {
            return Err(format!("no picture {name}"));
        }
        let texture = match name {
            "p" => P,
            "p@blur 1" => P1,
            "p@blur 2" => P2,
            "q" => Q,
            "q@blur 2" => Q2,
            _ => return Err(format!("no picture {name}")),
        };
        let (asked, _) = *self
            .requests
            .entry(name.to_owned())
            .or_insert((self.frame, self.ahead));
        if asked == self.frame && !self.ready {
            return Ok(None);
        }
        Ok(Some(picture(texture)))
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Err(MaskError::Failed(format!("no mask {name}")))
    }

    fn screen(&mut self, _path: &str) -> Result<Option<String>, String> {
        Ok(Some("<svg width='1280px' height='720px'></svg>".to_owned()))
    }

    fn look_ahead(&mut self, on: bool) {
        self.ahead = on;
    }
}

struct Quiet;

impl Sink for Quiet {
    fn event(&mut self, _event: &Event<'_>) {}
}

const TAG: u8 = 0;
const SEND_MESSAGE: u8 = 1;

enum Step {
    Tag(&'static str),
    /// Message 190 (false) or 191 (true) with its string.
    Filter(bool, &'static str),
    /// Message 221: a key wait, which compare mode passes on the next step.
    Pause,
}

/// `main`: a `<cg>`; a two-step blur ramp on it, then on to a key wait, then again; a `<cg>` under the blur; the blur
/// cleared.
const SCRIPT: [Step; 14] = [
    Step::Tag("<cg src='p' time='0'>"),
    Step::Pause,
    Step::Filter(false, "blur 1"),
    Step::Filter(false, "blur 2"),
    Step::Pause,
    Step::Filter(false, "blur 1"),
    Step::Pause,
    Step::Filter(false, "blur 2"),
    Step::Pause,
    Step::Tag("<cg src='q' time='0'>"),
    Step::Pause,
    Step::Filter(false, ""),
    Step::Pause,
    Step::Pause,
];

fn call(code: &mut Vec<u8>, function: u8, args: &[u32]) {
    // The VM's stack grows down, so the last argument is pushed first.
    for arg in args.iter().rev() {
        code.push(0x0D);
        code.extend(arg.to_le_bytes());
    }
    code.extend([0x04, function, u8::try_from(args.len()).unwrap(), 0x0E]);
}

fn exec() -> Exec {
    let mut data = Vec::new();
    let mut code = Vec::new();
    for step in &SCRIPT {
        let mut string = |text: &str| {
            let at = u32::try_from(data.len()).unwrap();
            data.extend(text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
            at
        };
        match *step {
            Step::Tag(tag) => {
                let offset = u16::try_from(string(tag)).unwrap();
                code.push(0x0A);
                code.extend(offset.to_le_bytes());
                code.extend([0x04, TAG, 1, 0x0E]);
            }
            Step::Filter(character, text) => {
                let at = string(text) + vm::DATA_BASE;
                call(
                    &mut code,
                    SEND_MESSAGE,
                    &[0, 190 + u32::from(character), 0, at],
                );
            }
            Step::Pause => call(&mut code, SEND_MESSAGE, &[0, 221]),
        }
    }
    code.push(0x05);
    let function = |name: &str, id: u8| Function {
        name: name.into(),
        id: id.into(),
        offset: 0,
    };
    Exec {
        variables: Vec::new(),
        memory_size: 16,
        functions: vec![
            function("tag", TAG),
            function("FrameLayer_SendMessage", SEND_MESSAGE),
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

/// Each picture texture the list draws, in draw order.
fn drawn(list: &DrawList) -> Vec<TextureId> {
    list.passes
        .iter()
        .flat_map(|pass| &pass.quads)
        .filter_map(|quad| match quad.source {
            Source::Texture(texture) if texture != WHITE => Some(texture),
            _ => None,
        })
        .collect()
}

const FRAMES: u64 = 90;

#[test]
fn a_blur_ramp_cuts_on_the_shown_picture_and_a_cg_under_it_is_blurred() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut pictures = Lazy::default();
    let mut frames = Vec::new();
    while engine.frame < FRAMES {
        pictures.frame = engine.frame;
        let list = engine.step(&mut Quiet, &mut pictures).unwrap();
        frames.push(drawn(&list));
    }
    assert!(engine.run.missing.is_empty(), "{:?}", engine.run.missing);
    let mut shown: Vec<&[TextureId]> = frames
        .iter()
        .map(Vec::as_slice)
        .filter(|frame| !frame.is_empty())
        .collect();
    shown.dedup();
    assert_eq!(
        shown,
        [[P], [P2], [P1], [P2], [Q2], [Q]].map(|want| want.to_vec()),
        "the ramp cuts straight to its last amount, a set and a clear cut at once, the next <cg> shows blurred"
    );
    assert!(
        ["p@blur 1", "p@blur 2", "q@blur 2"]
            .iter()
            .all(|name| pictures.requests[*name].1),
        "the lookahead loads every blurred picture before its set or <cg>: {:?}",
        pictures.requests
    );
}

#[test]
fn a_save_keeps_the_blur() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut pictures = Lazy::default();
    let mut save = None;
    while engine.frame < FRAMES && save.is_none() {
        pictures.frame = engine.frame;
        let list = engine.step(&mut Quiet, &mut pictures).unwrap();
        if drawn(&list) == [Q2] {
            save = engine.save().ok();
        }
    }
    let save = save
        .expect("a save while the blurred cg shows")
        .to_bytes()
        .unwrap();
    let mut loaded = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut fresh = Lazy::default();
    loaded
        .load(saves::Save::from_bytes(&save).unwrap(), &mut fresh)
        .unwrap();
    let mut restored = Vec::new();
    for _ in 0..10 {
        fresh.frame = loaded.frame;
        restored = drawn(&loaded.step(&mut Quiet, &mut fresh).unwrap());
        if !restored.is_empty() {
            break;
        }
    }
    assert_eq!(restored, [Q2]);
    let mut ready = Lazy {
        ready: true,
        ..Lazy::default()
    };
    common::a_load_starts_clean(&exec, engine, &save, 30, &mut ready);
}

#[test]
fn a_blurred_picture_the_platform_lacks_is_drawn_sharp_and_reported_once() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut pictures = Lazy {
        absent: Some("p@blur 1"),
        ..Lazy::default()
    };
    let mut frames = Vec::new();
    while engine.frame < FRAMES {
        pictures.frame = engine.frame;
        frames.push(drawn(&engine.step(&mut Quiet, &mut pictures).unwrap()));
    }
    frames.retain(|frame| !frame.is_empty());
    frames.dedup();
    assert_eq!(
        frames,
        [[P], [P2], [P], [P2], [Q2], [Q]].map(|want| want.to_vec())
    );
    let missing: Vec<&str> = engine
        .run
        .missing
        .iter()
        .map(|(_, error)| error.as_str())
        .collect();
    assert_eq!(missing, ["no picture p@blur 1"]);
}
