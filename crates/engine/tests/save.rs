//! A save round trip: run some frames, save, load the bytes into a fresh engine and run on; the trace equals an
//! unbroken run's, and the screen is rebuilt from the save.

mod common;

use engine::{Engine, Input, MaskError, Pictures};
use format::exec::{Exec, Function, Label};
use gfx::TextureId;
use scene::text::Align;
use scene::{Content, Layer, Tile, Tween};
use trace::{Event, Sink};

const WHITE: TextureId = TextureId(0);
const STORY: TextureId = TextureId(1);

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

/// A made-up option template, one tab-stop button with a text box, so a choice's options draw.
const SELECT: &str = "<svg width='749px' height='58px'><defs>\
    <ui:richtext id='plain' x='2' y='10' width='931' height='69' fontsize='24' color='white'>a</ui:richtext></defs>\
    <g id='off'><use xlink:href='#plain'/></g>\
    <ui:button tabstop='true' id='button' x='2' y='10' width='931' height='69' off='#off'/></svg>";

impl Pictures for Fixed {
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
        Ok(Some(picture(TextureId(if expression == "smile" {
            2
        } else {
            3
        }))))
    }

    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        match path {
            "screen/messageframe/novel.svg" => Ok(Some(FRAME.to_owned())),
            "screen/select/select.svg" => Ok(Some(SELECT.to_owned())),
            _ => Err(format!("no screen {path}")),
        }
    }
}

/// The `novel` frame's text boxes alone, the PC's normal ones: a message box and a name box, so the plate shows.
const FRAME: &str = "<svg width='1280px' height='720px'>
    <ui:custom id='message' x='203' y='485' width='868' height='160'/>
    <ui:custom id='name' x='203' y='444' width='290' height='27'/>
    </svg>";

#[derive(Default)]
struct Log(Vec<String>);

impl Sink for Log {
    fn event(&mut self, event: &Event<'_>) {
        self.0.push(format!("{event:?}"));
    }
}

const TAG: u8 = 0;
const SEND_MESSAGE: u8 = 1;
const GET_RESULT: u8 = 2;
const ENABLED: u32 = 0x1_0000;
/// The speaker message 172 names on the first page.
const SPEAKER: &str = "s";

fn call(code: &mut Vec<u8>, function: u8, args: &[u32]) {
    // The VM's stack grows down, so the last argument is pushed first.
    for arg in args.iter().rev() {
        code.push(0x0D);
        code.extend(arg.to_le_bytes());
    }
    code.extend([0x04, function, u8::try_from(args.len()).unwrap(), 0x0E]);
}

/// `main`: the window's frame, hidden then shown again in separate `<msgframe>`s, its colour, a `<cg>`, a character at the left changing expression, a story layer faded in over 300 ms, `<layerwait>`, message 173 centring the text
/// block, message 172 naming speaker [`SPEAKER`], message 0 (4 glyphs, a click pause, 6 glyphs) revealed by `_ms_out` and a key wait twice, message 1 (2 glyphs) the same once, a choice of two,
/// with texts, then the character's next expression, then the end.
fn exec() -> Exec {
    script(&[
        "<msgframe src='novel'>",
        "<msgframe visibility='false'>",
        "<message color='red'>",
        "<cg src='p' time='0'>",
        "<msgframe visibility='true'>",
        "<char na='a' dr='d' ex='smile' pl='l' tm='100'>",
        "<char na='a' ex='frown'>",
        "<layer id='1' src='p' position='50,0' opacity='0'>",
        "<layer id='1' opacity='1' time='300ms'>",
        "<layerwait>",
        "<char na='a' dr='' ex='frown' pl='' tm='100'>",
    ])
}

/// `main` running `tags`, with [`exec`]'s messages and choice before the last tag.
fn script(tags: &[&str]) -> Exec {
    let mut text: Vec<u16> = "xxxx".encode_utf16().collect();
    text.extend([0x07, 0x06]);
    text.extend("yyyyyy\0".encode_utf16());
    let first = u32::try_from(text.len() * 2).unwrap();
    text.extend("zz\0".encode_utf16());
    let messages: Vec<u8> = text.iter().flat_map(|unit| unit.to_le_bytes()).collect();
    let mut data = Vec::new();
    let mut labels = Vec::new();
    for label in ["left", "right", SPEAKER] {
        labels.push(u32::try_from(data.len()).unwrap() + vm::DATA_BASE);
        data.extend(label.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
    }
    let mut code = Vec::new();
    for (at, tag) in tags.iter().enumerate() {
        if at + 1 == tags.len() {
            call(&mut code, SEND_MESSAGE, &[0, 173, 1, 0]);
            call(&mut code, SEND_MESSAGE, &[0, 172, 0, labels[2]]);
            call(&mut code, SEND_MESSAGE, &[0, 224, 0, 0]);
            for message in [None, None, Some(1)] {
                if let Some(message) = message {
                    call(&mut code, SEND_MESSAGE, &[0, 224, 0, message]);
                }
                call(&mut code, SEND_MESSAGE, &[0, 223]);
                call(&mut code, SEND_MESSAGE, &[0, 221]);
            }
            call(&mut code, SEND_MESSAGE, &[0, 115]);
            call(&mut code, SEND_MESSAGE, &[0, 116, ENABLED, labels[0]]);
            call(&mut code, SEND_MESSAGE, &[0, 116, ENABLED | 1, labels[1]]);
            call(&mut code, SEND_MESSAGE, &[0, 117]);
            call(&mut code, GET_RESULT, &[]);
        }
        let offset = u16::try_from(data.len()).unwrap();
        data.extend(tag.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
        code.push(0x0A);
        code.extend(offset.to_le_bytes());
        code.extend([0x04, TAG, 1, 0x0E]);
    }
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
            function("tag", TAG),
            function("FrameLayer_SendMessage", SEND_MESSAGE),
            function("System_GetResult", GET_RESULT),
        ],
        labels: vec![Label {
            name: "main".into(),
            offset: 0,
        }],
        data,
        code,
        message_index: vec![0..first, first..u32::try_from(messages.len()).unwrap()],
        messages,
    }
}

/// Long enough for the unbroken run to pass the choice's 0.5 s answer fade and reach the script's end.
const FRAMES: u64 = 63;
/// The window's 0.3 s show fade on a load, in 30 fps frames: the loaded run trails the unbroken one by it.
const LOAD_FADE_FRAMES: u64 = 9;

/// Each record's alpha up to the last one `reveal` draws.
fn shown(reveal: scene::text::Reveal) -> Vec<f32> {
    (0..reveal.to).map(|index| reveal.alpha(index)).collect()
}
const PICK: u32 = 1;

/// Steps `engine` to frame `to`, answering the choice with [`PICK`].
fn run(engine: &mut Engine<'_>, log: &mut Log, to: u64) {
    while engine.frame < to {
        if engine.choice().is_some() {
            engine.answer(PICK, log).unwrap();
        }
        engine.step(log, &mut Fixed).unwrap();
    }
}

/// Saves at the `nth` frame a save is taken on, loads the bytes into a fresh engine and runs both to [`FRAMES`]:
/// the loaded run's trace and screen equal the unbroken run's from the save on.
fn round_trip(nth: usize, at_choice: bool) {
    let exec = exec();
    let mut unbroken = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut log = Log::default();
    let mut saves = Vec::new();
    let mut revealing = 0;
    while unbroken.frame < FRAMES {
        let reveal = unbroken.reveal();
        if reveal.progress < 1.0 {
            revealing += 1;
        }
        if let Ok(save) = unbroken.save() {
            assert_eq!(
                reveal.progress, 1.0,
                "a save waits for the segment to show whole"
            );
            saves.push((save, log.0.len(), unbroken.ahead.clone(), reveal));
        }
        let next = unbroken.frame + 1;
        run(&mut unbroken, &mut log, next);
    }
    assert!(revealing > 0, "the text reveals over several frames");
    assert_eq!(unbroken.align, Align::from_flags(0x10));
    let (save, events, ahead, reveal) = saves.swap_remove(nth);
    assert_eq!(save.natives.unanswered.is_some(), at_choice);
    assert!(at_choice || !ahead.is_empty());

    let mut loaded = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    loaded
        .load(
            saves::Save::from_bytes(&save.to_bytes().unwrap()).unwrap(),
            &mut Fixed,
        )
        .unwrap();
    assert_eq!(loaded.frame, save.frame);
    assert_eq!(loaded.ahead, ahead, "the lookahead runs again on a load");
    assert_eq!(
        loaded.reveal(),
        scene::text::Reveal {
            from: 0,
            to: reveal.to,
            progress: 0.0
        },
        "the page waits for the window's fade"
    );
    let mut after = Log::default();
    run(&mut loaded, &mut after, FRAMES + LOAD_FADE_FRAMES);

    assert_eq!(after.0, log.0[events..]);
    assert_eq!(loaded.end, unbroken.end);
    assert_eq!(
        loaded.align,
        Align::from_flags(0x10),
        "the text block keeps its place"
    );
    assert_eq!(
        loaded.window,
        engine::Window {
            frame: Some("novel".into()),
            hidden: false,
            color: Some("red".into()),
        },
        "the window keeps the look every msgframe and message set"
    );
    assert_eq!(
        shown(loaded.reveal()),
        shown(unbroken.reveal()),
        "later segments reveal as unbroken"
    );
    assert_eq!(
        loaded.run.changes.count(),
        0,
        "restored pictures are not changes"
    );
    assert_eq!(
        loaded.run.late_starts.len() + loaded.run.late_layers.len(),
        0
    );
    assert_eq!(loaded.scene.layers.len(), unbroken.scene.layers.len());
    for (left, right) in loaded.scene.layers.iter().zip(&unbroken.scene.layers) {
        assert_eq!(left.offset, right.offset);
        assert_eq!(left.content, right.content);
    }
}

#[test]
fn a_save_at_a_key_wait_runs_on_as_the_unbroken_run() {
    round_trip(0, false);
}

#[test]
fn a_save_at_the_second_segment_runs_on_as_the_unbroken_run() {
    round_trip(1, false);
}

#[test]
fn a_save_at_a_choice_runs_on_as_the_unbroken_run() {
    round_trip(3, true);
}

#[test]
fn a_choice_loaded_keeps_its_option_texts() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    while engine.choice().is_none() {
        engine.step(&mut Log::default(), &mut Fixed).unwrap();
    }
    engine.step(&mut Log::default(), &mut Fixed).unwrap();
    let save = engine.save().unwrap();

    let mut loaded = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    loaded
        .load(
            saves::Save::from_bytes(&save.to_bytes().unwrap()).unwrap(),
            &mut Fixed,
        )
        .unwrap();
    assert_eq!(loaded.natives.unanswered_texts(), ["left", "right"]);
}

/// A save loaded while an answered choice still fades out: the fade goes with the scene it belonged to. Its end is a
/// frame of the game left behind, which an earlier save would wait hundreds of frames for.
#[test]
fn a_load_during_a_choices_fade_out_runs_on_as_in_a_fresh_engine() {
    let exec = exec();
    let to_choice = |engine: &mut Engine<'_>| {
        while engine.choice().is_none() {
            assert!(engine.frame < FRAMES, "the choice opens");
            engine.step(&mut Log::default(), &mut Fixed).unwrap();
        }
        engine.frame
    };
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    while engine.save().is_err() {
        engine.step(&mut Log::default(), &mut Fixed).unwrap();
    }
    let early = engine.save().unwrap().to_bytes().unwrap();
    let load = |engine: &mut Engine<'_>| {
        let save = saves::Save::from_bytes(&early).unwrap();
        engine.load(save, &mut Fixed).unwrap();
    };
    let mut fresh = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    load(&mut fresh);

    to_choice(&mut engine);
    engine.answer(PICK, &mut Log::default()).unwrap();
    engine.step(&mut Log::default(), &mut Fixed).unwrap();
    load(&mut engine);

    assert_eq!(to_choice(&mut engine), to_choice(&mut fresh));
}

/// Records each character expression asked for.
#[derive(Default)]
struct Expressions(Vec<String>);

impl Pictures for Expressions {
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
        self.0.push(expression.to_owned());
        Fixed.chara(name, dress, expression)
    }
}

#[test]
fn a_load_asks_only_for_a_characters_last_expression() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let save = loop {
        if let Ok(save) = engine.save() {
            break save;
        }
        engine.step(&mut Log::default(), &mut Fixed).unwrap();
    };

    let mut loaded = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut asked = Expressions::default();
    loaded
        .load(
            saves::Save::from_bytes(&save.to_bytes().unwrap()).unwrap(),
            &mut asked,
        )
        .unwrap();
    loaded.step(&mut Log::default(), &mut asked).unwrap();
    assert!(asked.0.iter().any(|expression| expression == "frown"));
    assert!(
        !asked.0.iter().any(|expression| expression == "smile"),
        "the restore skips the superseded expression"
    );
}

#[test]
fn a_save_is_refused_mid_fade() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    engine.step(&mut Log::default(), &mut Fixed).unwrap();
    assert!(engine.save().is_err());
}

#[test]
fn a_save_refuses_other_bytes() {
    assert!(saves::Save::from_bytes(b"MRSV\x04\0\0\0").is_err());
    let mut old = b"MRSV\x03\0\0\0".to_vec();
    old.extend([0; 64]);
    assert!(
        saves::Save::from_bytes(&old)
            .unwrap_err()
            .contains("version 3")
    );
    assert!(saves::Save::from_bytes(b"nope").is_err());
}

/// A fresh engine in `mode` with the first save `exec` takes loaded.
fn load_first_save(exec: &Exec, mode: engine::Mode) -> Engine<'_> {
    let mut engine = Engine::new(exec, Vec::new(), WHITE).unwrap();
    let save = loop {
        if let Ok(save) = engine.save() {
            break save;
        }
        engine.step(&mut Log::default(), &mut Fixed).unwrap();
    };
    let mut loaded = Engine::new(exec, Vec::new(), WHITE).unwrap();
    loaded.run.mode = mode;
    loaded
        .load(
            saves::Save::from_bytes(&save.to_bytes().unwrap()).unwrap(),
            &mut Fixed,
        )
        .unwrap();
    loaded
}

/// A save holds no aspect ratio: one made in either mode loads into the mode Config has, where its story picture lies as
/// that mode's own save puts it.
#[test]
fn a_save_loads_across_the_aspect_ratios() {
    let exec = exec();
    let load = |saved: &str, loaded: &str| {
        let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
        engine.set_config("AspectRatio", saved.to_owned());
        let save = loop {
            engine.step(&mut Log::default(), &mut Fixed).unwrap();
            if let Ok(save) = engine.save() {
                break save.to_bytes().unwrap();
            }
        };
        let mut fresh = Engine::new(&exec, Vec::new(), WHITE).unwrap();
        fresh.set_config("AspectRatio", loaded.to_owned());
        fresh
            .load(saves::Save::from_bytes(&save).unwrap(), &mut Fixed)
            .unwrap();
        let mut story = Vec::new();
        for _ in 0..30 {
            let list = fresh.step(&mut Log::default(), &mut Fixed).unwrap();
            let quads = list.passes.last().unwrap().quads.iter();
            story = quads
                .filter(|quad| quad.source == gfx::Source::Texture(STORY))
                .map(|quad| quad.corners)
                .collect();
        }
        assert!(!story.is_empty());
        (save, story)
    };
    let (wide_save, wide) = load("16:9", "16:9");
    let (standard_save, standard) = load("4:3", "4:3");
    assert_eq!(wide_save, standard_save);
    assert_eq!(load("4:3", "16:9").1, wide);
    assert_eq!(load("16:9", "4:3").1, standard);
    let width = |story: &[[[f32; 2]; 4]]| story[0][3][0] - story[0][0][0];
    assert_eq!([width(&wide), width(&standard)], [100.0, 75.0]);
}

/// Loads the first save `exec` takes in `mode` and steps on: each frame's reveal until the page shows, the frame it
/// shows on included. `tap` advances on every frame of the window's fade but its last.
fn load_until_readable(mode: engine::Mode, tap: bool) -> Vec<scene::text::Reveal> {
    let exec = exec();
    let mut loaded = load_first_save(&exec, mode);
    let mut reveals = Vec::new();
    loop {
        let fading = u64::try_from(reveals.len()).unwrap() + 1 < LOAD_FADE_FRAMES;
        if tap && fading {
            loaded
                .input(engine::Input::Confirm, &mut Log::default())
                .unwrap();
        }
        loaded.step(&mut Log::default(), &mut Fixed).unwrap();
        let reveal = loaded.reveal();
        reveals.push(reveal);
        if reveal.progress > 0.0 {
            return reveals;
        }
    }
}

#[test]
fn a_load_shows_the_page_whole_once_the_window_has_faded_in() {
    for (mode, tap) in [
        (engine::Mode::Compare, false),
        (engine::Mode::Play, false),
        (engine::Mode::Play, true),
    ] {
        let reveals = load_until_readable(mode, tap);
        let (readable, fading) = reveals.split_last().unwrap();
        assert_eq!(
            fading.len(),
            usize::try_from(LOAD_FADE_FRAMES).unwrap(),
            "{mode:?}, tap {tap}: the page waits out the window's 0.3 s fade"
        );
        assert_eq!(
            shown(*readable),
            [1.0; 4],
            "{mode:?}, tap {tap}: the page shows whole, not revealed again"
        );
    }
}

/// A load holds the screen black for the 300 ms the PC's script waits before it resumes, then fades the restored
/// scene in from black over 500 ms, linear, over the window and the page text: the PC draws only its black from `end
/// fade out` to `begin fade in 500`, then the scene under the black (leftovers-32 r1, 45,683 to 46,799 ms).
#[test]
fn a_load_holds_black_then_fades_the_scene_in_over_500_ms() {
    let exec = exec();
    let mut loaded = load_first_save(&exec, engine::Mode::Play);
    let loaded_at = engine::frame_time(loaded.frame);
    let mut blacks = Vec::new();
    while engine::frame_time(loaded.frame) < loaded_at + 900_000 {
        loaded.step(&mut Log::default(), &mut Fixed).unwrap();
        let time = engine::frame_time(loaded.frame);
        let black = loaded
            .scene
            .layers
            .last()
            .and_then(|layer| match layer.content {
                Content::Fill {
                    colour: [0, 0, 0, 255],
                    ..
                } => Some(layer.opacity.at(time)),
                _ => None,
            });
        blacks.push(((time - loaded_at) / 1000, black));
    }
    let at = |ms: u64| {
        blacks
            .iter()
            .rev()
            .find(|(after, _)| *after <= ms)
            .and_then(|(_, black)| *black)
    };
    assert_eq!(at(33), Some(1.0), "{blacks:?}");
    assert_eq!(at(299), Some(1.0), "{blacks:?}");
    assert!((at(550).unwrap() - 0.5).abs() < 0.07, "{blacks:?}");
    assert_eq!(at(834), None, "{blacks:?}");
}

/// [`Fixed`], its story pictures still loading for the first `left` asks, as from a slow card.
struct Late {
    left: usize,
}

impl Late {
    const fn loading(&mut self) -> bool {
        let loading = self.left > 0;
        self.left = self.left.saturating_sub(1);
        loading
    }
}

impl Pictures for Late {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        if self.loading() {
            return Ok(None);
        }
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
        if self.loading() {
            return Ok(None);
        }
        Fixed.chara(name, dress, expression)
    }

    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        Fixed.screen(path)
    }
}

/// How black the last frame `engine` drew is over its scene.
fn black(engine: &Engine<'_>) -> f32 {
    let time = engine::frame_time(engine.frame - 1);
    engine
        .scene
        .layers
        .last()
        .filter(|layer| {
            matches!(
                layer.content,
                Content::Fill {
                    colour: [0, 0, 0, 255],
                    ..
                }
            )
        })
        .map_or(0.0, |layer| layer.opacity.at(time))
}

/// A picture that takes longer to load than the black's 300 ms never shows late: the black holds until the scene is
/// whole.
#[test]
fn a_loads_black_holds_until_its_pictures_have_loaded() {
    let exec = exec();
    let mut loaded = load_first_save(&exec, engine::Mode::Play);
    let mut late = Late { left: 40 };
    while late.left > 0 {
        loaded.step(&mut Log::default(), &mut late).unwrap();
        assert!((black(&loaded) - 1.0).abs() < f32::EPSILON);
    }
    for _ in 0..8 {
        loaded.step(&mut Log::default(), &mut late).unwrap();
    }
    assert!((0.3..0.8).contains(&black(&loaded)), "{}", black(&loaded));
}

/// [`Fixed`], with a picture on screen still waiting for its exact copy for the first `left` asks.
struct Inexact {
    left: usize,
}

impl Pictures for Inexact {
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

    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        Fixed.screen(path)
    }

    fn exact_pending(&mut self) -> bool {
        let pending = self.left > 0;
        self.left = self.left.saturating_sub(1);
        pending
    }
}

/// The black of a load stepped `frames` frames with `pictures`, each frame's.
fn blacks(pictures: &mut Inexact, frames: usize) -> Vec<f32> {
    let exec = exec();
    let mut loaded = load_first_save(&exec, engine::Mode::Play);
    (0..frames)
        .map(|_| {
            loaded.step(&mut Log::default(), pictures).unwrap();
            black(&loaded)
        })
        .collect()
}

/// A restored picture's exact copy landing after the black's 300 ms holds the black until it lands, so the copy is
/// never swapped in on a still page.
#[test]
fn a_loads_black_holds_for_an_exact_copy_landing_after_300_ms() {
    let blacks = blacks(&mut Inexact { left: 15 }, 30);
    assert!(
        blacks[..14]
            .iter()
            .all(|&black| (black - 1.0).abs() < f32::EPSILON),
        "{blacks:?}"
    );
    assert!((0.3..0.8).contains(&blacks[22]), "{blacks:?}");
}

/// The black holds for exact copies at most until 739 ms after the load, when the PC's own fade in began, then fades
/// in with the first copies.
#[test]
fn a_loads_black_holds_for_exact_copies_no_later_than_739_ms() {
    let blacks = blacks(&mut Inexact { left: usize::MAX }, 45);
    assert!((blacks[20] - 1.0).abs() < f32::EPSILON, "{blacks:?}");
    assert!((0.3..0.8).contains(&blacks[29]), "{blacks:?}");
    assert!(blacks[40] < f32::EPSILON, "{blacks:?}");
}

/// A click under the load's black turns no page: the PC takes input again once its fade in has ended.
#[test]
fn no_click_turns_a_loaded_page_before_it_is_seen() {
    let exec = exec();
    let mut loaded = load_first_save(&exec, engine::Mode::Play);
    loaded.step(&mut Log::default(), &mut Fixed).unwrap();
    let page = loaded.page.clone();
    // 300 ms of black and 500 ms of fade.
    for _ in 0..24 {
        assert!(black(&loaded) > 0.0);
        loaded.input(Input::Confirm, &mut Log::default()).unwrap();
        loaded.step(&mut Log::default(), &mut Fixed).unwrap();
        assert_eq!(loaded.page, page);
    }
    let shown = (loaded.page.clone(), loaded.reveal().to);
    loaded.input(Input::Confirm, &mut Log::default()).unwrap();
    for _ in 0..30 {
        loaded.step(&mut Log::default(), &mut Fixed).unwrap();
    }
    assert_ne!(
        (loaded.page.clone(), loaded.reveal().to),
        shown,
        "the reader is heard again"
    );
}

/// A skip held across a load ends its black at once and turns pages, as the PC with Ctrl held: `end fade in` 2 ms
/// after `begin fade in 500`, the first page turned 464 ms after `loadgame` (leftovers-35 r1 run a).
#[test]
fn a_skip_held_across_a_load_ends_its_black_and_turns_pages() {
    let exec = exec();
    let mut loaded = load_first_save(&exec, engine::Mode::Play);
    loaded.set_config("SkipMode", "all".to_owned());
    loaded.skip.held = true;
    let page = loaded.page.clone();
    loaded.step(&mut Log::default(), &mut Fixed).unwrap();
    loaded.step(&mut Log::default(), &mut Fixed).unwrap();
    assert!(black(&loaded) < f32::EPSILON, "{}", black(&loaded));
    // Pages turn once the saved sounds have started, 300 ms after the load.
    for _ in 0..20 {
        loaded.step(&mut Log::default(), &mut Fixed).unwrap();
    }
    assert_ne!(loaded.page, page, "the skip turned the page");
}

/// A load kept the PC's pad map on the Vita: Circle then opened the menu instead of hiding the window, and no gesture
/// worked (soak run-0004).
#[test]
fn a_load_keeps_the_platforms_pad() {
    let exec = exec();
    let mut engine = load_first_save(&exec, engine::Mode::Play);
    engine.pad = engine::Pad::Vita;
    let save = loop {
        if let Ok(save) = engine.save() {
            break save;
        }
        engine.step(&mut Log::default(), &mut Fixed).unwrap();
    };
    engine.load(save, &mut Fixed).unwrap();
    for _ in 0..60 {
        engine.step(&mut Log::default(), &mut Fixed).unwrap();
    }
    engine
        .input(engine::Input::Cancel, &mut Log::default())
        .unwrap();
    assert!(engine.menu.is_none(), "Circle opens no menu");
    assert!(!engine.message_window.shown(), "Circle hides the window");
}

/// The saved page's speaker shows with the page through the load's window fade, as the PC's name glyphs fade in with
/// the window (choice-4 run 1 frames 1237-1244).
#[test]
fn a_load_shows_the_speakers_name_with_the_window() {
    let exec = exec();
    let mut loaded = load_first_save(&exec, engine::Mode::Compare);
    for frame in 0..=LOAD_FADE_FRAMES {
        loaded.step(&mut Log::default(), &mut Fixed).unwrap();
        assert_eq!(loaded.name(), Some(SPEAKER), "frame {frame} of the load");
    }
}

/// load-click run 1 under Wine: a click inside the load's window fade is dropped, and the first click after it is
/// taken. Ours: the page waits on, then the click after the fade shows the next segment.
#[test]
fn a_click_in_a_loads_window_fade_is_dropped() {
    let exec = exec();
    let mut loaded = load_first_save(&exec, engine::Mode::Play);
    for _ in 0..LOAD_FADE_FRAMES {
        loaded
            .input(engine::Input::Confirm, &mut Log::default())
            .unwrap();
        loaded.step(&mut Log::default(), &mut Fixed).unwrap();
    }
    for _ in 0..30 {
        loaded.step(&mut Log::default(), &mut Fixed).unwrap();
    }
    assert_eq!(
        shown(loaded.reveal()),
        [1.0; 4],
        "the first segment still waits"
    );
    loaded
        .input(engine::Input::Confirm, &mut Log::default())
        .unwrap();
    for _ in 0..30 {
        loaded.step(&mut Log::default(), &mut Fixed).unwrap();
    }
    assert_eq!(
        loaded.reveal().to,
        10,
        "the click after the fade shows the next segment"
    );
}

/// The first save loaded into an engine that ran on to each later frame: through the pages, the choice and its
/// answer fade, and the character's last fade.
#[test]
fn a_load_from_any_later_frame_starts_as_in_a_fresh_engine() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let save = loop {
        if let Ok(save) = engine.save() {
            break save;
        }
        engine.step(&mut Log::default(), &mut Fixed).unwrap();
    };
    let bytes = save.to_bytes().unwrap();
    for dirty in save.frame + 1..FRAMES {
        let mut played = Engine::new(&exec, Vec::new(), WHITE).unwrap();
        run(&mut played, &mut Log::default(), dirty);
        common::a_load_starts_clean(&exec, played, &bytes, 20, &mut Fixed);
    }
}

/// A save of a script whose labels stand elsewhere is refused though its memory fits, and one of the same script loads.
#[test]
fn a_save_of_another_script_is_refused() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let save = loop {
        if let Ok(save) = engine.save() {
            break save;
        }
        engine.step(&mut Log::default(), &mut Fixed).unwrap();
    };
    let mut other = exec.clone();
    other.labels.last_mut().unwrap().offset += 1;
    let mut engine = Engine::new(&other, Vec::new(), WHITE).unwrap();
    assert!(engine.load(save.clone(), &mut Fixed).is_err());
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    engine.load(save, &mut Fixed).unwrap();
}

/// A save the VM cannot take (its memory sized for another script) loaded into an engine at each later frame: the
/// load fails and the game runs on as an engine that never tried it.
#[test]
fn a_failed_load_leaves_the_game_as_it_was() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let save = loop {
        if let Ok(save) = engine.save() {
            break save;
        }
        engine.step(&mut Log::default(), &mut Fixed).unwrap();
    };
    let mut other = saves::Save::from_bytes(&save.to_bytes().unwrap()).unwrap();
    other.vm.memory.push(0);
    let bytes = other.to_bytes().unwrap();
    for dirty in save.frame + 1..FRAMES {
        let [mut tried, mut untouched] = [(); 2].map(|()| {
            let mut played = Engine::new(&exec, Vec::new(), WHITE).unwrap();
            run(&mut played, &mut Log::default(), dirty);
            played
        });
        let loaded = saves::Save::from_bytes(&bytes).unwrap();
        assert!(tried.load(loaded, &mut Fixed).is_err());
        common::steps_alike(&mut tried, &mut untouched, 20, &mut Fixed);
    }
}

/// A load draws the story layers in the order the script made them, though a later `<layer>` moved the first and a
/// character changed since: a move makes no layer.
#[test]
fn a_load_keeps_the_order_the_layers_were_made_in() {
    let exec = script(&[
        "<msgframe src='novel'>",
        "<layer id='2' src='p' position='50,0'>",
        "<char na='a' dr='d' ex='smile' pl='l' tm='0'>",
        "<layer id='1' src='p' position='100,0'>",
        "<layer id='2' position='150,0'>",
        "<char na='a' dr='' ex='frown' pl='' tm='0'>",
        "<layerwait>",
    ]);
    let places = |engine: &Engine<'_>| -> Vec<f32> {
        engine
            .scene
            .layers
            .iter()
            .filter_map(|layer| match &layer.content {
                Content::Picture(tiles) if tiles[0].texture == STORY => {
                    Some(layer.offset[0].round())
                }
                _ => None,
            })
            .collect()
    };
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let save = loop {
        if let Ok(save) = engine.save() {
            break save;
        }
        engine.step(&mut Log::default(), &mut Fixed).unwrap();
    };
    assert_eq!(places(&engine), [190.0, 130.0], "2 was made first");
    let mut loaded = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let bytes = save.to_bytes().unwrap();
    loaded
        .load(saves::Save::from_bytes(&bytes).unwrap(), &mut Fixed)
        .unwrap();
    for _ in 0..LOAD_FADE_FRAMES {
        loaded.step(&mut Log::default(), &mut Fixed).unwrap();
    }
    assert_eq!(places(&loaded), [190.0, 130.0]);
}

/// `<layerclear id>` takes off only the story layer of that `id` and `parent`: the other layer and the character stay,
/// a clear of a layer not shown (another id, or the right id under another parent) changes nothing and is counted, and
/// a save after the clear loads the same screen.
#[test]
fn a_layerclear_by_id_takes_off_that_layer_alone_and_a_load_keeps_it_off() {
    let exec = script(&[
        "<msgframe src='novel'>",
        "<char na='a' dr='d' ex='smile' pl='l' tm='0'>",
        "<layer id='1' src='p' position='50,0'>",
        "<layer id='2' src='p' position='200,0'>",
        "<layer parent='cutin' id='3' src='p' position='300,0'>",
        "<layerclear id='1'>",
        "<layerclear id='9'>",
        "<layerclear id='2' parent='cutin'>",
        "<layerclear id='3' parent='cutin' time='0.5'>",
        "<layerwait>",
        "<char na='a' dr='' ex='frown' pl='' tm='0'>",
    ]);
    let pictures = |engine: &Engine<'_>| -> Vec<(TextureId, f32)> {
        engine
            .scene
            .layers
            .iter()
            .filter_map(|layer| match &layer.content {
                Content::Picture(tiles) => Some((tiles[0].texture, layer.offset[0].round())),
                _ => None,
            })
            .collect()
    };
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut log = Log::default();
    let save = loop {
        if let Ok(save) = engine.save() {
            break save;
        }
        engine.step(&mut log, &mut Fixed).unwrap();
    };
    let not_shown = log
        .0
        .iter()
        .filter(|event| event.contains("layerclear of a layer not shown"))
        .count();
    assert_eq!(not_shown, 2, "id 9, and id 2 under parent cutin");
    // Layer 2 moved by position 200, 1.2 * 200 display pixels; the character stands at the left, 1.2 * (200 - 400).
    let kept = [(TextureId(2), 10.0 - 240.0), (STORY, 10.0 + 240.0)];
    assert_eq!(pictures(&engine), kept);

    let mut loaded = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let bytes = save.to_bytes().unwrap();
    loaded
        .load(saves::Save::from_bytes(&bytes).unwrap(), &mut Fixed)
        .unwrap();
    for _ in 0..LOAD_FADE_FRAMES {
        loaded.step(&mut Log::default(), &mut Fixed).unwrap();
    }
    assert_eq!(pictures(&loaded), kept);
}

/// A story layer showing a character through `<layer char-src>` comes back after a load, in the dress it named.
#[test]
fn a_load_keeps_a_layer_char_src() {
    let exec = script(&[
        "<msgframe src='novel'>",
        "<layer id='a' char-src='a smile d' position='50,0'>",
        "<wait time='1'>",
    ]);
    let pictures = |engine: &Engine<'_>| -> Vec<(TextureId, f32)> {
        engine
            .scene
            .layers
            .iter()
            .filter_map(|layer| match &layer.content {
                Content::Picture(tiles) => Some((tiles[0].texture, layer.offset[0].round())),
                _ => None,
            })
            .collect()
    };
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let save = loop {
        if !pictures(&engine).is_empty()
            && let Ok(save) = engine.save()
        {
            break save;
        }
        assert!(engine.frame < 30, "no save with the layer shown");
        engine.step(&mut Log::default(), &mut Fixed).unwrap();
    };
    let kept = [(TextureId(2), 10.0 + 60.0)];
    assert_eq!(pictures(&engine), kept);

    let mut loaded = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let bytes = save.to_bytes().unwrap();
    loaded
        .load(saves::Save::from_bytes(&bytes).unwrap(), &mut Fixed)
        .unwrap();
    for _ in 0..LOAD_FADE_FRAMES {
        loaded.step(&mut Log::default(), &mut Fixed).unwrap();
    }
    assert_eq!(pictures(&loaded), kept);
}

/// A character whose first `<char>` finds no picture keeps the screen's centre, 512, for its later pictures, and a load
/// keeps it too (pages-16, PC quick save and load at `ma_11_11_h`: the character's picture stood at the same x before
/// the save and after the load).
#[test]
fn a_load_keeps_the_centre_of_a_character_made_without_a_picture() {
    let exec = script(&[
        "<msgframe src='novel'>",
        "<char na='a' ex='e' tm='0'>",
        "<char na='a' dr='d' ex='smile' pl='c' tm='0'>",
        "<wait time='1'>",
    ]);
    let pictures = |engine: &Engine<'_>| -> Vec<(TextureId, f32)> {
        engine
            .scene
            .layers
            .iter()
            .filter_map(|layer| match &layer.content {
                Content::Picture(tiles) if !tiles.is_empty() => {
                    Some((tiles[0].texture, layer.offset[0].round()))
                }
                _ => None,
            })
            .collect()
    };
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let save = loop {
        if !pictures(&engine).is_empty()
            && let Ok(save) = engine.save()
        {
            break save;
        }
        assert!(engine.frame < 30, "no save with the character shown");
        engine.step(&mut Log::default(), &mut Fixed).unwrap();
    };
    let kept = pictures(&engine);
    assert_eq!(kept, [(TextureId(2), 112.0f32.mul_add(-1.2, 10.0).round())]);

    let mut loaded = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let bytes = save.to_bytes().unwrap();
    loaded
        .load(saves::Save::from_bytes(&bytes).unwrap(), &mut Fixed)
        .unwrap();
    for _ in 0..LOAD_FADE_FRAMES {
        loaded.step(&mut Log::default(), &mut Fixed).unwrap();
    }
    assert_eq!(pictures(&loaded), kept);
}

/// A save during a story layer's picture change loads at the change's end: the new picture alone, as the standing
/// `<layer>` keeps no time.
#[test]
fn a_save_mid_change_loads_the_new_picture_alone() {
    let exec = script(&[
        "<msgframe src='novel'>",
        "<layer id='1' src='p'>",
        "<layer id='1' src='p' time='10'>",
        "<char na='a' dr='d' ex='frown' pl='c' tm='0'>",
    ]);
    let crossfading = |engine: &Engine<'_>| {
        engine
            .scene
            .layers
            .iter()
            .any(|layer| matches!(layer.content, Content::Crossfade(_)))
    };
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let save = loop {
        engine.step(&mut Log::default(), &mut Fixed).unwrap();
        if let Ok(save) = engine.save() {
            break save;
        }
    };
    assert!(crossfading(&engine), "the save is taken mid-change");

    let mut loaded = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    loaded
        .load(
            saves::Save::from_bytes(&save.to_bytes().unwrap()).unwrap(),
            &mut Fixed,
        )
        .unwrap();
    loaded.step(&mut Log::default(), &mut Fixed).unwrap();
    assert!(!crossfading(&loaded));
    assert!(loaded.scene.layers.iter().any(|layer| matches!(
        &layer.content,
        Content::Picture(tiles) if tiles[0].texture == STORY
    )));
}

/// Save to a slot at a key wait, list the page, and load the slot into a fresh engine: it runs on as the unbroken run.
#[test]
fn a_slot_saved_lists_and_loads_as_the_unbroken_run() {
    use saves::slot::{self, Kind, Memory, Slot, State, THUMB_HEIGHT, THUMB_WIDTH, Thumbnail};

    let exec = exec();
    let mut unbroken = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut log = Log::default();
    let mut store = Memory {
        frame: Some(Thumbnail(vec![
            7;
            usize::from(THUMB_WIDTH)
                * usize::from(THUMB_HEIGHT)
                * 4
        ])),
        ..Memory::default()
    };
    let mut events = None;
    while unbroken.frame < FRAMES {
        if events.is_none()
            && unbroken
                .save_slot(&mut store, Slot::save(7), String::new())
                .is_ok()
        {
            events = Some(log.0.len());
        }
        let next = unbroken.frame + 1;
        run(&mut unbroken, &mut log, next);
    }
    let events = events.expect("a key wait to save at");
    let (_, stored) = slot::load(&store, Slot::save(7)).unwrap();
    let page = slot::page(&store, Kind::Save, 7..13, stored.script).unwrap();
    assert!(
        matches!(&page[0], State::Filled { head, .. } if head.thumbnail == store.frame.clone().unwrap())
    );
    assert!(page[1..].iter().all(|state| *state == State::Empty));
    assert_eq!(
        slot::newest(&store, Kind::Save).unwrap(),
        Some(Slot::save(7))
    );

    let mut loaded = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    loaded.load_slot(&store, Slot::save(7), &mut Fixed).unwrap();
    let mut after = Log::default();
    run(&mut loaded, &mut after, FRAMES + LOAD_FADE_FRAMES);
    assert_eq!(after.0, log.0[events..]);
    assert_eq!(loaded.scene.layers.len(), unbroken.scene.layers.len());
    assert_eq!(shown(loaded.reveal()), shown(unbroken.reveal()));
}

/// Auto runs through a timed wait and turns every page to the choice, then leaves the choice to the reader, still on.
#[test]
fn auto_turns_through_a_timed_wait_and_waits_at_a_choice() {
    let exec = script(&["<wait time='1'>", "<layerwait>"]);
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = engine::Mode::Play;
    engine.auto.on = true;
    let mut log = Log::default();
    while engine.choice().is_none() && engine.frame < 900 {
        engine.step(&mut log, &mut Fixed).unwrap();
    }
    assert!(
        engine.choice().is_some(),
        "auto reached the choice by frame 900"
    );
    let at_choice = engine.frame;
    while engine.frame < at_choice + 300 {
        engine.step(&mut log, &mut Fixed).unwrap();
    }
    assert!(engine.choice().is_some(), "auto picks nothing");
    assert!(engine.auto.on);
    engine.answer(PICK, &mut log).unwrap();
    while engine.end.is_none() && engine.frame < at_choice + 600 {
        engine.step(&mut log, &mut Fixed).unwrap();
    }
    assert!(
        engine.end.is_some(),
        "the script runs on to its end after the pick"
    );
}

/// Runs a play-mode `engine` as a platform does, the store read around each step, the thumbnail captured when asked
/// and the reader's Confirm every tenth frame, until its choice shows and `after` more frames pass.
fn play_to_choice(engine: &mut Engine<'_>, store: &mut saves::slot::Memory, after: u64) {
    let mut shown = None;
    while shown.is_none_or(|at| engine.frame < at + after) {
        assert!(engine.frame < 600, "the choice shows");
        if std::mem::take(&mut engine.wants_thumbnail) {
            store.frame = Some(saves::slot::Thumbnail(vec![
                7;
                usize::from(
                    saves::slot::THUMB_WIDTH
                ) * usize::from(
                    saves::slot::THUMB_HEIGHT
                ) * 4
            ]));
        }
        engine.file_io(store, &mut Fixed);
        if shown.is_none() && engine.frame % 10 == 9 {
            engine
                .input(engine::Input::Confirm, &mut Log::default())
                .unwrap();
        }
        engine.step(&mut Log::default(), &mut Fixed).unwrap();
        engine.file_io(store, &mut Fixed);
        if shown.is_none() && engine.choice().is_some() {
            shown = Some(engine.frame);
        }
    }
}

fn auto_slots(store: &saves::slot::Memory) -> Vec<u32> {
    let mut numbers: Vec<u32> = store
        .files
        .iter()
        .filter_map(|(name, _)| saves::slot::Slot::from_file_name(name))
        .filter(|slot| slot.kind == saves::slot::Kind::Auto)
        .map(|slot| slot.number)
        .collect();
    numbers.sort_unstable();
    numbers
}

/// A shown choice takes one auto save into the slot after the newest auto slot, a ring of six, while `AutoSave` is on,
/// and none while it is off (files-13: message 117 asks for it; files-9: `0x61e170` once a page, `0x627bc0`'s slot).
#[test]
fn a_shown_choice_takes_one_auto_save_into_the_next_auto_slot() {
    let exec = exec();
    let mut store = saves::slot::Memory::default();
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    engine.run.mode = engine::Mode::Play;
    play_to_choice(&mut engine, &mut store, 30);
    assert_eq!(auto_slots(&store), [1], "one auto save at the choice");
    let (head, _) = saves::slot::load(
        &store,
        saves::slot::Slot::from_file_name(&store.files[0].0).unwrap(),
    )
    .unwrap();
    assert!(
        head.thumbnail.0.iter().all(|&byte| byte == 7),
        "the frame's thumbnail"
    );

    let mut again = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    again.run.mode = engine::Mode::Play;
    play_to_choice(&mut again, &mut store, 15);
    assert_eq!(auto_slots(&store), [1, 2], "the slot after the newest");
    for _ in 0..5 {
        let mut next = Engine::new(&exec, Vec::new(), WHITE).unwrap();
        next.run.mode = engine::Mode::Play;
        play_to_choice(&mut next, &mut store, 15);
    }
    assert_eq!(auto_slots(&store), [1, 2, 3, 4, 5, 6]);
    assert_eq!(
        saves::slot::newest(&store, saves::slot::Kind::Auto).unwrap(),
        Some(saves::slot::Slot {
            kind: saves::slot::Kind::Auto,
            number: 1
        }),
        "the seventh wraps to slot 1"
    );

    let mut off = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    off.run.mode = engine::Mode::Play;
    off.set_config("AutoSave", "FALSE".to_owned());
    let mut quiet = saves::slot::Memory::default();
    play_to_choice(&mut off, &mut quiet, 3);
    assert_eq!(auto_slots(&quiet), Vec::<u32>::new(), "AutoSave off");
}

/// An auto save on a full card says so, once, in our own notice (gaps-1: the PC tells nothing), and the store keeps
/// what it held; the next choice's failure stays quiet.
#[test]
fn an_auto_save_on_a_full_card_tells_once() {
    let exec = exec();
    let mut store = saves::slot::Memory {
        full: true,
        ..saves::slot::Memory::default()
    };
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    engine.run.mode = engine::Mode::Play;
    play_to_choice(&mut engine, &mut store, 30);
    assert_eq!(auto_slots(&store), Vec::<u32>::new());
    assert_eq!(
        engine.yes_no.as_ref().map(engine::yes_no::YesNo::prompt),
        Some(engine::UNWRITTEN),
        "{:?}",
        engine.run.missing
    );
}

/// A pick during the options' fade in is dropped and the auto save still waits for the faded-in frame (leftovers-10
/// runs e2, e3).
#[test]
fn a_pick_during_the_options_fade_in_is_dropped() {
    let exec = exec();
    let mut store = saves::slot::Memory::default();
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    engine.run.mode = engine::Mode::Play;
    let mut shown = None;
    let mut asked = None;
    while asked.is_none() {
        assert!(engine.frame < 600, "the thumbnail is asked for");
        if std::mem::take(&mut engine.wants_thumbnail) {
            asked = Some(engine.frame);
            store.frame = Some(saves::slot::Thumbnail(vec![
                9;
                usize::from(
                    saves::slot::THUMB_WIDTH
                ) * usize::from(
                    saves::slot::THUMB_HEIGHT
                ) * 4
            ]));
        }
        engine.file_io(&mut store, &mut Fixed);
        if shown.is_none() && engine.frame % 10 == 9 {
            engine
                .input(engine::Input::Confirm, &mut Log::default())
                .unwrap();
        }
        if shown.is_some_and(|shown| engine.frame == shown + 3) {
            for input in [engine::Input::Forward, engine::Input::Confirm] {
                engine.input(input, &mut Log::default()).unwrap();
            }
        }
        engine.step(&mut Log::default(), &mut Fixed).unwrap();
        engine.file_io(&mut store, &mut Fixed);
        if shown.is_none() && engine.choice().is_some() {
            shown = Some(engine.frame);
        }
    }
    assert!(engine.choice().is_some(), "the choice stays open");
    assert_eq!(
        asked.unwrap() - shown.unwrap(),
        14,
        "the first frame with the options whole"
    );
}

/// The choice's auto save takes its thumbnail right after the first frame that draws its options at the end of their
/// fade in, as the PC starts it in the main loop's pass after that frame (saves-8 run c, nothing held: options first
/// drawn at alpha 0.210, the save's draw right after the frame at 1.000, its thumbnail byte-equal to one under a held
/// skip, which draws them whole at once). A load of that save shows the choice again and takes no second auto save,
/// neither at the load nor at the pick (files-18 run 4, 89805 ms).
#[test]
fn a_choices_auto_save_shows_its_options_and_its_load_takes_none() {
    let exec = exec();
    let mut store = saves::slot::Memory::default();
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    engine.run.mode = engine::Mode::Play;
    let mut shown = None;
    let mut asked = None;
    while asked.is_none() {
        assert!(engine.frame < 600, "the thumbnail is asked for");
        if std::mem::take(&mut engine.wants_thumbnail) {
            asked = Some(engine.frame);
            store.frame = Some(saves::slot::Thumbnail(vec![
                9;
                usize::from(
                    saves::slot::THUMB_WIDTH
                ) * usize::from(
                    saves::slot::THUMB_HEIGHT
                ) * 4
            ]));
        }
        engine.file_io(&mut store, &mut Fixed);
        if shown.is_none() && engine.frame % 10 == 9 {
            engine
                .input(engine::Input::Confirm, &mut Log::default())
                .unwrap();
        }
        engine.step(&mut Log::default(), &mut Fixed).unwrap();
        engine.file_io(&mut store, &mut Fixed);
        if shown.is_none() && engine.choice().is_some() {
            shown = Some(engine.frame);
        }
    }
    let (shown, asked) = (shown.unwrap(), asked.unwrap());
    // `shown` is the frame after the one that stopped at message 117 and drew the options, their fade one frame in;
    // the ask comes before the next step, so the frame captured is the 15th with the options, 0.5 s into the fade.
    assert_eq!(asked - shown, 14, "the first frame with the options whole");
    assert_eq!(auto_slots(&store), [1], "saved once captured");
    let slot = saves::slot::Slot {
        kind: saves::slot::Kind::Auto,
        number: 1,
    };
    let (head, _) = saves::slot::load(&store, slot).unwrap();
    assert!(
        head.thumbnail.0.iter().all(|&byte| byte == 9),
        "the frame captured at the ask"
    );

    let mut log = Log::default();
    engine.load_slot(&store, slot, &mut Fixed).unwrap();
    for _ in 0..30 {
        engine.file_io(&mut store, &mut Fixed);
        engine.step(&mut log, &mut Fixed).unwrap();
        engine.file_io(&mut store, &mut Fixed);
    }
    assert!(engine.choice().is_some(), "the choice shows again");
    assert!(!engine.wants_thumbnail, "no frame asked for");
    engine.answer(PICK, &mut log).unwrap();
    for _ in 0..60 {
        engine.file_io(&mut store, &mut Fixed);
        engine.step(&mut log, &mut Fixed).unwrap();
        engine.file_io(&mut store, &mut Fixed);
    }
    assert_eq!(auto_slots(&store), [1], "no second auto save");
}

/// A pick made before the auto save is due still takes it, and the save holds the choice open, as the PC's does
/// (leftovers-7 run g2: Return 264 ms after message 117, the pick resumed the script, the file came ~330 ms on, and its
/// boot showed the options again; run b the same with Return at 358 ms).
#[test]
fn a_pick_before_the_auto_save_is_due_saves_the_choice_open() {
    let exec = exec();
    let mut store = saves::slot::Memory::default();
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    engine.run.mode = engine::Mode::Play;
    play_to_choice(&mut engine, &mut store, 3);
    engine.answer(PICK, &mut Log::default()).unwrap();
    for _ in 0..40 {
        if std::mem::take(&mut engine.wants_thumbnail) {
            store.frame = Some(saves::slot::Thumbnail(vec![
                7;
                usize::from(
                    saves::slot::THUMB_WIDTH
                ) * usize::from(
                    saves::slot::THUMB_HEIGHT
                ) * 4
            ]));
        }
        engine.file_io(&mut store, &mut Fixed);
        engine.step(&mut Log::default(), &mut Fixed).unwrap();
    }
    assert!(engine.choice().is_none(), "the pick resumed the script");
    assert!(
        !engine
            .run
            .missing
            .iter()
            .any(|(_, what)| what.starts_with("auto save")),
        "{:?}",
        engine.run.missing
    );
    assert_eq!(auto_slots(&store), [1], "the auto save is taken");

    let slot = saves::slot::Slot {
        kind: saves::slot::Kind::Auto,
        number: 1,
    };
    let mut loaded = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    loaded.load_slot(&store, slot, &mut Fixed).unwrap();
    loaded.step(&mut Log::default(), &mut Fixed).unwrap();
    assert!(loaded.choice().is_some(), "the save holds the choice open");
}

#[test]
fn a_load_inside_a_looping_shake_starts_still() {
    let exec = script(&[
        "<shake src='shakeloop?amp=5&time=0.5'>",
        "<msgframe src='novel'>",
    ]);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let save = loop {
        if let Ok(save) = engine.save() {
            break save;
        }
        engine.step(&mut Log::default(), &mut Fixed).unwrap();
    };
    assert_eq!(engine.shake.map(|shake| shake.looping), Some(true));

    let mut loaded = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    loaded
        .load(
            saves::Save::from_bytes(&save.to_bytes().unwrap()).unwrap(),
            &mut Fixed,
        )
        .unwrap();
    loaded.step(&mut Log::default(), &mut Fixed).unwrap();
    assert_eq!(loaded.shake, None);
}

/// `0x55cfd0`, which ends a shake, has five callers: the tag, a native, the scene's reset `0x657c50`, `0x6599d0` and
/// the `shake-src` setter `0x65ad66`. Neither `<cg>` nor skip is one of them.
#[test]
fn a_looping_shake_runs_on_through_a_cg_and_a_skip() {
    let exec = script(&[
        "<shake src='shakeloop?amp=5&time=0.5'>",
        "<cg src='p' time='0'>",
    ]);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    engine
        .input(engine::Input::Skip, &mut Log::default())
        .unwrap();
    for _ in 0..40 {
        engine.step(&mut Log::default(), &mut Fixed).unwrap();
    }
    assert_eq!(engine.shake.map(|shake| shake.looping), Some(true));
}

/// A `<layer>` move still running at the save runs on after the load from where it stood, as the PC's load of a save
/// under a pan does (coverage-2: `ka_13_13_m`), not jumping to its end.
#[test]
fn a_move_running_at_the_save_runs_on_after_the_load() {
    let exec = script(&[
        "<msgframe src='novel'>",
        "<layer id='1' src='p' position='0,0'>",
        "<layer id='1' position='-400,0' time='60'>",
        "<char na='a' dr='d' ex='smile' pl='l' tm='0'>",
    ]);
    let offset = |engine: &Engine<'_>| -> Vec<f32> {
        engine
            .scene
            .layers
            .iter()
            .filter(|layer| matches!(&layer.content, Content::Picture(tiles) if tiles[0].texture == STORY))
            .map(|layer| layer.offset[0])
            .collect()
    };
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut log = Log::default();
    let save = loop {
        if let Ok(save) = engine.save() {
            break save;
        }
        engine.step(&mut log, &mut Fixed).unwrap();
    };
    let mut loaded = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let bytes = save.to_bytes().unwrap();
    loaded
        .load(saves::Save::from_bytes(&bytes).unwrap(), &mut Fixed)
        .unwrap();
    let mut moving = Vec::new();
    for _ in 0..LOAD_FADE_FRAMES + 30 {
        engine.step(&mut log, &mut Fixed).unwrap();
        loaded.step(&mut Log::default(), &mut Fixed).unwrap();
        moving.push(offset(&engine));
    }
    assert_eq!(offset(&loaded), offset(&engine));
    assert_ne!(moving.first(), moving.last(), "the move still runs");
}

/// A `<layercamera>` pan still running at the save runs on after the load from where it stood, by the `<layer>`'s rule,
/// not jumping to its end, as on the PC (saves-6: `ma_13_13_r2`'s pan saved 1.77 s into its 5 s ends 3.97 s after the
/// load). A pan the skip ran ahead stands as far on after the load.
#[test]
fn a_camera_pan_running_at_the_save_runs_on_after_the_load() {
    const SKIPPED: std::ops::Range<u64> = 95..115;
    let exec = script(&[
        "<msgframe src='novel'>",
        "<cg src='p' time='0'>",
        "<wait time='3'>",
        "<layercamera zoom='2' time='0'>",
        "<layercamera position='200,300' time='60'>",
        "<char na='a' dr='d' ex='smile' pl='l' tm='0'>",
    ]);
    let view = |engine: &Engine<'_>| {
        let now = engine::frame_time(engine.frame) + engine.camera.ahead;
        (
            engine.camera.position.map(|pan| pan.at(now)),
            engine.camera.zoom.at(now),
        )
    };
    for skipped in [false, true] {
        let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
        let mut log = Log::default();
        let save = loop {
            if let Ok(save) = engine.save() {
                break save;
            }
            engine.skip.on = skipped && SKIPPED.contains(&engine.frame);
            engine.step(&mut log, &mut Fixed).unwrap();
        };
        assert_eq!(engine.camera.ahead > 0, skipped);
        engine.skip.on = false;
        let mut loaded = Engine::new(&exec, Vec::new(), WHITE).unwrap();
        let bytes = save.to_bytes().unwrap();
        loaded
            .load(saves::Save::from_bytes(&bytes).unwrap(), &mut Fixed)
            .unwrap();
        let mut moving = Vec::new();
        for _ in 0..LOAD_FADE_FRAMES + 30 {
            engine.step(&mut log, &mut Fixed).unwrap();
            loaded.step(&mut Log::default(), &mut Fixed).unwrap();
            moving.push(view(&engine));
        }
        assert_eq!(view(&loaded), view(&engine));
        assert_ne!(moving.first(), moving.last(), "the pan still runs");
    }
}

/// A skip held into a choice shows its options whole on their first frame, no fade in, and the choice's auto save
/// takes that frame (saves-7 run a2, Ctrl held: every option quad at alpha 0xff on the first frame that draws them,
/// the save's draw right after it). A toggled skip fades them in as at normal pace (saves-8 run d2: 0.199 on the first
/// frame, the save right after the frame at 1.000). Either way the skip waits at the choice, still on.
#[test]
fn a_held_skip_into_a_choice_shows_its_options_whole_at_once() {
    let exec = exec();
    for held in [true, false] {
        let mut store = saves::slot::Memory::default();
        let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
        engine.run.mode = engine::Mode::Play;
        engine.set_config("SkipMode", "all".to_owned());
        let mut first = None;
        let mut asked = None;
        while asked.is_none() {
            assert!(engine.frame < 600, "the thumbnail is asked for");
            if std::mem::take(&mut engine.wants_thumbnail) {
                asked = Some(engine.frame);
            }
            // A toggle is one press, released at once; a hold keeps the button down to the choice.
            engine.skip.held = held || engine.frame == 2;
            engine.step(&mut Log::default(), &mut Fixed).unwrap();
            engine.file_io(&mut store, &mut Fixed);
            if first.is_none() && !engine.choice_screen.texts.is_empty() {
                first = Some(engine.frame);
                let opacity = engine.choice_screen.texts[0].opacity;
                let whole = (opacity - 1.0).abs() < 1e-6;
                assert_eq!(
                    whole, held,
                    "held {held}: first frame's options at {opacity}"
                );
            }
        }
        assert!(engine.skip.on, "held {held}: the skip waits at the choice");
        let frames = asked.unwrap() - first.unwrap();
        assert_eq!(
            frames,
            if held { 0 } else { 14 },
            "held {held}: the auto save's frame"
        );
    }
}

/// The page and its revealed records' end after a load, then after a lift, the button pressed before the load or not.
fn page_after_a_lift(pressed: bool) -> ((Vec<u32>, usize), (Vec<u32>, usize)) {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    engine.run.mode = engine::Mode::Play;
    for _ in 0..60 {
        engine.step(&mut Log::default(), &mut Fixed).unwrap();
    }
    let save = engine.save().unwrap();
    if pressed {
        engine
            .input(Input::Press { x: 480.0, y: 272.0 }, &mut Log::default())
            .unwrap();
    }
    engine
        .load(
            saves::Save::from_bytes(&save.to_bytes().unwrap()).unwrap(),
            &mut Fixed,
        )
        .unwrap();
    for _ in 0..30 {
        engine.step(&mut Log::default(), &mut Fixed).unwrap();
    }
    let loaded = (engine.page.clone(), engine.reveal().to);
    engine
        .input(Input::Tap { x: 480.0, y: 272.0 }, &mut Log::default())
        .unwrap();
    for _ in 0..30 {
        engine.step(&mut Log::default(), &mut Fixed).unwrap();
    }
    (loaded, (engine.page.clone(), engine.reveal().to))
}

/// A left button pressed before a load and lifted after it turns no page, as the PC's (leftovers-29 r2: 0 script
/// calls in the 14 s after the lift); a lift alone after the load is a click.
#[test]
fn a_button_held_through_a_load_lifts_with_no_click() {
    let (saved, held) = page_after_a_lift(true);
    assert_eq!(held, saved, "the held button's lift turns no page");
    let (saved, clicked) = page_after_a_lift(false);
    assert_ne!(clicked, saved, "a click after the load turns the page");
}
