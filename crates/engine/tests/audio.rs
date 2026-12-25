use engine::{Audio, Engine, Input, MaskError, Mode, Pictures};
use format::exec::Exec;
use gfx::TextureId;
use natives::Command;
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

fn exec() -> Exec {
    exec_with(
        "<se src='s1'>",
        "<sound src='b1' volume='0.5' fade-time='2'>",
    )
}

fn exec_with(first: &str, second: &str) -> Exec {
    sounds_then_page(first, second).build()
}

fn sounds_then_page(first: &str, second: &str) -> Script {
    let mut script = Script::new();
    script.text("\u{7}\u{8}v1\0Hi").tag(first).tag(second);
    script.voice("v1").page(0);
    script
}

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

#[test]
fn messages_140_and_141_start_and_fade_out_music_tracks() {
    let mut script = Script::new();
    script.send(140, 7, 0).send(140, 7, 0);
    script.send(141, 0, 3000).send(140, 123, 0);
    let exec = script.build();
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

#[test]
fn a_track_after_a_fade_out_plays_at_full_play_volume() {
    let mut script = Script::new();
    script.send(140, 7, 0).send(141, 0, 3_000);
    let exec = script.tag("<sound src='b1'>").build();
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

#[test]
fn a_track_started_during_a_fade_out_overlaps_the_old_ones_fade_until_its_end() {
    let mut script = Script::new();
    script.send(140, 7, 0).send(141, 0, 3_000).send(140, 9, 0);
    let exec = script.page(0).build();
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
    // Track 9 alone is 2,483. Track 7 adds the tail of its fade.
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

#[test]
fn messages_182_and_143_and_se_loop_play_a_looping_effect_a_load_restarts() {
    let mut script = Script::new();
    for (message, first) in [(182, 1), (143, 7), (143, 150), (182, 0), (143, 9)] {
        script.send(message, first, 0);
    }
    let exec = script.tag("<se src='s1' loop='true'>").page(0).build();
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

#[test]
fn a_skip_held_over_a_load_plays_the_scripts_track_after_the_saved_one() {
    let mut script = sounds_then_page("<se src='s1'>", "<sound src='b1'>");
    let exec = script.tag("<sound src='b2'>").build();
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

#[test]
fn a_click_that_ends_a_key_wait_fades_the_voice_out_over_300_ms() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = Mode::Play;
    let mut sounds = Sounds::default();
    for _ in 0..30 {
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

/// `malie.ini` names characters 1 to 16 only. The PC plays the others at 80.
#[test]
fn a_voice_plays_at_its_characters_own_volume() {
    let system = saves::system::System::default();
    let voice = |character| engine::config::volumes(&system, character, None).voice;
    assert_eq!([0, 15].map(|index| voice(Some(index))), [90.0; 2]);
    assert_eq!([16, 21].map(|index| voice(Some(index))), [72.0; 2]);
}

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
