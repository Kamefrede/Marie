//! `<imgblk>` end to end: the changes inside a block show together under one held capture, which `</imgblk>` fades
//! out over the PC's 1.0 s default of its `<effect class='overlap' mask='' time=''>` (`0x64e650`, `0x5469d0`).

use engine::{Engine, MaskError, Pictures};
use format::exec::{Exec, Function, Label};
use gfx::{Source, TextureId};
use scene::{Content, Layer, Tile, Tween};
use trace::{Event, Sink};

const NORMAL_FRAME: &str = "<svg width='1280px' height='720px'></svg>";

const WHITE: TextureId = TextureId(0);
const BACK: TextureId = TextureId(1);
const FIRST: TextureId = TextureId(2);
const SECOND: TextureId = TextureId(3);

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
        offset: [400.0, 0.0],
        opacity: Tween::constant(1.0),
        blend: gfx::Blend::Alpha,
        filter: None,
        standard: None,
    }
}

struct Fixed;

impl Pictures for Fixed {
    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        assert_eq!(path, "screen/messageframe/normal.svg");
        Ok(Some(NORMAL_FRAME.to_owned()))
    }

    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        assert_eq!(name, "back");
        Ok(Some(picture(BACK)))
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Err(MaskError::Failed(format!("no mask {name}")))
    }

    fn chara(
        &mut self,
        name: &str,
        _dress: &str,
        _expression: &str,
    ) -> Result<Option<Layer>, String> {
        Ok(Some(picture(if name == "a" { FIRST } else { SECOND })))
    }
}

#[derive(Default)]
struct Tags(Vec<String>);

impl Sink for Tags {
    fn event(&mut self, event: &Event<'_>) {
        if let Event::Tag { name, .. } = event {
            self.0.push((*name).to_owned());
        }
    }
}

/// `main` running `tags`, then the end.
fn exec(tags: &[&str]) -> Exec {
    let mut data = Vec::new();
    let mut code = Vec::new();
    for tag in tags {
        let offset = u16::try_from(data.len()).unwrap();
        data.extend(tag.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
        code.push(0x0A);
        code.extend(offset.to_le_bytes());
        code.extend([0x04, 0, 1, 0x0E]);
    }
    code.push(0x05);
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
        code,
        message_index: Vec::new(),
        messages: Vec::new(),
    }
}

/// The display pass's pictures, and the held capture's alpha if it is drawn.
fn shown(list: &gfx::DrawList) -> (Vec<TextureId>, Option<f32>) {
    let display = list.passes.last().unwrap();
    let textures = display
        .quads
        .iter()
        .filter_map(|quad| match quad.source {
            Source::Texture(texture) => Some(texture),
            Source::Capture(_) => None,
        })
        .collect();
    let capture = display
        .quads
        .iter()
        .find(|quad| matches!(quad.source, Source::Capture(_)))
        .map(|quad| quad.colour[3]);
    (textures, capture)
}

/// Steps until the script ends, returning each frame's [`shown`].
fn run(engine: &mut Engine<'_>, tags: &mut Tags) -> Vec<(Vec<TextureId>, Option<f32>)> {
    let mut frames = Vec::new();
    while engine.end.is_none() {
        frames.push(shown(&engine.step(tags, &mut Fixed).unwrap()));
        assert!(frames.len() < 100, "the script never ended");
    }
    frames
}

const TWO_CHARACTERS: [&str; 4] = [
    "<imgblk>",
    "<char na='a' dr='d' ex='e' pl='l' tm='300'>",
    "<char na='b' dr='d' ex='e' pl='r'>",
    "</imgblk>",
];

#[test]
fn two_characters_in_a_block_show_together_under_one_second_crossfade() {
    let exec = exec(&TWO_CHARACTERS);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut tags = Tags::default();

    let frames = run(&mut engine, &mut tags);
    assert_eq!(tags.0, ["imgblk", "char", "char", "/imgblk"]);
    assert!(engine.natives.unknown.is_empty());
    assert_eq!(
        engine.run.changes.count(),
        1,
        "one change for the whole block"
    );
    // 1.0 s at 30 frames a second: the capture fades over 30 frames, then the script ends.
    assert_eq!(frames.len(), 31);
    let (first, capture) = &frames[0];
    let under = engine_alphas(&exec);
    assert_eq!(
        under,
        [1.0, 1.0],
        "a character's own fade gives way to the block's"
    );
    assert_eq!(
        first,
        &[SECOND, FIRST],
        "both characters stand under the capture"
    );
    assert_eq!(*capture, Some(1.0), "the old screen covers them whole");
    let alphas: Vec<f32> = frames.iter().filter_map(|(_, alpha)| *alpha).collect();
    assert!(
        alphas.windows(2).all(|pair| pair[1] < pair[0]),
        "{alphas:?}"
    );
    assert_eq!(frames.last().unwrap(), &(vec![SECOND, FIRST], None));
}

#[test]
fn a_picture_and_a_character_in_a_block_change_as_one() {
    let exec = exec(&[
        "<imgblk>",
        "<cg src='back' time='2.0' msg-hide='false'>",
        "<char na='a' dr='d' ex='e' pl='c'>",
        "</imgblk>",
    ]);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut tags = Tags::default();

    let frames = run(&mut engine, &mut tags);
    assert_eq!(tags.0, ["imgblk", "cg", "char", "/imgblk"]);
    assert_eq!(
        frames.len(),
        31,
        "the cg's own 2 s gives way to the block's 1 s, and it does not wait: the PC's handler skips its wait under \
         the block flag (0x64c4c4)"
    );
    assert_eq!(frames[0], (vec![BACK, FIRST], Some(1.0)));
    assert_eq!(frames.last().unwrap(), &(vec![BACK, FIRST], None));
}

#[test]
fn skip_runs_a_block_at_once() {
    let exec = exec(&TWO_CHARACTERS);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    engine.skip.held = true;
    let mut tags = Tags::default();

    let frames = run(&mut engine, &mut tags);
    assert_eq!(engine.run.changes.since(0)[0].end, 0);
    assert!(frames.len() <= 2, "{} frames", frames.len());
    assert_eq!(frames.last().unwrap(), &(vec![SECOND, FIRST], None));
}

/// 38 of the script's 182 blocks take a character away: it is gone under the capture from the block's start, not
/// fading beneath it.
#[test]
fn a_character_a_block_clears_is_gone_under_its_capture() {
    let exec = exec(&[
        "<char na='a' dr='d' ex='e' pl='l' tm='0'>",
        "<imgblk>",
        "<charclear na='a' time='0.5'>",
        "<char na='b' dr='d' ex='e' pl='r'>",
        "</imgblk>",
    ]);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();

    let mut seen = Vec::new();
    while engine.end.is_none() {
        let list = engine.step(&mut Tags::default(), &mut Fixed).unwrap();
        let first = list
            .passes
            .iter()
            .flat_map(|pass| &pass.quads)
            .any(|quad| matches!(quad.source, Source::Texture(FIRST)));
        seen.push((first, shown(&list).0.contains(&SECOND)));
    }
    assert!(engine.natives.unknown.is_empty());
    assert!(seen.len() > 30, "{} frames", seen.len());
    assert!(seen.iter().all(|&frame| frame == (false, true)), "{seen:?}");
}

#[test]
fn a_block_waits_for_the_characters_fades_before_its_capture() {
    let exec = exec(&[
        "<char na='a' dr='d' ex='e' pl='l' tm='300'>",
        "<imgblk>",
        "<char na='b' dr='d' ex='e' pl='r'>",
        "</imgblk>",
    ]);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut tags = Tags::default();

    let frames = run(&mut engine, &mut tags);
    // 300 ms is frame 9: the capture is taken then, with the first character whole and the second not yet standing.
    let held = frames
        .iter()
        .position(|(_, capture)| *capture == Some(1.0))
        .unwrap();
    assert_eq!(held, 9);
    assert_eq!(frames[8], (vec![FIRST], None));
    assert_eq!(frames.len(), 9 + 31);
}

/// The characters' alphas under the held capture on the block's first frame.
fn engine_alphas(exec: &Exec) -> Vec<f32> {
    let mut engine = Engine::new(exec, Vec::new(), WHITE).unwrap();
    let list = engine.step(&mut Tags::default(), &mut Fixed).unwrap();
    list.passes
        .last()
        .unwrap()
        .quads
        .iter()
        .filter(|quad| matches!(quad.source, Source::Texture(FIRST | SECOND)))
        .map(|quad| quad.colour[3])
        .collect()
}

/// At `0x64c4c4` the PC's `<cg>` handler skips its transition and its wait for a `time` at or under 0.0 (the float at
/// `0x7a3170`): the picture changes on the frame its tag runs, and the script runs on within that frame.
#[test]
fn a_picture_with_time_zero_changes_at_once_and_does_not_wait() {
    let exec = exec(&[
        "<cg src='back' time='0' msg-hide='false'>",
        "<cg src='back' time='0' msg-hide='false'>",
    ]);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut tags = Tags::default();

    let frames = run(&mut engine, &mut tags);
    assert_eq!(tags.0, ["cg", "cg"]);
    assert_eq!(frames, [(vec![BACK], None)], "{frames:?}");
}

/// Config's `cgeffect` at `high`: the PC's `<cg>` handler raises the pictures' flag and takes the skip's branch at
/// `0x64c4cd`, so a timed `<cg>`, masked or not, changes at once and does not wait, as one with time 0 does.
#[test]
fn cg_effect_skip_runs_a_timed_picture_change_at_once() {
    let exec = exec(&[
        "<cg src='back' time='300' msg-hide='false'>",
        "<cg src='back' mask='rule' time='300' msg-hide='false'>",
    ]);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    engine.set_config("CGEffectSkip", "TRUE".to_owned());
    let mut tags = Tags::default();

    let frames = run(&mut engine, &mut tags);
    assert_eq!(tags.0, ["cg", "cg"]);
    assert_eq!(frames, [(vec![BACK], None)], "{frames:?}");
}

/// `<charclear>`'s handler (`0x65ed50`) asks under the characters' flag: `CharaEffectSkip` takes its time, and
/// `CGEffectSkip` leaves it. The leaving character is drawn as its capture.
#[test]
fn chara_effect_skip_takes_a_charclears_time() {
    let exec = exec(&[
        "<char na='a' dr='d' ex='e' pl='l' tm='0'>",
        "<charclear na='a' tm='300'>",
        "<wait time='1000'>",
    ]);
    let frames_shown = |chara: &str, cg: &str| {
        let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
        engine.set_config("CharaEffectSkip", chara.to_owned());
        engine.set_config("CGEffectSkip", cg.to_owned());
        let mut tags = Tags::default();
        (0..30)
            .take_while(|_| {
                let (textures, capture) = shown(&engine.step(&mut tags, &mut Fixed).unwrap());
                textures.contains(&FIRST) || capture.is_some()
            })
            .count()
    };
    assert_eq!(frames_shown("TRUE", "FALSE"), 0, "gone at once");
    assert!(frames_shown("FALSE", "FALSE") > 5, "it fades out");
    assert_eq!(
        frames_shown("FALSE", "TRUE"),
        frames_shown("FALSE", "FALSE")
    );
}

/// Config's `cheffect` and `cgeffect` at `high`: `0x65bac0` gives `<char>`'s own `<layer type='char'>` no time under
/// `CharaEffectSkip`, and a `<layer>` none under `CGEffectSkip`; each leaves the other's fade alone. Each command reads
/// the item as it applies, so a change made mid-scene holds from the next tag.
#[test]
fn effect_skip_takes_the_time_from_its_kind_of_change() {
    let exec = exec(&[
        "<char na='a' dr='d' ex='e' pl='l' tm='300'>",
        "<layer id='x' src='back' time='300'>",
    ]);
    let first_frame = |chara: &str, cg: &str| {
        let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
        engine.set_config("CharaEffectSkip", chara.to_owned());
        engine.set_config("CGEffectSkip", cg.to_owned());
        let list = engine.step(&mut Tags::default(), &mut Fixed).unwrap();
        let alpha = |texture: TextureId| {
            list.passes
                .last()
                .unwrap()
                .quads
                .iter()
                .find(|quad| quad.source == Source::Texture(texture))
                .map(|quad| quad.colour[3])
        };
        (alpha(FIRST), alpha(BACK))
    };
    assert_eq!(
        first_frame("FALSE", "FALSE"),
        (None, None),
        "both fade in from nothing"
    );
    assert_eq!(first_frame("TRUE", "FALSE"), (Some(1.0), None));
    assert_eq!(first_frame("FALSE", "TRUE"), (None, Some(1.0)));
}
