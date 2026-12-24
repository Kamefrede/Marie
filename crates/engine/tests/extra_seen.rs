//! The Extra gallery's marks end to end: a `<cg>`, a layer's picture and a `<scene caption>` the script runs are kept
//! in the system file's `seen` and `scenes`, once each, and only names the gallery's lists hold.

use engine::{Engine, MaskError, Pictures, extra};
use format::exec::{Exec, Function, Label};
use gfx::TextureId;
use saves::system::{Found, System};
use scene::Layer;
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

struct Quiet;

impl Sink for Quiet {
    fn event(&mut self, _: &Event<'_>) {}
}

/// `main`: each of `tags` in turn, then the end.
fn exec(tags: &[&str]) -> Exec {
    exec_ending(tags, &[0x05])
}

/// [`exec`], with a page wait (message 221) before the end.
fn exec_waiting(tags: &[&str]) -> Exec {
    let mut end = Vec::new();
    for arg in [221_u32, 0] {
        end.push(0x0D);
        end.extend(arg.to_le_bytes());
    }
    end.extend([0x04, 1, 2, 0x0E, 0x05]);
    exec_ending(tags, &end)
}

fn exec_ending(tags: &[&str], end: &[u8]) -> Exec {
    let mut data = Vec::new();
    let mut code = Vec::new();
    for tag in tags {
        let offset = u16::try_from(data.len()).unwrap();
        data.extend(tag.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
        code.push(0x0A);
        code.extend(offset.to_le_bytes());
        code.extend([0x04, 0, 1, 0x0E]);
    }
    code.extend(end);
    Exec {
        variables: Vec::new(),
        memory_size: 16,
        functions: vec![
            Function {
                name: "tag".into(),
                id: 0,
                offset: 0,
            },
            Function {
                name: "FrameLayer_SendMessage".into(),
                id: 1,
                offset: 0,
            },
        ],
        labels: vec![Label {
            name: "main".into(),
            offset: 0,
        }],
        data,
        code,
        message_index: Vec::new(),
        messages: Vec::new(),
    }
}

fn gallery() -> extra::Gallery {
    extra::Gallery::new("\u{feff}cg,ev_a1,ev_a2,,\ncg,ev_b1,,,\n", "mv_1\nmv_101\n")
}

fn stored(engine: &mut Engine<'_>) -> System {
    let mut store = saves::slot::Memory::default();
    engine.store_system(&mut store).unwrap();
    let Found::Read(system) = saves::system::load(&mut store).unwrap() else {
        panic!("no system file");
    };
    system
}

#[test]
fn the_pictures_and_scenes_the_script_shows_are_kept_once_in_the_system_file() {
    let exec = exec(&[
        "<scene caption='one'>",
        "<cg src='ev_a2' time='0'>",
        "<cg src='bg_unlisted' time='0'>",
        "<layer id='a' src='ev_b1'>",
        "<cg src='ev_a2' time='0'>",
        "<scene caption='one'>",
        "<scene caption=''>",
        "<scene caption='two'>",
    ]);
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.gallery = gallery();

    for _ in 0..240 {
        engine.step(&mut Quiet, &mut NoPictures).unwrap();
    }

    let system = stored(&mut engine);
    assert_eq!(system.seen, ["ev_a2", "ev_b1"]);
    assert_eq!(system.scenes, ["one", "two"]);
    assert_eq!(extra::percent(&system, &engine.run.gallery.cgs), 66);
    assert!(
        engine.natives.unknown.is_empty(),
        "{:?}",
        engine.natives.unknown
    );
}

/// A new mark is in the file by the next page wait, so a player who leaves mid-chapter keeps it, and it is written once.
#[test]
fn a_new_mark_is_written_at_the_next_page_wait() {
    let exec = exec_waiting(&["<cg src='ev_a2' time='0'>"]);
    let mut store = saves::slot::Memory::default();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = engine::Mode::Play;
    engine.run.gallery = gallery();
    for _ in 0..60 {
        engine.step(&mut Quiet, &mut NoPictures).unwrap();
        engine.file_io(&mut store, &mut NoPictures);
    }
    assert!(engine.end.is_none(), "the page waits");
    let Found::Read(system) = saves::system::load(&mut store).unwrap() else {
        panic!("no system file at the page wait");
    };
    assert_eq!(system.seen, ["ev_a2"]);

    store.files.clear();
    for _ in 0..30 {
        engine.step(&mut Quiet, &mut NoPictures).unwrap();
        engine.file_io(&mut store, &mut NoPictures);
    }
    assert!(store.files.is_empty(), "nothing new, nothing written");
}

#[test]
fn without_the_gallery_lists_nothing_is_marked() {
    let exec = exec(&["<cg src='ev_a2' time='0'>"]);
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();

    for _ in 0..30 {
        engine.step(&mut Quiet, &mut NoPictures).unwrap();
    }

    assert_eq!(stored(&mut engine).seen, Vec::<String>::new());
}

#[test]
fn the_percent_counts_cg_variants_only_and_shows_1_for_any_seen() {
    let rows = (0..300)
        .map(|row| format!("cg,ev_{row}"))
        .collect::<Vec<_>>()
        .join("\n");
    let gallery = extra::Gallery::new(&rows, "mv_101\n");
    let mut system = System::default();
    assert_eq!(extra::percent(&system, &gallery.cgs), 0);
    extra::mark(&mut system, &gallery, extra::TITLE_MOVIE);
    assert_eq!(
        extra::percent(&system, &gallery.cgs),
        0,
        "a movie is not a CG"
    );
    extra::mark(&mut system, &gallery, "ev_0");
    assert_eq!(
        extra::percent(&system, &gallery.cgs),
        1,
        "1 of 300 floors to 0"
    );
    for row in 1..300 {
        extra::mark(&mut system, &gallery, &format!("ev_{row}"));
    }
    assert_eq!(extra::percent(&system, &gallery.cgs), 100);
}
