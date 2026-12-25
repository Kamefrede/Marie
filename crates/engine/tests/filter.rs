//! Picture filters end to end: `MALIE_CGFILTER` and `MALIE_CHARFILTER` (messages 190 and 191) set, change and clear
//! the filter on the pictures shown at once and on later ones of their kind; each side of a character's crossfade
//! keeps its own; a save keeps both filters; the lookahead hands out each tile a coming filter draws, one a frame,
//! so the frame that sets it bakes nothing.

mod common;

use engine::{Engine, MaskError, Pictures};
use format::exec::Exec;
use gfx::{DrawList, Filter, Program, Source, TextureId};
use scene::{Content, Layer, Tile, Tween};
use test_script::Script;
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

/// The tiles of [`Tiled`]'s picture.
const TILES: u32 = 35;

struct Tiled {
    bakes: bool,
}

impl Pictures for Tiled {
    fn picture(&mut self, _: &str) -> Result<Option<Layer>, String> {
        let mut layer = picture(BACK);
        let Content::Picture(tiles) = &mut layer.content else {
            unreachable!("a picture's content");
        };
        let tile = tiles[0];
        tiles.extend((1..TILES).map(|at| Tile {
            texture: TextureId(100 + at),
            ..tile
        }));
        Ok(Some(layer))
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Err(MaskError::Failed(format!("no mask {name}")))
    }

    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        Fixed.screen(path)
    }

    fn bakes_ahead(&self) -> bool {
        self.bakes
    }
}

struct Quiet;

impl Sink for Quiet {
    fn event(&mut self, _event: &Event<'_>) {}
}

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

fn exec(steps: &[Step]) -> Exec {
    let mut script = Script::new();
    for step in steps {
        match *step {
            Step::Tag(tag) => script.tag(tag),
            Step::Filter(character, text) => {
                let filter = script.string(text);
                script.send(190 + u32::from(character), 0, filter)
            }
            Step::Pause => script.page(0),
        };
    }
    script.build()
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

/// An exact copy put in out of view leaves its picture's filtered copies to bake: the next lookahead offers them again.
#[test]
fn a_picture_whose_texels_changed_is_baked_again_and_no_other() {
    let mut steps: Vec<Step> = AHEAD.into_iter().collect();
    steps.insert(4, Step::Pause);
    let exec = exec(&steps);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut offered = Vec::new();
    let mut changed = false;
    while engine.frame < FRAMES {
        engine.step(&mut Quiet, &mut Fixed).unwrap();
        offered.extend(engine.bake_ahead());
        if !changed && offered.len() == 2 {
            engine.forget_bakes(&[SMILE]);
            changed = true;
        }
    }
    assert_eq!(offered, [(BACK, INV), (SMILE, SLATE), (SMILE, SLATE)]);
}

/// [`Fixed`] on a platform that bakes what the engine hands out.
struct Baking;

impl Pictures for Baking {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        Fixed.picture(name)
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Fixed.mask(name)
    }

    fn chara(
        &mut self,
        name: &str,
        dress: &str,
        expression: &str,
    ) -> Result<Option<Layer>, String> {
        Fixed.chara(name, dress, expression)
    }

    fn bakes_ahead(&self) -> bool {
        true
    }
}

/// A high skip meets a filtered scene with no lookahead: the scene shows once its tiles are baked, one a frame.
#[test]
fn a_high_skip_shows_a_filtered_scene_once_its_tiles_are_baked() {
    let mut steps = vec![
        Step::Tag("<cg src='p' time='0'>"),
        Step::Tag("<char na='a' dr='d' ex='smile' pl='r' tm='0'>"),
        Step::Pause,
    ];
    steps.extend((0..40).map(|_| Step::Pause));
    steps.push(Step::Filter(false, "inv 100"));
    steps.push(Step::Filter(true, "col darkslategray 20"));
    steps.extend((0..80).map(|_| Step::Pause));
    let exec = exec(&steps);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    engine.run.mode = engine::Mode::Play;
    engine.set_config("SkipMode", "all".to_owned());
    engine.set_config("SkipSpeedHigh", "TRUE".to_owned());
    let (mut offered, mut unbaked, mut shown) = (Vec::new(), Vec::new(), 0);
    for frame in 0..60 {
        engine.skip.held = (10..40).contains(&frame);
        let list = engine.step(&mut Quiet, &mut Baking).unwrap();
        for (texture, program) in drawn(&list) {
            if let Program::Filtered { filter, .. } = program {
                shown += 1;
                if !offered.contains(&(texture, filter)) {
                    unbaked.push((frame, texture));
                }
            }
        }
        offered.extend(engine.bake_ahead());
    }
    assert!(shown > 0, "no filter drawn");
    assert!(unbaked.is_empty(), "drawn before baked: {unbaked:?}");
}

/// How many frames after the skip is let go a filtered scene of `TILES` tiles shows, when the platform has time for
/// `a_frame` bakes, and the most bakes it was asked for in one frame.
fn frames_to_land(a_frame: usize) -> (u64, usize) {
    let mut steps = vec![Step::Tag("<cg src='p' time='0'>"), Step::Pause];
    steps.extend((0..40).map(|_| Step::Pause));
    steps.push(Step::Filter(false, "inv 100"));
    steps.extend((0..200).map(|_| Step::Pause));
    let exec = exec(&steps);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    engine.run.mode = engine::Mode::Play;
    engine.set_config("SkipMode", "all".to_owned());
    engine.set_config("SkipSpeedHigh", "TRUE".to_owned());
    let mut most = 0;
    for frame in 0..100 {
        engine.skip.held = (10..20).contains(&frame);
        let list = engine.step(&mut Quiet, &mut Tiled { bakes: true }).unwrap();
        let filtered = |program: &Program| matches!(program, Program::Filtered { .. });
        if drawn(&list).iter().any(|(_, program)| filtered(program)) {
            return (frame - 10, most);
        }
        let mut baked = 0;
        while engine.bake_ahead().is_some() {
            baked += 1;
            if !engine.page_awaits_bakes() || baked == a_frame {
                break;
            }
        }
        most = most.max(baked);
    }
    panic!("no filter drawn");
}

/// A page a high skip lands on asks for bakes until its copies are made, so it comes as soon as the platform has time.
#[test]
fn a_high_skips_page_waits_no_longer_than_its_bakes_take() {
    let (one, _) = frames_to_land(1);
    let (four, most) = frames_to_land(4);
    assert_eq!(most, 4);
    assert_eq!(one - four, u64::from(TILES - TILES.div_ceil(4)));
}

/// What a run of `steps` with 35-tile pictures drew, on a platform with time for `a_frame` bakes while a page waits.
#[derive(Default)]
struct Run {
    /// The first frame that drew a filtered picture.
    shown: Option<u64>,
    /// The tiles drawn through a filter that no bake was handed out for, by frame.
    unbaked: Vec<(u64, TextureId)>,
    most_baked: usize,
    offered: usize,
}

fn run(steps: &[Step], skip: bool, waits: bool, a_frame: usize) -> Run {
    let exec = exec(steps);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    if skip {
        engine.run.mode = engine::Mode::Play;
        engine.set_config("SkipMode", "all".to_owned());
        engine.set_config("SkipSpeedHigh", "FALSE".to_owned());
    }
    let (mut run, mut offered) = (Run::default(), Vec::new());
    for frame in 0..400 {
        engine.skip.held = skip && frame >= 5;
        let list = engine
            .step(&mut Quiet, &mut Tiled { bakes: waits })
            .unwrap();
        for (texture, program) in drawn(&list) {
            if let Program::Filtered { filter, .. } = program {
                run.shown.get_or_insert(frame);
                if !offered.contains(&(texture, filter)) {
                    run.unbaked.push((frame, texture));
                }
            }
        }
        let mut baked = 0;
        while let Some(bake) = engine.bake_ahead() {
            offered.push(bake);
            baked += 1;
            if !engine.page_awaits_bakes() || baked == a_frame {
                break;
            }
        }
        run.most_baked = run.most_baked.max(baked);
    }
    run.offered = offered.len();
    run
}

/// `<cg>`, its filter after a wait of `seconds`, then pages.
fn filter_after(seconds: &'static str) -> Vec<Step> {
    let mut steps = vec![
        Step::Tag("<cg src='p' time='0'>"),
        Step::Pause,
        Step::Tag(seconds),
        Step::Filter(false, "inv 100"),
    ];
    steps.extend((0..200).map(|_| Step::Pause));
    steps
}

#[test]
fn a_page_waits_for_its_copies_at_reading_speed_and_at_a_normal_skip() {
    let steps = filter_after("<wait time='0.1'>");
    for skip in [false, true] {
        let run = run(&steps, skip, true, 4);
        assert!(run.shown.is_some(), "skip {skip}: no filter drawn");
        assert_eq!(run.unbaked, [], "skip {skip}");
        assert_eq!(run.most_baked, 4, "skip {skip}");
        assert_eq!(run.offered, TILES as usize, "skip {skip}");
    }
}

#[test]
fn a_page_whose_copies_were_baked_ahead_starts_when_it_did() {
    let steps = filter_after("<wait time='2.5'>");
    let waiting = run(&steps, false, true, 4);
    let unwaiting = run(&steps, false, false, 4);
    assert!(waiting.shown.is_some());
    assert_eq!(waiting.shown, unwaiting.shown);
    assert_eq!(waiting.most_baked, 1, "one a frame, nothing waits");
    assert_eq!(waiting.unbaked, []);
}

/// Pictures that come in some frames after they are asked for, on a platform that bakes ahead.
#[derive(Default)]
struct Slow {
    asked: std::collections::HashMap<String, u32>,
}

impl Pictures for Slow {
    fn picture(&mut self, src: &str) -> Result<Option<Layer>, String> {
        let asks = self.asked.entry(src.to_owned()).or_default();
        *asks += 1;
        let texture = if src.contains("new") { FROWN } else { BACK };
        Ok((*asks > 20 || texture == BACK).then(|| picture(texture)))
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Err(MaskError::Failed(format!("no mask {name}")))
    }

    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        Fixed.screen(path)
    }

    fn bakes_ahead(&self) -> bool {
        true
    }
}

/// Plays `steps`, skipping at normal speed when `skips`: every filtered picture drawn, and those drawn with no copy
/// handed out before.
fn slow_run(steps: &[Step], skips: bool) -> (Vec<TextureId>, Vec<TextureId>) {
    let exec = exec(steps);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    engine.run.mode = engine::Mode::Play;
    engine.set_config("SkipMode", "all".to_owned());
    let mut pictures = Slow::default();
    let (mut offered, mut shown, mut unbaked) = (Vec::new(), Vec::new(), Vec::new());
    for frame in 0..200 {
        engine.skip.held = skips && frame >= 10;
        if !skips && frame % 5 == 0 {
            engine.input(engine::Input::Confirm, &mut Quiet).unwrap();
        }
        let list = engine.step(&mut Quiet, &mut pictures).unwrap();
        for (texture, program) in drawn(&list) {
            if let Program::Filtered { filter, .. } = program {
                shown.push(texture);
                if !offered.contains(&(texture, filter)) {
                    unbaked.push(texture);
                }
            }
        }
        offered.extend(engine.bake_ahead());
    }
    (shown, unbaked)
}

/// Run 07-skip-normal, frame 1298: 24 tiles of the page left behind were baked under the filter of the page to come.
#[test]
fn an_old_picture_never_takes_the_filter_of_the_one_that_replaces_it() {
    let passed = [
        Step::Tag("<cg src='p' time='0'>"),
        Step::Pause,
        Step::Tag("<cg src='black' time='0'>"),
        Step::Filter(false, "inv 100"),
        Step::Tag("<cg src='new' time='0'>"),
        Step::Pause,
        Step::Pause,
    ];
    let held = [
        Step::Tag("<cg src='p' time='0'>"),
        Step::Pause,
        Step::Filter(false, "inv 100"),
        Step::Tag("<cg src='new' time='0'>"),
        Step::Pause,
        Step::Pause,
    ];
    for (steps, skips) in [(&passed[..], true), (&held[..], true), (&held[..], false)] {
        let (shown, unbaked) = slow_run(steps, skips);
        assert!(shown.contains(&FROWN), "the new picture never showed");
        assert!(!shown.contains(&BACK), "the old picture took the filter");
        assert!(unbaked.is_empty(), "drawn before baked: {unbaked:?}");
    }
}

/// Run 07-skip-normal, frame 4631: 10 MB of copies on kept blocks took 1 ms to make and the submit 112 ms to draw.
#[test]
fn a_frame_bakes_no_more_than_its_submit_can_draw() {
    const TILE: usize = 256 * 256 * 4 * 5 / 4;
    let in_a_frame = |make_us: u64| {
        (0..40)
            .take_while(|&made: &usize| engine::time_to_bake(make_us * made as u64, made * TILE))
            .count()
    };
    assert_eq!(in_a_frame(0), 4);
    assert_eq!(in_a_frame(5_000), 2);
}
