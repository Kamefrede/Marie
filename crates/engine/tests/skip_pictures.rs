//! A skip asks only for the pictures of the page a frame ends on: one a later command of the same frame replaces is
//! never loaded, and what a save, the gallery and the read marks keep is what a run with every picture in keeps.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use engine::{Engine, Input, MaskError, Mode, Pictures, extra};
use format::exec::{Exec, Function, Label};
use gfx::TextureId;
use scene::{Content, Layer, Tile, Tween};
use trace::{Event, Sink};

const SEND_MESSAGE: u8 = 0;
const TAG: u8 = 1;
const GET_RESULT: u8 = 2;
const PAGES: u32 = 24;
const ENABLED: u32 = 0x1_0000;

/// The box the jump asks with: `mb_yesno.svg`'s two buttons, as `read_marks.rs` has them.
const YES_NO_SVG: &str = "<svg width='640px' height='360px'><g transform='scale(0.8)'>
    <image id='frame' x='0' y='0' width='1280' height='720' xlink:href='./frame.png'/>
    <ui:button tabstop='true' id='yes_btn' x='325' y='295' width='310' height='69' off='#yes'/>
    <ui:button tabstop='true' id='no_btn' x='647' y='295' width='310' height='69' off='#no'/>
    <image id='yes' x='324' y='292' width='312' height='72' xlink:href='./yes_n.png'/>
    <image id='no' x='644' y='292' width='316' height='72' xlink:href='./no_n.png'/>
    </g></svg>";

struct Ignore;

impl Sink for Ignore {
    fn event(&mut self, _: &Event<'_>) {}
}

/// Pictures that come in `delay` frames after they are asked for, each with its own texture.
struct Slow {
    delay: usize,
    frame: usize,
    /// The frame each was first asked for on.
    asks: BTreeMap<String, usize>,
    /// Those the script asked for itself, not a lookahead.
    waited: BTreeSet<String>,
    pinning: bool,
}

impl Slow {
    const fn new(delay: usize) -> Self {
        Self {
            delay,
            frame: 0,
            asks: BTreeMap::new(),
            waited: BTreeSet::new(),
            pinning: false,
        }
    }

    fn get(&mut self, name: &str) -> Option<Layer> {
        if !self.pinning {
            self.waited.insert(name.to_owned());
        }
        let asked = *self.asks.entry(name.to_owned()).or_insert(self.frame);
        if self.frame < asked + self.delay {
            return None;
        }
        // A picture's id is its name's number, so two runs draw the same ids.
        let number: String = name.chars().filter(char::is_ascii_digit).collect();
        let kind = u32::from(name.as_bytes()[0]) * 1000;
        let texture = kind + number.parse::<u32>().unwrap();
        let tile = Tile {
            texture: TextureId(texture),
            x: 0,
            y: 0,
            width: 100,
            height: 100,
            shown: [100, 100],
            border: 0,
        };
        Some(Layer {
            content: if name.starts_with('m') {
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
            offset: [10.0, 20.0],
            opacity: Tween::constant(1.0),
            blend: gfx::Blend::Alpha,
            filter: None,
            standard: None,
        })
    }
}

impl Pictures for Slow {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        Ok(self.get(name))
    }

    fn mask(&mut self, _: &str) -> Result<Option<scene::Mask>, MaskError> {
        Err(MaskError::Absent)
    }

    fn chara(&mut self, name: &str, dress: &str, face: &str) -> Result<Option<Layer>, String> {
        assert!(!dress.is_empty(), "{name} {face} asked for undressed");
        Ok(self.get(&format!("{name}{face}")))
    }

    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        if path == engine::yes_no::SVG {
            Ok(Some(YES_NO_SVG.to_owned()))
        } else {
            Err(format!("screen {path}: not drawn on this platform yet"))
        }
    }

    fn look_ahead(&mut self, on: bool) {
        self.pinning = on;
    }
}

fn call(code: &mut Vec<u8>, function: u8, args: &[u32]) {
    for arg in args.iter().rev() {
        code.push(0x0D);
        code.extend(arg.to_le_bytes());
    }
    code.extend([0x04, function, u8::try_from(args.len()).unwrap(), 0x0E]);
}

/// The tags before page `page`: a background every fourth, a face and a layer each, a second character come and gone,
/// a layer cleared.
fn tags(page: u32) -> Vec<String> {
    let mut tags = Vec::new();
    if page.is_multiple_of(4) {
        tags.push(format!("<cg src='p{page}' time='0'>"));
    }
    tags.push(format!("<char na='a' dr='d' ex='{page}' pl='l' tm='0'>"));
    tags.push(format!("<layer id='s' src='s{page}' position='{page},9'>"));
    match page % 4 {
        1 => tags.push(format!("<char na='b' dr='d' ex='{page}' pl='r' tm='0'>")),
        2 => tags.push("<charclear na='b'>".to_owned()),
        3 => tags.push("<layerclear id='s'>".to_owned()),
        _ => {}
    }
    tags
}

fn exec() -> Exec {
    script(false)
}

fn text(data: &mut Vec<u8>, text: &str) -> u32 {
    let offset = u32::try_from(data.len()).unwrap();
    data.extend(text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
    vm::DATA_BASE + offset
}

/// What `mixed` puts before page `page`: a label every eight, a script flag, a masked and a blocked `<cg>`, the filters
/// of the picture and the characters, a camera and a movie.
fn mix(page: u32, code: &mut Vec<u8>, data: &mut Vec<u8>) {
    if page > 0 && page.is_multiple_of(8) {
        let name = text(data, &format!("part{}", page / 8));
        call(code, SEND_MESSAGE, &[0, 250, 0, name]);
    }
    code.push(0x0D);
    code.extend((page + 1).to_le_bytes());
    code.push(0x0D);
    code.extend((4 * (page % 3)).to_le_bytes());
    code.extend([0x07, 0x0E]);
    let filter = |on: bool| if on { "inv 100" } else { "" };
    let mut tag = |text: &str| {
        let offset = u16::try_from(data.len()).unwrap();
        data.extend(text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
        code.push(0x0A);
        code.extend(offset.to_le_bytes());
        code.extend([0x04, TAG, 1, 0x0E]);
    };
    match page % 8 {
        1 => tag(&format!("<cg src='q{page}' mask='m' time='500ms'>")),
        3 => {
            tag("<imgblk>");
            tag(&format!("<cg src='q{page}' time='500ms'>"));
            tag("</imgblk>");
        }
        // A layer come and gone within one skipped frame, its fade and wait between.
        4 => {
            tag(&format!("<layer id='f' src='f{page}' opacity='0'>"));
            tag("<layer id='f' opacity='100' time='300ms'>");
            tag("<layerwait>");
            tag("<layerclear id='f'>");
        }
        5 => tag("<layercamera zoom='2' time='0'>"),
        6 => tag("<layercamera zoom='1' time='0'>"),
        _ => {}
    }
    match page % 8 {
        2 | 4 => {
            let set = text(data, filter(page % 8 == 2));
            call(code, SEND_MESSAGE, &[0, 190, 0, set]);
        }
        5 | 7 => {
            let set = text(data, filter(page % 8 == 5));
            call(code, SEND_MESSAGE, &[0, 191, 0, set]);
        }
        _ => {}
    }
    if page == 13 {
        let movie = text(data, "m1");
        call(code, SEND_MESSAGE, &[0, 240, 0, movie]);
    }
}

/// [`PAGES`] pages behind [`tags`], and [`mix`] when `mixed`, then a choice.
fn script(mixed: bool) -> Exec {
    paged(PAGES, |page, code, data, labels| {
        if mixed {
            if page > 0 && page.is_multiple_of(8) {
                labels.push(Label {
                    name: format!("part{}", page / 8),
                    offset: u32::try_from(code.len()).unwrap(),
                });
            }
            mix(page, code, data);
        }
        for tag in tags(page) {
            let tag = text(data, &tag);
            call(code, TAG, &[tag]);
        }
    })
}

/// `pages` pages, each behind what `before` puts there, then a choice.
fn paged(pages: u32, before: impl Fn(u32, &mut Vec<u8>, &mut Vec<u8>, &mut Vec<Label>)) -> Exec {
    let mut data: Vec<u8> = "main\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut code = Vec::new();
    call(&mut code, SEND_MESSAGE, &[0, 250, 0, vm::DATA_BASE]);
    let mut labels = vec![Label {
        name: "main".into(),
        offset: 0,
    }];
    for page in 0..pages {
        before(page, &mut code, &mut data, &mut labels);
        call(&mut code, SEND_MESSAGE, &[0, 224, 0, page]);
        call(&mut code, SEND_MESSAGE, &[0, 223]);
        call(&mut code, SEND_MESSAGE, &[0, 221]);
        if page + 1 < pages {
            call(&mut code, SEND_MESSAGE, &[0, 222]);
        }
    }
    call(&mut code, SEND_MESSAGE, &[0, 115]);
    call(&mut code, SEND_MESSAGE, &[0, 116, ENABLED]);
    call(&mut code, SEND_MESSAGE, &[0, 117]);
    call(&mut code, GET_RESULT, &[]);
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
            function("FrameLayer_SendMessage", SEND_MESSAGE),
            function("tag", TAG),
            function("System_GetResult", GET_RESULT),
        ],
        labels,
        data,
        code,
        message_index: Vec::new(),
        messages: Vec::new(),
    }
}

fn boot<'a>(exec: &'a Exec, store: &mut saves::slot::Memory) -> Engine<'a> {
    let mut engine = Engine::new(exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = Mode::Play;
    let rows = (0..PAGES).fold("\u{feff}".to_owned(), |mut rows, page| {
        writeln!(rows, "cg,p{page},s{page},,").unwrap();
        rows
    });
    engine.run.gallery = extra::Gallery::new(&rows, "");
    engine.load_system(store).unwrap();
    engine
}

/// What a skip to the choice leaves.
struct Skipped {
    frames: usize,
    drawn: BTreeSet<u32>,
    save: Vec<u8>,
    system: Vec<u8>,
    asked: BTreeSet<String>,
    waited: BTreeSet<String>,
    store: saves::slot::Memory,
}

/// Steps to the choice with its page whole.
fn finish(mut engine: Engine<'_>, mut pictures: Slow, mut store: saves::slot::Memory) -> Skipped {
    let mut frames = 0;
    let mut save = loop {
        engine.step(&mut Ignore, &mut pictures).unwrap();
        frames += 1;
        pictures.frame = frames;
        assert!(
            frames < 2000,
            "no choice: {:?} box {} missing {:?}",
            engine.page,
            engine.yes_no.is_some(),
            engine.run.missing
        );
        if engine.choice().is_some()
            && let Ok(save) = engine.save()
        {
            break save;
        }
    };
    for _ in 0..40 {
        pictures.frame += 1;
        engine.step(&mut Ignore, &mut pictures).unwrap();
    }
    // The clock counts the frames the loads took; nothing else may differ.
    save.frame = 0;
    for (_, start) in &mut save.scene {
        *start = 0;
    }
    engine.store_system(&mut store).unwrap();
    let saves::system::Found::Read(system) = saves::system::load(&mut store).unwrap() else {
        panic!("no system file");
    };
    // The screens' own pictures are not this test's.
    let screens = |error: &str| {
        error.ends_with("not drawn on this platform yet") || error.contains("no prompt row")
    };
    assert!(engine.run.missing.iter().all(|(_, error)| screens(error)));
    Skipped {
        frames,
        drawn: engine
            .scene
            .layers
            .iter()
            .flat_map(Layer::tiles)
            .map(|tile| tile.texture.0)
            .collect(),
        save: save.to_bytes().unwrap(),
        system: system.to_bytes(),
        waited: pictures.waited,
        asked: pictures.asks.keys().cloned().collect(),
        store,
    }
}

fn skip(exec: &Exec, high: &str, delay: usize) -> Skipped {
    let mut store = saves::slot::Memory::default();
    let mut engine = boot(exec, &mut store);
    engine.set_config("SkipMode", "all".to_owned());
    engine.set_config("SkipSpeedHigh", high.to_owned());
    engine.skip.held = true;
    finish(engine, Slow::new(delay), store)
}

fn assert_same(slow: &Skipped, whole: &Skipped) {
    assert_eq!(slow.drawn, whole.drawn);
    assert_eq!(slow.save, whole.save, "the saves");
    assert_eq!(slow.system, whole.system, "the system files");
}

#[test]
fn a_high_skip_asks_only_for_the_pictures_its_frames_end_on() {
    let exec = exec();
    let whole = skip(&exec, "TRUE", 0);
    let slow = skip(&exec, "TRUE", 6);
    assert_same(&slow, &whole);
    let last = PAGES - 1;
    assert!(slow.asked.contains(&format!("a{last}")), "{:?}", slow.asked);
    assert!(slow.asked.len() <= 16, "{:?}", slow.asked);
    assert!(slow.frames < 60, "{} frames", slow.frames);
}

#[test]
fn a_normal_skip_keeps_the_same_saves_with_slow_pictures() {
    let exec = exec();
    let whole = skip(&exec, "FALSE", 0);
    let slow = skip(&exec, "FALSE", 6);
    assert_same(&slow, &whole);
    assert!(!slow.waited.contains("s23"), "cleared by its own page");
}

#[test]
fn the_jump_to_the_next_choice_asks_only_for_the_pictures_it_ends_on() {
    let exec = exec();
    let jump = |delay| {
        let mut store = skip(&exec, "TRUE", 0).store;
        let mut engine = boot(&exec, &mut store);
        engine.set_config("SkipMode", "auto".to_owned());
        engine.set_config("SkipSpeedHigh", "FALSE".to_owned());
        let mut pictures = Slow::new(0);
        while engine.yes_no.is_none() {
            engine.step(&mut Ignore, &mut pictures).unwrap();
            assert!(engine.frame < 60, "auto asks to jump");
        }
        for _ in 0..26 {
            engine.step(&mut Ignore, &mut pictures).unwrap();
        }
        engine.input(Input::Confirm, &mut Ignore).unwrap();
        finish(engine, Slow::new(delay), store)
    };
    let whole = jump(0);
    let slow = jump(6);
    assert_same(&slow, &whole);
    // The page behind the box asked for its own before the jump.
    let last = PAGES - 1;
    let ends_on = [format!("a{last}"), "p20".to_owned()];
    assert!(
        ends_on.iter().all(|name| slow.asked.contains(name)),
        "{:?}",
        slow.asked
    );
    assert!(slow.asked.len() <= 5, "{:?}", slow.asked);
}

/// Characters, layers, filters, masks, a block, a camera, a movie and script flags over three labels: at each stop and
/// at both speeds, a skip with slow loads leaves what one with instant loads does.
#[test]
fn a_skip_over_labels_with_everything_in_them_leaves_the_same_saves() {
    let exec = script(true);
    for high in ["TRUE", "FALSE"] {
        let whole = skip(&exec, high, 0);
        for delay in [1, 6, 11] {
            assert_same(&skip(&exec, high, delay), &whole);
        }
    }
}

/// A picture a skip passed and never showed is seen in the gallery, as on the PC, which shows each within its frame.
#[test]
fn a_picture_a_skip_passes_counts_as_seen() {
    let exec = exec();
    let skipped = skip(&exec, "TRUE", 6);
    assert!(!skipped.asked.contains("p8"), "{:?}", skipped.asked);
    let system = saves::system::System::from_bytes(&skipped.system).unwrap();
    assert!(
        system.seen.iter().any(|seen| seen.contains("p8")),
        "{:?}",
        system.seen
    );
}

/// What a frame shows: the story's textures and the page's messages.
type Drawn = (BTreeSet<u32>, Vec<u32>);

fn drawn(engine: &Engine<'_>) -> Drawn {
    let tiles = engine.scene.layers.iter().flat_map(Layer::tiles);
    (
        tiles.map(|tile| tile.texture.0).collect(),
        engine.shown().messages,
    )
}

/// Every page as it stands whole, read through with instant loads.
fn whole_pages(exec: &Exec) -> Vec<Drawn> {
    let mut engine = boot(exec, &mut saves::slot::Memory::default());
    let mut pictures = Slow::new(0);
    let mut pages: Vec<Drawn> = Vec::new();
    for _ in 0..4000 {
        engine.step(&mut Ignore, &mut pictures).unwrap();
        let (tiles, messages) = drawn(&engine);
        if !messages.is_empty() && engine.reveal().progress >= 1.0 {
            if pages.last().is_none_or(|(_, last)| *last != messages) {
                pages.push((tiles, messages));
            }
            engine.input(Input::Confirm, &mut Ignore).unwrap();
        }
        if engine.choice().is_some() {
            break;
        }
    }
    assert_eq!(pages.len(), PAGES as usize);
    pages
}

/// A high skip over pages read up to `read`, its button let go after `held` frames: the page the script stands on and
/// what shows, each frame.
fn fly(exec: &Exec, read: u32, held: usize, delay: usize) -> Vec<(Option<u32>, Drawn)> {
    let mut store = saves::slot::Memory::default();
    let system = saves::system::System {
        read: ["main", "part1", "part2"]
            .map(|label| (label.to_owned(), read))
            .to_vec(),
        ..Default::default()
    };
    saves::system::store(&mut store, &system).unwrap();
    let mut engine = boot(exec, &mut store);
    engine.set_config("SkipMode", "read".to_owned());
    engine.set_config("SkipSpeedHigh", "TRUE".to_owned());
    let mut pictures = Slow::new(delay);
    let mut frames = Vec::new();
    for frame in 0..30 + held.max(50) + 20 {
        // The first page stands whole before the skip starts.
        engine.skip.held = (30..30 + held).contains(&frame);
        pictures.frame = frame;
        engine.step(&mut Ignore, &mut pictures).unwrap();
        frames.push((engine.page.last().copied(), drawn(&engine)));
    }
    frames
}

#[test]
fn a_high_skip_runs_as_fast_with_slow_pictures_and_stops_on_a_whole_page() {
    let exec = exec();
    let pages = whole_pages(&exec);
    let stop = 17;
    let instant = fly(&exec, stop - 1, 50, 0);
    let slow = fly(&exec, stop - 1, 50, 6);
    // Up to the frame the stopping page's own pictures hold its message.
    let stops = instant.iter().position(|(page, _)| *page == Some(stop));
    let stops = stops.expect("the instant skip stops");
    let messages = |frames: &[(Option<u32>, Drawn)]| -> Vec<Option<u32>> {
        frames[30..stops].iter().map(|(page, _)| *page).collect()
    };
    assert_eq!(messages(&slow), messages(&instant));
    for (frame, (_, shows)) in slow.iter().enumerate().skip(30) {
        assert!(pages.contains(shows), "frame {frame} shows {shows:?}");
    }
    assert_eq!(slow.last().unwrap().1, pages[stop as usize]);
    let whole = slow
        .iter()
        .position(|(_, shows)| *shows == pages[stop as usize]);
    assert!(whole.unwrap() <= stops + 14, "{whole:?} after {stops}");
}

#[test]
fn a_high_skip_let_go_shows_the_page_it_stands_on_whole() {
    let exec = exec();
    let pages = whole_pages(&exec);
    let slow = fly(&exec, PAGES, 2, 6);
    for (frame, (_, shows)) in slow.iter().enumerate().skip(30) {
        assert!(pages.contains(shows), "frame {frame} shows {shows:?}");
    }
    let (page, shows) = slow.last().unwrap();
    assert_eq!(*shows, pages[page.unwrap() as usize]);
}

#[test]
fn a_high_skip_reaches_a_choice_with_its_page_whole() {
    let exec = exec();
    let pages = whole_pages(&exec);
    let slow = fly(&exec, PAGES, 50, 6);
    for (frame, (_, shows)) in slow.iter().enumerate().skip(30) {
        assert!(pages.contains(shows), "frame {frame} shows {shows:?}");
    }
    assert_eq!(slow.last().unwrap().1, pages[PAGES as usize - 1]);
}

/// The movie before page 13 shows alone once it is in, and no frame shows a page's new text over the pictures of another.
#[test]
fn a_high_skip_draws_nothing_half_around_filters_and_a_movie() {
    const MOVIE: u32 = 109_001;
    let exec = script(true);
    let pages = whole_pages(&exec);
    let slow = fly(&exec, PAGES, 50, 6);
    let mut movies = 0;
    for (frame, (_, shows)) in slow.iter().enumerate().skip(30) {
        let movie = shows.0.contains(&MOVIE);
        movies += usize::from(movie);
        assert!(
            movie || pages.contains(shows),
            "frame {frame} shows {shows:?}"
        );
    }
    assert!(movies > 0, "the movie shows");
    assert_eq!(slow.last().unwrap().1, pages[PAGES as usize - 1]);
}

/// A picture change on every page, loads of 6 frames: pages show whole one after another as their loads end, and the
/// page the skip is let go on shows last.
#[test]
fn a_long_high_skip_shows_one_whole_page_after_another() {
    shows_whole_pages("");
}

/// A wait between each page's two pictures ends every frame of the skip there, on no page.
#[test]
fn a_high_skip_whose_frames_end_between_two_pictures_shows_whole_pages() {
    shows_whole_pages("<layerwait>");
}

fn shows_whole_pages(between: &str) {
    const HELD: usize = 60;
    let exec = paged(600, |page, code, data, _| {
        for tag in [
            format!("<cg src='p{page}' time='0'>"),
            between.to_owned(),
            format!("<char na='a' dr='d' ex='{page}' pl='l' tm='0'>"),
        ]
        .iter()
        .filter(|tag| !tag.is_empty())
        {
            let tag = text(data, tag);
            call(code, TAG, &[tag]);
        }
    });
    let slow = fly(&exec, 600, HELD, 6);
    let mut scenes = BTreeSet::new();
    for (frame, (stands_on, (tiles, messages))) in slow.iter().enumerate().skip(30) {
        let [page] = messages[..] else {
            panic!("frame {frame} shows the messages {messages:?}");
        };
        assert_eq!(
            *tiles,
            BTreeSet::from([97_000 + page, 112_000 + page]),
            "frame {frame} shows page {page} half"
        );
        assert!(Some(page) <= *stands_on);
        if frame < 30 + HELD {
            scenes.insert(page);
        }
    }
    assert!(scenes.len() >= 8, "{scenes:?}");
    let let_go = slow[30 + HELD - 1].0;
    let mut after = slow[30 + HELD..]
        .iter()
        .map(|(_, (_, messages))| messages[0]);
    let last_flown = *scenes.last().unwrap();
    assert!(
        after
            .clone()
            .all(|page| page == last_flown || Some(page) == let_go),
        "a page landed after the stop"
    );
    assert_eq!(after.next_back(), let_go);
}

#[derive(Default)]
struct Fallbacks(Vec<String>);

impl Sink for Fallbacks {
    fn event(&mut self, event: &Event<'_>) {
        if let Event::Fallback { name, .. } = event {
            self.0.push((*name).to_owned());
        }
    }
}

/// A driver reads a `fallback` as a mask no archive holds: one a skip passed without asking for it is not that.
#[test]
fn a_mask_a_skip_passes_is_no_fallback() {
    let exec = paged(PAGES, |page, code, data, _| {
        let tag = text(
            data,
            &format!("<cg src='p{page}' mask='m{page}' time='300'>"),
        );
        call(code, TAG, &[tag]);
    });
    let mut store = saves::slot::Memory::default();
    let mut engine = boot(&exec, &mut store);
    engine.set_config("SkipMode", "all".to_owned());
    engine.set_config("SkipSpeedHigh", "TRUE".to_owned());
    engine.skip.held = true;
    let mut pictures = Slow::new(6);
    let mut fallbacks = Fallbacks::default();
    while engine.choice().is_none() {
        engine.step(&mut fallbacks, &mut pictures).unwrap();
        pictures.frame += 1;
        assert!(pictures.frame < 2000, "no choice");
    }
    let passed = (0..PAGES).filter(|page| !pictures.asks.contains_key(&format!("p{page}")));
    assert!(passed.clone().count() > 0);
    for page in passed {
        assert!(
            !fallbacks.0.contains(&format!("m{page}")),
            "{:?}",
            fallbacks.0
        );
    }
}

/// The soak's run-0015: a start at a label that sets no dress leaves a character undressed, and the lookahead asked for
/// its next picture in an empty dress ([`Slow`] refuses one).
#[test]
fn an_undressed_character_is_not_looked_ahead_for() {
    let exec = paged(PAGES, |page, code, data, _| {
        let tag = text(data, &format!("<char na='a' ex='{page}' pl='l' tm='0'>"));
        call(code, TAG, &[tag]);
    });
    let mut engine = boot(&exec, &mut saves::slot::Memory::default());
    let mut pictures = Slow::new(0);
    while engine.choice().is_none() {
        engine.step(&mut Ignore, &mut pictures).unwrap();
        pictures.frame += 1;
        engine.input(Input::Confirm, &mut Ignore).unwrap();
        assert!(pictures.frame < 4000, "no choice");
    }
    let undressed = |error: &str| error == "character a: no dress yet";
    let missing = engine.run.missing.iter();
    assert_eq!(
        missing.filter(|(_, error)| undressed(error)).count(),
        PAGES as usize
    );
}
