//! The message window's 0.3 s show and hide fades block the script, as the PC's `0x661df0` does (`0x662650` pumps
//! frames until the fade's tween completes): a `<cg>` that hides the window starts its transition when the hide ends.

use engine::{Engine, MaskError, Pictures};
use format::exec::{Exec, Function, Label};
use gfx::{Source, Target, TextureId};
use scene::{Content, Layer, Tile, Tween};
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

/// `main`: `_ms_out` on an empty page and its key wait, then `tag(first)`, `tag(<se src='x'>)` and the end.
fn exec(first: &str) -> Exec {
    let mut data = Vec::new();
    let mut string = |text: &str| {
        let offset = u8::try_from(data.len()).unwrap();
        data.extend(text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
        offset
    };
    let first = string(first);
    let se = string("<se src='x'>");
    let mut code = Vec::new();
    for message in [223_u32, 221] {
        for arg in [message, 0] {
            code.push(0x0D);
            code.extend(arg.to_le_bytes());
        }
        code.extend([0x04, 1, 2, 0x0E]);
    }
    code.extend([
        0x09, first, 0x04, 0, 1, 0x0E, 0x09, se, 0x04, 0, 1, 0x0E, 0x05,
    ]);
    Exec {
        variables: Vec::new(),
        memory_size: 16,
        functions: vec![
            Function {
                name: "tag".into(),
                id: 0,
                offset: 0,
            },
            Function {
                name: "FrameLayer_SendMessage".into(),
                id: 1,
                offset: 0,
            },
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

/// Steps until the script runs `<se>`; returns that frame.
fn frame_of_se(engine: &mut Engine<'_>, tags: &mut Tags) -> u64 {
    while !tags.0.iter().any(|tag| tag == "se") {
        assert!(engine.frame < 100, "the script never reaches <se>");
        engine.step(tags, &mut Fixed).unwrap();
    }
    engine.frame - 1
}

/// Steps to the frame the script runs `first`: the empty segment's reveal starts when the window's show ends at
/// 300 ms (frame 9), and its key wait resumes a frame later.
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

    // The hide runs from frame 10 (333 ms) to 633 ms, frame 19, and the transition starts a PC step later, at 650 ms
    // (layer-camera-18: the PC starts 5 to 18 ms after the hide's end): the old screen's capture covers the screen whole
    // until then, and frame 20 shows the sweep 16.7 ms in.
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

    // The transition ends at 1,650 ms: the script resumes on frame 50.
    assert_eq!(frame_of_se(&mut engine, &mut tags), 50);
    assert_eq!(engine.run.changes.since(0)[0].end, 1_649_999);
}

/// The old screen is captured with the window at the `<cg>`'s apply, and the window then fades out under that capture
/// until the transition starts (mask-fix-13 run 1: capture at frame 659 with `novel_base` at 0xb2, then the hide's
/// 0xac..0x03 drawn before both overlap draws).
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

/// The PC loads a `<cg>` movie's layer before the window's hide, and its clock runs from there under the old screen's
/// capture (movie-frame-7: `mv_11` shows 333 ms of movie 305 ms after its tag, as the transition starts).
#[test]
fn a_cg_movie_runs_from_its_tag_while_the_window_hides() {
    let exec = exec("<cg src='mv' time='1000ms'>");
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut tags = Tags::default();
    run_to_first(&mut engine, &mut tags);

    // The tag runs at frame 10 (333 ms); the hide ends at frame 19 (633 ms), the transition starts at 650 ms.
    for _ in 11..=19 {
        engine.step(&mut tags, &mut Fixed).unwrap();
    }
    let clocks = engine.scene.movie_clocks(engine::frame_time(19));
    assert_eq!(clocks, [(MOVIE, 300_000, false)]);
    assert_eq!(frame_of_se(&mut engine, &mut tags), 50);
}

/// The PC's `msg-hide` reader (`0x64e5d0`) takes only `true` as true: the script's 69 `false` and 1 `flase` keep the
/// window (layer-camera-20: `r_6_6_i`'s `<cg src='25_g' time='0' msg-hide='false'>` at PC 21025497 builds no hide).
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
    // The PC's own `<movie>` expansion writes `hidden` (recorder-19 seq 3392); the script writes `false`.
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

    // The hide runs from frame 10 (333 ms) to 633 ms: `<se>` and the script's end wait for frame 19.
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

/// Under skip the window's show and hide take no time, at both speeds: the PC at high turns 230 of 238 pages in 0 or 1
/// of its frames (dialog-26 `pc-high-frames.txt`), where a 300 ms show would cost it 9 (dialog-27).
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

/// A page after a hide is called while the window still fades out, and `reveal` is still the page before's until then:
/// `--skip-until` took that page for a whole one, recorded it without a glyph and spent its one click on the typing
/// (main-43, `ma_10_m_10f` 23013, which never turned).
#[test]
fn a_page_called_behind_a_hide_shows_whole_only_once_it_has_typed() {
    const AFTER_THE_HIDE: usize = 7;
    let mut exec = exec("<msgframe visibility='false'>");
    exec.code.truncate(exec.code.len() - AFTER_THE_HIDE);
    for args in [&[0_u32, 224, 0, 0][..], &[0, 223], &[0, 221]] {
        for arg in args.iter().rev() {
            exec.code.push(0x0D);
            exec.code.extend(arg.to_le_bytes());
        }
        exec.code
            .extend([0x04, 1, u8::try_from(args.len()).unwrap(), 0x0E]);
    }
    exec.code.push(0x05);
    exec.messages = "xxxx\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    exec.message_index = std::iter::once(0..u32::try_from(exec.messages.len()).unwrap()).collect();
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut tags = Tags::default();
    run_to_first(&mut engine, &mut tags);

    while !engine.page_shows_whole() {
        assert!(engine.frame < 100, "the page never shows whole");
        engine.step(&mut tags, &mut Fixed).unwrap();
    }
    let reveal = engine.reveal();
    assert_eq!((reveal.from, reveal.to), (0, 4));
    // The hide from 333 ms, the show and four glyphs at 25 ms: 300 ms, 300 ms and 62 ms at the least.
    assert!(engine.frame > 28, "whole on frame {}", engine.frame - 1);
}
