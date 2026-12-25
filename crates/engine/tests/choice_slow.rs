//! A choice whose pictures take frames to load, reached every way a player reaches one: its options show whole, plates
//! and text from one frame, over the scene the choice belongs to and never over one a skip kept, nor under its window.

use std::collections::BTreeMap;

use engine::{Engine, Input, MaskError, Mode, Pictures};
use format::exec::Exec;
use gfx::TextureId;
use scene::{Content, Layer, Tile, Tween};
use test_script::Script;
use trace::{Event, Sink};

const PAGES: u32 = 24;
const OPTIONS: usize = 2;
const DELAY: u64 = 6;
const PLATE: u32 = 90_000;
const WINDOW: u32 = 80_000;
/// The picture the choice stands over, or the film before it.
const SCENE: u32 = 1 + PAGES;
const FILM: u32 = 70_000;

const SELECT: &str = "<svg width='749px' height='58px'><g transform='scale(0.8)'><defs>\
    <ui:richtext id='plain' x='2' y='10' width='931' height='69' fontsize='24' color='white'>a</ui:richtext>\
    <ui:richtext id='lit' x='2' y='10' width='931' height='69' fontsize='24' color='red'>b</ui:richtext></defs>\
    <g id='off'><image x='0' y='8' width='936' height='72' xlink:href='./normal.png'/><use xlink:href='#plain'/></g>\
    <g id='focused'><image x='0' y='8' width='936' height='72' xlink:href='./normal.png'/>\
    <image x='0' y='8' width='936' height='72' xlink:href='./focus.png'/><use xlink:href='#lit'/></g>\
    <ui:button tabstop='true' id='button' x='2' y='10' width='931' height='69' off='#off' off_focus='#focused'/>\
    </g></svg>";
const YES_NO: &str = "<svg width='640px' height='360px'><g transform='scale(0.8)'>\
    <ui:button tabstop='true' id='yes_btn' x='325' y='295' width='310' height='69'/>\
    <ui:button tabstop='true' id='no_btn' x='647' y='295' width='310' height='69'/></g></svg>";
const FRAME: &str = "<svg width='1024px' height='200px'>\
    <image id='frame' x='0' y='0' width='1024' height='200' xlink:href='./window.png'/></svg>";

struct Ignore;

impl Sink for Ignore {
    fn event(&mut self, _: &Event<'_>) {}
}

/// Pictures that come in one after another, each `delay` frames after the one before, as from the Vita's one worker.
struct Slow {
    delay: u64,
    frame: u64,
    due: BTreeMap<String, u64>,
}

impl Slow {
    const fn new(delay: u64) -> Self {
        Self {
            delay,
            frame: 0,
            due: BTreeMap::new(),
        }
    }

    fn comes(&mut self, name: &str) -> bool {
        let last = self.due.values().copied().max().unwrap_or(0);
        let due = last.max(self.frame) + self.delay;
        self.frame >= *self.due.entry(name.to_owned()).or_insert(due)
    }

    fn get(&mut self, name: &str, texture: u32) -> Option<Layer> {
        self.comes(name).then(|| Layer {
            content: Content::Picture(vec![Tile {
                texture: TextureId(texture),
                x: 0,
                y: 0,
                width: 100,
                height: 100,
                shown: [100, 100],
                border: 0,
            }]),
            scale: [0.01; 2],
            turn: 0.0,
            offset: [0.0; 2],
            opacity: Tween::constant(1.0),
            blend: gfx::Blend::Alpha,
            filter: None,
            standard: None,
        })
    }
}

impl Pictures for Slow {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        if name.starts_with('m') {
            return Ok(self.get(name, FILM));
        }
        let page: u32 = name[1..].parse().map_err(|_| format!("picture {name}"))?;
        Ok(self.get(name, 1 + page))
    }

    fn mask(&mut self, _: &str) -> Result<Option<scene::Mask>, MaskError> {
        Err(MaskError::Absent)
    }

    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        let text = match path {
            engine::choice_screen::SVG => SELECT,
            engine::yes_no::SVG => YES_NO,
            _ if path.starts_with("screen/messageframe/") => FRAME,
            _ => return Err(format!("no screen {path}")),
        };
        Ok(self.comes(path).then(|| text.to_owned()))
    }

    fn screen_picture(&mut self, path: &str) -> Result<Option<Layer>, String> {
        let texture = match path {
            "screen/select/normal.dzi" => PLATE,
            "screen/select/focus.dzi" => PLATE + 1,
            _ if path.starts_with("screen/messageframe/") => WINDOW,
            _ => return Err(format!("no screen picture {path}")),
        };
        Ok(self.get(path, texture))
    }
}

/// [`PAGES`] pages, each on its own background, then a choice on one more, whose `<cg>` hides the window.
/// With `film`, a film the skip passes comes between.
fn exec(film: bool) -> Exec {
    let mut script = Script::behind(|main| {
        main.send(157, 0, 0);
    });
    script.label(test_script::STORY);
    for page in 0..PAGES {
        script.tag(&format!("<cg src='p{page}' time='0'>"));
        script.page(page);
    }
    script.tag(&format!("<cg src='p{PAGES}' time='0'>"));
    if film {
        script.film("m1");
    }
    script.choice(&[("a", true), ("b", true)]);
    script.build()
}

fn textures(layers: &[Layer]) -> Vec<u32> {
    layers
        .iter()
        .filter_map(|layer| match &layer.content {
            Content::Picture(tiles) => tiles.first().map(|tile| tile.texture.0),
            _ => None,
        })
        .collect()
}

/// Steps `engine` to a choice that has stood `after` frames, checking each frame drawn, and returns how many frames the
/// open choice waited for its options.
fn to_choice(
    engine: &mut Engine<'_>,
    pictures: &mut Slow,
    scene: u32,
    mut hands: impl FnMut(&mut Engine<'_>),
) -> u64 {
    let mut waited = 0;
    let mut stood = 0;
    while stood < 20 {
        assert!(engine.frame < 4_000, "the choice shows");
        hands(engine);
        engine.step(&mut Ignore, pictures).unwrap();
        pictures.frame += 1;
        engine.audio.clear();
        let texts = engine.choice_screen.texts.len();
        let staged = textures(&engine.scene.layers[..engine.scene.staged]);
        let drawn = textures(&engine.scene.layers[engine.scene.staged..]);
        let plates = drawn.iter().filter(|&&texture| texture == PLATE).count();
        assert_eq!(plates, texts, "frame {}: a plate a text", engine.frame);
        if texts == 0 {
            waited += u64::from(engine.choice().is_some());
            continue;
        }
        assert_eq!(texts, OPTIONS);
        assert_eq!(
            staged,
            [scene],
            "frame {}: the choice's scene",
            engine.frame
        );
        stood += 1;
        // The window's 300 ms fade out, landing two passes late, has run by then.
        if stood > 12 {
            assert!(engine.scene.window.is_empty(), "frame {}", engine.frame);
        }
    }
    waited
}

fn boot(exec: &Exec) -> Engine<'_> {
    let mut engine = Engine::new(exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = Mode::Play;
    engine.set_config("SkipMode", "all".to_owned());
    engine
}

/// Reads on with a press every `every` frames.
fn read(every: u64) -> impl FnMut(&mut Engine<'_>) {
    move |engine| {
        if engine.choice().is_none() && engine.frame.is_multiple_of(every) {
            engine.input(Input::Confirm, &mut Ignore).unwrap();
        }
    }
}

#[test]
fn a_choice_read_to_shows_whole_over_its_own_scene() {
    let exec = exec(false);
    to_choice(&mut boot(&exec), &mut Slow::new(DELAY), SCENE, read(9));
}

#[test]
fn a_choice_a_skip_runs_into_shows_whole_over_its_own_scene() {
    let exec = exec(false);
    for high in ["FALSE", "TRUE"] {
        for (held, from) in [(true, 0), (true, 40), (false, 40), (false, 95)] {
            let mut engine = boot(&exec);
            engine.set_config("SkipSpeedHigh", high.to_owned());
            let mut on = read(9);
            let waited = to_choice(&mut engine, &mut Slow::new(DELAY), SCENE, |engine| {
                if engine.frame < from {
                    on(engine);
                }
                // Let go at once, the press leaves the skip on.
                engine.skip.held = engine.frame >= from && (held || engine.frame == from);
            });
            assert!(waited > 0, "high {high}, held {held}: the scene loads");
        }
    }
}

/// The film's last picture stays up behind the choice, so it loads though the skip passed it.
#[test]
fn a_choice_right_after_a_film_a_skip_passed_shows() {
    let exec = exec(true);
    for high in ["FALSE", "TRUE"] {
        let mut engine = boot(&exec);
        engine.set_config("SkipSpeedHigh", high.to_owned());
        engine.skip.held = true;
        to_choice(&mut engine, &mut Slow::new(DELAY), FILM, |_| {});
    }
}

#[test]
fn a_choice_the_jump_ends_at_shows_whole_over_its_own_scene() {
    let exec = exec(false);
    let mut store = saves::slot::Memory::default();
    let mut engine = boot(&exec);
    engine.load_system(&mut store).unwrap();
    engine.set_config("SkipMode", "all".to_owned());
    to_choice(&mut engine, &mut Slow::new(0), SCENE, read(9));
    engine.store_system(&mut store).unwrap();

    let mut engine = boot(&exec);
    engine.load_system(&mut store).unwrap();
    engine.set_config("SkipMode", "auto".to_owned());
    let mut asked = false;
    to_choice(&mut engine, &mut Slow::new(DELAY), SCENE, |engine| {
        if engine.yes_no.is_some() && engine.frame.is_multiple_of(30) {
            asked = true;
            engine.input(Input::Confirm, &mut Ignore).unwrap();
        }
    });
    assert!(asked, "auto asks to jump");
}

#[test]
fn a_choice_a_load_stands_on_shows_whole_over_its_own_scene() {
    let exec = exec(false);
    let mut engine = boot(&exec);
    to_choice(&mut engine, &mut Slow::new(0), SCENE, read(9));
    let save = engine.save().unwrap();
    for held in [false, true] {
        let mut loaded = boot(&exec);
        let mut pictures = Slow::new(DELAY);
        loaded.load(save.clone(), &mut pictures).unwrap();
        to_choice(&mut loaded, &mut pictures, SCENE, |engine| {
            engine.skip.held = held;
        });
    }
}

/// A press before the options show is lost, as one before the PC's first frame with them is: a page not yet up holds
/// its press, but a choice has no option the player could have aimed at.
#[test]
fn a_press_before_the_options_show_picks_nothing() {
    let exec = exec(false);
    let mut engine = boot(&exec);
    engine.set_config("SkipSpeedHigh", "TRUE".to_owned());
    to_choice(&mut engine, &mut Slow::new(DELAY), SCENE, |engine| {
        engine.skip.held = engine.choice().is_none();
        if engine.choice().is_some() && engine.choice_screen.texts.is_empty() {
            engine.input(Input::Forward, &mut Ignore).unwrap();
            engine.input(Input::Confirm, &mut Ignore).unwrap();
            let [x, y] = [480.0, 300.0];
            engine.input(Input::Tap { x, y }, &mut Ignore).unwrap();
        }
    });
    assert_eq!(engine.choice().map(<[u32]>::len), Some(OPTIONS));
    assert_eq!(engine.choice_focus, None);
}
