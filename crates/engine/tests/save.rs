//! A save round trip: run some frames, save, load the bytes into a fresh engine and run on; the trace equals an
//! unbroken run's, and the screen is rebuilt from the save.

use engine::{Engine, Pictures};
use format::exec::{Exec, Function, Label};
use gfx::TextureId;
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
        }]),
        scale: 1.0,
        offset: [10.0, 20.0],
        opacity: Tween::constant(1.0),
        blend: gfx::Blend::Alpha,
    }
}

struct Fixed;

impl Pictures for Fixed {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        assert_eq!(name, "p");
        Ok(Some(picture(STORY)))
    }

    fn mask(&mut self, name: &str) -> Result<Option<TextureId>, String> {
        Err(format!("no mask {name}"))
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
}

#[derive(Default)]
struct Log(Vec<String>);

impl Sink for Log {
    fn event(&mut self, event: &Event<'_>) {
        self.0.push(format!("{event:?}"));
    }
}

/// `main`: a character at the left, a story layer faded in over 300 ms, `<layerwait>`, then the character's next
/// expression, then the end.
fn exec() -> Exec {
    let tags = [
        "<char na='a' dr='d' ex='smile' pl='l' tm='100'>",
        "<layer id='1' src='p' position='50,0' opacity='0'>",
        "<layer id='1' opacity='1' time='300ms'>",
        "<layerwait>",
        "<char na='a' dr='' ex='frown' pl='' tm='100'>",
    ];
    let mut data = Vec::new();
    let mut code = Vec::new();
    for tag in tags {
        let offset = u16::try_from(data.len()).unwrap();
        data.extend(tag.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
        code.push(0x0A);
        code.extend(offset.to_le_bytes());
        code.extend([0x04, 0, 1, 0x0E]);
    }
    code.push(0x05);
    Exec {
        variables: Vec::new(),
        memory_size: 16,
        functions: vec![Function {
            name: "tag".into(),
            id: 0,
            offset: 0,
        }],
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

const SAVED_AT: u64 = 5;
const FRAMES: u64 = 16;

#[test]
fn a_loaded_save_runs_on_as_the_unbroken_run() {
    let exec = exec();
    let mut unbroken = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut whole = Log::default();
    for _ in 0..FRAMES {
        unbroken.step(&mut whole, &mut Fixed).unwrap();
    }

    let mut first = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut log = Log::default();
    for _ in 0..SAVED_AT {
        first.step(&mut log, &mut Fixed).unwrap();
    }
    let bytes = first.save().unwrap().to_bytes().unwrap();
    let mut loaded = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    loaded
        .load(saves::Save::from_bytes(&bytes).unwrap())
        .unwrap();
    assert_eq!(loaded.frame, SAVED_AT);
    for _ in SAVED_AT..FRAMES {
        loaded.step(&mut log, &mut Fixed).unwrap();
    }

    assert_eq!(log.0, whole.0);
    assert_eq!(loaded.end, unbroken.end);
    assert_eq!(loaded.scene.layers.len(), unbroken.scene.layers.len());
    for (left, right) in loaded.scene.layers.iter().zip(&unbroken.scene.layers) {
        assert_eq!(left.offset, right.offset);
        assert_eq!(left.content, right.content);
    }
}

#[test]
fn a_save_refuses_other_bytes() {
    assert!(saves::Save::from_bytes(b"MRSV\x02\0\0\0").is_err());
    assert!(saves::Save::from_bytes(b"nope").is_err());
}
