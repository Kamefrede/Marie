//! A picture change end to end: the script's `tag` call reaches the natives, the engine changes the scene, and the
//! draw lists show the transition and then the new picture alone. The script waits inside `<cg>` until the
//! transition ends, as the PC does (research/cg-blocking.md).

use engine::{Engine, MaskError, Pictures};
use format::exec::{Exec, Function, Label};
use gfx::{Program, Source, Target, TextureId};
use scene::{Content, Layer, Tile, Tween};
use trace::{Event, Sink};

/// The engine start's `normal` message frame, read before the first page; no boxes, so pages keep the default box.
const NORMAL_FRAME: &str = "<svg width='1280px' height='720px'></svg>";

const WHITE: TextureId = TextureId(0);
const TILE: TextureId = TextureId(1);
const MASK: TextureId = TextureId(2);

struct Fixed;

impl Pictures for Fixed {
    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        assert_eq!(path, "screen/messageframe/normal.svg");
        Ok(Some(NORMAL_FRAME.to_owned()))
    }

    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        assert_eq!(name, "pic");
        Ok(Some(Layer {
            content: Content::Picture(vec![Tile {
                texture: TILE,
                x: 0,
                y: 0,
                width: 256,
                height: 256,
                shown: [256, 256],
                border: 0,
            }]),
            scale: [1.0; 2],
            turn: 0.0,
            offset: [0.0, 0.0],
            opacity: Tween::constant(1.0),
            blend: gfx::Blend::Alpha,
            filter: None,
            standard: None,
        }))
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        assert_eq!(name, "m");
        Ok(Some(scene::Mask {
            texture: MASK,
            size: [640, 480],
            aspect: format::tf::Aspect::Wide,
        }))
    }
}

#[derive(Default)]
struct Tags(Vec<String>);

impl Sink for Tags {
    fn event(&mut self, event: &Event<'_>) {
        match event {
            Event::Tag { name, .. } => self.0.push((*name).to_owned()),
            Event::LateStart { change, frames } => {
                self.0.push(format!("late_start {change} {frames}"));
            }
            Event::Missing { kind, error } => self.0.push(format!("missing {kind} {error}")),
            Event::Fallback { kind, name } => self.0.push(format!("fallback {kind} {name}")),
            _ => {}
        }
    }
}

/// `main`: `tag(<cg src='pic' mask='m' time='100ms'>)`, then `<msgframe>`, then the end.
fn exec() -> Exec {
    exec_with("<cg src='pic' mask='m' time='100ms'>")
}

/// `main`: `tag(cg)`, then `<msgframe>`, then the end.
fn exec_with(cg: &str) -> Exec {
    let mut data = Vec::new();
    let mut string = |text: &str| {
        let offset = u8::try_from(data.len()).unwrap();
        data.extend(text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
        offset
    };
    let cg = string(cg);
    let layer = string("<msgframe id='01'>");
    Exec {
        variables: Vec::new(),
        memory_size: 16,
        functions: vec![Function {
            name: "tag".into(),
            id: 0,
            offset: 0,
        }],
        labels: vec![Label {
            name: "main".into(),
            offset: 0,
        }],
        data,
        code: vec![
            0x09, cg, 0x04, 0, 1, 0x0E, 0x09, layer, 0x04, 0, 1, 0x0E, 0x05,
        ],
        message_index: Vec::new(),
        messages: Vec::new(),
    }
}

#[test]
fn a_run_of_many_changes_keeps_the_last_and_its_reader_misses_none() {
    const CHANGES: usize = 1_000;
    let mut exec = exec();
    let cg = exec.code[..6].to_vec();
    exec.code = cg.repeat(CHANGES);
    exec.code.push(0x05);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut tags = Tags::default();
    let mut read = Vec::new();
    let mut most_held = 0;
    while engine.end.is_none() {
        engine.step(&mut tags, &mut Fixed).unwrap();
        let time = engine::frame_time(engine.frame - 1);
        let ended = engine
            .run
            .changes
            .since(read.len())
            .iter()
            .take_while(|change| change.end <= time);
        read.extend(ended.map(|change| change.frame));
        most_held = most_held.max(engine.run.changes.held());
    }

    assert_eq!(engine.run.changes.count(), CHANGES);
    assert_eq!(read.len(), CHANGES);
    assert!(
        read.windows(2).all(|pair| pair[1] - pair[0] == read[1]),
        "each change waits for its own transition"
    );
    assert_eq!(most_held, 512);
}

#[test]
fn a_cg_tag_draws_its_transition_then_the_picture() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut tags = Tags::default();

    let first = engine.step(&mut tags, &mut Fixed).unwrap();
    assert_eq!(tags.0, ["cg"], "the script blocks inside <cg>");
    assert_eq!(engine.run.changes.count(), 1);
    assert_eq!(engine.end, None);
    assert_eq!(
        first.passes.len(),
        2,
        "the old screen is captured on the first frame"
    );
    assert_eq!(first.passes[0].target, Target::Capture(gfx::CaptureSlot(0)));
    let shown = &first.passes[1].quads;
    assert_eq!(shown[0].source, Source::Texture(TILE));
    assert!(matches!(
        shown[1].program,
        Program::MaskWeight { sweep: 255 }
    ));
    assert!(matches!(shown[2].program, Program::Mask { sweep: 255 }));

    // 100 ms is three frames at 30 per second: frame 3 shows the picture alone.
    let mut last = first;
    for frame in 1..=3 {
        last = engine.step(&mut tags, &mut Fixed).unwrap();
        let resumed = frame == 3;
        assert_eq!(tags.0.len() == 2, resumed, "frame {frame}");
    }
    assert_eq!(tags.0, ["cg", "msgframe"]);
    assert_eq!(engine.end, Some(engine::End::Script));
    assert!(engine.natives.unknown.is_empty());
    assert_eq!(last.passes.len(), 1);
    let sources: Vec<_> = last.passes[0]
        .quads
        .iter()
        .map(|quad| quad.source)
        .collect();
    assert_eq!(sources, [Source::Texture(TILE)]);
}

/// Skip runs a change at once, as the PC's does (dialog-26: 15 `<cg>`s in 9 PC frames): the script goes on the next
/// frame, which shows the new picture alone, not a change half done.
#[test]
fn skip_runs_a_cg_at_once_and_the_next_frame_shows_the_picture_alone() {
    let exec = exec_with("<cg src='pic' mask='m' time='1000ms'>");
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    engine.skip.held = true;
    let mut tags = Tags::default();

    engine.step(&mut tags, &mut Fixed).unwrap();
    assert_eq!(engine.run.changes.since(0)[0].end, 0);
    let next = engine.step(&mut tags, &mut Fixed).unwrap();
    assert_eq!(tags.0, ["cg", "msgframe"]);
    let sources: Vec<_> = next.passes[0]
        .quads
        .iter()
        .map(|quad| quad.source)
        .collect();
    assert_eq!(sources, [Source::Texture(TILE)]);
}

/// A plain `<cg>` under skip runs on in the frame it starts; one still loading holds the script until it shows.
#[test]
fn skip_passes_a_plain_cg_within_its_frame_once_its_picture_loads() {
    let exec = exec_with("<cg src='pic' time='1000ms'>");
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    engine.skip.held = true;
    let mut tags = Tags::default();
    engine.step(&mut tags, &mut Fixed).unwrap();
    assert_eq!(
        tags.0,
        ["cg", "msgframe"],
        "the wait passed in the cg's frame"
    );

    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    engine.skip.held = true;
    let mut tags = Tags::default();
    let mut slow = Slow { polls: 0, ready: 2 };
    engine.step(&mut tags, &mut slow).unwrap();
    assert_eq!(tags.0, ["cg"], "the script waits for the picture");
    assert_eq!(engine.run.changes.since(0), []);
    engine.step(&mut tags, &mut slow).unwrap();
    assert_eq!(
        tags.0,
        ["cg", "late_start 0 1", "msgframe"],
        "it shows a frame late and its wait passes in that frame"
    );
}

#[test]
fn a_cg_without_a_time_lasts_one_second_as_on_the_pc() {
    let exec = exec_with("<cg src='pic' mask='m'>");
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut tags = Tags::default();

    engine.step(&mut tags, &mut Fixed).unwrap();
    for frame in 1..=30 {
        engine.step(&mut tags, &mut Fixed).unwrap();
        assert_eq!(tags.0.len() == 2, frame == 30, "frame {frame}");
    }
    assert_eq!(engine.run.changes.since(0)[0].end, 1_000_000);
}

/// A bare `<cg time>` is in seconds, as `<wait time>`: `0.5` lasts as long as `500ms` (3 of the script's 1,799 `time`
/// strings: 0.2, 0.3, 0.5).
#[test]
fn a_cg_time_without_a_unit_is_in_seconds() {
    for time in ["0.5", "500ms"] {
        let exec = exec_with(&format!("<cg src='pic' mask='m' time='{time}'>"));
        let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
        engine.step(&mut Tags::default(), &mut NoMasks).unwrap();
        assert_eq!(engine.run.changes.since(0)[0].end, 500_000, "time='{time}'");
    }
}

/// Pictures whose masks fail to read.
struct NoMasks;

impl Pictures for NoMasks {
    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        Fixed.screen(path)
    }

    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        Fixed.picture(name)
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Err(MaskError::Failed(format!("mask {name} not found")))
    }
}

#[test]
fn a_missing_mask_fades_evenly_and_is_counted() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut tags = Tags::default();

    let first = engine.step(&mut tags, &mut NoMasks).unwrap();
    assert_eq!(engine.run.changes.count(), 1, "the change still happens");
    assert_eq!(engine.run.missing, []);
    assert_eq!(
        engine.run.missing_masks,
        [(0, "mask m not found".to_owned())]
    );
    assert_eq!(first.passes[0].quads.len(), 0, "no mask in the capture");
    let fade = first.passes[1].quads.last().unwrap();
    assert_eq!(fade.program, Program::Texture);
    assert!((fade.colour[3] - 1.0).abs() < f32::EPSILON);
}

/// Pictures whose archives hold no masks, like the PC's `masuk7`, a script typo.
struct AbsentMasks;

impl Pictures for AbsentMasks {
    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        Fixed.screen(path)
    }

    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        Fixed.picture(name)
    }

    fn mask(&mut self, _: &str) -> Result<Option<scene::Mask>, MaskError> {
        Err(MaskError::Absent)
    }
}

#[test]
fn a_mask_in_no_archive_fades_evenly_and_is_traced_as_a_fallback() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut tags = Tags::default();

    let first = engine.step(&mut tags, &mut AbsentMasks).unwrap();
    assert_eq!(engine.run.changes.count(), 1, "the change still happens");
    assert_eq!(engine.run.missing_masks, []);
    assert_eq!(engine.run.absent_masks, [(0, "m".to_owned())]);
    assert!(tags.0.contains(&"fallback mask m".to_owned()));
    assert!(!tags.0.iter().any(|event| event.starts_with("missing")));
    assert_eq!(first.passes[0].quads.len(), 0, "no mask in the capture");
}

/// A slow source: the picture becomes resident only on the `ready`th call, as a load still in flight would.
struct Slow {
    polls: u32,
    ready: u32,
}

impl Pictures for Slow {
    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        Fixed.screen(path)
    }

    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        self.polls += 1;
        if self.polls < self.ready {
            return Ok(None);
        }
        Fixed.picture(name)
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Fixed.mask(name)
    }
}

#[test]
fn a_change_whose_picture_is_not_resident_keeps_the_old_screen_and_starts_late() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut tags = Tags::default();
    let mut slow = Slow { polls: 0, ready: 3 };

    // Frames 0 and 1: the picture is loading, so no change has started and the empty old screen stays live.
    for frame in 0..2 {
        let list = engine.step(&mut tags, &mut slow).unwrap();
        assert_eq!(engine.run.changes.since(0), [], "frame {frame}");
        assert_eq!(list.passes.len(), 1, "frame {frame}: no capture yet");
    }
    assert_eq!(tags.0, ["cg"], "the script stays inside <cg>");

    // Frame 2: resident, so the transition starts here, two frames late, and runs its full 100 ms.
    let first = engine.step(&mut tags, &mut slow).unwrap();
    assert_eq!(
        first.passes.len(),
        2,
        "the old screen is captured on the start frame"
    );
    assert_eq!(engine.run.changes.since(0)[0].frame, 2);
    assert_eq!(tags.0, ["cg", "late_start 0 2"]);
    assert_eq!(
        engine.run.late_starts,
        [engine::LateStart {
            change: 0,
            frame: 2,
            frames: 2
        }]
    );

    // The script resumes on the frame the full transition ends: 2 + 3.
    for frame in 3..=5 {
        engine.step(&mut tags, &mut slow).unwrap();
        assert_eq!(tags.0.len() == 3, frame == 5, "frame {frame}");
    }
    assert_eq!(tags.0[2], "msgframe");
}

#[test]
fn a_resident_picture_starts_on_time() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut tags = Tags::default();
    engine.step(&mut tags, &mut Fixed).unwrap();
    assert_eq!(engine.run.changes.since(0)[0].frame, 0);
    assert_eq!(engine.run.late_starts, []);
}

/// A picture that loads for a frame and then fails, as a name with no file does once the lookup runs.
struct SlowMissing {
    polls: u32,
}

impl Pictures for SlowMissing {
    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        Fixed.screen(path)
    }

    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        self.polls += 1;
        if self.polls < 2 {
            return Ok(None);
        }
        Err(format!("picture {name} not found"))
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Fixed.mask(name)
    }
}

#[test]
fn a_change_that_fails_after_loading_is_missing_not_late() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut tags = Tags::default();
    let mut pictures = SlowMissing { polls: 0 };
    for _ in 0..3 {
        engine.step(&mut tags, &mut pictures).unwrap();
    }
    assert_eq!(engine.run.changes.since(0), []);
    assert_eq!(
        engine.run.missing,
        [(1, "picture pic not found".to_owned())]
    );
    assert_eq!(engine.run.late_starts, []);
    assert_eq!(
        tags.0,
        ["cg", "missing picture picture pic not found", "msgframe"],
        "the script carries on past the missing picture"
    );
}

/// Pictures that become resident on the frame after their first request, as a load off the frame thread does.
#[derive(Default)]
struct NextFrame {
    frame: u64,
    requested: Vec<(String, u64)>,
}

impl NextFrame {
    fn ready(&mut self, key: String) -> bool {
        let frame = self.frame;
        let Some(&(_, at)) = self.requested.iter().find(|(name, _)| *name == key) else {
            self.requested.push((key, frame));
            return false;
        };
        at < frame
    }
}

impl Pictures for NextFrame {
    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        Fixed.screen(path)
    }

    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        if !self.ready(format!("picture:{name}")) {
            return Ok(None);
        }
        Fixed.picture(name)
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        if !self.ready(format!("mask:{name}")) {
            return Ok(None);
        }
        Fixed.mask(name)
    }
}

/// `main`: a message page (a key wait), then `<cg src='pic' mask='m' time='100ms'>`, then the end.
fn message_then_cg() -> Exec {
    let mut exec = exec();
    exec.functions.push(Function {
        name: "FrameLayer_SendMessage".into(),
        id: 1,
        offset: 0,
    });
    exec.code = vec![
        0x11, 220, 0x0F, 0x04, 1, 2, 0x0E, 0x09, 0, 0x04, 0, 1, 0x0E, 0x05,
    ];
    exec
}

#[test]
fn a_message_wait_requests_the_next_messages_pictures_so_the_change_starts_on_time() {
    let exec = message_then_cg();
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut tags = Tags::default();
    let mut pictures = NextFrame::default();

    engine.step(&mut tags, &mut pictures).unwrap();
    assert_eq!(tags.0.len(), 0, "the script waits on the page");
    let requested: Vec<_> = pictures
        .requested
        .iter()
        .map(|(key, _)| key.as_str())
        .collect();
    assert_eq!(
        requested,
        ["mask:m", "picture:pic"],
        "requested before the script names them"
    );

    pictures.frame = 1;
    engine.step(&mut tags, &mut pictures).unwrap();
    assert_eq!(
        tags.0,
        ["cg"],
        "the change starts on the frame the script reaches it"
    );
    assert_eq!(engine.run.changes.count(), 1);
    assert_eq!(engine.run.late_starts.len(), 0);
}

/// Config's Display Aspect Ratio acts on the next frame inside a running change, both ways, and nothing is asked again.
#[test]
fn the_aspect_ratio_switches_inside_a_change_on_the_next_frame() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut tags = Tags::default();
    let tiles = |list: &gfx::DrawList| -> Vec<f32> {
        let quads = list.passes.iter().flat_map(|pass| &pass.quads);
        let tiles = quads.filter(|quad| quad.source == Source::Texture(TILE));
        tiles
            .map(|quad| quad.corners[3][0] - quad.corners[0][0])
            .collect()
    };
    let mut widths = Vec::new();
    for value in ["16:9", "4:3", "16:9"] {
        engine.set_config("AspectRatio", value.to_owned());
        let list = engine.step(&mut tags, &mut Fixed).unwrap();
        widths.push(tiles(&list));
    }
    assert_eq!(widths, [[256.0], [192.0], [256.0]]);
}
