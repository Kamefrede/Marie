//! Picture filters end to end: `MALIE_CGFILTER` and `MALIE_CHARFILTER` (messages 190 and 191) set, change and clear
//! the filter on the pictures shown at once and on later ones of their kind; each side of a character's crossfade
//! keeps its own; a save keeps both filters; the lookahead hands out each tile a coming filter draws, one a frame,
//! so the frame that sets it bakes nothing.

mod common;

use engine::{Engine, MaskError, Pictures};
use format::exec::{Exec, Function, Label};
use gfx::{DrawList, Filter, Program, Source, TextureId};
use scene::{Content, Layer, Tile, Tween};
use trace::{Event, Sink};

const WHITE: TextureId = TextureId(0);
const BACK: TextureId = TextureId(1);
const SMILE: TextureId = TextureId(2);
const FROWN: TextureId = TextureId(3);

const INV: Filter = Filter::Inv { weight: 255 };
const SLATE: Filter = Filter::Col {
    weight: 51,
    hls: [127, 63, 64],
};
const ORANGE: Filter = Filter::Col {
    weight: 51,
    hls: [27, 127, 255],
};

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
        offset: [10.0, 20.0],
        opacity: Tween::constant(1.0),
        blend: gfx::Blend::Alpha,
        filter: None,
        standard: None,
    }
}

struct Fixed;

impl Pictures for Fixed {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        assert_eq!(name, "p");
        Ok(Some(picture(BACK)))
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Err(MaskError::Failed(format!("no mask {name}")))
    }

    fn chara(
        &mut self,
        _name: &str,
        _dress: &str,
        expression: &str,
    ) -> Result<Option<Layer>, String> {
        Ok(Some(picture(if expression == "smile" {
            SMILE
        } else {
            FROWN
        })))
    }

    fn screen(&mut self, _path: &str) -> Result<Option<String>, String> {
        Ok(Some("<svg width='1280px' height='720px'></svg>".to_owned()))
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

/// `main`: a `<cg>` and a character; both filters set; the character's changed; a character change with its filter
/// cleared as it starts; the `<cg>`'s cleared.
const SCRIPT: [Step; 15] = [
    Step::Tag("<cg src='p' time='0'>"),
    Step::Tag("<char na='a' dr='d' ex='smile' pl='r' tm='0'>"),
    Step::Pause,
    Step::Filter(false, "inv 100"),
    Step::Filter(true, "col darkslategray 20"),
    Step::Pause,
    Step::Filter(true, "col orange 20"),
    Step::Pause,
    Step::Tag("<char na='a' ex='frown' tm='1000'>"),
    Step::Filter(true, ""),
    Step::Pause,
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

fn exec(script: &[Step]) -> Exec {
    let mut data = Vec::new();
    let mut code = Vec::new();
    for step in script {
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

/// Each picture texture the list draws, with the program it is drawn through, in draw order.
fn drawn(list: &DrawList) -> Vec<(TextureId, Program)> {
    list.passes
        .iter()
        .flat_map(|pass| &pass.quads)
        .filter_map(|quad| match quad.source {
            Source::Texture(texture) if [BACK, SMILE, FROWN].contains(&texture) => {
                Some((texture, quad.program))
            }
            _ => None,
        })
        .collect()
}

const FRAMES: u64 = 60;

const fn filtered(filter: Filter, premultiply: bool) -> Program {
    Program::Filtered {
        filter,
        premultiply,
    }
}

#[test]
fn filters_set_change_clear_and_cross_a_character_change() {
    let exec = exec(&SCRIPT);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut frames = Vec::new();
    while engine.frame < FRAMES {
        let list = engine.step(&mut Quiet, &mut Fixed).unwrap();
        frames.push(drawn(&list));
    }
    assert!(engine.run.missing.is_empty(), "{:?}", engine.run.missing);
    let seen = |want: &[(TextureId, Program)]| frames.iter().position(|frame| frame == want);
    let plain = seen(&[(BACK, Program::Texture), (SMILE, Program::Texture)]);
    let set = seen(&[
        (BACK, filtered(INV, false)),
        (SMILE, filtered(SLATE, false)),
    ]);
    let changed = seen(&[
        (BACK, filtered(INV, false)),
        (SMILE, filtered(ORANGE, false)),
    ]);
    let crossing = frames.iter().position(|frame| {
        frame.contains(&(SMILE, filtered(ORANGE, true)))
            && frame.contains(&(FROWN, Program::Premultiplied))
    });
    let cleared = seen(&[(BACK, Program::Texture), (FROWN, Program::Texture)]);
    let order = [plain, set, changed, crossing, cleared];
    assert!(order.iter().all(Option::is_some), "{order:?}\n{frames:#?}");
    assert!(order.is_sorted(), "{order:?}");
}

#[test]
fn a_save_keeps_both_filters() {
    let exec = exec(&SCRIPT);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut save = None;
    while engine.frame < FRAMES && save.is_none() {
        let list = engine.step(&mut Quiet, &mut Fixed).unwrap();
        if drawn(&list).contains(&(SMILE, filtered(ORANGE, false))) {
            save = engine.save().ok();
        }
    }
    let save = save
        .expect("a save at the key wait after the change")
        .to_bytes()
        .unwrap();
    let mut loaded = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    loaded
        .load(saves::Save::from_bytes(&save).unwrap(), &mut Fixed)
        .unwrap();
    let restored = loaded.step(&mut Quiet, &mut Fixed).unwrap();
    assert_eq!(
        drawn(&restored),
        [
            (BACK, filtered(INV, false)),
            (SMILE, filtered(ORANGE, false))
        ]
    );
    common::a_load_starts_clean(&exec, engine, &save, 30, &mut Fixed);
}

/// `main`: a `<cg>` and a character, a key wait, then a half-second wait before both filters are set.
const AHEAD: [Step; 7] = [
    Step::Tag("<cg src='p' time='0'>"),
    Step::Tag("<char na='a' dr='d' ex='smile' pl='r' tm='0'>"),
    Step::Pause,
    Step::Tag("<wait time='0.5'>"),
    Step::Filter(false, "inv 100"),
    Step::Filter(true, "col darkslategray 20"),
    Step::Pause,
];

#[test]
fn the_lookahead_bakes_a_coming_filters_tiles_before_the_frame_that_sets_it() {
    let exec = exec(&AHEAD);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut offered = Vec::new();
    let mut unbaked = Vec::new();
    let mut set = None;
    while engine.frame < FRAMES {
        let list = engine.step(&mut Quiet, &mut Fixed).unwrap();
        for (texture, program) in drawn(&list) {
            if let Program::Filtered { filter, .. } = program {
                set.get_or_insert(engine.frame);
                if !offered.contains(&(texture, filter)) {
                    unbaked.push((engine.frame, texture, filter));
                }
            }
        }
        offered.extend(engine.bake_ahead());
    }
    assert!(set.is_some(), "no filter drawn");
    assert!(unbaked.is_empty(), "drawn before baked ahead: {unbaked:?}");
    assert_eq!(offered, [(BACK, INV), (SMILE, SLATE)]);
}
