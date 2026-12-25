//! The backlog's record: each page's `_ms_clear` files one entry, the whole page with its speaker, and the page still
//! showing has none yet; the log holds the PC's 32 entries, travels in a save and empties at a label's start.

use engine::backlog::{CAP, Entry};
use engine::{Engine, MaskError, Pictures};
use format::exec::Exec;
use gfx::TextureId;
use saves::slot::{Kind, Memory, Slot, THUMB_HEIGHT, THUMB_WIDTH, Thumbnail};
use scene::Layer;
use test_script::Script;
use trace::{Event, Sink};

struct NoPictures;

impl Pictures for NoPictures {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        Err(format!("no picture {name}"))
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Err(MaskError::Failed(format!("no mask {name}")))
    }

    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        Err(format!("no screen {path}"))
    }
}

/// `config/backlog.svg`'s elements in their order and places, each picture a fill whose red is its place in [`SHADES`]:
/// nothing of the game's own. `loading` names a picture still on its way.
struct BacklogPictures {
    loading: Option<&'static str>,
}

/// The pictures in the PC's draw order (screens-15, f2505), red 1 up; red 0 is a black fill of the screen's own.
const SHADES: [&str; 7] = [
    "screen/config/frame.dzi",
    "screen/config/backlog_base1.dzi",
    "screen/config/backlog_base2.dzi",
    "screen/config/backlog_caption.dzi",
    "screen/config/bl_close_n.dzi",
    "screen/config/bl_close_o.dzi",
    "screen/config/knob_bl.dzi",
];

impl Pictures for BacklogPictures {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        Err(format!("no picture {name}"))
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Err(MaskError::Failed(format!("no mask {name}")))
    }

    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        if path != engine::backlog_screen::SVG {
            return Err(format!("no screen {path}"));
        }
        Ok(Some(
            "<svg width='640px' height='360px'><g transform='scale(0.8)'>
            <rect id='bg' x='0' y='0' width='1280' height='720' fill='black' opacity='1'/>
            <image x='76' y='16' width='1128' height='688' xlink:href='./backlog_base1.png'/>
            <image x='1156' y='96' width='20' height='576' xlink:href='./backlog_base2.png'/>
            <image x='112' y='48' width='144' height='28' xlink:href='./backlog_caption.png'/>
            <defs><image id='knob_bl' x='-10' y='-24' width='20' height='48' xlink:href='./knob_bl.png'/>
            <image id='bl_close_n' x='916' y='40' width='225' height='45' xlink:href='./bl_close_n.png'/>
            <image id='bl_close_o' x='916' y='40' width='225' height='45' xlink:href='./bl_close_o.png'/></defs>
            <g id='bl_close_normal'><use xlink:href='#bl_close_n'/></g>
            <g id='bl_close_over'><use xlink:href='#bl_close_n'/><use xlink:href='#bl_close_o'/></g>
            <ui:button tabstop='true' id='bl_close_btn' x='916' y='40' width='225' height='45' off='#bl_close_normal' off_over='#bl_close_over'/>
            </g></svg>"
                .to_owned(),
        ))
    }

    fn screen_picture(&mut self, path: &str) -> Result<Option<Layer>, String> {
        if self.loading.is_some_and(|loading| path.contains(loading)) {
            return Ok(None);
        }
        let shade = SHADES
            .iter()
            .position(|each| *each == path)
            .ok_or_else(|| format!("no picture {path}"))?;
        Ok(Some(Layer {
            content: scene::Content::Fill {
                colour: [u8::try_from(shade + 1).unwrap(), 0, 0, 255],
                rect: [0.0, 0.0, 1.0, 1.0],
            },
            scale: [1.0; 2],
            turn: 0.0,
            offset: [0.0; 2],
            opacity: scene::Tween::constant(1.0),
            blend: gfx::Blend::Alpha,
            filter: None,
            standard: None,
        }))
    }
}

struct Ignore;

impl Sink for Ignore {
    fn event(&mut self, _: &Event<'_>) {}
}

/// `pages` times: speaker `A`, voice `v`, message 0 (two letters, a click pause between) as a page of two segments.
fn exec(pages: usize) -> Exec {
    let mut script = Script::new();
    script.text("x\u{7}\u{6}y");
    for _ in 0..pages {
        script.speaker("A").voice("v").segments(0, 2);
    }
    script.build()
}

fn entries(engine: &Engine) -> Vec<Entry> {
    engine.run.backlog.entries().cloned().collect()
}

fn read_to_end(engine: &mut Engine) {
    for _ in 0..2000 {
        if engine.end.is_some() {
            return;
        }
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
        engine.input(engine::Input::Confirm, &mut Ignore).unwrap();
    }
    panic!("the script never ended");
}

/// reader-1: three PC runs opened the backlog at a page's first pause; each laid out one entry, the page before.
#[test]
fn a_page_files_one_entry_at_its_clear_with_its_speaker_and_voice() {
    let exec = exec(1);
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();

    engine.step(&mut Ignore, &mut NoPictures).unwrap();
    assert_eq!(entries(&engine), [], "the page showing is not in the log");

    read_to_end(&mut engine);
    let page = Entry {
        messages: vec![0],
        speaker: Some("A".into()),
        voices: vec!["v".into()],
        flags: 0,
    };
    assert_eq!(entries(&engine), [page]);
}

/// A page skip passes starts no voice, yet the log keeps it, so the backlog can replay it.
#[test]
fn a_skipped_page_files_the_same_entry_as_a_read_one() {
    let exec = exec(3);
    let mut read = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    read_to_end(&mut read);

    for high in ["TRUE", "FALSE"] {
        let mut skipped = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
        skipped.run.mode = engine::Mode::Play;
        skipped.set_config("SkipMode", "all".to_owned());
        skipped.set_config("SkipSpeedHigh", high.to_owned());
        skipped.skip.held = true;
        while skipped.end.is_none() {
            assert!(skipped.frame < 200, "the skip reaches the end");
            skipped.step(&mut Ignore, &mut NoPictures).unwrap();
        }
        assert_eq!(entries(&skipped), entries(&read), "SkipSpeedHigh {high}");
    }
}

#[test]
fn the_log_keeps_the_last_32_pages() {
    let exec = exec(40);
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();

    read_to_end(&mut engine);
    let log = entries(&engine);
    assert_eq!(log.len(), CAP);
    assert_eq!(
        log.last().map(|entry| entry.messages.as_slice()),
        Some([0].as_slice())
    );
}

/// Steps to the next point a save can be taken at: a key wait with its segment whole.
fn to_save_point(engine: &mut Engine<'_>) {
    for _ in 0..200 {
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
        if engine.save().is_ok() {
            return;
        }
    }
    panic!("no save point");
}

/// Past `waits` key waits to the save point after them.
fn past_waits(engine: &mut Engine<'_>, waits: usize) {
    for _ in 0..waits {
        engine.input(engine::Input::Confirm, &mut Ignore).unwrap();
        to_save_point(engine);
    }
}

fn store() -> Memory {
    Memory {
        frame: Some(Thumbnail(vec![
            0;
            usize::from(THUMB_WIDTH)
                * usize::from(THUMB_HEIGHT)
                * 4
        ])),
        ..Memory::default()
    }
}

/// backlog-10: the PC's reopen after a quick load (f4232) draws the open's 633 quads (f3112): the three waits' entries
/// gone, the restored segment once. Its quick save holds the log's entries (backlog-11).
#[test]
fn a_quick_load_gives_back_the_log_as_at_the_quick_save() {
    let exec = exec(4);
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = engine::Mode::Play;
    to_save_point(&mut engine);
    past_waits(&mut engine, 2);
    let saved = entries(&engine);
    assert_eq!(saved.len(), 1);
    let mut store = store();
    let quick = Slot {
        kind: Kind::Quick,
        number: 1,
    };
    engine.save_slot(&mut store, quick, String::new()).unwrap();

    past_waits(&mut engine, 3);
    assert_eq!(entries(&engine).len(), 2);
    engine.load_slot(&store, quick, &mut NoPictures).unwrap();
    assert_eq!(entries(&engine), saved);
    // Past the load's fade in, before which it takes no input.
    for _ in 0..30 {
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
    }
    assert_eq!(entries(&engine), saved, "the restore files nothing");

    past_waits(&mut engine, 2);
    assert_eq!(
        entries(&engine).len(),
        2,
        "the next page files at its clear"
    );
}

/// The PC's log comes back from its save after a restart too, so every slot holds it: the auto save and the ten
/// save slots alike.
#[test]
fn a_load_in_a_fresh_engine_shows_the_saved_log_from_every_slot_kind() {
    let exec = exec(3);
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = engine::Mode::Play;
    to_save_point(&mut engine);
    past_waits(&mut engine, 2);
    let saved = entries(&engine);
    let slots = [Kind::Auto, Kind::Quick]
        .map(|kind| Slot { kind, number: 1 })
        .into_iter()
        .chain((1..=10).map(Slot::save));
    let mut store = store();
    for slot in slots.clone() {
        engine.save_slot(&mut store, slot, String::new()).unwrap();
    }
    for slot in slots {
        let mut fresh = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
        assert_eq!(entries(&fresh), []);
        fresh.load_slot(&store, slot, &mut NoPictures).unwrap();
        assert_eq!(entries(&fresh), saved, "{slot:?}");
    }
}

#[test]
fn a_full_log_adds_its_entries_to_a_slot() {
    let exec = exec(40);
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = engine::Mode::Play;
    to_save_point(&mut engine);
    past_waits(&mut engine, 70);
    let full = engine.save().unwrap();
    assert_eq!(full.log.len(), CAP);
    let mut bare = full.clone();
    bare.log.clear();
    let added = full.to_bytes().unwrap().len() - bare.to_bytes().unwrap().len();
    println!("a full log of {CAP} one-message entries adds {added} bytes");
    let voices: usize = full.log.iter().map(|entry| entry.voices.len()).sum();
    assert_eq!(added, CAP * (4 + 4 + 1 + 4 + 1 + 4 + 1) + voices * (4 + 1));
}

#[test]
fn a_save_whose_log_names_a_message_outside_the_script_does_not_load() {
    let exec = exec(2);
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = engine::Mode::Play;
    to_save_point(&mut engine);
    past_waits(&mut engine, 2);
    let mut save = engine.save().unwrap();
    save.log[0].messages = vec![9];
    let error = engine.load(save, &mut NoPictures).unwrap_err();
    assert!(error.contains("message 9"), "{error}");
}

/// What a platform's frame does before the step while the backlog stands open without heights: each entry's text
/// from the exec, a height for each, handed back.
fn lay_out_backlog(engine: &mut Engine<'_>, exec: &Exec) -> Vec<scene::text::BacklogText> {
    let Some(entries) = engine.backlog_wanted() else {
        return Vec::new();
    };
    let texts: Vec<_> = entries
        .map(|entry| {
            scene::text::BacklogText::page(
                exec,
                &entry.messages,
                entry.speaker.as_deref(),
                entry.flags,
            )
            .unwrap()
        })
        .collect();
    engine.show_backlog(
        &vec![64.0; texts.len()],
        &vec![vec![[275.0, 12.0, 1129.0, 37.0]]; texts.len()],
        &vec![
            vec![scene::text::BacklogItem {
                lines: [0, 0],
                voice: Some(0),
            }];
            texts.len()
        ],
        0,
    );
    texts
}

/// At the second segment's page wait of [`exec`]'s second page, the first page filed.
fn at_second_wait(exec: &Exec) -> Engine<'_> {
    let mut engine = Engine::new(exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = engine::Mode::Play;
    for _ in 0..20 {
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
    }
    for _ in 0..3 {
        engine.input(engine::Input::Confirm, &mut Ignore).unwrap();
        for _ in 0..20 {
            engine.step(&mut Ignore, &mut NoPictures).unwrap();
        }
    }
    assert_eq!(entries(&engine).len(), 1);
    engine.audio.clear();
    engine
}

fn input(engine: &mut Engine<'_>, input: engine::Input) -> Vec<engine::Audio> {
    engine.input(input, &mut Ignore).unwrap();
    std::mem::take(&mut engine.audio)
}

#[test]
fn up_at_a_page_wait_opens_the_backlog_on_each_page_and_escape_closes_it() {
    let exec = exec(2);
    let mut engine = at_second_wait(&exec);
    assert!(
        input(&mut engine, engine::Input::Back).is_empty(),
        "the open is silent"
    );
    let texts = lay_out_backlog(&mut engine, &exec);
    let letters: Vec<usize> = texts
        .iter()
        .filter_map(|text| text.ranges.last().map(|range| range.letters[1]))
        .collect();
    assert_eq!(
        letters,
        [2],
        "the page filed whole, the page showing not yet"
    );
    assert_eq!(texts[0].name.as_deref(), Some("A"));
    assert!(engine.backlog_wanted().is_none(), "handed back once");
    assert!(matches!(
        engine.backlog_screen,
        Some(engine::backlog_screen::Open::Shown(_))
    ));

    let before = entries(&engine);
    let mut pictures = BacklogPictures { loading: None };
    step(&mut engine, &mut pictures, 10);
    input(&mut engine, engine::Input::Confirm);
    step(&mut engine, &mut pictures, 5);
    assert_eq!(entries(&engine), before, "the script waits under it");
    assert!(
        engine.menu.is_none(),
        "Escape is the backlog's, not the menu's"
    );

    assert_eq!(
        input(&mut engine, engine::Input::Cancel),
        [engine::Audio::System(engine::SystemSe::Cancel)]
    );
    step(&mut engine, &mut pictures, 10);
    assert!(engine.backlog_screen.is_none());
}

#[test]
fn the_backlog_takes_no_input_until_the_platform_hands_its_heights_back() {
    let exec = exec(2);
    let mut engine = at_second_wait(&exec);
    input(&mut engine, engine::Input::Back);
    assert!(
        input(&mut engine, engine::Input::Cancel).is_empty(),
        "Escape waits for the heights"
    );
    assert!(
        engine.backlog_wanted().is_some(),
        "still open, still wanting"
    );
}

/// The backlog's layers in the scene, from its black under all: each fill's red ([`SHADES`]' place, 0 for the screen's
/// own black), 99 for the entries, with each one's opacity.
fn backlog_layers(engine: &Engine<'_>) -> Vec<(u8, f32)> {
    let time = engine::frame_time(engine.frame);
    let layers = &engine.scene.layers;
    let Some(start) = layers.iter().position(
        |layer| matches!(layer.content, scene::Content::Fill { rect, .. } if rect[1] < 0.0),
    ) else {
        return Vec::new();
    };
    layers[start..]
        .iter()
        .filter_map(|layer| {
            let shade = match &layer.content {
                scene::Content::Fill { colour, .. } => colour[0],
                scene::Content::Backlog { .. } => 99,
                _ => return None,
            };
            Some((shade, layer.opacity.at(time)))
        })
        .collect()
}

fn step(engine: &mut Engine<'_>, pictures: &mut BacklogPictures, frames: usize) {
    for _ in 0..frames {
        engine.step(&mut Ignore, pictures).unwrap();
    }
}

/// Whether the scene's layers `layers` hold the backlog: its black under all.
fn holds_backlog(layers: &[Layer]) -> bool {
    layers
        .iter()
        .any(|layer| matches!(layer.content, scene::Content::Fill { rect, .. } if rect[1] < 0.0))
}

/// The scene's running overlap: whether it has a mask, its length, and whether the screen it captured held the backlog.
/// Where the sweep's first frame puts the page, and its alpha: the target of each pass with a page mark.
fn sweeps_page(engine: &Engine<'_>) -> (Vec<gfx::Target>, f32) {
    let captured = engine
        .scene
        .overlap
        .as_ref()
        .map_or(0, |overlap| overlap.captured);
    let (list, marks) = engine.scene.marked_frame(captured);
    let targets = marks
        .iter()
        .filter(|mark| mark.text == scene::Text::Page)
        .map(|mark| list.passes[mark.pass].target)
        .collect();
    (targets, engine.text_alpha())
}

fn overlap(engine: &Engine<'_>) -> Option<(bool, scene::Micros, bool)> {
    engine.scene.overlap.as_ref().map(|overlap| {
        (
            overlap.mask.is_some(),
            overlap.progress.duration,
            holds_backlog(&overlap.old),
        )
    })
}

#[test]
fn the_backlog_draws_whole_in_the_pcs_order_under_one_crossfade_in_and_one_out() {
    let exec = exec(2);
    let mut engine = at_second_wait(&exec);
    let mut pictures = BacklogPictures { loading: None };
    input(&mut engine, engine::Input::Back);
    lay_out_backlog(&mut engine, &exec);

    step(&mut engine, &mut pictures, 1);
    assert_eq!(
        backlog_layers(&engine),
        [],
        "the frame its pictures come in still shows the story"
    );
    step(&mut engine, &mut pictures, 1);
    assert_eq!(
        overlap(&engine),
        Some((false, 300_000, false)),
        "one plain 300 ms overlap from the story"
    );
    let (targets, alpha) = sweeps_page(&engine);
    assert!(
        matches!(targets[..], [gfx::Target::Capture(_)]),
        "the page goes away in the story's capture, none under the backlog: {targets:?}"
    );
    assert!(alpha > 0.99, "the page whole in the capture: {alpha}");
    let layers = backlog_layers(&engine);
    let order: Vec<u8> = layers.iter().map(|(shade, _)| *shade).collect();
    // Black under all, Config's frame, the black sheet, panel, track, caption, close, the selected entry's pink mark
    // (one line), the entries, the knob.
    assert_eq!(order, [0, 1, 0, 2, 3, 4, 5, 0xff, 99, 7]);
    assert!(
        layers.iter().all(|(_, alpha)| (alpha - 1.0).abs() < 1e-6),
        "the screen draws whole under the overlap: {layers:?}"
    );
    let story = engine.scene.layers.len() - order.len();
    assert_eq!(
        story, 1,
        "only the window's text layer: the story is the capture's"
    );
    let entries = engine
        .scene
        .layers
        .iter()
        .find_map(|layer| match &layer.content {
            scene::Content::Backlog { entries, shift } => Some((entries.clone(), *shift)),
            _ => None,
        });
    // The one entry at the view's top: 98 SVG px, 78.4 on the page, 75.5 on the display.
    assert_eq!(entries, Some((0..1, 78.4 * 960.0 / 1024.0 + 2.0)));
    assert!(
        input(&mut engine, engine::Input::Cancel).is_empty(),
        "no input under the open's crossfade"
    );

    step(&mut engine, &mut pictures, 10);
    assert!(engine.dialog_sweep.is_none(), "the open's sweep is over");
    assert_eq!(
        input(&mut engine, engine::Input::Cancel),
        [engine::Audio::System(engine::SystemSe::Cancel)]
    );
    assert!(engine.backlog_screen.is_none());
    step(&mut engine, &mut pictures, 1);
    assert_eq!(
        overlap(&engine),
        Some((false, 300_000, true)),
        "the close blends the backlog out over the story"
    );
    let (targets, alpha) = sweeps_page(&engine);
    assert!(
        matches!(targets[..], [gfx::Target::Display]),
        "the page comes in with the story, none in the backlog's capture: {targets:?}"
    );
    assert!(
        alpha > 0.99,
        "the page whole from the close's first frame: {alpha}"
    );
    assert_eq!(backlog_layers(&engine), []);
}

#[test]
fn a_backlog_still_loading_shows_nothing_and_takes_no_input() {
    let exec = exec(2);
    let mut engine = at_second_wait(&exec);
    let mut pictures = BacklogPictures {
        loading: Some("knob_bl"),
    };
    input(&mut engine, engine::Input::Back);
    lay_out_backlog(&mut engine, &exec);
    step(&mut engine, &mut pictures, 12);
    assert_eq!(backlog_layers(&engine), []);
    assert!(
        engine.dialog_sweep.is_none(),
        "no sweep before its pictures"
    );
    assert!(
        input(&mut engine, engine::Input::Cancel).is_empty(),
        "no input while loading"
    );

    pictures.loading = None;
    step(&mut engine, &mut pictures, 2);
    assert_eq!(overlap(&engine), Some((false, 300_000, false)));
}

/// [`exec`]'s thirteen pages read to the last page's first wait, the backlog open on its 12 entries, 64 SVG px each, and
/// its open's sweep over.
fn twelve_open(exec: &Exec) -> (Engine<'_>, BacklogPictures) {
    let mut engine = Engine::new(exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = engine::Mode::Play;
    for _ in 0..40 {
        for _ in 0..20 {
            engine.step(&mut Ignore, &mut NoPictures).unwrap();
        }
        if entries(&engine).len() == 12 {
            break;
        }
        engine.input(engine::Input::Confirm, &mut Ignore).unwrap();
    }
    assert_eq!(entries(&engine).len(), 12);
    let mut pictures = BacklogPictures { loading: None };
    input(&mut engine, engine::Input::Back);
    lay_out_backlog(&mut engine, exec);
    step(&mut engine, &mut pictures, 14);
    assert!(engine.dialog_sweep.is_none(), "the open's sweep is over");
    (engine, pictures)
}

/// The entries drawn: the first and one past the last.
fn view(engine: &Engine<'_>) -> Option<core::ops::Range<usize>> {
    engine
        .scene
        .layers
        .iter()
        .find_map(|layer| match &layer.content {
            scene::Content::Backlog { entries, .. } => Some(entries.clone()),
            _ => None,
        })
}

fn at(page: [f32; 2]) -> [f32; 2] {
    engine::dialog::to_display(page)
}

#[test]
fn l_r_the_track_and_the_knob_scroll_the_backlog_through_the_engine() {
    let exec = exec(13);
    let (mut engine, mut pictures) = twelve_open(&exec);
    // 12 entries of 51.2 page px in a 458.4 px view: at the end, 3 to 11 drawn, 8 of them whole.
    assert_eq!(view(&engine), Some(3..12));

    for _ in 0..11 {
        input(&mut engine, engine::Input::PagePrev);
    }
    step(&mut engine, &mut pictures, 1);
    // Scrolled to its first line's top, inside the entry: entry 9's top comes into the view.
    assert_eq!(
        view(&engine),
        Some(0..10),
        "L selects the entry before, scrolled into view by its rect"
    );
    for _ in 0..11 {
        input(&mut engine, engine::Input::PageNext);
    }
    step(&mut engine, &mut pictures, 1);
    // The last line's bottom on the view's bottom, short of the list's end: entry 2's foot shows.
    assert_eq!(view(&engine), Some(2..12));

    // The track above the knob: one page, which clamps to the top.
    let [x, y] = at([932.8, 90.0]);
    input(&mut engine, engine::Input::Press { x, y });
    input(&mut engine, engine::Input::Tap { x, y });
    step(&mut engine, &mut pictures, 1);
    assert_eq!(view(&engine), Some(0..9));

    // The knob, now at the bar's top, dragged to its bottom.
    let [x, y] = at([932.8, 88.8]);
    input(&mut engine, engine::Input::Press { x, y });
    let [x, y] = at([932.8, 526.4]);
    input(&mut engine, engine::Input::Hover { x, y });
    input(&mut engine, engine::Input::Tap { x, y });
    step(&mut engine, &mut pictures, 1);
    assert_eq!(view(&engine), Some(3..12));
}

#[test]
fn clicks_beside_an_entrys_text_play_nothing_as_on_the_pc() {
    let exec = exec(13);
    let (mut engine, mut pictures) = twelve_open(&exec);
    let [x, y] = at([932.8, 90.0]);
    input(&mut engine, engine::Input::Press { x, y });
    input(&mut engine, engine::Input::Tap { x, y });
    step(&mut engine, &mut pictures, 1);
    assert_eq!(view(&engine), Some(0..9));

    // backlog-10's clicks where they fell (backlog-14: its points were 1024x600, y 1.2y - 98 in window units): beside
    // entries 0, 1 and 2, and in the gap above entry 2's text.
    for page in [
        [190.0, 88.3],
        [190.0, 139.2],
        [190.0, 188.2],
        [400.0, 188.2],
    ] {
        let [x, y] = at(page);
        assert!(
            input(&mut engine, engine::Input::Hover { x, y }).is_empty(),
            "no hover sound at {page:?}"
        );
        assert!(
            input(&mut engine, engine::Input::Press { x, y }).is_empty(),
            "silent press at {page:?}"
        );
        assert!(
            input(&mut engine, engine::Input::Tap { x, y }).is_empty(),
            "silent at {page:?}"
        );
        step(&mut engine, &mut pictures, 1);
        assert!(engine.audio.is_empty(), "nothing plays after {page:?}");
        assert_eq!(view(&engine), Some(0..9));
    }
    assert!(engine.backlog_screen.is_some());
}

/// backlog-14: Confirm replays the selected entry's voice through the story's path, again from its start on a second
/// press; an entry without a voice plays nothing; the close lets the voice play on.
#[test]
fn the_backlog_replays_an_entrys_voice_and_its_close_lets_it_play_on() {
    let exec = exec(13);
    let (mut engine, mut pictures) = twelve_open(&exec);
    let voices = |audio: Vec<engine::Audio>| -> Vec<String> {
        audio
            .into_iter()
            .filter_map(|audio| match audio {
                engine::Audio::Voice { name, .. } => Some(name),
                engine::Audio::VoiceStop { ms } => Some(format!("stop {ms}")),
                _ => None,
            })
            .collect()
    };
    assert_eq!(
        voices(input(&mut engine, engine::Input::Confirm)),
        ["v"],
        "the last entry's voice"
    );
    input(&mut engine, engine::Input::Back);
    assert_eq!(voices(input(&mut engine, engine::Input::Confirm)), ["v"]);
    assert_eq!(
        voices(input(&mut engine, engine::Input::Confirm)),
        ["v"],
        "a second press starts it over"
    );

    input(&mut engine, engine::Input::Cancel);
    step(&mut engine, &mut pictures, 90);
    assert_eq!(voices(std::mem::take(&mut engine.audio)), [""; 0]);
}

#[test]
fn every_open_but_the_first_scrolls_the_last_item_into_view_by_its_rect() {
    let exec = exec(13);
    let (mut engine, mut pictures) = twelve_open(&exec);
    assert_eq!(view(&engine), Some(3..12), "the first open: the list's end");
    input(&mut engine, engine::Input::Cancel);
    step(&mut engine, &mut pictures, 14);
    assert!(engine.backlog_screen.is_none());

    input(&mut engine, engine::Input::Back);
    lay_out_backlog(&mut engine, &exec);
    step(&mut engine, &mut pictures, 14);
    // The last line's bottom on the view's bottom, short of the end: entry 2's foot shows (the PC's 464 against 466).
    assert_eq!(view(&engine), Some(2..12), "a later open");
}

/// The page on show at a save keeps its voices for the entry filed after the load (engine-sweep: 411 labels' entries came
/// back a voice short).
#[test]
fn the_page_shown_at_a_save_files_its_voice_after_the_load() {
    let exec = exec(3);
    let bytes = at_second_wait(&exec).save().unwrap().to_bytes().unwrap();
    let mut loaded = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    loaded.run.mode = engine::Mode::Play;
    loaded
        .load(saves::Save::from_bytes(&bytes).unwrap(), &mut NoPictures)
        .unwrap();
    read_to_end(&mut loaded);
    let voices: Vec<_> = entries(&loaded)
        .into_iter()
        .map(|entry| entry.voices)
        .collect();
    assert_eq!(voices, [["v"], ["v"], ["v"]]);
}

/// The PC's reopen after a quick load (backlog-10 f4232) is a later open too: 464, not 466.
#[test]
fn a_load_does_not_make_the_next_open_the_first_again() {
    let exec = exec(13);
    let (mut engine, mut pictures) = twelve_open(&exec);
    input(&mut engine, engine::Input::Cancel);
    step(&mut engine, &mut pictures, 14);
    let save = engine.save().unwrap();
    engine.load(save, &mut pictures).unwrap();
    // Past the load's fade in, before which it takes no input.
    step(&mut engine, &mut pictures, 30);

    input(&mut engine, engine::Input::Back);
    lay_out_backlog(&mut engine, &exec);
    step(&mut engine, &mut pictures, 14);
    assert_eq!(view(&engine), Some(2..12));
}

/// reader-1 `hide1`: at a page wait the hide takes the window down with `check`; a confirm brings it back with `check`
/// and is used up, so only the next one turns the page; a hide or a cancel while hidden brings it back too (reader-2
/// `hide2`: Escape), and the backlog and skip wait.
#[test]
fn a_hide_at_a_page_wait_hides_the_window_and_the_next_confirm_only_brings_it_back() {
    let exec = exec(3);
    let mut engine = at_second_wait(&exec);
    let check = [engine::Audio::System(engine::SystemSe::Check)];
    let shown = |engine: &Engine<'_>| engine.message_window.shown();
    assert!(shown(&engine));
    assert_eq!(input(&mut engine, engine::Input::Hide), check);
    assert!(!shown(&engine), "hidden");
    for ignored in [
        engine::Input::Back,
        engine::Input::Skip,
        engine::Input::PageNext,
    ] {
        assert_eq!(input(&mut engine, ignored), [], "{ignored:?} waits");
    }
    assert!(engine.backlog_wanted().is_none());
    assert_eq!(input(&mut engine, engine::Input::Confirm), check);
    assert!(shown(&engine), "back");
    for _ in 0..20 {
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
    }
    assert_eq!(entries(&engine).len(), 1, "the confirm turned no page");

    for back in [
        engine::Input::Hide,
        engine::Input::Cancel,
        engine::Input::Menu,
    ] {
        assert_eq!(input(&mut engine, engine::Input::Hide), check);
        assert_eq!(input(&mut engine, back), check, "{back:?} brings it back");
        assert!(shown(&engine));
        assert!(engine.menu.is_none(), "and opens no menu");
    }
    engine.input(engine::Input::Confirm, &mut Ignore).unwrap();
    for _ in 0..20 {
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
    }
    assert_eq!(entries(&engine).len(), 2, "the next confirm turns the page");
}

/// reader-4 `hide4`: auto on, a hide during the next reveal takes the window down with `check` and the reveal runs on;
/// hidden, auto turns no page; shown again, auto turns it.
#[test]
fn a_hide_during_a_reveal_hides_the_window_and_auto_turns_no_page_while_hidden() {
    let exec = exec(4);
    let mut engine = at_second_wait(&exec);
    let check = [engine::Audio::System(engine::SystemSe::Check)];
    engine.input(engine::Input::Auto, &mut Ignore).unwrap();
    while engine.reveal().progress >= 1.0 || engine.reveal().progress <= 0.0 {
        assert!(engine.frame < 400, "the next segment never types");
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
    }
    let filed = entries(&engine).len();
    engine.audio.clear();
    assert_eq!(
        input(&mut engine, engine::Input::Hide),
        check,
        "hides mid-reveal"
    );
    assert!(!engine.message_window.shown());
    for _ in 0..300 {
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
    }
    assert!(engine.reveal().progress >= 1.0, "the reveal ran on");
    assert_eq!(entries(&engine).len(), filed, "no page turns while hidden");
    assert_eq!(input(&mut engine, engine::Input::Hide), check);
    for _ in 0..300 {
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
    }
    assert!(entries(&engine).len() > filed, "shown, auto turns the page");
}

/// gaps-1 `av-off`: with `autovoice` off, auto leaves a voiced page's window down and turns it as before; set back on
/// mid-scene, the next segment shows. Off with auto off, or with the character's box off, the window shows.
#[test]
fn autovoice_off_under_auto_keeps_a_voiced_pages_window_down() {
    let exec = exec(8);
    let mut engine = at_second_wait(&exec);
    engine.run.characters = vec!["others".into()];
    engine.set_config("IsAutoMSG", "FALSE".to_owned());
    let next_segment = |engine: &mut Engine| {
        let filed = entries(engine).len();
        while entries(engine).len() == filed {
            assert!(engine.frame < 4000, "auto turned no page");
            engine.step(&mut Ignore, &mut NoPictures).unwrap();
        }
        for _ in 0..30 {
            engine.step(&mut Ignore, &mut NoPictures).unwrap();
        }
    };

    engine.input(engine::Input::Confirm, &mut Ignore).unwrap();
    next_segment(&mut engine);
    assert!(engine.message_window.shown(), "auto off: the window shows");

    engine.input(engine::Input::Auto, &mut Ignore).unwrap();
    next_segment(&mut engine);
    assert!(!engine.message_window.shown(), "auto on: only the voice");
    next_segment(&mut engine);
    assert!(!engine.message_window.shown(), "and auto still turns pages");

    engine.set_config("Voice/CHARA01", "FALSE".to_owned());
    next_segment(&mut engine);
    assert!(
        engine.message_window.shown(),
        "a muted voice shows its text"
    );
    engine.set_config("Voice/CHARA01", "TRUE".to_owned());
    next_segment(&mut engine);
    assert!(!engine.message_window.shown());

    engine.set_config("IsAutoMSG", "TRUE".to_owned());
    next_segment(&mut engine);
    assert!(engine.message_window.shown(), "set back on mid-scene");
}

/// The PC's auto asks again whether the window shows as it starts and as it stops (`0x61e0b0`, `0x61e100` ->
/// `0x662600`): with `autovoice` off a voiced page's text comes back when auto stops, before any press can turn it.
#[test]
fn autovoice_off_shows_the_voiced_page_when_auto_stops() {
    let exec = exec(8);
    let steps = |engine: &mut Engine| {
        for _ in 0..20 {
            engine.step(&mut Ignore, &mut NoPictures).unwrap();
        }
    };
    for stop in [
        engine::Input::Auto,
        engine::Input::Cancel,
        engine::Input::Shortcut(engine::menu::Command::Config),
    ] {
        let mut engine = at_second_wait(&exec);
        engine.pad = engine::Pad::Vita;
        engine.run.characters = vec!["others".into()];
        engine.set_config("IsAutoMSG", "FALSE".to_owned());
        engine.sounding.voice = true;
        input(&mut engine, engine::Input::Auto);
        steps(&mut engine);
        assert!(!engine.message_window.shown(), "auto on: only the voice");
        let filed = entries(&engine).len();

        input(&mut engine, stop);
        assert!(!engine.auto.on, "{stop:?} stops auto");
        steps(&mut engine);
        assert!(engine.message_window.shown(), "{stop:?} shows the page");
        assert_eq!(entries(&engine).len(), filed, "{stop:?} turns no page");
    }
}

/// Config's `EnableShowAnimation` off: the window's hide and its next show land at once, as under skip (`0x661df0`);
/// on, each fades. Each fade reads the item as it starts, so a change made mid-scene holds from the next one.
#[test]
fn show_animation_off_hides_and_shows_the_window_at_once() {
    let exec = exec(4);
    let mut engine = at_second_wait(&exec);
    let just_after = |engine: &Engine| {
        let start = engine.message_window.fade_start() + 1;
        engine.message_window.text_alpha(start, start)
    };
    input(&mut engine, engine::Input::Hide);
    assert!(just_after(&engine) > 0.9, "on: the hide fades");
    input(&mut engine, engine::Input::Hide);
    for _ in 0..20 {
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
    }

    engine.set_config("EnableShowAnimation", "FALSE".to_owned());
    engine.step(&mut Ignore, &mut NoPictures).unwrap();
    input(&mut engine, engine::Input::Hide);
    assert!(just_after(&engine) < f32::EPSILON, "off: hidden at once");
    input(&mut engine, engine::Input::Hide);
    assert!(
        just_after(&engine) > 1.0 - f32::EPSILON,
        "off: shown at once"
    );
}

/// Config's `FadeBGM` on, set mid-scene: the next page's voice takes the music to half over 300 ms, it holds while the
/// voice plays and comes back over 1000 ms (`0x64dbf0`, `0x64d5e0`, `0x64dcc0`). Off, the music stays.
#[test]
fn fade_bgm_dips_the_music_under_a_voice() {
    let exec = exec(4);
    let full = engine::config::volumes(&saves::system::System::default(), None, None).bgm;
    let last_bgm = |engine: &mut Engine| {
        std::mem::take(&mut engine.audio)
            .iter()
            .rev()
            .find_map(|audio| match audio {
                engine::Audio::Volumes(volumes)
                | engine::Audio::Voice {
                    volumes: Some(volumes),
                    ..
                } => Some(volumes.bgm),
                _ => None,
            })
    };
    let run = |fade: &str| {
        let mut engine = at_second_wait(&exec);
        engine.set_config("FadeBGM", fade.to_owned());
        engine.input(engine::Input::Confirm, &mut Ignore).unwrap();
        engine.sounding.voice = true;
        for _ in 0..20 {
            engine.step(&mut Ignore, &mut NoPictures).unwrap();
        }
        let held = last_bgm(&mut engine);
        engine.sounding.voice = false;
        for _ in 0..15 {
            engine.step(&mut Ignore, &mut NoPictures).unwrap();
        }
        let rising = last_bgm(&mut engine);
        for _ in 0..30 {
            engine.step(&mut Ignore, &mut NoPictures).unwrap();
        }
        (held, rising, last_bgm(&mut engine))
    };
    let (held, rising, back) = run("TRUE");
    assert_eq!(held, Some(full * 0.5), "held at half under the voice");
    assert!(
        rising.unwrap() > full * 0.5 && rising.unwrap() < full,
        "{rising:?}"
    );
    assert_eq!(back, Some(full), "back to full");
    assert_eq!(
        run("FALSE"),
        (Some(full), None, None),
        "off: only the voice's own volumes"
    );
}

/// The Vita's pad at a page wait follows research/controls.md's table: Circle stops auto, else hides the window; Start
/// turns auto on; Left opens the menu, L the backlog, Right starts skip and Down turns the page. Without the Vita's
/// map Cancel opens the menu, as Escape does on the PC, and Left does nothing.
#[test]
fn the_vita_pad_at_a_page_wait_follows_the_controls_table() {
    use engine::Input;
    let exec = exec(3);
    let vita = || {
        let mut engine = at_second_wait(&exec);
        engine.pad = engine::Pad::Vita;
        engine
    };
    let check = [engine::Audio::System(engine::SystemSe::Check)];

    let mut engine = vita();
    assert_eq!(input(&mut engine, Input::Cancel), check);
    assert!(
        !engine.message_window.shown() && engine.menu.is_none(),
        "Circle hides"
    );

    let mut engine = vita();
    input(&mut engine, Input::Auto);
    assert!(engine.auto.on, "Start turns auto on");
    input(&mut engine, Input::Cancel);
    assert!(
        !engine.auto.on && engine.message_window.shown(),
        "Circle stops auto first"
    );
    input(&mut engine, Input::Auto);
    input(&mut engine, Input::Auto);
    assert!(!engine.auto.on, "Start turns auto off");

    let mut engine = vita();
    input(&mut engine, Input::Left);
    assert!(engine.menu.is_some(), "Left opens the menu");

    let mut engine = vita();
    input(&mut engine, Input::PagePrev);
    assert!(engine.backlog_wanted().is_some(), "L opens the backlog");

    let mut engine = vita();
    input(&mut engine, Input::Right);
    assert!(engine.skip.on, "Right starts skip");
    input(&mut engine, Input::Right);
    assert!(!engine.skip.on, "and stops it");

    let mut engine = vita();
    input(&mut engine, Input::Forward);
    for _ in 0..20 {
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
    }
    assert_eq!(entries(&engine).len(), 2, "Down turns the page");

    let mut engine = at_second_wait(&exec);
    input(&mut engine, Input::Left);
    assert!(engine.menu.is_none(), "the PC's Left opens nothing");
    input(&mut engine, Input::Cancel);
    assert!(engine.menu.is_some(), "the PC's Escape opens the menu");
}

/// The Vita's front-panel gestures at a page wait (research/controls.md): flicks left, right, up and down give auto,
/// skip, the backlog and the menu; a touch held a second turns auto on and its lift does nothing more; a short move is
/// still a tap that turns the page.
#[test]
fn the_vita_gestures_at_a_page_wait_flick_hold_and_still_tap() {
    use engine::Input;
    let exec = exec(3);
    let vita = || {
        let mut engine = at_second_wait(&exec);
        engine.pad = engine::Pad::Vita;
        engine
    };
    let touch = |engine: &mut Engine<'_>, to: (f32, f32)| {
        input(engine, Input::Press { x: 400.0, y: 300.0 });
        input(engine, Input::Hover { x: to.0, y: to.1 });
        input(engine, Input::Tap { x: to.0, y: to.1 });
    };

    let mut engine = vita();
    touch(&mut engine, (380.0, 305.0));
    assert!(engine.auto.on, "a flick left is auto");

    let mut engine = vita();
    touch(&mut engine, (420.0, 290.0));
    assert!(engine.skip.on, "a flick right is skip");

    let mut engine = vita();
    touch(&mut engine, (405.0, 280.0));
    assert!(
        engine.backlog_wanted().is_some(),
        "a flick up is the backlog"
    );

    let mut engine = vita();
    touch(&mut engine, (395.0, 320.0));
    assert!(engine.menu.is_some(), "a flick down is the menu");

    let mut engine = vita();
    input(&mut engine, Input::Press { x: 400.0, y: 300.0 });
    for _ in 0..31 {
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
    }
    assert!(engine.auto.on, "a held touch is auto");
    let pages = entries(&engine).len();
    input(&mut engine, Input::Tap { x: 400.0, y: 300.0 });
    assert!(
        engine.auto.on && entries(&engine).len() == pages,
        "and its lift does nothing more"
    );

    let mut engine = vita();
    touch(&mut engine, (410.0, 305.0));
    for _ in 0..20 {
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
    }
    assert_eq!(entries(&engine).len(), 2, "a short move taps");
}

/// R turns a screen's page: it starts no skip that would run once the screen closes.
#[test]
fn the_skip_button_in_a_screen_starts_no_skip() {
    let exec = exec(13);
    let (mut engine, mut pictures) = twelve_open(&exec);
    engine.skip.held = true;
    step(&mut engine, &mut pictures, 2);
    engine.skip.held = false;
    step(&mut engine, &mut pictures, 2);
    assert!(!engine.skip.on);
}

/// A character's voice box off leaves the backlog's replay of its voice unplayed, as every voice of that character
/// (reader-12 `mute`: the page's voice, `V` and the menu's Voice started no buffer; the replay itself is assumed alike).
/// `v` has no `v_` code: `others`.
#[test]
fn the_backlogs_replay_obeys_the_characters_voice_box() {
    let exec = exec(13);
    let (mut engine, _) = twelve_open(&exec);
    engine.run.characters = vec!["others".into()];
    engine.set_config("Voice/CHARA01", "FALSE".to_owned());
    let replayed = input(&mut engine, engine::Input::Confirm)
        .into_iter()
        .any(|audio| matches!(audio, engine::Audio::Voice { .. }));
    assert!(!replayed, "the box off plays no replay");
}

/// main-15 `whshown`, `whup`, `whdown`: one notch down turns a shown page, and no notch does anything while hidden.
#[test]
fn a_notch_down_turns_a_shown_page_and_does_nothing_while_the_window_is_hidden() {
    let exec = exec(3);
    let mut engine = at_second_wait(&exec);
    let run = |engine: &mut Engine<'_>| {
        for _ in 0..20 {
            engine.step(&mut Ignore, &mut NoPictures).unwrap();
        }
        entries(engine).len()
    };
    input(&mut engine, engine::Input::Hide);
    input(&mut engine, engine::Input::ScrollDown);
    input(&mut engine, engine::Input::ScrollUp);
    assert!(!engine.message_window.shown());
    assert_eq!(run(&mut engine), 1);
    input(&mut engine, engine::Input::Hide);
    input(&mut engine, engine::Input::ScrollUp);
    assert_eq!(run(&mut engine), 1);
    input(&mut engine, engine::Input::ScrollDown);
    assert_eq!(run(&mut engine), 2);
}

/// The PC's `B` opens the backlog at a page wait, no menu opened (research/controls.md).
#[test]
fn a_shortcut_does_its_menu_buttons_command_with_no_menu() {
    let exec = exec(3);
    let mut engine = at_second_wait(&exec);
    let backlog = engine::menu::Command::Backlog;
    input(&mut engine, engine::Input::Shortcut(backlog));
    assert!(engine.menu.is_none());
    assert!(engine.backlog_wanted().is_some());
}

/// After a long skip the backlog opens on the entries its view shows and lays the others out a few a frame: each frame
/// shows what it shows with every entry laid out at once.
#[test]
fn a_backlog_opened_after_a_skip_lays_out_a_few_entries_a_frame() {
    use engine::backlog_screen::{BacklogScreen, Opening};
    use scene::page::{Entries, Logged, Story};

    let texts: Vec<String> = (1..=CAP)
        .map(|entry| "The jolly fjord keeps going by. ".repeat(1 + entry * 7 % 9))
        .collect();
    let mut script = Script::new();
    for (message, text) in (0..).zip(&texts) {
        script.text(text).page(message);
    }
    let exec = script.build();
    let messages: Vec<[u32; 1]> = (0..).take(CAP).map(|message| [message]).collect();
    let log = || {
        messages.iter().map(|messages| Logged {
            messages,
            name: None,
            flags: 0,
        })
    };
    let story = || {
        let font = include_bytes!("../../glyph/fonts/Literata-24.ttf").as_slice();
        Story::new(font.into(), std::sync::Arc::new([]), &mut Sheets).unwrap()
    };
    for opening in [Opening::First, Opening::Later] {
        let open =
            |laid: &Entries| BacklogScreen::new(&laid.heights, &laid.lines, &laid.items, opening);
        let mut all = story();
        let whole = open(&all.open_log(&exec, log(), true).unwrap());
        let of_all = all.work().layouts;

        let mut story = story();
        let laid = story.open_log(&exec, log(), false).unwrap();
        assert!(laid.missing > 0);
        assert!(story.work().layouts * 2 < of_all, "the first frame");
        let mut screen = open(&laid);
        let mut missing = laid.missing;
        for frame in 0.. {
            assert_eq!(screen.selected(), whole.selected());
            assert!((screen.knob() - whole.knob()).abs() < 0.01, "frame {frame}");
            let (shown, wanted) = (screen.in_view(), whole.in_view());
            assert_eq!(shown.len(), wanted.len(), "frame {frame}");
            for (shown, wanted) in shown.iter().zip(&wanted) {
                assert!(shown.0 == wanted.0 && (shown.1 - wanted.1).abs() < 0.05);
                assert!(shown.0 >= missing, "an entry in the view is not laid out");
            }
            if missing == 0 {
                break;
            }
            let before = story.work().layouts;
            let laid = story.open_log(&exec, log(), false).unwrap();
            assert!(story.work().layouts - before <= of_all / 8, "a later frame");
            screen.lay_older(&laid.heights, &laid.lines, &laid.items, laid.missing);
            missing = laid.missing;
        }
    }
}

/// An input waits for the entries not laid out yet, and acts on the frame they come.
#[test]
fn an_input_to_a_part_laid_backlog_acts_once_every_entry_is_in() {
    let exec = exec(2);
    let mut engine = at_second_wait(&exec);
    let mut pictures = BacklogPictures { loading: None };
    input(&mut engine, engine::Input::Back);
    engine.show_backlog(&[64.0], &[Vec::new()], &[Vec::new()], 1);
    step(&mut engine, &mut pictures, 40);
    assert!(!engine.backlog_moves());
    input(&mut engine, engine::Input::Cancel);
    assert!(engine.backlog_moves() && engine.backlog_screen.is_some());
    lay_out_backlog(&mut engine, &exec);
    step(&mut engine, &mut pictures, 1);
    assert!(engine.backlog_screen.is_none(), "closed");
}

struct Sheets;

impl gfx::Renderer for Sheets {
    type Error = ();

    fn upload(&mut self, _: u32, _: u32, _: &[u8]) -> Result<TextureId, ()> {
        Ok(TextureId(0))
    }

    fn update(&mut self, _: TextureId, _: &[u8]) -> Result<(), ()> {
        Ok(())
    }

    fn write(&mut self, _: TextureId, _: [u32; 2], _: [u32; 2], _: &[u8]) -> Result<(), ()> {
        Ok(())
    }

    fn bake_ahead(&mut self, _: TextureId, _: gfx::Filter) -> Result<(), ()> {
        Ok(())
    }

    fn submit(&mut self, _: &gfx::DrawList) -> Result<(), ()> {
        Ok(())
    }

    fn read_frame(&mut self) -> Result<Vec<u8>, ()> {
        Ok(Vec::new())
    }
}
