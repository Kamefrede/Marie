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

const TAG: u8 = 0;
const SEND_MESSAGE: u8 = 1;
const GET_RESULT: u8 = 2;
const ENABLED: u32 = 0x1_0000;

fn call(code: &mut Vec<u8>, function: u8, args: &[u32]) {
    // The VM's stack grows down, so the last argument is pushed first.
    for arg in args.iter().rev() {
        code.push(0x0D);
        code.extend(arg.to_le_bytes());
    }
    code.extend([0x04, function, u8::try_from(args.len()).unwrap(), 0x0E]);
}

/// `main`: a character at the left, a story layer faded in over 300 ms, `<layerwait>`, message 7 and a key wait,
/// message 8 and a key wait, a choice of two, then the character's next expression, then the end.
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
    for (at, tag) in tags.iter().enumerate() {
        if at + 1 == tags.len() {
            for message in [7, 8] {
                call(&mut code, SEND_MESSAGE, &[0, 224, 0, message]);
                call(&mut code, SEND_MESSAGE, &[0, 221]);
            }
            call(&mut code, SEND_MESSAGE, &[0, 115]);
            call(&mut code, SEND_MESSAGE, &[0, 116, ENABLED]);
            call(&mut code, SEND_MESSAGE, &[0, 116, ENABLED | 1]);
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
        message_index: Vec::new(),
        messages: Vec::new(),
    }
}

const FRAMES: u64 = 24;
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
    while unbroken.frame < FRAMES {
        if let Ok(save) = unbroken.save() {
            saves.push((save, log.0.len(), unbroken.ahead.clone()));
        }
        let next = unbroken.frame + 1;
        run(&mut unbroken, &mut log, next);
    }
    let (save, events, ahead) = saves.swap_remove(nth);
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
    let mut after = Log::default();
    run(&mut loaded, &mut after, FRAMES);

    assert_eq!(after.0, log.0[events..]);
    assert_eq!(loaded.end, unbroken.end);
    assert_eq!(loaded.changes.len(), 0, "restored pictures are not changes");
    assert_eq!(loaded.late_starts.len() + loaded.late_layers.len(), 0);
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
fn a_save_at_a_choice_runs_on_as_the_unbroken_run() {
    round_trip(2, true);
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
    assert!(saves::Save::from_bytes(b"MRSV\x02\0\0\0").is_err());
    assert!(saves::Save::from_bytes(b"nope").is_err());
}
