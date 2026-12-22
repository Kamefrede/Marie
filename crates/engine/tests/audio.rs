//! Sound end to end: `<se>` and `<sound>` tags and message 142's voice name reach `Engine::audio` in script order, each
//! traced as an `audio` event, without blocking the script. The voice name inside a message's text plays nothing: the
//! PC starts voices only from message 142 (`0x64d6d0`).

use engine::{Audio, Engine, MaskError, Pictures};
use format::exec::{Exec, Function, Label};
use gfx::TextureId;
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

#[derive(Default)]
struct Sounds(Vec<String>);

impl Sink for Sounds {
    fn event(&mut self, event: &Event<'_>) {
        if let Event::Audio {
            channel,
            src,
            volume,
            fade,
        } = event
        {
            self.0
                .push(format!("{channel} {src:?} {volume:?} {fade:?}"));
        }
    }
}

/// `main`: `<se src='s1'>`, `<sound src='b1' volume='0.5' fade-time='2'>`, message 142 with voice `v1`, message 0
/// (which names voice `v1` in its text) joins the page, a key wait, then the end.
fn exec() -> Exec {
    exec_with(
        "<se src='s1'>",
        "<sound src='b1' volume='0.5' fade-time='2'>",
    )
}

/// [`exec`] with `first` and `second` in place of its `<se>` and `<sound>`.
fn exec_with(first: &str, second: &str) -> Exec {
    let mut data = Vec::new();
    let mut string = |text: &str| {
        let offset = u8::try_from(data.len()).unwrap();
        data.extend(text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
        offset
    };
    let se = string(first);
    let sound = string(second);
    let voice = string("v1");
    let message: Vec<u8> = [0x07, 0x08]
        .into_iter()
        .chain("v1".encode_utf16())
        .chain([0])
        .chain("Hi".encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect();
    let message_len = u32::try_from(message.len()).unwrap();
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
        // The stack's last push is a native's first argument.
        code: vec![
            0x09, se, 0x04, 0, 1, 0x0E, //
            0x09, sound, 0x04, 0, 1, 0x0E, //
            0x09, voice, 0x0F, 0x11, 142, 0x0F, 0x04, 1, 4, 0x0E, //
            0x0F, 0x0F, 0x11, 224, 0x0F, 0x04, 1, 4, 0x0E, //
            0x11, 220, 0x0F, 0x04, 1, 2, 0x0E, //
            0x05,
        ],
        message_index: std::iter::once(0..message_len).collect(),
        messages: message,
    }
}

#[test]
fn sound_tags_and_message_142_become_audio_commands_in_script_order() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    let mut sounds = Sounds::default();

    engine.step(&mut sounds, &mut NoPictures).unwrap();

    assert_eq!(
        engine.audio,
        [
            Audio::Se { src: "s1".into() },
            Audio::Music {
                src: Some("b1".into()),
                volume: Some(0.5),
                fade: 2.0,
            },
            Audio::Voice { name: "v1".into() },
        ]
    );
    assert_eq!(
        sounds.0,
        [
            "se Some(\"s1\") None None",
            "music Some(\"b1\") Some(0.5) Some(2.0)",
            "voice Some(\"v1\") None None",
        ]
    );
    assert_eq!(engine.end, None, "the script waits on the page");
    assert!(engine.natives.unknown.is_empty());
}

/// `main`: message 140 starts track 7, again (already playing), message 141 fades it out over 3000 ms, message 140
/// starts track 123, then the end.
#[test]
fn messages_140_and_141_start_and_fade_out_music_tracks() {
    let message = |code: u8, first: u8, second: u32| {
        let mut bytes = vec![0x0D];
        bytes.extend(second.to_le_bytes());
        bytes.extend([0x11, first, 0x11, code, 0x0F, 0x04, 0, 4, 0x0E]);
        bytes
    };
    let mut code: Vec<u8> = [
        message(140, 7, 0),
        message(140, 7, 0),
        message(141, 0, 3000),
        message(140, 123, 0),
    ]
    .concat();
    code.push(0x05);
    let exec = Exec {
        variables: Vec::new(),
        memory_size: 16,
        functions: vec![Function {
            name: "FrameLayer_SendMessage".into(),
            id: 0,
            offset: 0,
        }],
        labels: vec![Label {
            name: "main".into(),
            offset: 0,
        }],
        data: Vec::new(),
        code,
        message_index: Vec::new(),
        messages: Vec::new(),
    };
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();

    engine
        .step(&mut Sounds::default(), &mut NoPictures)
        .unwrap();

    let music = |src: &str, volume, fade| Audio::Music {
        src: Some(src.to_owned()),
        volume: Some(volume),
        fade,
    };
    assert_eq!(
        engine.audio,
        [
            music("07", 1.0, 0.0),
            Audio::MusicStop { fade: 3.0 },
            music("123", 1.0, 0.0),
        ]
    );
    assert!(engine.natives.unknown.is_empty());
}

/// A save keeps the music's play volume where its fade ends, and a load sets it at once.
#[test]
fn a_load_restores_the_musics_play_volume_without_a_fade() {
    let exec = exec_with("<sound src='b1'>", "<sound volume='0.3' fade-time='5'>");
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    let save = loop {
        engine
            .step(&mut Sounds::default(), &mut NoPictures)
            .unwrap();
        if let Ok(save) = engine.save() {
            break save;
        }
        assert!(engine.frame < 60, "no key wait reached");
    };

    let mut loaded = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    loaded.load(save, &mut NoPictures).unwrap();
    loaded
        .step(&mut Sounds::default(), &mut NoPictures)
        .unwrap();

    assert!(
        loaded.audio.contains(&Audio::Music {
            src: Some("b1".into()),
            volume: Some(0.3),
            fade: 0.0,
        }),
        "{:?}",
        loaded.audio
    );
}
