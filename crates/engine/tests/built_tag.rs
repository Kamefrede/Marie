//! Messages 230, 231 and 232 build a tag a piece at a time and run it, as the PC does (`0x64af30`): the script uses them
//! for `<novel enable='false'>` and `<novel enable='true'>`, which change nothing on the PC's screen.

use engine::{Engine, MaskError, Pictures};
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

#[derive(Default)]
struct Tags(Vec<String>);

impl Sink for Tags {
    fn event(&mut self, event: &Event<'_>) {
        if let Event::Tag { name, attrs } = event {
            let attrs: Vec<String> = attrs
                .iter()
                .map(|(key, value)| format!("{key}={value}"))
                .collect();
            self.0.push(format!("{name} {}", attrs.join(" ")));
        }
    }
}

/// `<novel enable='false'>`, `<novel enable='true'>`, then a page.
fn exec() -> Exec {
    let mut script = Script::new();
    for value in ["false", "true"] {
        let [tag, name, value] = ["novel", "enable", value].map(|text| script.string(text));
        script
            .send(230, tag, 0)
            .send(231, name, value)
            .send(232, 0, 0);
    }
    script.page(0).build()
}

#[test]
fn messages_230_to_232_run_the_novel_tag_they_build_and_it_changes_nothing() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    let mut tags = Tags::default();

    engine.step(&mut tags, &mut NoPictures).unwrap();

    assert_eq!(tags.0, ["novel enable=false", "novel enable=true"]);
    assert!(
        engine.natives.unknown.is_empty(),
        "{:?}",
        engine.natives.unknown
    );
}
