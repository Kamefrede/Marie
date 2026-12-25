//! A full-screen movie (message 240, `MALIE_MOVIE`): the PC's `<movie>` expansion hides the window, the movie plays
//! once as the background, and the script waits until it ends or the reader skips it, then the window shows again.

use engine::{Engine, Input, MaskError, Pictures};
use format::exec::Exec;
use gfx::TextureId;
use scene::{Content, Layer, Tile, Tween};
use test_script::Script;
use trace::{Event, Sink};

/// The engine start's `normal` message frame, read before the first page; no boxes, so pages keep the default box.
const NORMAL_FRAME: &str = "<svg width='1280px' height='720px'></svg>";

const MOVIE: TextureId = TextureId(1);
/// Ten movie frames at 30 a second.
const LENGTH: u64 = 333_333;
/// Their packet times: whole ms on the 30 a second grid.
const PACKETS: [u64; 10] = [
    0, 33_000, 67_000, 100_000, 133_000, 167_000, 200_000, 233_000, 267_000, 300_000,
];

struct OneMovie;

impl Pictures for OneMovie {
    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        Ok((path == "screen/messageframe/normal.svg").then(|| NORMAL_FRAME.to_owned()))
    }

    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        assert_eq!(name, "m");
        Ok(Some(Layer {
            content: Content::Movie {
                tile: Tile {
                    texture: MOVIE,
                    x: 0,
                    y: 0,
                    width: 800,
                    height: 600,
                    shown: [800, 600],
                    border: 0,
                },
                start: 0,
                length: LENGTH,
                once: false,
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

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Err(MaskError::Failed(format!("no mask {name}")))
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

/// A film, then the end. `MALIE_MOVIE` sends the bare movie name, as on the real `exec.dat` (movies-gate: message 240
/// at first boot carries `mv_01e`).
fn exec() -> Exec {
    Script::new().film("m").build()
}

/// Steps until the script ends, giving `input` before frame `at`; returns the frame the script ended on and the movie
/// packet shown after it.
fn run(input: Option<(u64, Input)>, tags: &mut Tags) -> (u64, Vec<(TextureId, u64, bool)>) {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    let mut shown = Vec::new();
    while engine.end.is_none() {
        assert!(engine.frame < 100, "the movie wait never ends");
        if let Some((at, input)) = input
            && engine.frame == at
        {
            engine.input(input, tags).unwrap();
        }
        engine.step(tags, &mut OneMovie).unwrap();
        shown = engine
            .scene
            .movie_clocks(engine::frame_time(engine.frame))
            .into_iter()
            .map(|(texture, clock, once)| {
                let packet = scene::movie_packet(&PACKETS, LENGTH, clock, once);
                (texture, packet, once)
            })
            .collect();
    }
    assert_eq!(engine.run.missing, []);
    assert!(engine.natives.unknown.is_empty());
    (engine.frame - 1, shown)
}

#[test]
fn the_script_waits_for_the_movie_to_end_and_the_window_shows_after() {
    let mut tags = Tags::default();
    let (end, shown) = run(None, &mut tags);
    assert_eq!(
        tags.0,
        [
            "movie",
            "msgframe",
            "layer",
            "layerclear",
            "layerclear",
            "layerwait",
            "msgframe"
        ]
    );
    // The movie starts on frame 0 and its 333,333 us end on frame 10.
    assert_eq!(end, 10);
    assert_eq!(shown, [(MOVIE, 9, true)], "the movie holds its last frame");

    let mut confirmed = Tags::default();
    let (confirm_end, _) = run(Some((3, Input::Confirm)), &mut confirmed);
    assert_eq!(confirm_end, end, "a click does not end the movie");

    let mut skipped = Tags::default();
    let (skip_end, held) = run(Some((3, Input::Skip)), &mut skipped);
    assert_eq!(skip_end, 3, "a skip ends the movie on its frame");
    assert_eq!(
        held,
        [(MOVIE, 2, true)],
        "the movie holds the frame shown at the skip"
    );
    assert_eq!(skipped.0, tags.0);
}

/// Display Aspect Ratio switched twice inside a film: each frame shows it at that frame's shape, and its clock and its
/// end stay those of a film left alone.
#[test]
fn a_film_runs_on_through_a_switch_of_the_aspect_ratio() {
    let play = |switches: &[(u64, &str)]| {
        let exec = exec();
        let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
        let mut frames = Vec::new();
        while engine.end.is_none() {
            assert!(engine.frame < 100, "the movie wait never ends");
            if let Some((_, value)) = switches.iter().find(|(at, _)| *at == engine.frame) {
                engine.set_config("AspectRatio", (*value).to_owned());
            }
            let list = engine.step(&mut Tags::default(), &mut OneMovie).unwrap();
            let film = list.passes.last().unwrap().quads.iter();
            let film = film.filter(|quad| quad.source == gfx::Source::Texture(MOVIE));
            let widths: Vec<f32> = film
                .map(|quad| quad.corners[3][0] - quad.corners[0][0])
                .collect();
            let clocks = engine.scene.movie_clocks(engine::frame_time(engine.frame));
            frames.push((widths, clocks));
        }
        frames
    };
    let alone = play(&[]);
    let switched = play(&[(3, "4:3"), (7, "16:9")]);
    assert_eq!(alone.len(), switched.len());
    for (at, (alone, switched)) in alone.iter().zip(&switched).enumerate() {
        let width = if (3..7).contains(&at) { 600.0 } else { 800.0 };
        assert_eq!(alone.0, [800.0]);
        assert_eq!(switched.0, [width], "frame {at}");
        assert_eq!(alone.1, switched.1, "frame {at}");
    }
}

/// The PC's movie wait `0x65b830` holds while the movie plays and the skip check `0x5096f0` fails
/// (research/pc-reference-hooks.md): a skip running, at either speed, ends the movie on the frame it meets it.
#[test]
fn a_running_skip_ends_the_movie_at_once_at_either_speed() {
    for high in ["FALSE", "TRUE"] {
        let exec = exec();
        let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
        engine.set_config("SkipMode", "all".to_owned());
        engine.set_config("SkipSpeedHigh", high.to_owned());
        engine.skip.on = true;
        let mut tags = Tags::default();
        while engine.end.is_none() {
            assert!(engine.frame < 100, "the movie wait never ends");
            engine.step(&mut tags, &mut OneMovie).unwrap();
        }
        // The script ends on the film, so a high skip takes one more frame to put its first picture up.
        assert!(
            engine.frame <= 3,
            "SkipSpeedHigh {high}: ended on frame {}",
            engine.frame
        );
    }
}

/// Films whose first frame never comes, then a picture over them: the skip passes them at either speed without asking.
#[test]
fn a_skip_never_asks_for_a_film_it_passes() {
    struct NoFilm(usize);
    impl Pictures for NoFilm {
        fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
            OneMovie.screen(path)
        }
        fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
            if name == "after" {
                return OneMovie.picture("m");
            }
            self.0 += 1;
            Ok(None)
        }
        fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
            OneMovie.mask(name)
        }
    }
    for high in ["FALSE", "TRUE"] {
        let exec = Script::new()
            .film("m")
            .film("m")
            .tag("<cg src='after' time='0'>")
            .build();
        let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
        engine.set_config("SkipMode", "all".to_owned());
        engine.set_config("SkipSpeedHigh", high.to_owned());
        engine.skip.on = true;
        let mut pictures = NoFilm(0);
        let mut frames = 0;
        while engine.end.is_none() && frames < 100 {
            engine.step(&mut Tags::default(), &mut pictures).unwrap();
            frames += 1;
        }
        assert!(frames <= 4, "SkipSpeedHigh {high}: {frames} frames");
        assert_eq!(pictures.0, 0, "SkipSpeedHigh {high}: films asked for");
    }
}

/// The Vita's R sends `Skip` and holds the skip button down: a tap ends the movie and starts no skip behind it.
#[test]
fn a_tap_on_r_ends_the_movie_and_leaves_no_skip_running() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.pad = engine::Pad::Vita;
    let mut tags = Tags::default();
    for _ in 0..3 {
        engine.step(&mut tags, &mut OneMovie).unwrap();
    }
    engine.input(Input::Skip, &mut tags).unwrap();
    engine.input(Input::PageNext, &mut tags).unwrap();
    engine.skip.held = true;
    engine.step(&mut tags, &mut OneMovie).unwrap();
    assert!(engine.end.is_some(), "the movie ended");
    assert!(!engine.skip.on);
}

/// `exec`'s film, then a page the reader turns.
fn film_then_page() -> Exec {
    Script::new().text("abcd").film("m").page(0).build()
}

/// A film, auto and a voice go on with the reader's hands off the pad, so the Vita stays awake for them; a page alone
/// lets it sleep.
#[test]
fn the_story_runs_by_itself_through_a_movie_auto_and_a_voice_and_not_at_a_page() {
    let exec = film_then_page();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = engine::Mode::Play;
    let mut tags = Tags::default();
    for _ in 0..3 {
        engine.step(&mut tags, &mut OneMovie).unwrap();
    }
    assert!(engine.runs_by_itself(), "a film plays");
    for _ in 0..200 {
        engine.step(&mut tags, &mut OneMovie).unwrap();
    }
    assert!(engine.reveal().to > 0, "the page came");
    assert!(!engine.runs_by_itself(), "the page waits for the reader");
    engine.auto.on = true;
    assert!(engine.runs_by_itself(), "auto turns it");
    engine.auto.on = false;
    engine.sounding.voice = true;
    assert!(engine.runs_by_itself(), "a voice sounds");
}

/// Measured under Wine (last-points `hfilm4`): H in a film plays `check` and the film runs on, the script waits at its
/// end until a click, `check` again, and the next page shows its window. Circle, which the PC has not, does nothing.
#[test]
fn a_hide_during_a_movie_holds_the_story_at_its_end_until_the_next_press() {
    let check = [engine::Audio::System(engine::SystemSe::Check)];
    for press in [Input::Hide, Input::Cancel] {
        let exec = film_then_page();
        let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
        engine.pad = engine::Pad::Vita;
        engine.run.mode = engine::Mode::Play;
        let mut tags = Tags::default();
        for _ in 0..3 {
            engine.step(&mut tags, &mut OneMovie).unwrap();
        }
        engine.audio.clear();
        engine.input(press, &mut tags).unwrap();
        let hides = press == Input::Hide;
        assert_eq!(engine.audio == check, hides, "{press:?}");
        for _ in 0..200 {
            engine.step(&mut tags, &mut OneMovie).unwrap();
        }
        assert_eq!(engine.reveal().to == 0, hides, "{press:?}: the story waits");
        if hides {
            engine.audio.clear();
            engine.input(Input::Confirm, &mut tags).unwrap();
            assert_eq!(engine.audio, check);
            for _ in 0..60 {
                engine.step(&mut tags, &mut OneMovie).unwrap();
            }
        }
        assert!(engine.reveal().to > 0, "the page came");
        assert!(engine.message_window.shown(), "{press:?}: its window shows");
    }
}
