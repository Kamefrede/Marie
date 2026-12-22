//! Config's items as the PC keeps them, in the system file's `config` section.
//!
//! Each sits by its registry key name, its value the registry's string. A key the player never set reads as the PC's
//! fresh-install default (research/screens.md, "Config's items, keys and defaults").

use saves::system::System;

/// Every item the four pages set, with the default a fresh install runs on, given data4's `malie.ini` as shipped.
/// The sound channels sit in the PC's `Sound` section by `malie.ini [SOUNDDEFAULTVOLUME]`'s names; the master's
/// name there is unread, `Master` is ours.
const DEFAULTS: [(&str, &str); 25] = [
    ("FullScreen", "FALSE"),
    ("CharaEffectSkip", "FALSE"),
    ("CGEffectSkip", "FALSE"),
    ("EnableShowAnimation", "TRUE"),
    ("AspectRatio", "16:9"),
    ("VoiceCut", "TRUE"),
    ("InputComment", "TRUE"),
    ("AutoSave", "TRUE"),
    ("MessageSpeed", "5"),
    ("AutoSpeed", "50"),
    ("MessageOpacity", "70"),
    ("OpenFace", "TRUE"),
    ("IsAutoMSG", "TRUE"),
    ("SkipMode", "readonly"),
    ("SkipSpeedHigh", "FALSE"),
    ("EnableReadColor", "FALSE"),
    ("FadeBGM", "FALSE"),
    ("Sound/Master", "100"),
    ("Sound/BGM", "45"),
    ("Sound/Voice", "90"),
    ("Sound/Env", "70"),
    ("Sound/SE", "70"),
    ("Sound/SystemSE", "40"),
    ("Sound/Movie", "80"),
    ("SystemVoice", "0"),
];

/// The voice page's boxes with a character, `chara01_chk` on.
///
/// data4's `malie.ini [CONFIG]` names 22, and the PC draws only those (dialog-19's run). The PC keeps each in a script global `g_cv<nn>` whose values are unread; ours are on
/// until the player turns them off.
pub const CHARAS: [&str; 22] = [
    "Voice/CHARA01",
    "Voice/CHARA02",
    "Voice/CHARA03",
    "Voice/CHARA04",
    "Voice/CHARA05",
    "Voice/CHARA06",
    "Voice/CHARA07",
    "Voice/CHARA08",
    "Voice/CHARA09",
    "Voice/CHARA10",
    "Voice/CHARA11",
    "Voice/CHARA12",
    "Voice/CHARA13",
    "Voice/CHARA14",
    "Voice/CHARA15",
    "Voice/CHARA16",
    "Voice/CHARA17",
    "Voice/CHARA18",
    "Voice/CHARA19",
    "Voice/CHARA20",
    "Voice/CHARA21",
    "Voice/CHARA22",
];

/// The mixer's kind volumes from the sound page: each lane's slider times the master's.
///
/// The PC's `v = play volume * kind volume / 100` (`0x64a7d0`). The voice also takes a character's 80, the measured fresh-install
/// voice of 72 (row 47); the system voice takes the voice's. **Assumed**: the master scales each lane linearly.
#[must_use]
pub fn volumes(system: &System) -> audio::Volumes {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a slider's value is at most 100"
    )]
    let lane = |key| {
        int(system, key).min(100) as f32 * int(system, "Sound/Master").min(100) as f32 / 100.0
    };
    let voice = lane("Sound/Voice") * 0.8;
    audio::Volumes {
        bgm: lane("Sound/BGM"),
        se: lane("Sound/SE"),
        voice,
        system_voice: voice,
        system_se: lane("Sound/SystemSE"),
    }
}

/// Item `key`'s value: the player's, else the default; an unknown key reads empty.
#[must_use]
pub fn get<'s>(system: &'s System, key: &str) -> &'s str {
    system
        .config
        .iter()
        .find(|(each, _)| each == key)
        .map(|(_, value)| value.as_str())
        .or_else(|| {
            DEFAULTS
                .iter()
                .find(|(each, _)| *each == key)
                .map(|(_, value)| *value)
        })
        .or_else(|| CHARAS.contains(&key).then_some("TRUE"))
        .unwrap_or("")
}

/// A bool item, true when its value is `TRUE`, as the PC's loader reads it (`0x62b700`).
#[must_use]
pub fn flag(system: &System, key: &str) -> bool {
    get(system, key) == "TRUE"
}

/// An int item, its leading digits as `_wtoi` reads them, 0 when it has none.
#[must_use]
pub fn int(system: &System, key: &str) -> u32 {
    let value = get(system, key);
    let digits = value
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(value.len());
    value[..digits].parse().unwrap_or(0)
}

/// Sets item `key` to `value`, as an option or slider does on the click.
pub fn set(system: &mut System, key: &str, value: String) {
    match system.config.iter_mut().find(|(each, _)| each == key) {
        Some((_, old)) => *old = value,
        None => system.config.push((key.to_owned(), value)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh install runs on the PC's defaults; what the player sets reads back, and survives the system file.
    #[test]
    fn items_read_their_defaults_until_set_and_survive_the_system_file() {
        let mut system = System::default();
        assert_eq!(int(&system, "MessageSpeed"), 5);
        assert_eq!(int(&system, "MessageOpacity"), 70);
        assert!(flag(&system, "VoiceCut"));
        assert_eq!(get(&system, "SkipMode"), "readonly");
        set(&mut system, "VoiceCut", "FALSE".to_owned());
        set(&mut system, "Sound/BGM", "60".to_owned());
        set(&mut system, "Sound/BGM", "30".to_owned());
        let back = System::from_bytes(&system.to_bytes()).unwrap();
        assert!(!flag(&back, "VoiceCut"));
        assert_eq!(int(&back, "Sound/BGM"), 30);
        assert_eq!(back.config.len(), 2);
    }
}
