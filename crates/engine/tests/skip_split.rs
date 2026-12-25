//! A high skip splits no page it passes unseen into its screens, and a page it stops on stands on its first screen as
//! the reader's own turn leaves it.

use std::collections::BTreeMap;
use std::sync::Arc;

use engine::{Engine, Input, MaskError, Mode, Pictures};
use format::exec::Exec;
use gfx::TextureId;
use scene::{Content, Layer, Tile, Tween};
use test_script::Script;
use trace::{Event, Sink};

const PAGES: u32 = 30;
/// The page each stop is tested on.
const STOP: u32 = 18;

struct Ignore;

impl Sink for Ignore {
    fn event(&mut self, _: &Event<'_>) {}
}

/// One tile for every name, in `delay` frames after it is first asked for.
struct Slow {
    delay: u64,
    frame: u64,
    asked: BTreeMap<String, u64>,
}

impl Slow {
    fn new(delay: u64) -> Self {
        Self {
            delay,
            frame: 0,
            asked: BTreeMap::new(),
        }
    }
}

impl Pictures for Slow {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        let asked = *self.asked.entry(name.to_owned()).or_insert(self.frame);
        if self.frame < asked + self.delay {
            return Ok(None);
        }
        let tile = Tile {
            texture: TextureId(1),
            x: 0,
            y: 0,
            width: 100,
            height: 100,
            shown: [100, 100],
            border: 0,
        };
        Ok(Some(Layer {
            content: if name == "film" {
                Content::Movie {
                    tile,
                    start: 0,
                    length: 333_333,
                    once: false,
                }
            } else {
                Content::Picture(vec![tile])
            },
            scale: [1.0; 2],
            turn: 0.0,
            offset: [0.0; 2],
            opacity: Tween::constant(1.0),
            blend: gfx::Blend::Alpha,
            filter: None,
            standard: None,
        }))
    }

    fn mask(&mut self, _: &str) -> Result<Option<scene::Mask>, MaskError> {
        Err(MaskError::Absent)
    }
}

/// Pages of two screens, a picture before each, with `at_stop` behind page [`STOP`]'s text in place of its wait.
fn exec(at_stop: impl Fn(&mut Script)) -> Exec {
    let text = "The jolly fjord keeps going by. ".repeat(12);
    let mut script = Script::new();
    for page in 0..PAGES {
        script.tag(&format!("<cg src='p{page}' time='0'>"));
        script.text(&text).message(page).out();
        if page == STOP {
            at_stop(&mut script);
        }
        script.turn();
    }
    script.choice(&[("a", true)]).build()
}

fn boot(exec: &Exec, read: u32) -> Engine<'_> {
    let mut store = saves::slot::Memory::default();
    let system = saves::system::System {
        read: vec![(test_script::STORY.to_owned(), read)],
        ..Default::default()
    };
    saves::system::store(&mut store, &system).unwrap();
    let mut engine = Engine::new(exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = Mode::Play;
    let literata = include_bytes!("../../glyph/fonts/Literata-24.ttf").as_slice();
    engine.run.fonts = Some(scene::story::Fonts::new(literata, Arc::new([])).unwrap());
    engine.load_system(&mut store).unwrap();
    engine.set_config("SkipMode", "read".to_owned());
    engine.set_config("SkipSpeedHigh", "TRUE".to_owned());
    engine
}

fn step(engine: &mut Engine<'_>, pictures: &mut Slow) {
    engine.step(&mut Ignore, pictures).unwrap();
    pictures.frame += 1;
}

/// What a page stands as: its messages, its screen, its reveal, the backlog's entries and the save's reveal.
#[derive(Debug, PartialEq)]
struct Stands {
    page: Vec<u32>,
    screen: Option<std::ops::Range<usize>>,
    reveal: (usize, usize),
    filed: usize,
    save: Option<[u32; 2]>,
    choice: bool,
}

fn stands(engine: &Engine<'_>) -> Stands {
    let reveal = engine.reveal();
    Stands {
        page: engine.shown().messages,
        screen: engine.screen(),
        reveal: (reveal.from, reveal.to),
        filed: engine.run.backlog.entries().count(),
        save: engine.save().ok().map(|save| save.reveal),
        choice: engine.choice().is_some(),
    }
}

/// How page `page` stands when the reader turns to it: on its first screen, shown whole.
fn read_to(exec: &Exec, page: u32) -> Stands {
    let mut engine = boot(exec, 0);
    let mut pictures = Slow::new(0);
    for _ in 0..4000 {
        step(&mut engine, &mut pictures);
        if engine.page == [page] {
            // The choice's options are in and a save is taken.
            for _ in 0..600 {
                step(&mut engine, &mut pictures);
            }
            return stands(&engine);
        }
        engine.input(Input::Confirm, &mut Ignore).unwrap();
    }
    panic!("page {page} never came");
}

/// Skips with the button held `held` frames from page 0, then waits.
fn skip<'a>(exec: &'a Exec, read: u32, held: usize, delay: u64) -> (Engine<'a>, Slow) {
    let mut engine = boot(exec, read);
    let mut pictures = Slow::new(delay);
    for _ in 0..30 {
        step(&mut engine, &mut pictures);
    }
    engine.skip.held = true;
    for _ in 0..held {
        step(&mut engine, &mut pictures);
    }
    engine.skip.held = false;
    engine.skip.on &= engine.choice().is_some();
    for _ in 0..300 {
        step(&mut engine, &mut pictures);
    }
    (engine, pictures)
}

#[test]
fn a_high_skip_splits_only_the_pages_it_shows() {
    let exec = exec(|_| {});
    let work = |engine: &Engine<'_>| engine.run.fonts.as_ref().unwrap().work.layouts;
    let mut engine = boot(&exec, PAGES);
    let mut pictures = Slow::new(0);
    let before = work(&engine);
    while engine.page != [0] {
        step(&mut engine, &mut pictures);
    }
    let a_page = work(&engine) - before;
    assert!(a_page > 0, "page 0 was split");
    for _ in 0..30 {
        step(&mut engine, &mut pictures);
    }
    // Its first page's pictures never come, so none of the pages it passes shows.
    pictures.delay = 1000;
    engine.skip.held = true;
    let before = work(&engine);
    for _ in 0..3 {
        step(&mut engine, &mut pictures);
    }
    assert!(engine.page.last().is_some_and(|&page| page >= 16));
    assert_eq!(work(&engine), before, "a page none sees is split");

    let mut engine = boot(&exec, PAGES);
    let mut pictures = Slow::new(0);
    for _ in 0..30 {
        step(&mut engine, &mut pictures);
    }
    engine.skip.held = true;
    let before = work(&engine);
    for _ in 0..3 {
        step(&mut engine, &mut pictures);
    }
    let split = (work(&engine) - before) / a_page;
    assert!(split <= 2 * 3, "{split} pages split in 3 frames");
}

#[test]
fn a_skip_let_go_stands_on_the_pages_first_screen() {
    let exec = exec(|_| {});
    for (held, delay) in [(1, 0), (2, 0), (1, 6), (2, 6), (2, 40)] {
        let (engine, _) = skip(&exec, PAGES, held, delay);
        let page = engine.page[0];
        assert!(page > 0, "the skip turned pages");
        let stood = stands(&engine);
        assert_eq!(
            stood,
            read_to(&exec, page),
            "held {held}, pictures {delay} late"
        );
        assert!(stood.save.unwrap()[0] < stood.save.unwrap()[1]);
    }
}

/// The page goes on from its first screen: a press shows the second, the next one turns the page and marks it read.
#[test]
fn an_unread_page_stops_a_skip_on_its_first_screen() {
    let exec = exec(|_| {});
    for delay in [0, 6] {
        let (mut engine, mut pictures) = skip(&exec, STOP - 1, 50, delay);
        let stood = stands(&engine);
        assert_eq!(stood, read_to(&exec, STOP), "pictures {delay} late");
        let first = stood.screen.unwrap();
        assert_eq!(engine.read_mark(), Some(STOP - 1));
        let press = |engine: &mut Engine<'_>, pictures: &mut Slow| {
            engine.input(Input::Confirm, &mut Ignore).unwrap();
            for _ in 0..300 {
                step(engine, pictures);
            }
        };
        press(&mut engine, &mut pictures);
        assert_eq!(engine.screen().unwrap().start, first.end);
        assert_eq!(engine.page, [STOP]);
        assert_eq!(engine.read_mark(), Some(STOP - 1));
        press(&mut engine, &mut pictures);
        assert_eq!(engine.page, [STOP + 1]);
        assert_eq!(engine.read_mark(), Some(STOP));
    }
}

#[test]
fn a_choice_over_a_page_stops_a_skip_on_its_first_screen() {
    let exec = exec(|script| {
        script.choice(&[("a", true)]);
    });
    for delay in [0, 6] {
        let (engine, _) = skip(&exec, PAGES, 50, delay);
        let stood = stands(&engine);
        assert!(stood.choice, "the skip stops at the choice");
        assert!(stood.save.is_some());
        assert_eq!(stood, read_to(&exec, STOP), "pictures {delay} late");
    }
}

#[test]
fn an_unread_film_over_a_page_stops_a_skip_on_its_first_screen() {
    let exec = exec(|script| {
        script.film("film");
    });
    for delay in [0, 6] {
        let mut engine = boot(&exec, STOP - 1);
        let mut pictures = Slow::new(delay);
        for _ in 0..30 {
            step(&mut engine, &mut pictures);
        }
        engine.skip.held = true;
        let first = read_to(&exec, STOP - 1).screen;
        let mut shown = 0;
        for _ in 0..200 {
            step(&mut engine, &mut pictures);
            // The page's message joins it a while before its `_ms_out`.
            if engine.shown().messages == [STOP] && engine.reveal().to > 0 {
                shown += 1;
                assert_eq!(engine.screen(), first);
                assert_eq!(engine.reveal().to, first.as_ref().unwrap().end);
            }
        }
        assert!(shown >= 8, "the film plays over the page: {shown} frames");
    }
}
