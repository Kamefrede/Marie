//! The message window's marks, which the PC has none of: when each comes and goes, that they belong to the window, and
//! that a run without them draws what it drew before.

use std::sync::Arc;

use engine::{Engine, Input, MaskError, Mode, Pictures, Upload, marks};
use format::exec::Exec;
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

/// The mark the last frame drew over the window, with its glyph's opacity.
fn drawn(engine: &Engine<'_>) -> Option<(&'static str, f32)> {
    let marks: Vec<(usize, f32)> = engine
        .scene
        .window
        .iter()
        .filter_map(|layer| match &layer.content {
            Content::Part { tiles, part } if tiles[0].texture == MARKS => {
                let cell = [0.0, 42.0, 84.0, 126.0]
                    .iter()
                    .position(|left| (left - part[0]).abs() < 0.5)
                    .expect("a cell of the art");
                Some((cell, layer.opacity.to))
            }
            _ => None,
        })
        .collect();
    match marks[..] {
        [] => None,
        [(0, _), (cell, opacity)] => Some((["", WAIT, AUTO, SKIP][cell], opacity)),
        _ => panic!("one tab with one glyph on it: {marks:?}"),
    }
}

fn mark(engine: &Engine<'_>) -> Option<&'static str> {
    drawn(engine).map(|(mark, _)| mark)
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
        if mark(engine).is_some() {
            assert_eq!(mark(engine), Some(WAIT));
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
    assert_eq!(mark(&engine), Some(WAIT));
    input(&mut engine, Input::Confirm);
    steps(&mut engine, 1);
    assert_eq!(mark(&engine), None, "gone with the press");
    to_wait(&mut engine);
    assert_eq!(engine.page, [1]);
}

#[test]
fn the_page_wait_breathes_slowly_and_never_goes_out() {
    let exec = pages(1);
    let mut engine = play(&exec);
    to_wait(&mut engine);
    steps(&mut engine, 10);
    let mut seen = Vec::new();
    for _ in 0..144 {
        steps(&mut engine, 1);
        seen.push(drawn(&engine).unwrap().1);
    }
    let lowest = seen.iter().copied().fold(1.0, f32::min);
    let highest = seen.iter().copied().fold(0.0, f32::max);
    assert!((0.39..0.45).contains(&lowest), "{lowest}");
    assert!(highest > 0.95, "{highest}");
    let fastest = seen.windows(2).map(|pair| (pair[1] - pair[0]).abs());
    assert!(fastest.fold(0.0, f32::max) < 0.04, "no blink");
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
    assert_eq!(mark(&engine), None);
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
        assert_eq!(mark(&engine), Some(AUTO));
    }
    engine.sounding.voice = false;
    steps(&mut engine, 300);
    assert!(engine.page[0] > 1, "auto turns pages");
    assert_eq!(mark(&engine), Some(AUTO));
    input(&mut engine, Input::Auto);
    steps(&mut engine, 1);
    assert_ne!(mark(&engine), Some(AUTO));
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
            assert_eq!(mark(&engine), Some(SKIP), "{high} {held} frame {frame}");
        }
        steps(&mut engine, 25);
        assert_ne!(engine.page, first, "{high} {held}: the skip turns pages");
        engine.skip.on = false;
        engine.skip.held = false;
        steps(&mut engine, 1);
        assert_ne!(mark(&engine), Some(SKIP), "{high} {held}");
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
        assert_eq!(mark(&engine), Some(SKIP));
    }
}

#[test]
fn a_hidden_window_takes_its_mark_along_as_it_fades() {
    let exec = pages(2);
    let mut engine = play(&exec);
    to_wait(&mut engine);
    input(&mut engine, Input::Auto);
    steps(&mut engine, 60);
    input(&mut engine, Input::Hide);
    let mut last = 1.0;
    for _ in 0..12 {
        steps(&mut engine, 1);
        let opacity = drawn(&engine).map_or(0.0, |(_, opacity)| opacity);
        assert!(opacity <= last, "fades out");
        last = opacity;
    }
    assert_eq!(drawn(&engine), None);
    input(&mut engine, Input::Hide);
    steps(&mut engine, 12);
    assert_eq!(mark(&engine), Some(AUTO));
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
    assert_eq!(mark(&engine), None);

    let mut script = Script::new();
    script.text("Hi").page(0);
    let exec = script.film("film").text("Ho").page(1).build();
    let mut engine = play(&exec);
    to_wait(&mut engine);
    assert!(engine.mark(engine::frame_time(engine.frame)).is_some());
    input(&mut engine, Input::Confirm);
    engine.auto.on = true;
    let mut filmed = false;
    for _ in 0..60 {
        steps(&mut engine, 1);
        if engine.runs_by_itself() && engine.mark(engine::frame_time(engine.frame)).is_none() {
            filmed = true;
            assert_eq!(mark(&engine), None);
        }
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
    assert_eq!(mark(&engine), None);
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

#[test]
fn the_mark_is_drawn_texel_for_pixel_where_its_area_says() {
    let exec = pages(1);
    let mut engine = play(&exec);
    to_wait(&mut engine);
    let [left, top, right, bottom] = marks::area();
    let ours = engine.scene.window.iter().filter_map(|layer| {
        let Content::Part { part, .. } = &layer.content else {
            return None;
        };
        assert_eq!(layer.scale, [1.0, 1.0]);
        let [x, y] = layer.offset;
        Some([part[0] + x, part[1] + y, part[2] + x, part[3] + y])
    });
    let ours: Vec<_> = ours.collect();
    assert_eq!(ours, [[left, top, right, bottom]; 2]);
}
