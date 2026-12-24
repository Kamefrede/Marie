//! Sound end to end: `<se>` and `<sound>` tags and message 142's voice name reach `Engine::audio` in script order, each
//! traced as an `audio` event, without blocking the script. The voice name inside a message's text plays nothing: the
//! PC starts voices only from message 142 (`0x64d6d0`).

use engine::{Audio, Engine, Input, MaskError, Mode, Pictures};
use format::exec::{Exec, Function, Label};
use gfx::TextureId;
use natives::Command;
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

/// The soak's run-0048 (`r_ver`): `<sound src='3'>` is the PC's `03.ogg`, and was silence here.
#[test]
fn a_track_named_by_one_digit_plays_its_two_digit_file() {
    let exec = exec_with("<se src='3'>", "<sound src='3'>");
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine
        .step(&mut Sounds::default(), &mut NoPictures)
        .unwrap();
    let names = engine.audio.iter().filter_map(|audio| match audio {
        Audio::Se { src, .. } | Audio::Music { src: Some(src), .. } => Some(src.as_str()),
        _ => None,
    });
    assert_eq!(names.collect::<Vec<_>>(), ["3", "03"]);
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
            Audio::Se {
                src: "s1".into(),
                volume: 1.0,
                looping: false,
                cut_ms: 0,
                rise_ms: 0,
            },
            Audio::Music {
                src: Some("b1".into()),
                volume: Some(0.5),
                fade: 2.0,
                rise_ms: 0,
                looping: true,
            },
            Audio::Voice {
                name: "v1".into(),
                volumes: Some(audio::Volumes::PC),
            },
        ]
    );
    assert_eq!(
        sounds.0,
        [
            "se Some(\"s1\") Some(1.0) None",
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
        rise_ms: 0,
        looping: true,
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

    let mut skipped = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    skipped.set_config("SkipMode", "all".to_owned());
    skipped.skip.on = true;
    skipped
        .step(&mut Sounds::default(), &mut NoPictures)
        .unwrap();
    assert!(
        skipped.audio.contains(&Audio::MusicStop { fade: 0.0 }),
        "under skip the PC stops the music at once (main-1 run 1, `0x64d8e0`): {:?}",
        skipped.audio
    );
}

/// `<sound fade-time>` reads as `<wait time>` does: `2s`, `2000ms` and `2` are the same 2 seconds (8 of the script's 27
/// `fade-time` strings carry the `s`).
#[test]
fn a_sound_fade_time_with_a_unit_suffix_fades_as_long_as_a_bare_one() {
    for fade in ["2s", "2000ms", "2"] {
        let exec = exec_with(
            "<sound src='b1'>",
            &format!("<sound volume='0.3' fade-time='{fade}'>"),
        );
        let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
        while engine.audio.len() < 2 {
            engine
                .step(&mut Sounds::default(), &mut NoPictures)
                .unwrap();
            assert!(engine.frame < 60, "no second <sound> reached");
        }
        assert_eq!(
            engine.audio[1],
            Audio::Music {
                src: None,
                volume: Some(0.3),
                fade: 2.0,
                rise_ms: 0,
                looping: true,
            },
            "fade-time='{fade}'"
        );
    }
}

/// The PC's load restarts the saved track at play volume 100, rising from silence over 1,000 ms (`0x627070` ->
/// `0x6268f0(0x3e8)`): a `<sound volume>` before the save is not restored.
#[test]
fn a_load_restarts_the_music_at_full_volume_rising_over_a_second() {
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
    while loaded.save().is_err() {
        loaded
            .step(&mut Sounds::default(), &mut NoPictures)
            .unwrap();
        assert!(loaded.frame < 120, "no key wait reached after the load");
    }
    let saved_again = loaded.save().unwrap();
    // The saved track rises once the old one's fade has ended.
    for _ in 0..10 {
        loaded
            .step(&mut Sounds::default(), &mut NoPictures)
            .unwrap();
    }

    let music: Vec<_> = loaded
        .audio
        .iter()
        .filter(|command| matches!(command, Audio::Music { .. }))
        .collect();
    assert_eq!(
        music,
        [&Audio::Music {
            src: Some("b1".into()),
            volume: Some(1.0),
            fade: 0.0,
            rise_ms: 1000,
            looping: true,
        }]
    );

    assert!(
        saved_again
            .scene
            .iter()
            .any(|(kept, _)| matches!(kept, Command::Sound { src: Some(src), .. } if src == "b1")),
        "a save after a load keeps the music: {:?}",
        saved_again.scene
    );
}

/// `main`: message 140 starts track 7, message 141 fades it out over 3,000 ms, then `<sound src='b1'>` with no
/// volume. Played through the mixer as the platforms do, the new track is heard at the music's default level, not at
/// the 0 the fade-out left.
#[test]
fn a_track_after_a_fade_out_plays_at_full_play_volume() {
    let exec = exec_with("<sound src='b1'>", "");
    let mut code = Vec::new();
    for (message, first, second) in [(140_u8, 7_u8, 0_u32), (141, 0, 3_000)] {
        code.push(0x0D);
        code.extend(second.to_le_bytes());
        code.extend([0x11, first, 0x11, message, 0x0F, 0x04, 1, 4, 0x0E]);
    }
    code.extend([0x09, 0, 0x04, 0, 1, 0x0E, 0x05]);
    let exec = Exec { code, ..exec };
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine
        .step(&mut Sounds::default(), &mut NoPictures)
        .unwrap();

    let rate = 44_100;
    let mono = codec::Pcm { rate, channels: 1 };
    let (mut feeder, mut mixer) = audio::mixer(rate, Vec::new(), audio::Volumes::PC);
    let mut out = vec![0_i16; 2];
    for command in &engine.audio {
        let music = audio::Channel::Bgm;
        match command {
            Audio::Music {
                src, volume, fade, ..
            } => {
                if let Some(volume) = volume {
                    feeder.fade(music, *volume, audio::fade_frames(*fade, rate));
                }
                if src.is_some() {
                    feeder.start(music);
                    feeder.push(music, mono, &[10_000]).unwrap();
                    feeder.play(music);
                }
            }
            Audio::MusicStop { fade } => {
                feeder.fade_out(music, audio::fade_frames(*fade, rate));
                // Past the fade: the track has ended and its play volume reached 0.
                let frames = usize::try_from(audio::fade_frames(*fade, rate)).unwrap();
                mixer.mix(&mut vec![0; frames * 2]);
            }
            other => panic!("not music: {other:?}"),
        }
    }
    mixer.mix(&mut out);

    // -12.1 dB: the PC's BGM SetVolume -1210 at play volume 100.
    assert_eq!(out[0], 2_483, "{:?}", engine.audio);
}

/// The PC plays `<se src volume>` at that play volume (`0x6264c0` -> `0x6277d0`, volume x 100), and its `<se>` handler
/// (`0x64cfe0`) stops every effect at once before it reads the tag, so `<se volume>` without a src only stops.
#[test]
fn an_effects_volume_is_its_play_volume_and_a_bare_se_volume_stops_it() {
    let exec = exec_with("<se src='s1' volume='0.5'>", "<se volume='0.3'>");
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine
        .step(&mut Sounds::default(), &mut NoPictures)
        .unwrap();
    assert_eq!(
        engine.audio[..2],
        [
            Audio::Se {
                src: "s1".into(),
                volume: 0.5,
                looping: false,
                cut_ms: 0,
                rise_ms: 0,
            },
            Audio::SeStop { ms: 0 },
        ]
    );

    let rate = 44_100;
    let mono = codec::Pcm { rate, channels: 1 };
    let (mut feeder, mut mixer) = audio::mixer(rate, Vec::new(), audio::Volumes::PC);
    let effect = audio::Channel::Se;
    let mut played = vec![0_i16; 2];
    let mut stopped = vec![0_i16; 2];
    for command in &engine.audio[..2] {
        match command {
            Audio::Se { volume, .. } => {
                feeder.fade(effect, *volume, 0);
                feeder.start(effect);
                feeder.push(effect, mono, &[10_000, 10_000]).unwrap();
                feeder.play(effect);
                mixer.mix(&mut played);
            }
            Audio::SeStop { ms } => {
                feeder.fade_out(effect, audio::millis_frames(*ms, rate));
                mixer.mix(&mut stopped);
            }
            other => panic!("not an effect: {other:?}"),
        }
    }

    // v = 50 x SE 70 / 100 = 35: -0.004 x 65^2 = -16.9 dB, as the PC's SetVolume -1690.
    assert_eq!(played[0], 1_429, "{:?}", engine.audio);
    assert_eq!(stopped, [0, 0]);
}

/// Plays music `commands` through `feeder` as both platforms do, every track a constant: `07` at 1,000, others at
/// 10,000, queued `frames` long.
fn play_music(feeder: &mut audio::Feeder, commands: &[Audio], frames: usize) {
    let rate = feeder.rate();
    let mono = codec::Pcm { rate, channels: 1 };
    let music = audio::Channel::Bgm;
    for command in commands {
        match command {
            Audio::Music {
                src,
                volume,
                fade,
                rise_ms,
                looping: true,
            } => {
                if let Some(src) = src {
                    feeder.set_music_aside(src);
                }
                match volume {
                    Some(volume) if *rise_ms > 0 => {
                        feeder.rise(music, *volume, audio::millis_frames(*rise_ms, rate));
                    }
                    Some(volume) => feeder.fade(music, *volume, audio::fade_frames(*fade, rate)),
                    None => {}
                }
                if let Some(src) = src {
                    let level = if src == "07" { 1_000 } else { 10_000 };
                    feeder.start(music);
                    feeder.push(music, mono, &vec![level; frames]).unwrap();
                    feeder.play(music);
                }
            }
            Audio::MusicStop { fade } => {
                let fade = audio::fade_frames(*fade, rate);
                feeder.fade_out(music, fade);
            }
            _ => {}
        }
    }
}

/// `main`: message 140 starts track 7, message 141 fades it out over 3,000 ms, message 140 starts track 9, then a
/// key wait. As on the PC (sound-volume-6 run 2, overlap-2.txt): track 9 plays at once at play volume 100 while
/// track 7 runs its own fade to its end under it, and nothing fades track 9. A save there holds track 9 alone, so a
/// load (both platforms load only at start, into a fresh mixer) starts track 9 with nothing under it, rising from
/// silence over 1,000 ms (`0x6268f0(0x3e8)`).
#[test]
fn a_track_started_during_a_fade_out_overlaps_the_old_ones_fade_until_its_end() {
    let exec = exec_with("", "");
    let mut code = Vec::new();
    for (message, first, second) in [(140_u8, 7_u8, 0_u32), (141, 0, 3_000), (140, 9, 0)] {
        code.push(0x0D);
        code.extend(second.to_le_bytes());
        code.extend([0x11, first, 0x11, message, 0x0F, 0x04, 1, 4, 0x0E]);
    }
    code.extend([0x11, 220, 0x0F, 0x04, 1, 2, 0x0E, 0x05]);
    let exec = Exec { code, ..exec };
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
    let [first, stop, second] = &engine.audio[..] else {
        panic!("{:?}", engine.audio);
    };

    // At 1 kHz a frame is an engine ms.
    let (mut feeder, mut mixer) = audio::mixer(1_000, Vec::new(), audio::Volumes::PC);
    let mut mix = |frames: usize| {
        let mut out = vec![0_i16; frames * 2];
        mixer.mix(&mut out);
        out.into_iter().step_by(2).collect::<Vec<_>>()
    };
    play_music(&mut feeder, std::slice::from_ref(first), 5_000);
    play_music(&mut feeder, std::slice::from_ref(stop), 5_000);
    mix(2_170);
    play_music(&mut feeder, std::slice::from_ref(second), 5_000);
    let overlap = mix(1_000);
    // Track 9 alone is 2,483 (-12.1 dB, the PC's -1210); track 7 adds its fade's 830 ms tail on top.
    assert!(overlap[0] > 2_483 + 20, "{}", overlap[0]);
    assert!(overlap[..800].iter().all(|&sample| sample > 2_483));
    assert!(overlap[830..].iter().all(|&sample| sample == 2_483));
    assert_eq!(feeder.underruns(), 0);

    let mut loaded = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    loaded.load(save, &mut NoPictures).unwrap();
    for _ in 0..10 {
        loaded
            .step(&mut Sounds::default(), &mut NoPictures)
            .unwrap();
    }
    let music: Vec<_> = loaded
        .audio
        .iter()
        .filter(|command| matches!(command, Audio::Music { .. } | Audio::MusicStop { .. }))
        .cloned()
        .collect();
    assert_eq!(
        music,
        [
            Audio::MusicStop { fade: 0.3 },
            Audio::Music {
                src: Some("09".into()),
                volume: Some(1.0),
                fade: 0.0,
                rise_ms: 1_000,
                looping: true,
            }
        ]
    );
    let (mut feeder, mut mixer) = audio::mixer(1_000, Vec::new(), audio::Volumes::PC);
    play_music(&mut feeder, &music[1..], 5_000);
    let mut out = vec![0_i16; 2_200];
    mixer.mix(&mut out);
    let left: Vec<_> = out.into_iter().step_by(2).collect();
    assert!(left[0] < 100, "{}", left[0]);
    assert!(left[..1_000].windows(2).all(|pair| pair[0] <= pair[1]));
    assert!(left[999..].iter().all(|&sample| sample == 2_483));
}

/// `main`: message 182(1) then 143(7), 143(150), 182(0), 143(9), then `<se src='s1' loop='true'>` and a key wait. As
/// the PC (`0x64d6a0`, `0x626d50`, `0x6264c0`): 143 plays its effect by number on the `<se>` channel, looping while
/// 182's loop word is set and fading the effect before it over 300 ms; 182(0) stops it at once; `<se loop='true'>`
/// loops too, cutting the one before. A save there keeps the looping effect, and a load plays it again rising over
/// 1,000 ms (`0x627070`) while the effect playing fades over the pre-load's 1,000 ms (leftovers-32 r1).
#[test]
fn messages_182_and_143_and_se_loop_play_a_looping_effect_a_load_restarts() {
    let exec = exec_with("<se src='s1' loop='true'>", "");
    let mut code = Vec::new();
    for (message, first) in [(182_u8, 1_u8), (143, 7), (143, 150), (182, 0), (143, 9)] {
        code.push(0x0D);
        code.extend(0_u32.to_le_bytes());
        code.extend([0x11, first, 0x11, message, 0x0F, 0x04, 1, 4, 0x0E]);
    }
    code.extend([0x09, 0, 0x04, 0, 1, 0x0E]);
    code.extend([0x11, 220, 0x0F, 0x04, 1, 2, 0x0E, 0x05]);
    let exec = Exec { code, ..exec };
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
    let effect = |src: &str, looping, cut_ms, rise_ms| Audio::Se {
        src: src.to_owned(),
        volume: 1.0,
        looping,
        cut_ms,
        rise_ms,
    };
    assert_eq!(
        engine.audio,
        [
            effect("07", true, 300, 0),
            effect("150", true, 300, 0),
            Audio::SeStop { ms: 0 },
            effect("09", false, 300, 0),
            effect("s1", true, 0, 0),
        ]
    );
    assert!(engine.natives.unknown.is_empty());

    let bytes = save.to_bytes().unwrap();
    let mut loaded = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    loaded
        .load(saves::Save::from_bytes(&bytes).unwrap(), &mut NoPictures)
        .unwrap();
    for _ in 0..10 {
        loaded
            .step(&mut Sounds::default(), &mut NoPictures)
            .unwrap();
    }
    assert!(
        loaded.audio.contains(&effect("s1", true, 700, 1_000)),
        "{:?}",
        loaded.audio
    );
    assert!(!loaded.audio.contains(&Audio::SeStop { ms: 0 }));
}

/// A save after a one-shot effect holds no effect: the load fades the `<se>` channel out over 1,000 ms. The PC's
/// pre-load `0x626d80(1000)` fades the channel's sound and clears its handle, so the slot's stop at once (`0x626d50`
/// with 0, `0x627850(1, 0)`) finds no handle and cuts nothing.
#[test]
fn a_load_with_no_looping_effect_fades_the_effect_channel_over_the_pre_load() {
    let exec = exec_with("<se src='s1'>", "");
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
    for _ in 0..10 {
        loaded
            .step(&mut Sounds::default(), &mut NoPictures)
            .unwrap();
    }
    assert!(
        loaded.audio.contains(&Audio::SeStop { ms: 1_000 }),
        "{:?}",
        loaded.audio
    );
}

/// A skip held over a load turns the loaded page once the saved track has started, as the PC's first page turned 464 ms
/// after `loadgame` (leftovers-35 r1): the script's own track replaces the saved one and is not replaced by it.
#[test]
fn a_skip_held_over_a_load_plays_the_scripts_track_after_the_saved_one() {
    let mut exec = exec_with("<se src='s1'>", "<sound src='b1'>");
    let after_the_wait = u8::try_from(exec.data.len()).unwrap();
    exec.data.extend(
        "<sound src='b2'>"
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes),
    );
    assert_eq!(exec.code.pop(), Some(0x05));
    exec.code
        .extend([0x09, after_the_wait, 0x04, 0, 1, 0x0E, 0x05]);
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
    loaded.run.mode = Mode::Play;
    loaded.load(save, &mut NoPictures).unwrap();
    loaded.set_config("SkipMode", "all".to_owned());
    loaded.skip.held = true;
    for _ in 0..20 {
        loaded
            .step(&mut Sounds::default(), &mut NoPictures)
            .unwrap();
    }
    let tracks: Vec<_> = loaded
        .audio
        .iter()
        .filter_map(|command| match command {
            Audio::Music { src, .. } => src.as_deref(),
            _ => None,
        })
        .collect();
    assert_eq!(tracks, ["b1", "b2"]);
}

/// A save with no music fades the playing track out on a load and starts none: the PC's pre-load fades the music
/// channel over 300 ms and clears its handle (`0x64e390` -> `0x627130` -> `0x6269d0(0x12c)`), and the slot restarts
/// nothing when the saved started flag is clear (`0x627070`). The old voice fades over 500 ms (`0x64e5c0`).
#[test]
fn a_load_of_a_save_with_no_music_fades_the_old_track_and_voice_out() {
    let exec = exec_with("<se src='s1'>", "");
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
    for _ in 0..10 {
        loaded
            .step(&mut Sounds::default(), &mut NoPictures)
            .unwrap();
    }
    let music: Vec<_> = loaded
        .audio
        .iter()
        .filter(|command| matches!(command, Audio::Music { .. } | Audio::MusicStop { .. }))
        .collect();
    assert_eq!(music, [&Audio::MusicStop { fade: 0.3 }]);
    assert!(loaded.audio.contains(&Audio::VoiceStop { ms: 500 }));
}

/// `<sound loop='true'>` is the play call's default (`0x6264e4`: every track loops) and `fadetime` a misspelling the exe
/// holds no string for: both start the track as a bare `<sound src volume>` does, and neither counts as unread.
#[test]
fn a_sound_loop_and_a_misspelt_fadetime_play_the_track_as_without_them() {
    for second in [
        "<sound src='b2' volume='1' loop='true'>",
        "<sound src='b2' volume='1' fadetime='3'>",
        "<sound src='b2' volume='1' fade-time='2' loop='true'>",
    ] {
        let exec = exec_with("<sound src='b1'>", second);
        let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
        while engine.audio.len() < 2 {
            engine
                .step(&mut Sounds::default(), &mut NoPictures)
                .unwrap();
            assert!(engine.frame < 60, "no second <sound> reached");
        }
        let Audio::Music { src, volume, .. } = &engine.audio[1] else {
            panic!("{second}: {:?}", engine.audio[1]);
        };
        assert_eq!(
            (src.as_deref(), *volume),
            (Some("b2"), Some(1.0)),
            "{second}"
        );
        assert!(engine.natives.unknown.is_empty(), "{second}");
    }
}

/// Config's `VoiceCut`, on by default: the reader's click that ends a key wait fades the voice out over 300 ms, as the
/// PC does (script-fixes-34 run 1: 4 fades, each on a click), and the voice plays on until then.
#[test]
fn a_click_that_ends_a_key_wait_fades_the_voice_out_over_300_ms() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = Mode::Play;
    let mut sounds = Sounds::default();
    for _ in 0..10 {
        engine.step(&mut sounds, &mut NoPictures).unwrap();
    }
    assert_eq!(
        engine.audio.last(),
        Some(&Audio::Voice {
            name: "v1".into(),
            volumes: Some(audio::Volumes::PC),
        })
    );
    assert_eq!(engine.end, None, "the script waits on the page");

    engine.input(Input::Confirm, &mut sounds).unwrap();
    engine.step(&mut sounds, &mut NoPictures).unwrap();

    assert_eq!(engine.audio.last(), Some(&Audio::VoiceStop { ms: 300 }));
    assert_eq!(
        sounds.0.last().map(String::as_str),
        Some("voice None Some(0.0) Some(0.3)")
    );
}

/// Config's `VoiceCut` set off in the system file: the click ends the key wait and the voice plays on.
#[test]
fn with_voice_cut_off_the_click_leaves_the_voice_playing() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = Mode::Play;
    engine.set_config("VoiceCut", "FALSE".to_owned());
    let mut sounds = Sounds::default();
    for _ in 0..10 {
        engine.step(&mut sounds, &mut NoPictures).unwrap();
    }
    engine.input(Input::Confirm, &mut sounds).unwrap();
    engine.step(&mut sounds, &mut NoPictures).unwrap();

    assert!(
        !engine
            .audio
            .iter()
            .any(|audio| matches!(audio, Audio::VoiceStop { .. }))
    );
}

/// A voice's character box on Config's voice page: off, that character's voice plays silent, as the PC's mixer gives it
/// volume 0 at each tick (`0x626ac0`), so the voice sounding now goes quiet at once and still counts as sounding for
/// auto's wait; on again, it is heard at `others`' 72. Another character's voice is not touched.
#[test]
fn a_character_whose_box_is_off_plays_silent_and_the_voice_sounding_now_goes_quiet() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = Mode::Play;
    let codes = (1..=21).map(|number| format!("c{number}"));
    engine.run.characters = codes.chain(["others".to_owned()]).collect();
    engine.set_config("Voice/CHARA01", "FALSE".to_owned());
    engine.audio.clear();
    let mut sounds = Sounds::default();
    for _ in 0..10 {
        engine.step(&mut sounds, &mut NoPictures).unwrap();
    }
    assert_eq!(
        engine.audio.last(),
        Some(&Audio::Voice {
            name: "v1".into(),
            volumes: Some(audio::Volumes::PC),
        })
    );
    assert!(
        !engine
            .audio
            .iter()
            .any(|audio| matches!(audio, Audio::Volumes(_))),
        "`v1` has no `v_` code: it is `others`, whose box is on, so the volumes stand"
    );

    let rate = 1_000;
    let mono = codec::Pcm { rate, channels: 1 };
    let (mut feeder, mut mixer) = audio::mixer(rate, Vec::new(), audio::Volumes::PC);
    let voice = audio::Channel::Voice;
    feeder.start(voice);
    feeder.push(voice, mono, &[10_000; 64]).unwrap();
    feeder.play(voice);
    let mut out = vec![0_i16; 2];
    mixer.mix(&mut out);
    let heard = (10_000.0 * audio::pc_gain(72.0)).round();
    assert_eq!(f32::from(out[0]), heard);

    engine.audio.clear();
    engine.set_config("Voice/CHARA22", "FALSE".to_owned());
    let [Audio::Volumes(off)] = engine.audio[..] else {
        panic!("one volumes command: {:?}", engine.audio);
    };
    assert_eq!(off.voice, 0.0);
    feeder.set_volumes(off);
    mixer.mix(&mut out);
    assert_eq!(out[0], 0, "the voice sounding now went quiet at once");
    assert!(feeder.sounds(voice), "it still plays, so auto waits for it");

    engine.audio.clear();
    engine.set_config("Voice/CHARA22", "TRUE".to_owned());
    let [Audio::Volumes(on)] = engine.audio[..] else {
        panic!("one volumes command: {:?}", engine.audio);
    };
    assert_eq!(on, audio::Volumes::PC);
    feeder.set_volumes(on);
    mixer.mix(&mut out);
    assert_eq!(f32::from(out[0]), heard);
}

/// Config's sound sliders change what sounds now: music playing as a slider moves is heard at the new volume at once, a
/// sound started later plays at it too, and the volumes stand at the next boot from the system file.
#[test]
fn a_volume_slider_changes_what_plays_now_and_stands_after_a_restart() {
    let exec = exec();
    let mut store = saves::slot::Memory::default();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.load_system(&mut store).unwrap();
    assert!(
        engine.audio.is_empty(),
        "no system file: the mixer's own fresh-install volumes stand"
    );
    assert_eq!(
        engine::config::volumes(&saves::system::System::default(), None, None),
        audio::Volumes::PC,
        "the sliders' defaults are the mixer's fresh-install volumes"
    );

    let rate = 1_000;
    let mono = codec::Pcm { rate, channels: 1 };
    let (mut feeder, mut mixer) = audio::mixer(rate, Vec::new(), audio::Volumes::PC);
    let music = audio::Channel::Bgm;
    feeder.start(music);
    feeder.push(music, mono, &[10_000; 64]).unwrap();
    feeder.play(music);
    let mut out = vec![0_i16; 2];
    mixer.mix(&mut out);
    let level = |volume: f32| (10_000.0 * audio::pc_gain(volume)).round();
    assert_eq!(f32::from(out[0]), level(45.0));

    engine.set_config("Sound/BGM", "90".to_owned());
    engine.set_config("Sound/Master", "50".to_owned());
    let [_, Audio::Volumes(halved)] = engine.audio[..] else {
        panic!("a volumes command per move: {:?}", engine.audio);
    };
    assert_eq!(halved.bgm, 45.0, "the master times the lane's own");
    assert_eq!(
        halved.voice, 36.0,
        "the voice's 90 times the master and a character's 80"
    );
    engine.audio.clear();
    engine.set_config("Sound/Master", "100".to_owned());
    let [Audio::Volumes(volumes)] = engine.audio[..] else {
        panic!("one volumes command: {:?}", engine.audio);
    };
    feeder.set_volumes(volumes);
    mixer.mix(&mut out);
    assert_eq!(
        f32::from(out[0]),
        level(90.0),
        "the playing track took it at once"
    );

    let effect = audio::Channel::Se;
    feeder.start(effect);
    feeder.push(effect, mono, &[10_000; 4]).unwrap();
    feeder.play(effect);
    feeder.stop(music);
    mixer.mix(&mut out);
    assert_eq!(
        f32::from(out[0]),
        level(70.0),
        "a new effect plays at the SE slider's 70"
    );

    engine.store_system(&mut store).unwrap();
    let mut next_boot = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    next_boot.load_system(&mut store).unwrap();
    assert_eq!(
        next_boot.audio,
        [Audio::Volumes(volumes)],
        "the boot hands the mixer the stored volumes"
    );
    assert_eq!(volumes.bgm, 90.0);
}

/// `malie.ini` gives characters 1 to 16 a volume of 100 and names no other, which the PC then plays at 80: its voices
/// go out at 90 (main-12: -40 hundredths of a dB) and 72 (sound-volume run 1: -313) of 100 on a fresh install.
#[test]
fn a_voice_plays_at_its_characters_own_volume() {
    let system = saves::system::System::default();
    let voice = |character| engine::config::volumes(&system, character, None).voice;
    assert_eq!([0, 15].map(|index| voice(Some(index))), [90.0; 2]);
    assert_eq!([16, 21].map(|index| voice(Some(index))), [72.0; 2]);
}

/// A voice cut by the next fades out at its own character's volume, as the PC's mixer asks each buffer's own key
/// (`0x626ac0`): a character whose box is off stays silent under the next voice, one whose box is on is heard fading
/// under a silenced one, and a box clicked during the fade reaches the fading voice too. The new voice's volumes go
/// with it: the mixer thread may take a grain at any point, and no grain plays the cut voice at the next one's volume.
#[test]
fn a_fading_voice_keeps_its_own_characters_box() {
    let level = |sample: f32| (sample * audio::pc_gain(90.0)).round();
    let (off, on) = (Some(0), Some(1));
    for (old, new) in [(off, on), (on, off)] {
        let mut system = saves::system::System::default();
        engine::config::set(&mut system, "Voice/CHARA01", "FALSE".to_owned());
        let rate = 1_000;
        let mono = codec::Pcm { rate, channels: 1 };
        let start = engine::config::volumes(&system, old, None);
        let (mut feeder, mut mixer) = audio::mixer(rate, Vec::new(), start);
        let voice = audio::Channel::Voice;
        feeder.start(voice);
        feeder.push(voice, mono, &[10_000; 64]).unwrap();
        feeder.play(voice);
        feeder.fade_out(voice, audio::millis_frames(300, rate));
        let mut out = vec![0_i16; 2];
        let cut_voice_heard = |mixer: &mut audio::Mixer, out: &mut [i16]| {
            mixer.mix(out);
            out[0] != 0
        };
        let own = old == on;
        assert_eq!(cut_voice_heard(&mut mixer, &mut out), own);

        assert!(
            feeder.set_voice_aside("new", Some(engine::config::volumes(&system, new, old))),
            "the cut voice fades under the next"
        );
        assert_eq!(
            cut_voice_heard(&mut mixer, &mut out),
            own,
            "a grain between the swap and the next voice's start plays the cut voice at its own volume"
        );
        feeder.start(voice);
        feeder.push(voice, mono, &[2_000; 64]).unwrap();
        feeder.play(voice);
        let mut out = vec![0_i16; 2];
        mixer.mix(&mut out);
        let fading = f32::from(out[0]);
        if old == off {
            assert_eq!(fading, level(2_000.0), "only the new voice is heard");
        } else {
            assert!(
                fading > 0.0,
                "the fading voice is heard under the silenced one"
            );
            assert!(fading <= level(10_000.0));
        }

        let flipped = if old == off { "TRUE" } else { "FALSE" };
        let box_key = if old == off {
            "Voice/CHARA01"
        } else {
            "Voice/CHARA02"
        };
        engine::config::set(&mut system, box_key, flipped.to_owned());
        feeder.set_volumes(engine::config::volumes(&system, new, old));
        mixer.mix(&mut out);
        if old == off {
            assert!(
                f32::from(out[0]) > level(2_000.0),
                "the box clicked on: the fading voice is heard"
            );
        } else {
            assert_eq!(
                out[0], 0,
                "the box clicked off: the fading voice goes quiet"
            );
        }
    }
}

/// Config's movie slider reaches the movies' sound: a move sends the mixer the movie volume, the master scaling it as
/// every lane, and a movie opens at its linear gain, as the PC's movie buffer takes `2000 * log10(v / 100)`.
#[test]
fn the_movie_slider_sets_the_gain_a_movie_opens_at() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    assert_eq!(audio::Volumes::PC.movie_gain(), 0.8, "a fresh install's 80");

    engine.set_config("Sound/Movie", "50".to_owned());
    engine.set_config("Sound/Master", "50".to_owned());
    let Some(Audio::Volumes(volumes)) = engine.audio.last() else {
        panic!("a volumes command per move: {:?}", engine.audio);
    };
    assert_eq!(volumes.movie_gain(), 0.25);
}
