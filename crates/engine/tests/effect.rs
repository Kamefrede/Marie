//! `<ef src=…>`: the display is captured on the tag's frame, and the effect SVG's passes draw that capture over the
//! scene at the times its own SMIL sets, its `Add` pass additively, until its last animation ends.

use engine::{Engine, Found, MaskError, Pictures};
use format::exec::{Exec, Function, Label};
use gfx::{Blend, CaptureSlot, DrawList, Quad, Source, Target, TextureId};
use scene::Layer;
use trace::{Event, Sink};

const NORMAL_FRAME: &str = "<svg width='1280px' height='720px'></svg>";

const WHITE: TextureId = TextureId(0);

/// Shaped like the game's effect files (written for this test): a shaken copy of the capture, and a copy that fades
/// while it grows about the centre through the `Add` filter.
const EFFECT: &str = "<svg width='800' height='600' xmlns:m='' m:expand='true'>
  <defs><filter id='Add'><feBlend mode='screen' in2='BackgroundImage' in='SourceGraphic'/></filter></defs>
  <defs><image id='cg' x='0' y='0' width='800' height='600' xlink:href='$'/></defs>
  <use xlink:href='#cg'>
    <animateTransform attributeName='transform' type='translate' begin='0' dur='500ms'
      values='0,10;0,-10;0,0' fill='freeze' additive='sum'/>
  </use>
  <g m:expand='true' transform='translate(400,300)'>
    <use xlink:href='#cg' transform='translate(-400,-300)' filter='url(#Add)'/>
    <animate attributeName='opacity' begin='0' dur='1s' keyTimes='0;1' values='1;0' fill='freeze'/>
    <animateTransform attributeName='transform' type='scale' begin='0' dur='1s' keyTimes='0;1'
      values='1;1.1' fill='freeze' additive='sum'/>
  </g>
</svg>";

struct Fixed;

impl Pictures for Fixed {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        Err(format!("no picture {name}"))
    }

    fn mask(&mut self, name: &str) -> Result<Option<TextureId>, MaskError> {
        Err(MaskError::Failed(format!("no mask {name}")))
    }

    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        assert_eq!(path, "screen/messageframe/normal.svg");
        Ok(Some(NORMAL_FRAME.to_owned()))
    }

    fn story_svg(&mut self, name: &str) -> Result<Option<Found>, String> {
        assert_eq!(name, "effect3");
        Ok(Some(Found::Svg {
            dir: "event".into(),
            text: EFFECT.into(),
        }))
    }
}

struct Quiet;

impl Sink for Quiet {
    fn event(&mut self, _: &Event<'_>) {}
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

/// `main`: `<ef src='effect3'>`, then message 0 revealed by `_ms_out` and a key wait, then the end.
fn exec() -> Exec {
    let messages: Vec<u8> = "xx\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let data: Vec<u8> = "<ef src='effect3'>"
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
fn an_effect_draws_the_captured_display_by_its_svgs_clock_then_ends() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let frames: Vec<DrawList> = (0..32)
        .map(|_| engine.step(&mut Quiet, &mut Fixed).unwrap())
        .collect();
    assert_eq!(engine.missing, []);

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

    let unit_y = 544.0 / 600.0;
    let [shaken, added] = passes(first)[..] else {
        panic!("two passes at the start: {:?}", passes(first));
    };
    assert_eq!(shaken.blend, Blend::Alpha);
    assert_eq!(shaken.colour[3], 1.0);
    assert!(close(shaken.corners[0][1], 10.0 * unit_y), "{shaken:?}");
    assert!(close(shaken.corners[3][0], 960.0), "{shaken:?}");
    assert_eq!(
        added.blend,
        Blend::Add,
        "the effect's Add is the PC's additive"
    );
    assert_eq!(added.colour[3], 1.0);
    assert!(close(added.corners[0][0], 0.0), "{added:?}");

    let [shaken, _] = passes(&frames[6])[..] else {
        panic!("two passes at 200 ms");
    };
    assert!(
        close(shaken.corners[0][1], -6.0 * unit_y),
        "200 ms: 10 -> -10 over 250 ms, linear: {shaken:?}"
    );

    let [shaken, added] = passes(&frames[15])[..] else {
        panic!("two passes at 500 ms");
    };
    assert!(close(shaken.corners[0][1], 0.0), "{shaken:?}");
    assert_eq!(added.colour[3], 127.0 / 255.0, "half faded, cut to a byte");
    assert!(
        close(added.corners[0][0], -0.025 * 960.0) && close(added.corners[3][1], 1.025 * 544.0),
        "grown to 1.05 about the centre: {added:?}"
    );

    assert_eq!(
        passes(&frames[29]).len(),
        2,
        "the effect runs until its last animation ends at 1 s"
    );
    assert_eq!(passes(&frames[30]), [], "and draws nothing from then");
}
