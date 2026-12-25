//! The message window's 0.3 s show and hide fades block the script, as on the PC.

use engine::{Engine, MaskError, Pictures};
use format::exec::Exec;
use gfx::{Source, Target, TextureId};
use scene::{Content, Layer, Tile, Tween};
use test_script::Script;
use trace::{Event, Sink};

const WHITE: TextureId = TextureId(0);
const TILE: TextureId = TextureId(1);
const MOVIE: TextureId = TextureId(2);
const ART: TextureId = TextureId(3);

struct Fixed;

impl Pictures for Fixed {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        let tile = |texture| Tile {
            texture,
            x: 0,
            y: 0,
            width: 256,
            height: 256,
            shown: [256, 256],
            border: 0,
        };
        let content = match name {
            "pic" => Content::Picture(vec![tile(TILE)]),
            "mv" => Content::Movie {
                tile: tile(MOVIE),
                start: 0,
                length: 6_000_000,
                once: false,
            },
            _ => panic!("no picture {name}"),
        };
        Ok(Some(Layer {
            content,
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
        Err(MaskError::Failed(format!("no mask {name}")))
    }

    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        assert_eq!(path, "screen/messageframe/normal.svg");
        Ok(Some(
            "<svg width='1280px' height='720px'>
            <image x='0' y='0' width='1280' height='720' xlink:href='./base.png'/>
            </svg>"
                .to_owned(),
        ))
    }

    fn screen_picture(&mut self, path: &str) -> Result<Option<Layer>, String> {
        assert_eq!(path, "screen/messageframe/base.dzi");
        Ok(Some(Layer {
            content: Content::Picture(vec![Tile {
                texture: ART,
                x: 0,
                y: 0,
                width: 256,
                height: 256,
                shown: [256, 256],
                border: 0,
            }]),
            scale: [1.0 / 256.0; 2],
            turn: 0.0,
            offset: [0.0, 0.0],
            opacity: Tween::constant(1.0),
            blend: gfx::Blend::Alpha,
            filter: None,
            standard: None,
        }))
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

fn exec(first: &str) -> Exec {
    Script::new().page(0).tag(first).tag("<se src='x'>").build()
}

fn frame_of_se(engine: &mut Engine<'_>, tags: &mut Tags) -> u64 {
    while !tags.0.iter().any(|tag| tag == "se") {
        assert!(engine.frame < 100, "the script never reaches <se>");
        engine.step(tags, &mut Fixed).unwrap();
    }
    engine.frame - 1
}

/// The window's show ends at 300 ms (frame 9), and the empty segment's key wait resumes a frame later.
fn run_to_first(engine: &mut Engine<'_>, tags: &mut Tags) -> gfx::DrawList {
    for frame in 0..10 {
        engine.step(tags, &mut Fixed).unwrap();
        assert!(tags.0.is_empty(), "frame {frame}");
    }
    let list = engine.step(tags, &mut Fixed).unwrap();
    assert!(!tags.0.is_empty(), "the script runs on frame 10");
    list
}

#[test]
fn a_cg_that_hides_the_window_starts_its_transition_when_the_hide_ends() {
    let exec = exec("<cg src='pic' time='1000ms'>");
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut tags = Tags::default();
    run_to_first(&mut engine, &mut tags);

    // The hide ends at frame 19 (633 ms) and the transition starts a PC step later, at 650 ms: frame 20 shows the
    // sweep 16.7 ms in.
    let old_alpha = |list: &gfx::DrawList| {
        let old = list.passes.last().unwrap().quads.last().unwrap();
        assert!(matches!(old.source, Source::Capture(_)));
        old.colour[3]
    };
    for frame in 11..20 {
        let list = engine.step(&mut tags, &mut Fixed).unwrap();
        assert_eq!(list.passes.len(), 1, "frame {frame}");
        assert!(
            (old_alpha(&list) - 1.0).abs() < f32::EPSILON,
            "frame {frame} shows the old screen whole"
        );
    }
    let moved = engine.step(&mut tags, &mut Fixed).unwrap();
    assert!(
        old_alpha(&moved) < 1.0,
        "the transition moves from frame 20"
    );

    // The transition ends at 1,650 ms.
    assert_eq!(frame_of_se(&mut engine, &mut tags), 50);
    assert_eq!(engine.run.changes.since(0)[0].end, 1_649_999);
}

/// The PC captures the window at the `<cg>`'s apply and fades it out under that capture.
#[test]
fn a_cg_captures_the_window_and_fades_it_under_the_old_screen() {
    let exec = exec("<cg src='pic' time='1000ms'>");
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut tags = Tags::default();
    let applied = run_to_first(&mut engine, &mut tags);

    let art_alpha = |quads: &[gfx::Quad]| {
        quads
            .iter()
            .find(|quad| quad.source == Source::Texture(ART))
            .map(|quad| quad.colour[3])
    };
    let capture = applied
        .passes
        .iter()
        .find(|pass| matches!(pass.target, Target::Capture(_)))
        .expect("the <cg>'s frame captures the old screen");
    let captured = art_alpha(&capture.quads).expect("the capture holds the window art");
    let mut alphas = Vec::new();
    for frame in 11..30 {
        let list = engine.step(&mut tags, &mut Fixed).unwrap();
        let display = list.passes.last().unwrap();
        let Some(art) = art_alpha(&display.quads) else {
            break;
        };
        assert!(
            matches!(display.quads.last().unwrap().source, Source::Capture(_)),
            "frame {frame}: the old screen's capture is drawn over the art"
        );
        alphas.push(art);
    }
    assert!((captured - 0.7).abs() < 0.01, "{captured}");
    assert!(
        alphas.len() >= 6,
        "the art fades under the capture over 30 fps frames of its 300 ms hide: {alphas:?}"
    );
    assert!(
        alphas.windows(2).all(|pair| pair[1] <= pair[0]),
        "{alphas:?}"
    );
    assert!(*alphas.last().unwrap() < 0.01, "{alphas:?}");
}

/// The PC loads a `<cg>` movie's layer before the window's hide, and its clock runs from there.
#[test]
fn a_cg_movie_runs_from_its_tag_while_the_window_hides() {
    let exec = exec("<cg src='mv' time='1000ms'>");
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut tags = Tags::default();
    run_to_first(&mut engine, &mut tags);

    // The hide ends at frame 19 (633 ms), the transition starts at 650 ms.
    for _ in 11..=19 {
        engine.step(&mut tags, &mut Fixed).unwrap();
    }
    let clocks = engine.scene.movie_clocks(engine::frame_time(19));
    assert_eq!(clocks, [(MOVIE, 300_500, false)]);
    assert_eq!(frame_of_se(&mut engine, &mut tags), 50);
}

/// The PC takes only `true` as true, and the script has a `flase`.
#[test]
fn a_cg_with_msg_hide_false_keeps_the_window_and_starts_at_once() {
    for hide in ["false", "flase", "0"] {
        let exec = exec(&format!("<cg src='pic' time='1000ms' msg-hide='{hide}'>"));
        let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
        let mut tags = Tags::default();
        run_to_first(&mut engine, &mut tags);

        assert_eq!(frame_of_se(&mut engine, &mut tags), 40, "msg-hide={hide}");
        assert_eq!(
            engine.run.changes.since(0)[0].end,
            1_333_333,
            "msg-hide={hide}"
        );
    }
}

#[test]
fn a_msgframe_hide_holds_the_next_command_until_its_fade_ends() {
    // The PC's own `<movie>` expansion writes `hidden`; the script writes `false`.
    for tag in [
        "<msgframe visibility='false'>",
        "<msgframe visibility='hidden'>",
    ] {
        msgframe_hide_holds_the_next_command(tag);
    }
}

fn msgframe_hide_holds_the_next_command(tag: &str) {
    let exec = exec(tag);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut tags = Tags::default();
    run_to_first(&mut engine, &mut tags);

    // The hide runs from frame 10 (333 ms) to frame 19 (633 ms).
    for frame in 11..19 {
        assert!(engine.audio.is_empty(), "{tag} frame {frame}");
        assert_eq!(engine.end, None, "{tag} frame {frame}");
        engine.step(&mut tags, &mut Fixed).unwrap();
    }
    assert!(engine.audio.is_empty() && engine.end.is_none(), "frame 18");
    engine.step(&mut tags, &mut Fixed).unwrap();
    assert_eq!(engine.audio.len(), 1, "frame 19 plays <se>");
    assert_eq!(engine.end, Some(engine::End::Script));
}

/// The PC's window fades take no time under skip.
#[test]
fn skip_shows_and_hides_the_window_at_once() {
    let exec = exec("<cg src='pic' time='1000ms'>");
    for high in ["FALSE", "TRUE"] {
        let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
        engine.set_config("SkipMode", "all".to_owned());
        engine.set_config("SkipSpeedHigh", high.to_owned());
        engine.skip.held = true;
        let mut tags = Tags::default();
        let se = frame_of_se(&mut engine, &mut tags);
        assert!(se <= 2, "SkipSpeedHigh {high}: <se> on frame {se}");
        assert!(
            !engine.message_window.shown(),
            "SkipSpeedHigh {high}: the <cg> hid the window"
        );
    }
}

/// The page is called while the window still fades out, and `reveal` is still the page before's until then.
#[test]
fn a_page_called_behind_a_hide_shows_whole_only_once_it_has_typed() {
    let mut script = Script::new();
    script.text("").text("xxxx").page(0);
    let exec = script.tag("<msgframe visibility='false'>").page(1).build();
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut tags = Tags::default();
    run_to_first(&mut engine, &mut tags);

    while !engine.page_shows_whole() {
        assert!(engine.frame < 100, "the page never shows whole");
        engine.step(&mut tags, &mut Fixed).unwrap();
    }
    let reveal = engine.reveal();
    assert_eq!((reveal.from, reveal.to), (0, 4));
    // The hide starts at 333 ms: 300 ms of hide, 300 ms of show and at least 62 ms of glyphs.
    assert!(engine.frame > 28, "whole on frame {}", engine.frame - 1);
}
