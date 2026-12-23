//! `<ef src=…>`: the display is captured on the tag's frame, and the PC's hard-coded builder for `src` draws two passes
//! of that capture over the scene as tweens, its `Add` pass additively, until its 1 s timer ends (ef-12).

mod common;

use engine::{Engine, Found, MaskError, Pictures};
use format::exec::{Exec, Function, Label};
use gfx::{Blend, CaptureSlot, DrawList, Quad, Source, Target, TextureId};
use scene::Layer;
use trace::{Event, Sink};

const NORMAL_FRAME: &str = "<svg width='1280px' height='720px'></svg>";

const WHITE: TextureId = TextureId(0);

struct Fixed;

impl Pictures for Fixed {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        Err(format!("no picture {name}"))
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Err(MaskError::Failed(format!("no mask {name}")))
    }

    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        assert_eq!(path, "screen/messageframe/normal.svg");
        Ok(Some(NORMAL_FRAME.to_owned()))
    }

    fn story_svg(&mut self, name: &str) -> Result<Option<Found>, String> {
        Err(format!("no story svg {name}"))
    }
}

/// Counts the script's `FrameLayer_SendMessage` calls.
#[derive(Default)]
struct Messages(usize);

impl Sink for Messages {
    fn event(&mut self, event: &Event<'_>) {
        if matches!(
            event,
            Event::Native {
                name: "FrameLayer_SendMessage",
                ..
            }
        ) {
            self.0 += 1;
        }
    }
}

const TAG: u8 = 0;
const SEND_MESSAGE: u8 = 1;

fn call(code: &mut Vec<u8>, function: u8, args: &[u32]) {
    // The VM's stack grows down, so the last argument is pushed first.
    for arg in args.iter().rev() {
        code.push(0x0D);
        code.extend(arg.to_le_bytes());
    }
    code.extend([0x04, function, u8::try_from(args.len()).unwrap(), 0x0E]);
}

/// `main`: `<ef src='effect2'>`, then message 0 revealed by `_ms_out` and a key wait, then the end.
fn exec() -> Exec {
    let messages: Vec<u8> = "xx\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let data: Vec<u8> = "<ef src='effect2'>"
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    let mut code = vec![0x0A, 0, 0, 0x04, TAG, 1, 0x0E];
    call(&mut code, SEND_MESSAGE, &[0, 224, 0, 0]);
    call(&mut code, SEND_MESSAGE, &[0, 223]);
    call(&mut code, SEND_MESSAGE, &[0, 221]);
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
        message_index: std::iter::once(0..u32::try_from(messages.len()).unwrap()).collect(),
        messages,
    }
}

const SLOT: Source = Source::Capture(CaptureSlot(1));

/// The display pass's quads that sample the effect's capture, bottom first.
fn passes(list: &DrawList) -> Vec<Quad> {
    let display = list.passes.last().unwrap();
    assert_eq!(display.target, Target::Display);
    display
        .quads
        .iter()
        .filter(|quad| quad.source == SLOT)
        .copied()
        .collect()
}

fn close(got: f32, want: f32) -> bool {
    (got - want).abs() < 0.01
}

#[test]
fn an_effect_draws_the_captured_display_by_the_pcs_builder_then_ends() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut messages = Messages::default();
    let mut frames = Vec::new();
    let mut resumed = None;
    for frame in 0..34 {
        frames.push(engine.step(&mut messages, &mut Fixed).unwrap());
        if messages.0 > 0 {
            resumed.get_or_insert(frame);
        }
    }
    assert_eq!(engine.run.missing, []);
    assert_eq!(
        resumed,
        Some(32),
        "the script waits for the effect's 1 s and its two tail frames, as the PC's next call comes on the frame after them"
    );

    let first = &frames[0];
    assert_eq!(
        first.passes.len(),
        2,
        "the tag's frame captures the display"
    );
    assert_eq!(first.passes[0].target, Target::Capture(CaptureSlot(1)));
    assert!(
        first.passes[0].quads.iter().all(|quad| quad.source != SLOT),
        "the capture holds the scene without the effect"
    );
    assert!(
        frames[1..].iter().all(|list| list
            .passes
            .iter()
            .all(|pass| pass.target == Target::Display)),
        "the display is captured once"
    );

    // The PC's 600 world units span the 540 px picture area, which starts 2 px down.
    let unit_y = 540.0 / 600.0;
    let area_top = 2.0;
    let [shaken, added] = passes(first)[..] else {
        panic!("two passes at the start: {:?}", passes(first));
    };
    assert_eq!(shaken.blend, Blend::Alpha);
    assert_eq!(shaken.colour[3], 1.0);
    assert!(
        close(shaken.corners[0][1], (-20.0f32).mul_add(unit_y, area_top)),
        "{shaken:?}"
    );
    assert!(close(shaken.corners[3][0], 960.0), "{shaken:?}");
    assert_eq!(
        shaken.uv,
        [0.0, 2.0 / 544.0, 1.0, 542.0 / 544.0],
        "the pass samples the capture's picture area"
    );
    assert_eq!(
        added.blend,
        Blend::Add,
        "the PC draws pass B with [1,5,2,1]"
    );
    assert_eq!(added.colour[3], 1.0);
    assert!(
        close(added.corners[0][0], -0.05 * 960.0),
        "pass B starts at scale 1.1 about the centre: {added:?}"
    );

    let [shaken, _] = passes(&frames[3])[..] else {
        panic!("two passes at 100 ms");
    };
    let eased = (1.0 - (0.6 * std::f32::consts::PI).cos()) / 2.0;
    assert!(
        close(
            shaken.corners[0][1],
            35.0f32.mul_add(eased, -20.0).mul_add(unit_y, area_top)
        ),
        "100 ms: the shake's second step, -20 -> 15 over 62.5 ms on easeInOutSine: {shaken:?}"
    );

    let [shaken, added] = passes(&frames[15])[..] else {
        panic!("two passes at 500 ms");
    };
    assert!(
        close(shaken.corners[0][1], area_top),
        "the shake ends at 500 ms: {shaken:?}"
    );
    let expo = 1.001 * (1.0 - 2f32.powi(-5));
    assert_eq!(
        added.colour[3],
        7.0 / 255.0,
        "alpha 1 -> 0 on easeOutExpo, cut to a byte"
    );
    let scale = 1.9f32.mul_add(expo, 1.1);
    assert!(
        close(added.corners[0][0], (1.0 - scale) / 2.0 * 960.0),
        "scale 1.1 -> 3 on the same curve: {added:?}"
    );

    assert_eq!(
        passes(&frames[29]).len(),
        2,
        "the effect runs until its 1 s timer ends"
    );
}

/// The PC's pass A lands two tween passes late: drawn at elapsed 1005 and 1014 ms, gone on the pass after. In ms that
/// is up to 33.3 ms past the 1 s tween at any frame rate: ours draws it on the frame at 1000 ms, shown to 1033 ms, and
/// not on the one at 1033 ms (pages-8; two of our 30 fps frames drew it to 1067 ms).
#[test]
fn an_effects_first_pass_draws_two_passes_past_its_end() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let frames: Vec<DrawList> = (0..33)
        .map(|_| engine.step(&mut Messages::default(), &mut Fixed).unwrap())
        .collect();

    let [shaken] = passes(&frames[30])[..] else {
        panic!("frame 30: pass A alone: {:?}", passes(&frames[30]));
    };
    assert_eq!(
        shaken.blend,
        Blend::Alpha,
        "frame 30: pass A draws past the 1 s tween"
    );
    assert_eq!(passes(&frames[31]), [], "gone 33.3 ms past it");
    assert_eq!(
        passes(&frames[32]),
        [],
        "and the frame the script resumes on draws no effect"
    );
}

/// The page's save loaded into an engine that went on into an `<ef>`: [`exec`] with its page and key wait also before
/// the effect.
#[test]
fn a_load_mid_effect_starts_as_in_a_fresh_engine() {
    let mut exec = exec();
    let page = exec.code[7..exec.code.len() - 1].to_vec();
    exec.code.splice(0..0, page);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let save = loop {
        if let Ok(save) = engine.save() {
            break save.to_bytes().unwrap();
        }
        assert!(engine.frame < 60, "a save point comes");
        engine.step(&mut Messages::default(), &mut Fixed).unwrap();
    };
    while engine.scene.effect.is_none() {
        assert!(engine.frame < 120, "the effect starts");
        engine.step(&mut Messages::default(), &mut Fixed).unwrap();
    }
    for _ in 0..5 {
        engine.step(&mut Messages::default(), &mut Fixed).unwrap();
    }
    common::a_load_starts_clean(&exec, engine, &save, 40, &mut Fixed);
}
