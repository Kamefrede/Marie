//! Message 172 names the page's speaker until `_ms_clear` empties the page, as the PC's backlog entry holds it, and
//! the window shows that name with the page.

use engine::{Engine, MaskError, Pictures};
use format::exec::Exec;
use gfx::TextureId;
use scene::Layer;
use scene::text::{Align, Boxes, MESSAGE};
use test_script::Script;
use trace::{Event, Sink};

/// The boxes text lays out in when no frame SVG was read: the `novel` message box.
const NOVEL: Boxes = Boxes {
    message: MESSAGE,
    name: None,
};

struct NoPictures;

impl Pictures for NoPictures {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        Err(format!("no picture {name}"))
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Err(MaskError::Failed(format!("no mask {name}")))
    }

    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        if path != "screen/messageframe/novel.svg" {
            return Err(format!("no screen {path}"));
        }
        Ok(Some(
            "<svg width='1280px' height='720px'>
            <ui:custom id='message' x='203' y='485' width='868' height='160'/>
            <ui:custom id='name' x='203' y='444' width='290' height='27'/>
            </svg>"
                .to_owned(),
        ))
    }
}

struct Ignore;

impl Sink for Ignore {
    fn event(&mut self, _: &Event<'_>) {}
}

/// Message 0's page with speaker `A`, then its page again without one.
fn exec() -> Exec {
    Script::new().text("x").speaker("A").page(0).page(0).build()
}

#[test]
fn message_172_names_the_speaker_until_the_page_clears() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();

    engine.step(&mut Ignore, &mut NoPictures).unwrap();
    assert_eq!(engine.speaker.as_deref(), Some("A"));
    assert_eq!(engine.page, [0]);

    while engine.pages.is_empty() {
        assert!(engine.frame < 60, "the page never turns");
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
    }
    assert_eq!(engine.speaker, None);
    assert_eq!(engine.pages, [(vec![0], Align::TOP, NOVEL)]);
    assert!(engine.natives.unknown.is_empty());
}

/// [`exec`] in the `novel` frame, which has a name box.
fn framed() -> Exec {
    let mut script = Script::new();
    script.text("x").tag("<msgframe src='novel'>");
    script.speaker("A").page(0).page(0).build()
}

/// choice-4 run 1: the PC draws the speaker's name from the `MALIE_NAME` call's frame, fading in with the window's
/// show, and stops at the `_ms_clear` frame (frame 3961), a page before `name_show` hides the plate.
#[test]
fn the_name_shows_with_the_window_and_clears_with_the_page() {
    let exec = framed();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    let mut named = Vec::new();
    while engine.speaker.is_some() || named.is_empty() {
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
        named.push((engine.name().map(str::to_owned), engine.text_alpha()));
        assert!(named.len() < 100, "the page clears");
    }
    let (cleared, shown) = named.split_last().unwrap();
    assert!(
        shown.iter().all(|(name, _)| name.as_deref() == Some("A")),
        "the name shows on every frame of its page: {shown:?}"
    );
    assert!(
        shown.iter().any(|&(_, alpha)| alpha > 0.0 && alpha < 1.0),
        "the name shows while the window fades in: {shown:?}"
    );
    assert_eq!(cleared.0, None, "the clear drops the name with the page");
}

/// The PC draws the page text at its window's alpha on the two tween passes before, `v(t - 16.7 ms) v(t - 33.3 ms)`
/// (mask-fix-6 run 2), whatever our frame rate: 100 ms into the player's easeInSine hide that is cos(83.3 / 300 pi/2)
/// cos(66.7 / 300 pi/2). Two of our 30 fps frames before drew it at 66.7 and 33.3 ms, 33.3 ms late (pages-8).
#[test]
fn the_window_lags_the_pcs_two_passes_in_ms_at_our_frame_rate() {
    let exec = framed();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = engine::Mode::Play;
    for _ in 0..40 {
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
    }
    let hide = engine::frame_time(engine.frame);
    engine.input(engine::Input::Hide, &mut Ignore).unwrap();
    while engine::frame_time(engine.frame) <= hide + 100_000 {
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
    }
    assert_eq!(engine::frame_time(engine.frame - 1), hide + 100_000);
    let curve = |ms: f32| (ms / 300.0 * std::f32::consts::FRAC_PI_2).cos();
    let pc = curve(100.0 - 50.0 / 3.0) * curve(100.0 - 100.0 / 3.0);
    assert!(
        (engine.text_alpha() - pc).abs() < 1e-3,
        "ours {} vs the PC's {pc}",
        engine.text_alpha()
    );
}

/// reader-5 `hide6`: a hide while the page's voice sounds fades the frame, the close button, the page and the name
/// together (the four drawn windows' alphas 0.7, 1, 1, 1 before, 0.02 to 0.03 as the show comes back), plays `check`
/// and touches no voice (no stop or volume change logged for it). The name stays the page's, drawn at the text's alpha.
#[test]
fn the_players_hide_fades_the_name_with_the_window_and_plays_only_check() {
    let exec = framed();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = engine::Mode::Play;
    for _ in 0..40 {
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
    }
    assert_eq!(engine.name(), Some("A"));
    assert!(engine.text_alpha() >= 1.0);
    engine.audio.clear();
    engine.input(engine::Input::Hide, &mut Ignore).unwrap();
    assert_eq!(
        engine.audio,
        [engine::Audio::System(engine::SystemSe::Check)],
        "check only"
    );
    for _ in 0..20 {
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
    }
    assert_eq!(engine.name(), Some("A"), "the page keeps its name");
    assert!(
        engine.text_alpha() <= 0.0,
        "the name fades out with the window"
    );
}
