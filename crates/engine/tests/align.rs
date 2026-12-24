//! Message 173 sets where the window places its text block, through the PC's position table, for every page until
//! the next message 173.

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
}

struct Ignore;

impl Sink for Ignore {
    fn event(&mut self, _: &Event<'_>) {}
}

/// Message 173 centres the block for the first page and puts it at the top again for the second.
fn exec() -> Exec {
    let mut script = Script::new();
    script.text("x");
    script.send(173, 1, 0).page(0);
    script.send(173, 0, 0).page(0);
    script.build()
}

#[test]
fn message_173_places_the_pages_after_it_until_the_next_one() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();

    engine.step(&mut Ignore, &mut NoPictures).unwrap();
    assert_eq!(engine.page, [0]);
    assert_eq!(engine.align, Align::from_flags(0x10));

    while engine.pages.is_empty() {
        assert!(engine.frame < 60, "the page never turns");
        engine.step(&mut Ignore, &mut NoPictures).unwrap();
    }
    assert_eq!(engine.pages, [(vec![0], Align::from_flags(0x10), NOVEL)]);
    assert_eq!(engine.page, [0]);
    assert_eq!(engine.align, Align::TOP);
    assert!(engine.natives.unknown.is_empty());
}
