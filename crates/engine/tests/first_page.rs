//! The scenario's first page: no message wait precedes it, so the lookahead runs when the title dialog starts the
//! scenario, and the platform can rasterise the page's glyphs before it shows.

use engine::{Engine, MaskError, Pictures};
use format::exec::Exec;
use gfx::TextureId;
use scene::Layer;
use scene::page::Shown;
use scene::story::{SHORT, Style};
use scene::text::Align;
use test_script::Script;
use trace::{Event, Sink};

const FIRST_MESSAGE: u32 = 7;

struct NoPictures;

impl Pictures for NoPictures {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        Err(format!("no picture {name}"))
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Err(MaskError::Failed(format!("no mask {name}")))
    }

    fn chara(&mut self, name: &str, _: &str, _: &str) -> Result<Option<Layer>, String> {
        Err(format!("no character {name}"))
    }
}

struct Ignore;

impl Sink for Ignore {
    fn event(&mut self, _: &Event<'_>) {}
}

/// `main` opens the title dialog; the story shows one message's page.
fn exec() -> Exec {
    let mut script = Script::behind(|main| {
        main.dialog(441).stop();
    });
    // `title.nut` sets `f` before the scenario starts.
    script.variable("f", 0, 0);
    script.label(test_script::STORY).page(FIRST_MESSAGE).build()
}

#[test]
fn the_title_dialog_looks_ahead_to_the_first_page() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();

    engine.step(&mut Ignore, &mut NoPictures).unwrap();

    assert_eq!(engine.page, []);
    assert_eq!(
        engine.ahead,
        [Shown {
            messages: vec![FIRST_MESSAGE],
            column: SHORT,
            style: Style::new(None),
            align: Align::TOP,
            name: None,
        }]
    );
}
