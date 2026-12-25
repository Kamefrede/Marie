//! The reader's marks, which the PC has none of: when each comes and goes, where the words stand, and that a run without
//! them draws what it drew before.

use std::sync::Arc;

use engine::marks::{self, Running};
use engine::{Engine, Input, MaskError, Mode, Pictures, Upload};
use format::exec::Exec;
use format::tf::Aspect;
use gfx::{Blend, DrawList, TextureId};
use scene::{Content, Layer, Tile, Tween};
use test_script::Script;
use trace::{Event, Sink};

const BASE: TextureId = TextureId(1);
const MARKS: TextureId = TextureId(2);

const WAIT: &str = "wait";
const AUTO: &str = "auto";
const SKIP: &str = "skip";

struct Ignore;

impl Sink for Ignore {
    fn event(&mut self, _: &Event<'_>) {}
}

fn one_tile(texture: TextureId) -> Layer {
    Layer {
        content: Content::Picture(vec![Tile {
            texture,
            x: 0,
            y: 0,
            width: 8,
            height: 8,
            shown: [8, 8],
            border: 0,
        }]),
        scale: [1.0; 2],
        turn: 0.0,
        offset: [0.0; 2],
        opacity: Tween::constant(1.0),
        blend: Blend::Alpha,
        filter: None,
        standard: None,
    }
}

/// Every frame has one picture; a story picture is in `delay` frames after the first ask.
#[derive(Default)]
struct Window {
    delay: u32,
    asks: u32,
}

impl Pictures for Window {
    fn picture(&mut self, _: &str) -> Result<Option<Layer>, String> {
        self.asks += 1;
        Ok((self.asks > self.delay).then(|| one_tile(TextureId(3))))
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Err(MaskError::Failed(format!("no mask {name}")))
    }

    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        if !path.starts_with("screen/messageframe/") {
            return Err(format!("no screen {path}"));
        }
        Ok(Some(
            "<svg width='1280px' height='720px'>
            <image id='base' x='156' y='428' width='968' height='296' xlink:href='./base.png'/>
            <ui:custom id='message' x='203' y='485' width='868' height='160'/>
            </svg>"
                .to_owned(),
        ))
    }

    fn screen_picture(&mut self, _: &str) -> Result<Option<Layer>, String> {
        Ok(Some(one_tile(BASE)))
    }

    fn upload(&mut self, width: u32, height: u32, rgba: &[u8]) -> Upload {
        assert_eq!(rgba.len(), (width * height * 4) as usize);
        Upload(1)
    }

    fn uploaded(&mut self, _: Upload) -> Result<Option<TextureId>, String> {
        Ok(Some(MARKS))
    }
}

fn play(exec: &Exec) -> Engine<'_> {
    let mut engine = Engine::new(exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = Mode::Play;
    let literata = include_bytes!("../../glyph/fonts/Literata-24.ttf").as_slice();
    engine.run.fonts = Some(scene::story::Fonts::new(literata, Arc::new([])).unwrap());
    engine.show_marks(&mut Window::default());
    engine
}

fn steps(engine: &mut Engine<'_>, frames: u32) {
    for _ in 0..frames {
        engine.step(&mut Ignore, &mut Window::default()).unwrap();
    }
}

fn input(engine: &mut Engine<'_>, input: Input) {
    engine.input(input, &mut Ignore).unwrap();
}

/// The marks' layers of the last frame: each its place, left, top, right, bottom, and its opacity.
fn words(engine: &Engine<'_>) -> Vec<([f32; 4], f32)> {
    let ours = engine.scene.window.iter().filter_map(|layer| {
        let Content::Part { tiles, part } = &layer.content else {
            return None;
        };
        assert_eq!(tiles[0].texture, MARKS);
        assert_eq!(layer.scale, [1.0, 1.0], "texel for pixel");
        let [x, y] = layer.offset;
        let place = [part[0] + x, part[1] + y, part[2] + x, part[3] + y];
        Some((place, layer.opacity.to))
    });
    ours.collect()
}

/// The marks the last frame shows.
fn marks(engine: &Engine<'_>) -> Vec<&'static str> {
    let aspect = engine.scene.aspect;
    let places = words(engine);
    let mut shown = Vec::new();
    for (name, mode) in [(AUTO, Running::Auto), (SKIP, Running::Skip)] {
        let area = mode.area(aspect);
        let parts = places.iter().filter(|(place, _)| {
            place[0] >= area[0] && place[1] >= area[1] && place[2] <= area[2] && place[3] <= area[3]
        });
        match parts.count() {
            0 => {}
            2 => shown.push(name),
            count => panic!("{count} parts of {name}"),
        }
    }
    assert_eq!(places.len(), 2 * shown.len(), "a word out of its corner");
    shown.extend(engine.cursor().map(|_| WAIT));
    shown
}

fn pages(count: u32) -> Exec {
    let mut script = Script::new();
    for page in 0..count {
        script.text("The jolly fjord keeps going by.").page(page);
    }
    script.build()
}

/// Steps to the page wait, checking that nothing shows before the page is whole.
fn to_wait(engine: &mut Engine<'_>) {
    for _ in 0..600 {
        steps(engine, 1);
        if !marks(engine).is_empty() {
            assert_eq!(marks(engine), [WAIT]);
            assert!(engine.page_shows_whole(), "the page still types");
            return;
        }
    }
    panic!("no mark at the page wait");
}

#[test]
fn the_page_wait_shows_from_the_whole_page_to_the_press() {
    let exec = pages(3);
    let mut engine = play(&exec);
    to_wait(&mut engine);
    steps(&mut engine, 200);
    assert_eq!(marks(&engine), [WAIT]);
    input(&mut engine, Input::Confirm);
    steps(&mut engine, 1);
    assert_eq!(marks(&engine), [""; 0], "gone with the press");
    to_wait(&mut engine);
    assert_eq!(engine.page, [1]);
}

/// Each part's highest and lowest place and opacity over `frames`, and the most either changes from frame to frame.
struct Swing {
    range: [f32; 2],
    fastest: f32,
}

fn swing(seen: &[f32]) -> Swing {
    Swing {
        range: [
            seen.iter().copied().fold(f32::MAX, f32::min),
            seen.iter().copied().fold(f32::MIN, f32::max),
        ],
        fastest: seen
            .windows(2)
            .map(|pair| (pair[1] - pair[0]).abs())
            .fold(0.0, f32::max),
    }
}

#[test]
fn the_page_waits_triangle_dips_onto_a_bar_that_stands_still() {
    let exec = pages(1);
    let mut engine = play(&exec);
    to_wait(&mut engine);
    steps(&mut engine, 10);
    let (mut bars, mut tops, mut opacities) = (Vec::new(), Vec::new(), Vec::new());
    for _ in 0..66 {
        steps(&mut engine, 1);
        let [bar, triangle] = engine.cursor().unwrap();
        bars.push(bar);
        tops.push(triangle.corners[0][1]);
        opacities.push(triangle.colour[3]);
        let area = marks::wait_area();
        for [x, y] in [bar, triangle].iter().flat_map(|quad| quad.corners) {
            assert!((area[0]..=area[2]).contains(&x) && (area[1]..=area[3]).contains(&y));
        }
    }
    assert!(bars.iter().all(|bar| *bar == bars[0]));
    let height = swing(&tops);
    assert!((2.9..=3.0).contains(&(height.range[1] - height.range[0])));
    assert!(height.fastest < 0.35, "calm: {}", height.fastest);
    let opacity = swing(&opacities);
    assert!(opacity.range[0] > 0.7 && opacity.fastest < 0.05);
}

#[test]
fn a_running_modes_arrow_breathes_beside_a_still_word() {
    let exec = pages(1);
    let mut engine = play(&exec);
    to_wait(&mut engine);
    engine.auto.on = true;
    engine.sounding.voice = true;
    let mut seen = Vec::new();
    for _ in 0..96 {
        steps(&mut engine, 1);
        let [(_, arrow), (_, word)] = words(&engine)[..] else {
            panic!("an arrow and a word");
        };
        assert!((word - 1.0).abs() < f32::EPSILON);
        seen.push(arrow);
    }
    let breath = swing(&seen);
    assert!((0.34..0.37).contains(&breath.range[0]) && breath.range[1] > 0.99);
    assert!(breath.fastest < 0.05, "no blink: {}", breath.fastest);
}

#[test]
fn the_words_stand_in_the_pictures_own_corners() {
    let exec = pages(1);
    let mut engine = play(&exec);
    to_wait(&mut engine);
    engine.auto.on = true;
    engine.sounding.voice = true;
    steps(&mut engine, 1);
    assert_eq!(marks(&engine), [AUTO]);
    for (aspect, left, right) in [(Aspect::Wide, 0.0, 960.0), (Aspect::Standard, 120.0, 840.0)] {
        let [auto, skip] = [Running::Auto, Running::Skip].map(|mode| mode.area(aspect));
        assert!((auto[0] - left - 11.0).abs() < 0.01, "{auto:?}");
        assert!((right - skip[2] - 11.0).abs() < 0.01, "{skip:?}");
        assert_eq!([auto[1], auto[3]], [skip[1], skip[3]]);
    }
}

#[test]
fn each_screen_of_a_split_page_waits_with_the_mark() {
    let mut script = Script::new();
    script.text(&"The jolly fjord keeps going by. ".repeat(12));
    let exec = script.page(0).build();
    let mut engine = play(&exec);
    to_wait(&mut engine);
    let first = engine.screen().expect("the page is split");
    input(&mut engine, Input::Confirm);
    steps(&mut engine, 1);
    assert_eq!(marks(&engine), [""; 0]);
    to_wait(&mut engine);
    assert_eq!(engine.screen().unwrap().start, first.end);
}

#[test]
fn auto_shows_from_its_press_to_the_next_over_a_voice_too() {
    let exec = pages(8);
    let mut engine = play(&exec);
    to_wait(&mut engine);
    input(&mut engine, Input::Auto);
    engine.sounding.voice = true;
    for _ in 0..300 {
        steps(&mut engine, 1);
        assert_eq!(marks(&engine), [AUTO]);
    }
    engine.sounding.voice = false;
    steps(&mut engine, 300);
    assert!(engine.page[0] > 1, "auto turns pages");
    assert_eq!(marks(&engine), [AUTO]);
    input(&mut engine, Input::Auto);
    steps(&mut engine, 1);
    assert_ne!(marks(&engine), [AUTO]);
    to_wait(&mut engine);
}

#[test]
fn a_skip_shows_while_it_runs_normal_high_and_held() {
    let exec = pages(400);
    for (high, held) in [("FALSE", false), ("TRUE", false), ("FALSE", true)] {
        let mut engine = play(&exec);
        engine.set_config("SkipMode", "all".to_owned());
        engine.set_config("SkipSpeedHigh", high.to_owned());
        to_wait(&mut engine);
        engine.skip.held = held;
        engine.skip.on = !held;
        let first = engine.page.clone();
        for frame in 0..5 {
            steps(&mut engine, 1);
            assert_eq!(marks(&engine), [SKIP], "{high} {held} frame {frame}");
        }
        steps(&mut engine, 25);
        assert_ne!(engine.page, first, "{high} {held}: the skip turns pages");
        engine.skip.on = false;
        engine.skip.held = false;
        steps(&mut engine, 1);
        assert_ne!(marks(&engine), [SKIP], "{high} {held}");
        to_wait(&mut engine);
    }
}

#[test]
fn a_skip_shows_over_the_scene_a_high_skip_keeps() {
    let mut script = Script::new();
    script.text("Hi").page(0);
    script.tag("<cg src='slow' time='0'>").text("Ho").page(1);
    let exec = script.build();
    let mut engine = play(&exec);
    engine.set_config("SkipMode", "all".to_owned());
    engine.set_config("SkipSpeedHigh", "TRUE".to_owned());
    to_wait(&mut engine);
    let mut slow = Window { delay: 60, asks: 0 };
    engine.skip.on = true;
    for _ in 0..5 {
        engine.step(&mut Ignore, &mut slow).unwrap();
        assert_eq!(marks(&engine), [SKIP]);
    }
}

#[test]
fn the_players_hide_clears_the_marks_at_once() {
    let exec = pages(2);
    let mut engine = play(&exec);
    to_wait(&mut engine);
    input(&mut engine, Input::Hide);
    steps(&mut engine, 1);
    assert_eq!(marks(&engine), [""; 0]);
    input(&mut engine, Input::Hide);
    steps(&mut engine, 12);
    assert_eq!(marks(&engine), [WAIT]);
    input(&mut engine, Input::Auto);
    steps(&mut engine, 1);
    assert_eq!(marks(&engine), [AUTO]);
    input(&mut engine, Input::Hide);
    steps(&mut engine, 1);
    assert_eq!(marks(&engine), [""; 0]);
}

#[test]
fn a_word_stands_while_the_script_hides_the_window() {
    let mut script = Script::new();
    script.text("Hi").page(0);
    script.tag("<msgframe visibility='hidden'>");
    script.tag("<cg src='slow' time='2000'>");
    let exec = script.text("Ho").page(1).build();
    let mut engine = play(&exec);
    to_wait(&mut engine);
    input(&mut engine, Input::Auto);
    let mut hidden = 0;
    for _ in 0..200 {
        steps(&mut engine, 1);
        assert_eq!(marks(&engine), [AUTO]);
        hidden += u32::from(engine.text_alpha() <= 0.0);
    }
    assert!(hidden > 10, "the script never hid the window");
}

/// The menu's press takes the display's frame for a thumbnail: the frame it takes has no mark, and the menu opens on it.
#[test]
fn a_thumbnail_is_taken_from_a_frame_without_marks() {
    let exec = pages(3);
    for auto in [false, true] {
        for press in [
            Input::Menu,
            Input::Shortcut(engine::menu::Command::Save),
            Input::Shortcut(engine::menu::Command::QSave),
        ] {
            let mut engine = play(&exec);
            to_wait(&mut engine);
            engine.auto.on = auto;
            engine.sounding.voice = true;
            steps(&mut engine, 1);
            assert_eq!(marks(&engine), [if auto { AUTO } else { WAIT }]);
            engine.sounding.voice = false;
            let page = engine.page.clone();
            input(&mut engine, press);
            assert!(
                !engine.wants_thumbnail,
                "{press:?}: the display holds a mark"
            );
            steps(&mut engine, 1);
            assert!(engine.wants_thumbnail, "{press:?}: asked once it is clear");
            assert_eq!(marks(&engine), [""; 0]);
            assert_eq!(engine.page, page);
        }
    }
}

#[test]
fn a_choice_and_a_film_show_none() {
    let mut script = Script::new();
    script.text("Hi").page(0);
    let exec = script.choice(&[("a", true), ("b", true)]).build();
    let mut engine = play(&exec);
    to_wait(&mut engine);
    input(&mut engine, Input::Auto);
    steps(&mut engine, 300);
    assert!(engine.choice().is_some() && engine.auto.on);
    assert_eq!(marks(&engine), [""; 0]);

    let mut script = Script::new();
    script.text("Hi").page(0);
    let exec = script.film("film").text("Ho").page(1).build();
    let mut engine = play(&exec);
    to_wait(&mut engine);
    input(&mut engine, Input::Confirm);
    engine.auto.on = true;
    let mut filmed = false;
    for _ in 0..60 {
        steps(&mut engine, 1);
        filmed |= marks(&engine).is_empty();
    }
    assert!(filmed, "the film never played");
}

#[test]
fn a_screen_over_the_window_covers_the_mark() {
    let exec = pages(2);
    let mut engine = play(&exec);
    to_wait(&mut engine);
    input(&mut engine, Input::Shortcut(engine::menu::Command::Config));
    steps(&mut engine, 30);
    assert!(engine.config.is_some());
    assert_eq!(marks(&engine), [""; 0]);
}

/// A run's draw lists, each frame's quads of the marks' texture left out if `marked`.
fn lists(exec: &Exec, marked: bool) -> Vec<DrawList> {
    let mut engine = Engine::new(exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = Mode::Play;
    if marked {
        engine.show_marks(&mut Window::default());
    }
    engine.set_config("SkipMode", "all".to_owned());
    (0..400)
        .map(|frame| {
            match frame {
                60 | 150 => input(&mut engine, Input::Auto),
                100 => input(&mut engine, Input::Confirm),
                200 => engine.skip.on = true,
                260 => engine.skip.on = false,
                300 => input(&mut engine, Input::Hide),
                _ => {}
            }
            let mut list = engine.step(&mut Ignore, &mut Window::default()).unwrap();
            for pass in &mut list.passes {
                let ours = gfx::Source::Texture(MARKS);
                pass.quads.retain(|quad| quad.source != ours);
            }
            list
        })
        .collect()
}

#[test]
fn a_run_without_marks_draws_the_same_but_for_them() {
    let exec = pages(100);
    assert_eq!(lists(&exec, true), lists(&exec, false));
}
