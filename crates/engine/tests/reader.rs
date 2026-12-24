//! Play mode: the reader's advance (Confirm or a tap) resumes a key wait whose page shows whole, and the pad's cursor and confirm answer a choice.

use engine::{Engine, Input, MaskError, Mode, Pictures};
use format::exec::Exec;
use gfx::TextureId;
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
}

/// The picks the script was handed.
#[derive(Default)]
struct Picks(Vec<(u32, u32)>);

impl Sink for Picks {
    fn event(&mut self, event: &Event<'_>) {
        if let Event::Choice { count, picked } = event {
            self.0.push((*count, *picked));
        }
    }
}

/// Message 7's page, a choice of three with the middle one hidden, then message 8's page.
fn exec() -> Exec {
    let mut script = Script::new();
    script.page(7);
    script.choice(&[("a", true), ("b", false), ("c", true)]);
    script.page(8).build()
}

fn steps(engine: &mut Engine<'_>, picks: &mut Picks, frames: u32) {
    for _ in 0..frames {
        engine.step(picks, &mut NoPictures).unwrap();
    }
}

#[test]
fn play_mode_holds_a_key_wait_until_the_reader_advances_and_the_cursor_picks() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = Mode::Play;
    let mut picks = Picks::default();

    steps(&mut engine, &mut picks, 10);
    assert_eq!(engine.page, [7]);
    assert_eq!(engine.choice(), None, "the key wait holds");

    engine
        .input(Input::Hover { x: 0.0, y: 0.0 }, &mut picks)
        .unwrap();
    engine.input(Input::Forward, &mut picks).unwrap();
    steps(&mut engine, &mut picks, 3);
    assert_eq!(engine.choice(), None, "only an advance resumes it");

    engine
        .input(Input::Tap { x: 0.0, y: 0.0 }, &mut picks)
        .unwrap();
    steps(&mut engine, &mut picks, 3);
    assert_eq!(
        engine.choice(),
        Some([0, 2].as_slice()),
        "the hidden option is not offered"
    );

    assert_eq!(engine.choice_focus, None, "no option is focused at show");
    engine.input(Input::Confirm, &mut picks).unwrap();
    assert!(
        picks.0.is_empty(),
        "Confirm with nothing focused picks nothing"
    );
    engine.input(Input::Back, &mut picks).unwrap();
    assert_eq!(
        engine.choice_focus,
        Some(1),
        "the first Back focuses the last option"
    );
    engine.input(Input::Forward, &mut picks).unwrap();
    assert_eq!(
        engine.choice_focus,
        Some(0),
        "the cursor wraps past the last option"
    );
    engine.input(Input::Back, &mut picks).unwrap();
    assert_eq!(
        engine.choice_focus,
        Some(1),
        "the cursor wraps past the first option"
    );
    engine.input(Input::Confirm, &mut picks).unwrap();
    assert_eq!(picks.0, [(3, 2)]);
    steps(&mut engine, &mut picks, 15);
    assert!(
        engine.page.is_empty(),
        "the options' fade out holds the script"
    );
    steps(&mut engine, &mut picks, 1);
    assert_eq!(engine.page, [8]);
}

#[test]
fn compare_mode_resumes_a_key_wait_on_the_next_frame() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    let mut picks = Picks::default();

    steps(&mut engine, &mut picks, 12);
    assert_eq!(engine.choice(), Some([0, 2].as_slice()));
}
