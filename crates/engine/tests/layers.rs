use engine::{Engine, MaskError, Pictures};
use format::exec::Exec;
use gfx::{CaptureSlot, Source, Target, TextureId};
use scene::{Content, Layer, Tile, Tween};
use test_script::Script;
use trace::{Event, Sink};

const NORMAL_FRAME: &str = "<svg width='1280px' height='720px'></svg>";

const WHITE: TextureId = TextureId(0);
const STORY: TextureId = TextureId(1);
const SMILE: TextureId = TextureId(2);
const FROWN: TextureId = TextureId(3);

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
    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        assert_eq!(path, "screen/messageframe/normal.svg");
        Ok(Some(NORMAL_FRAME.to_owned()))
    }

    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        assert_eq!(name, "p");
        Ok(Some(picture(STORY)))
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Err(MaskError::Failed(format!("no mask {name}")))
    }

    fn chara(
        &mut self,
        name: &str,
        dress: &str,
        expression: &str,
    ) -> Result<Option<Layer>, String> {
        assert_eq!((name, dress), ("a", "d"), "an empty dr keeps the dress");
        Ok(Some(picture(if expression == "smile" {
            SMILE
        } else {
            FROWN
        })))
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

const TAGS: [&str; 5] = [
    "<char na='a' dr='d' ex='smile' pl='r' tm='100'>",
    "<layer id='1' src='p' position='50,0' opacity='0'>",
    "<layer id='1' opacity='1' time='300ms'>",
    "<layerwait>",
    "<char na='a' dr='' ex='frown' pl='' tm='100'>",
];

fn exec(tags: &[&str]) -> Exec {
    Script::new().tags(tags).build()
}

fn textures(list: &gfx::DrawList) -> Vec<(TextureId, f32, f32)> {
    pass_textures(list.passes.last().unwrap())
}

fn pass_textures(pass: &gfx::Pass) -> Vec<(TextureId, f32, f32)> {
    pass.quads
        .iter()
        .filter_map(|quad| match quad.source {
            Source::Texture(texture) => Some((texture, quad.corners[0][0].round(), quad.colour[3])),
            Source::Capture(_) => None,
        })
        .collect()
}

#[test]
fn layers_and_characters_draw_and_layerwait_holds_the_script() {
    let exec = exec(&TAGS);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut tags = Tags::default();

    let first = engine.step(&mut tags, &mut Fixed).unwrap();
    assert_eq!(tags.0, ["char", "layer", "layer", "layerwait"]);
    assert_eq!(engine.run.missing, []);
    assert_eq!(first.passes.len(), 1, "an entrance needs no crossfade");
    assert_eq!(textures(&first), []);
    assert_eq!(
        engine.scene.layers.len(),
        3,
        "the story's two, then the window's place"
    );
    assert_eq!(engine.scene.layers[2].content, Content::Window);
    let character = &engine.scene.layers[0];
    assert!((character.offset[0] - (10.0 + 240.0)).abs() < 1e-3);

    for frame in 1..9 {
        engine.step(&mut tags, &mut Fixed).unwrap();
        assert_eq!(tags.0.len(), 4, "frame {frame}");
    }
    let resumed = engine.step(&mut tags, &mut Fixed).unwrap();
    assert_eq!(tags.0.len(), 5);
    assert_eq!(engine.end, Some(engine::End::Script));
    let crossfade = &resumed.passes[0];
    assert_eq!(crossfade.target, Target::Capture(CaptureSlot(3)));
    assert_eq!(crossfade.clear, [0, 0, 0, 0]);
    assert_eq!(pass_textures(crossfade), [(SMILE, 10.0 + 240.0, 1.0)]);
    assert_eq!(textures(&resumed), [(STORY, 70.0, 1.0)]);
    assert_eq!(resumed.passes[1].quads.len(), 2);

    let midway = engine.step(&mut tags, &mut Fixed).unwrap();
    let weights: Vec<(TextureId, f32)> = pass_textures(&midway.passes[0])
        .into_iter()
        .map(|(texture, _, alpha)| (texture, (alpha * 255.0).round()))
        .collect();
    assert_eq!(weights, [(SMILE, 171.0), (FROWN, 84.0)]);

    for _ in 0..2 {
        engine.step(&mut tags, &mut Fixed).unwrap();
    }
    let settled = engine.step(&mut tags, &mut Fixed).unwrap();
    assert_eq!(settled.passes.len(), 1);
    assert_eq!(
        textures(&settled),
        [(FROWN, 10.0 + 240.0, 1.0), (STORY, 70.0, 1.0)]
    );
}

/// A bare `<layer time>` is in seconds, as in `<wait time>`.
#[test]
fn a_layer_time_without_a_unit_is_in_seconds() {
    let resumes = ["300ms", "0.3", "1"].map(|time| {
        let fade = format!("<layer id='1' opacity='1' time='{time}'>");
        let exec = exec(&[TAGS[1], &fade, TAGS[3], TAGS[4]]);
        let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
        let mut tags = Tags::default();
        while tags.0.len() < 4 {
            engine.step(&mut tags, &mut Fixed).unwrap();
            assert!(engine.frame < 100, "time='{time}' never resumed");
        }
        engine.frame
    });
    assert_eq!(resumes[0], resumes[1]);
    assert_eq!(resumes[2], resumes[0] + 21, "1 s is 21 frames after 300 ms");
}

/// The PC ends the running change first, even an entrance that has not started showing.
#[test]
fn a_change_during_a_fade_starts_from_the_running_change_s_end() {
    let exec = exec(&[
        "<char na='a' dr='d' ex='smile' pl='c' tm='100'>",
        "<char na='a' dr='' ex='frown' pl='' tm='100'>",
    ]);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let first = engine.step(&mut Tags::default(), &mut Fixed).unwrap();
    assert_eq!(first.passes[0].target, Target::Capture(CaptureSlot(3)));
    assert_eq!(pass_textures(&first.passes[0]), [(SMILE, 10.0, 1.0)]);
    // The slot covers the pictures' area only, rounded out to PC pixels (3/4 of a display pixel, counted from 2
    // display rows down).
    let over = first.passes[1].quads.last().unwrap();
    assert_eq!(
        (over.source, over.blend),
        (Source::Capture(CaptureSlot(3)), gfx::Blend::Over)
    );
    assert_eq!(over.corners[0], [9.75, 20.0]);
    assert_eq!(over.corners[3], [110.25, 120.5]);
    assert_eq!(
        over.uv,
        [9.75 / 960.0, 20.0 / 544.0, 110.25 / 960.0, 120.5 / 544.0]
    );
}

/// The PC's crossfade covers its picture area at most, 2 display rows inside the display at each edge.
#[test]
fn a_tall_characters_crossfade_stays_within_the_picture_area() {
    struct Tall;
    impl Pictures for Tall {
        fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
            Fixed.screen(path)
        }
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
            let mut layer = Fixed.chara(name, dress, expression)?.unwrap();
            if let Content::Picture(tiles) = &mut layer.content {
                tiles[0].height = 700;
                tiles[0].shown = [100, 700];
            }
            layer.offset = [10.0, -50.0];
            Ok(Some(layer))
        }
    }
    let exec = exec(&[
        "<char na='a' dr='d' ex='smile' pl='c' tm='100'>",
        "<char na='a' dr='' ex='frown' pl='' tm='100'>",
    ]);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let first = engine.step(&mut Tags::default(), &mut Tall).unwrap();
    let over = first.passes[1].quads.last().unwrap();
    assert_eq!(over.source, Source::Capture(CaptureSlot(3)));
    assert_eq!([over.corners[0][1], over.corners[3][1]], [2.0, 542.0]);
    assert_eq!([over.uv[1], over.uv[3]], [2.0 / 544.0, 542.0 / 544.0]);
}

#[test]
fn charclear_fades_the_characters_out_over_half_a_second() {
    let exec = exec(&[
        "<char na='a' dr='d' ex='smile' pl='c' tm='0'>",
        "<charclear>",
        "<layerwait>",
        "<char na='a' dr='d' ex='frown' pl='' tm='0'>",
    ]);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut tags = Tags::default();
    let first = engine.step(&mut tags, &mut Fixed).unwrap();
    assert_eq!(tags.0, ["char", "charclear", "layerwait"]);
    assert_eq!(first.passes[0].target, Target::Capture(CaptureSlot(3)));
    assert_eq!(pass_textures(&first.passes[0]), [(SMILE, 10.0, 1.0)]);
    assert_eq!(textures(&first), []);

    // 100 ms in, p's byte is 51, so the old picture shows at 204.
    for _ in 1..3 {
        engine.step(&mut tags, &mut Fixed).unwrap();
    }
    let fifth = engine.step(&mut tags, &mut Fixed).unwrap();
    let [(texture, _, alpha)] = pass_textures(&fifth.passes[0])[..] else {
        panic!("one picture in the slot");
    };
    assert_eq!((texture, (alpha * 255.0).round()), (SMILE, 204.0));

    for frame in 4..15 {
        engine.step(&mut tags, &mut Fixed).unwrap();
        assert_eq!(tags.0.len(), 3, "frame {frame}");
    }
    let after = engine.step(&mut tags, &mut Fixed).unwrap();
    assert_eq!(tags.0.len(), 4);
    assert_eq!(after.passes.len(), 1);
    assert_eq!(textures(&after), [(FROWN, 10.0, 1.0)]);
}

#[test]
fn a_bare_layerwait_after_a_timed_charclear_waits_out_the_leave() {
    let exec = exec(&[
        "<char na='a' dr='d' ex='smile' pl='c' tm='0'>",
        "<charclear>",
        "<layer id='1' src='p' opacity='0'>",
        "<layer id='1' opacity='0.8' time='500ms'>",
        "<layerwait>",
        "<layer id='1' opacity='0' time='700ms'>",
        "<layerwait>",
        "<char na='a' dr='d' ex='frown' pl='' tm='0'>",
    ]);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut tags = Tags::default();
    let mut resumes = Vec::new();
    while tags.0.len() < 8 {
        let before = tags.0.len();
        engine.step(&mut tags, &mut Fixed).unwrap();
        if before > 0 && tags.0.len() > before {
            resumes.push((engine.frame - 1, tags.0.len()));
        }
        assert!(engine.frame < 100, "the script never resumed");
    }
    assert_eq!(
        tags.0[..5],
        ["char", "charclear", "layer", "layer", "layerwait"]
    );
    assert_eq!(resumes, [(15, 7), (36, 8)]);
}

#[test]
fn a_named_charclear_leaves_the_other_characters() {
    let exec = exec(&[
        "<char na='a' dr='d' ex='smile' pl='c' tm='0'>",
        "<charclear na='z' tm='100'>",
        "<charclear na='a' tm='100'>",
    ]);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let first = engine.step(&mut Tags::default(), &mut Fixed).unwrap();
    assert_eq!(first.passes.len(), 2);
    assert_eq!(pass_textures(&first.passes[0]), [(SMILE, 10.0, 1.0)]);
    for _ in 1..4 {
        engine.step(&mut Tags::default(), &mut Fixed).unwrap();
    }
    let gone = engine.step(&mut Tags::default(), &mut Fixed).unwrap();
    assert_eq!(gone.passes.len(), 1);
    assert_eq!(textures(&gone), []);
}

/// The PC's bare `<layerclear>` empties the story layers' container alone.
#[test]
fn a_bare_layerclear_leaves_the_characters_and_the_cutin_layers() {
    let exec = exec(&[
        "<char na='a' dr='d' ex='smile' pl='c' tm='0'>",
        "<layer id='1' src='p' position='50,0'>",
        "<layer parent='cutin' id='2' src='p' position='100,0'>",
        "<layerclear>",
    ]);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    engine.step(&mut Tags::default(), &mut Fixed).unwrap();
    let after = engine.step(&mut Tags::default(), &mut Fixed).unwrap();
    assert_eq!(textures(&after), [(STORY, 130.0, 1.0), (SMILE, 10.0, 1.0)]);
}

#[test]
fn a_layerclear_with_a_time_fades_the_layer_out_as_a_charclear_does() {
    let exec = exec(&[
        "<layer id='1' src='p' position='50,0'>",
        "<layerclear id='1' time='0.5'>",
        "<layerwait>",
        "<char na='a' dr='d' ex='frown' pl='c' tm='0'>",
    ]);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut tags = Tags::default();
    let first = engine.step(&mut tags, &mut Fixed).unwrap();
    assert_eq!(tags.0, ["layer", "layerclear", "layerwait"]);
    assert_eq!(first.passes[0].target, Target::Capture(CaptureSlot(3)));
    assert_eq!(pass_textures(&first.passes[0]), [(STORY, 70.0, 1.0)]);
    assert_eq!(textures(&first), []);

    for _ in 1..3 {
        engine.step(&mut tags, &mut Fixed).unwrap();
    }
    let third = engine.step(&mut tags, &mut Fixed).unwrap();
    let [(texture, _, alpha)] = pass_textures(&third.passes[0])[..] else {
        panic!("one picture in the slot");
    };
    assert_eq!((texture, (alpha * 255.0).round()), (STORY, 204.0));

    for frame in 4..15 {
        engine.step(&mut tags, &mut Fixed).unwrap();
        assert_eq!(tags.0.len(), 3, "frame {frame}");
    }
    let after = engine.step(&mut tags, &mut Fixed).unwrap();
    assert_eq!(tags.0.len(), 4);
    assert_eq!(after.passes.len(), 1);
    assert_eq!(textures(&after), [(FROWN, 10.0, 1.0)]);
}

#[test]
fn a_layer_char_src_draws_the_character_and_keeps_its_dress() {
    let exec = exec(&[
        "<layer id='a' char-src='a smile d' position='50,0'>",
        "<char na='a' ex='frown' pl='c' tm='0'>",
    ]);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    engine.step(&mut Tags::default(), &mut Fixed).unwrap();
    let after = engine.step(&mut Tags::default(), &mut Fixed).unwrap();
    assert_eq!(engine.run.missing, []);
    assert_eq!(textures(&after), [(FROWN, 10.0, 1.0), (SMILE, 70.0, 1.0)]);
}

/// The PC draws its story layers in the order it made them, not by `id`.
#[test]
fn story_layers_draw_in_the_order_made_over_the_characters() {
    let exec = exec(&[
        "<layer id='2' src='p' position='0,0'>",
        "<layer id='1' src='p' position='50,0'>",
        "<char na='a' dr='d' ex='smile' pl='c' tm='0'>",
        "<layer id='3' src='p' position='100,0'>",
        "<layerclear id='2'>",
        "<layer id='2' src='p' position='150,0'>",
    ]);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    engine.step(&mut Tags::default(), &mut Fixed).unwrap();
    let after = engine.step(&mut Tags::default(), &mut Fixed).unwrap();
    assert_eq!(
        textures(&after),
        [
            (SMILE, 10.0, 1.0),
            (STORY, 70.0, 1.0),
            (STORY, 130.0, 1.0),
            (STORY, 190.0, 1.0)
        ]
    );
}

#[test]
fn a_layerwait_id_waits_for_that_layer_alone() {
    let resume = |wait: &str| {
        let exec = exec(&[
            "<layer id='1' src='p' opacity='0'>",
            "<layer id='1' opacity='1' time='300ms'>",
            "<layer id='2' src='p' opacity='0'>",
            "<layer id='2' opacity='1' time='1'>",
            wait,
            TAGS[4],
        ]);
        let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
        let mut tags = Tags::default();
        while tags.0.len() < 6 {
            engine.step(&mut tags, &mut Fixed).unwrap();
            assert!(engine.frame < 100, "{wait} never resumed");
        }
        engine.frame
    };
    let all = resume("<layerwait>");
    assert_eq!(resume("<layerwait id='2'>"), all);
    assert_eq!(
        resume("<layerwait id='1'>"),
        all - 21,
        "300 ms is 21 frames before 1 s"
    );
    let none = resume("<wait time='0'>");
    assert_eq!(resume("<layerwait id='3'>"), none, "no layer 3: no wait");
    assert_eq!(
        resume("<layerwait parent='cutin' id='1'>"),
        none,
        "layer 1 is not cutin's"
    );
}

#[test]
fn a_char_src_stands_the_character_at_its_position() {
    let exec = exec(&[
        "<char src='a smile d' position='413.5 600 0'>",
        "<wait time='0.1'>",
        "<char na='a' ex='frown' pl='c' tm='0'>",
    ]);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut tags = Tags::default();
    let mut shown = engine.step(&mut tags, &mut Fixed).unwrap();
    assert_eq!(tags.0, ["char", "wait"], "no slot cleared, no wait");
    assert_eq!(engine.run.missing, []);
    assert!(
        engine.natives.unknown.is_empty(),
        "{:?}",
        engine.natives.unknown
    );
    assert_eq!(textures(&shown), [(SMILE, (10.0f32 + 16.2).round(), 1.0)]);
    while tags.0.len() < 3 {
        engine.step(&mut tags, &mut Fixed).unwrap();
    }
    shown = engine.step(&mut tags, &mut Fixed).unwrap();
    assert_eq!(textures(&shown), [(FROWN, 10.0, 1.0)]);
}

#[test]
fn a_cg_over_a_running_character_crossfade_keeps_the_old_expression() {
    let exec = exec(&[
        "<char na='a' dr='d' ex='smile' pl='c' tm='100'>",
        "<wait time='0.2'>",
        "<char na='a' dr='' ex='frown' pl='' tm='1000'>",
        "<wait time='0.2'>",
        "<cg src='p' time='500'>",
    ]);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut captured_smile = false;
    for _ in 0..60 {
        let list = engine.step(&mut Tags::default(), &mut Fixed).unwrap();
        let kept: Vec<_> = engine.textures().collect();
        for pass in &list.passes {
            for (texture, ..) in pass_textures(pass) {
                assert!(
                    texture == WHITE || kept.contains(&texture),
                    "{texture:?} drawn but not kept"
                );
                captured_smile |= texture == SMILE && list.passes.len() == 3;
            }
        }
    }
    assert!(captured_smile, "the cg's capture drew the old expression");
}

/// The PC clamps a running crossfade to its end while the skip holds.
#[test]
fn skip_ends_a_character_change_and_leave_at_once() {
    let exec_change = exec(&[
        "<char na='a' dr='d' ex='smile' pl='c' tm='0'>",
        "<char na='a' dr='' ex='frown' pl='' tm='100'>",
    ]);
    let mut engine = Engine::new(&exec_change, Vec::new(), WHITE).unwrap();
    engine.skip.on = true;
    let changed = engine.step(&mut Tags::default(), &mut Fixed).unwrap();
    assert_eq!(changed.passes.len(), 1, "no crossfade slot");
    assert_eq!(textures(&changed), [(FROWN, 10.0, 1.0)]);

    let exec_leave = exec(&[
        "<char na='a' dr='d' ex='smile' pl='c' tm='0'>",
        "<charclear>",
    ]);
    let mut engine = Engine::new(&exec_leave, Vec::new(), WHITE).unwrap();
    engine.skip.on = true;
    let cleared = engine.step(&mut Tags::default(), &mut Fixed).unwrap();
    assert_eq!(cleared.passes.len(), 1, "no leave slot");
    assert_eq!(textures(&cleared), []);
}

fn stepped(
    tags: &[&str],
    frames: usize,
    skip: impl Fn(usize) -> bool,
) -> Vec<(TextureId, f32, f32)> {
    let exec = exec(tags);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut list = None;
    for frame in 0..frames {
        engine.skip.on = skip(frame);
        list = Some(engine.step(&mut Tags::default(), &mut Fixed).unwrap());
    }
    textures(&list.unwrap())
}

const PAN: [&str; 2] = [
    "<layer id='1' src='p' position='50,0' opacity='0'>",
    "<layer id='1' opacity='1' position='250,0' time='100000ms'>",
];

/// On the PC a running tween goes on under the skip at twice its pace; it does not jump to its end.
#[test]
fn a_layer_tween_running_when_the_skip_starts_runs_on_the_animators_clock() {
    let skipped = stepped(&PAN, 41, |frame| frame >= 10);
    let played = stepped(&PAN, 71, |_| false);
    assert_eq!(
        skipped[0].1, played[0].1,
        "10 frames, then 2 s of the pan in 1 s"
    );
    assert!(skipped[0].1 < 100.0, "the pan still running");
}

#[test]
fn a_layer_tween_started_under_skip_ends_at_once() {
    let skipped = stepped(&PAN, 2, |_| true);
    let ended = stepped(&PAN, 3010, |_| false);
    assert_eq!(skipped, ended);
    assert_eq!(ended[0].2, 1.0, "the fade's end");
}

#[test]
fn a_tag_under_skip_leaves_the_layers_running_pan_running() {
    let tags = [
        PAN[0],
        "<layer id='1' position='250,0' time='100000ms'>",
        "<wait time='1'>",
        "<layer id='1' opacity='1' time='1000ms'>",
    ];
    let skipped = stepped(&tags, 25, |frame| frame >= 20);
    let ended = stepped(&PAN, 3010, |_| false);
    assert_eq!(skipped[0].2, 1.0, "the fade's end");
    assert!(skipped[0].1 < ended[0].1, "the pan is not at its end");
}

#[test]
fn a_save_after_a_skipped_pan_keeps_its_end() {
    let exec = paged(&PAN, 30);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    engine.skip.on = true;
    for _ in 0..3 {
        engine.step(&mut Tags::default(), &mut Fixed).unwrap();
    }
    engine.skip.on = false;
    let save = loop {
        if let Ok(save) = engine.save() {
            break save.to_bytes().unwrap();
        }
        assert!(engine.frame < 90, "a key wait after the skip");
        engine.step(&mut Tags::default(), &mut Fixed).unwrap();
    };
    let mut loaded = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    loaded
        .load(saves::Save::from_bytes(&save).unwrap(), &mut Fixed)
        .unwrap();
    let mut list = None;
    for _ in 0..30 {
        list = Some(loaded.step(&mut Tags::default(), &mut Fixed).unwrap());
    }
    let ended = stepped(&PAN, 3010, |_| false);
    assert!(textures(&list.unwrap()).contains(&ended[0]));
}

#[test]
fn a_pan_under_a_skip_switched_on_off_and_on_runs_2x_only_under_it() {
    let skip = |frame: usize| (10..20).contains(&frame) || (30..40).contains(&frame);
    let skipped = stepped(&PAN, 50, skip);
    let played = stepped(&PAN, 70, |_| false);
    assert_eq!(skipped[0].1, played[0].1, "50 frames, 20 of them at 2x");
}

fn paged(tags: &[&str], pages: usize) -> Exec {
    let mut script = Script::new();
    script.text("Hi").tags(tags);
    for _ in 0..pages {
        script.page(0);
    }
    script.build()
}

/// The pan starts 1 s in: a start moved back past the frame clock's 0 stands at 0.
#[test]
fn a_save_mid_pan_keeps_the_hurried_pan() {
    let exec = paged(&[PAN[0], "<wait time='1'>", PAN[1]], 30);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut played = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    for frame in 0..50 {
        engine.skip.on = frame >= 35;
        engine.step(&mut Tags::default(), &mut Fixed).unwrap();
        played.step(&mut Tags::default(), &mut Fixed).unwrap();
    }
    engine.skip.on = false;
    let save = loop {
        if let Ok(save) = engine.save() {
            break save.to_bytes().unwrap();
        }
        assert!(engine.frame < 90, "a key wait after the skip");
        engine.step(&mut Tags::default(), &mut Fixed).unwrap();
    };
    let mut loaded = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    loaded
        .load(saves::Save::from_bytes(&save).unwrap(), &mut Fixed)
        .unwrap();
    let mut kept = Vec::new();
    let mut went_on = Vec::new();
    for _ in 0..5 {
        kept = textures(&loaded.step(&mut Tags::default(), &mut Fixed).unwrap());
        went_on = textures(&engine.step(&mut Tags::default(), &mut Fixed).unwrap());
    }
    let pan = |list: &[(TextureId, f32, f32)]| {
        list.iter()
            .find(|(texture, ..)| *texture == STORY)
            .map(|(_, x, _)| *x)
    };
    let unhurried = textures(&played.step(&mut Tags::default(), &mut Fixed).unwrap());
    assert_eq!(pan(&kept), pan(&went_on));
    assert!(
        pan(&kept) > pan(&unhurried),
        "the save keeps the skip's lead"
    );
}

/// A `<wait>` that begins under the skip moves the PC's animators' clock to the wait's end. One already running when
/// the skip starts just ends.
#[test]
fn only_a_wait_begun_under_the_skip_ends_a_running_layer_tween() {
    let tags = [
        "<layer id='1' src='p' position='50,0' opacity='0'>",
        "<layer id='1' opacity='1' position='100,0' time='25000ms'>",
        "<wait time='0.1'>",
        "<wait time='30'>",
    ];
    let ended = stepped(&tags[..2], 1510, |_| false);
    let begun_under_skip = stepped(&tags, 4, |frame| frame >= 2);
    assert_eq!(begun_under_skip, ended);
    let running = [tags[0], tags[1], tags[3]];
    let already_running = stepped(&running, 4, |frame| frame >= 2);
    assert_eq!(already_running, stepped(&tags[..2], 4, |frame| frame >= 2));
    assert_ne!(already_running, ended);
}

#[test]
fn two_timed_layerclears_fade_together_each_over_its_own_time() {
    let exec = exec(&[
        "<layer id='1' src='p' position='50,0'>",
        "<layer id='2' src='p' position='100,0'>",
        "<layerclear id='1' time='300ms'>",
        "<layerclear id='2' time='500ms'>",
        "<char na='a' dr='d' ex='frown' pl='c' tm='0'>",
    ]);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut tags = Tags::default();
    engine.step(&mut tags, &mut Fixed).unwrap();
    assert_eq!(tags.0.len(), 5, "the clears hold nothing");
    for _ in 1..3 {
        engine.step(&mut tags, &mut Fixed).unwrap();
    }
    let third = engine.step(&mut tags, &mut Fixed).unwrap();
    let mut alphas: Vec<f32> = third
        .passes
        .iter()
        .flat_map(pass_textures)
        .filter(|&(texture, _, _)| texture == STORY)
        .map(|(_, _, alpha)| (alpha * 255.0).round())
        .collect();
    alphas.sort_by(f32::total_cmp);
    assert_eq!(alphas, [170.0, 204.0]);
}
