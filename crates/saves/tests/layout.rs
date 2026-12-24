//! A save's layout against a stored file: a change to the bytes a [`Save`] writes must come with a new
//! [`saves::VERSION`]. The save is made up: names like `a` and `b`, no game text.
//!
//! Before the release, a bump re-records the file: `MARIE_RECORD_SAVE=1 cargo test -p saves --test layout`.
//! From the release on, `docs/saves.md` holds the rule: the released file stays, and a loader reads it.

use natives::{ChoiceOption, Command, Curve, LayerSource, Record};
use saves::{LogEntry, Save};

const STORED: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/layout.bin");

/// The scene commands that put pictures on the screen.
fn pictures() -> Vec<(Command, u64)> {
    vec![
        (
            Command::Cg {
                src: "j".into(),
                mask: Some("k".into()),
                ms: 500,
                hide: true,
                shade: false,
            },
            1,
        ),
        (
            Command::Layer {
                parent: Some("back".into()),
                id: "l".into(),
                src: Some(LayerSource::Picture("m".into())),
                position: Some([1.5, -2.25]),
                center: None,
                scale: Some(0.5),
                rotate: None,
                opacity: Some(0.75),
                ms: 250,
                accel: -1,
                mask: None,
            },
            2,
        ),
        (
            Command::Layer {
                parent: None,
                id: "n".into(),
                src: Some(LayerSource::Chara {
                    name: "o".into(),
                    expression: "p".into(),
                    dress: None,
                }),
                position: None,
                center: Some([3.0, 4.0]),
                scale: None,
                rotate: Some(90.0),
                opacity: None,
                ms: 0,
                accel: 1,
                mask: Some("q".into()),
            },
            3,
        ),
        (
            Command::Char {
                name: "r".into(),
                dress: Some("s".into()),
                expression: "t".into(),
                place: Some(400.0),
                ms: 0,
            },
            4,
        ),
    ]
}

/// The scene commands for sound, the message window and the camera.
fn sound_and_window() -> Vec<(Command, u64)> {
    vec![
        (
            Command::Sound {
                src: Some("u".into()),
                volume: Some(0.5),
                fade: 1.0,
            },
            5,
        ),
        (Command::MessageAlign { flags: 3 }, 6),
        (
            Command::MessageFrame {
                src: Some("v".into()),
                visible: Some(false),
            },
            7,
        ),
        (Command::MessageColor { color: "w".into() }, 8),
        (
            Command::Filter {
                character: true,
                text: "x".into(),
            },
            9,
        ),
        (
            Command::Camera {
                position: Some([5.0, 6.0]),
                zoom: Some(2.0),
                rotate: None,
                ms: 100,
                curve: Curve::InOutSine,
            },
            10,
        ),
        (
            Command::Se {
                src: "y".into(),
                volume: 0.25,
                looping: true,
                cut_ms: 11,
                rise_ms: 12,
            },
            11,
        ),
        (Command::TextSpeed { ms: Some(30) }, 12),
        (Command::FontSize { size: None }, 13),
    ]
}

fn made_up() -> Save {
    let option = |word, text: &str| ChoiceOption {
        word,
        text: text.into(),
    };
    Save {
        script: 0x1112_1314_1516_1718,
        frame: 0x0102_0304_0506_0708,
        vm: vm::State {
            memory: vec![1, 2, 3, 0xff],
            stack: vec![4, 0xdead_beef],
            ip: 5,
            sp: 6,
            fp: 7,
        },
        natives: natives::State {
            options: Some(vec![option(1, "a"), option(2, "b")]),
            shown: Some(Vec::new()),
            unanswered: Some(vec![3, 4]),
            track: 9,
            effect_loop: true,
            records: vec![
                Record {
                    name: "c".into(),
                    slot: Some(-2),
                    dress: Some("d".into()),
                },
                Record {
                    name: "e".into(),
                    slot: None,
                    dress: None,
                },
            ],
        },
        page: vec![10, 11],
        reveal: [12, 13],
        speaker: Some("f".into()),
        log: vec![LogEntry {
            messages: vec![14],
            speaker: None,
            voices: vec!["g".into()],
            flags: 0x81,
        }],
        voices: vec!["h".into(), "i".into()],
        voice: None,
        scene: [pictures(), sound_and_window()].concat(),
    }
}

#[test]
fn a_changed_layout_comes_with_a_new_version() {
    let bytes = made_up()
        .to_bytes()
        .expect("every command is a screen command");
    if std::env::var_os("MARIE_RECORD_SAVE").is_some() {
        std::fs::write(STORED, &bytes).expect("the stored save is written");
    }
    let stored = std::fs::read(STORED).expect("tests/layout.bin is in the repository");
    let stored_version = u32::from_le_bytes(stored[4..8].try_into().expect("a save has a version"));
    assert_eq!(
        stored_version,
        saves::VERSION,
        "VERSION moved: re-record tests/layout.bin before the release; after it, keep the released file and add its loader (docs/saves.md)"
    );
    assert!(
        bytes == stored,
        "the save layout changed but VERSION is still {stored_version}: bump saves::VERSION"
    );
    assert_eq!(Save::from_bytes(&stored), Ok(made_up()));
}
