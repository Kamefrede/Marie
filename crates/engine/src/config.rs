//! Config's items, by the PC's registry key names and string values.

use format::tf::Aspect;
use saves::system::System;

/// A fresh install's values, as the PC ships them.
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

/// Lighter than the PC's `#ae1dac`, which is hard to read on a choice's button.
pub const READ_COLOUR: [f32; 3] = [214.0 / 255.0, 150.0 / 255.0, 1.0];

/// The voice page's characters, `chara01_chk` on.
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

/// `CHARA01` to `CHARA16`.
const CHARACTERS_AT_FULL: usize = 16;

/// The PC's volume is 80 for a character its ini leaves out.
fn character_volume(character: Option<usize>) -> f32 {
    if character.is_some_and(|index| index < CHARACTERS_AT_FULL) {
        100.0
    } else {
        80.0
    }
}

#[must_use]
pub fn muted(system: &System, character: Option<usize>) -> bool {
    character
        .and_then(|index| CHARAS.get(index))
        .is_some_and(|key| !flag(system, key))
}

/// A muted character's voice plays at 0.
/// The game's data names no system voice files, so none sounds here either.
#[must_use]
pub fn volumes(system: &System, character: Option<usize>, fading: Option<usize>) -> audio::Volumes {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a slider's value is at most 100"
    )]
    let lane = |key| {
        int(system, key).min(100) as f32 * int(system, "Sound/Master").min(100) as f32 / 100.0
    };
    let character_voice = |character: Option<usize>| {
        if muted(system, character) {
            0.0
        } else {
            lane("Sound/Voice") * character_volume(character) / 100.0
        }
    };
    audio::Volumes {
        bgm: lane("Sound/BGM"),
        se: lane("Sound/SE"),
        voice: character_voice(character),
        fading_voice: character_voice(fading),
        system_se: lane("Sound/SystemSE"),
        movie: lane("Sound/Movie"),
    }
}

/// In the file's order. The last is the PC's `others`.
#[must_use]
pub fn characters(ini: &str) -> Vec<String> {
    let mut in_section = false;
    let mut codes = Vec::new();
    for line in ini.lines().map(str::trim) {
        if line.starts_with('[') {
            in_section = line.eq_ignore_ascii_case("[CONFIG]");
            continue;
        }
        let Some((name, value)) = line.split_once('=') else {
            continue;
        };
        let number = name.trim().get(5..).unwrap_or("");
        let chara = name
            .trim()
            .get(..5)
            .is_some_and(|head| head.eq_ignore_ascii_case("CHARA"));
        if in_section
            && chara
            && !number.is_empty()
            && number.bytes().all(|byte| byte.is_ascii_digit())
        {
            codes.push(value.trim().to_owned());
        }
    }
    codes
}

/// The letters after `v_`, matched without case, else the last code. `None` when `codes` is empty.
#[must_use]
pub fn character(codes: &[String], name: &str) -> Option<usize> {
    let code = name.strip_prefix("v_").map_or("", |rest| {
        let end = rest
            .find(|c: char| !c.is_ascii_alphabetic())
            .unwrap_or(rest.len());
        &rest[..end]
    });
    codes
        .iter()
        .position(|each| each.eq_ignore_ascii_case(code))
        .or_else(|| codes.len().checked_sub(1))
}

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

#[must_use]
pub fn flag(system: &System, key: &str) -> bool {
    get(system, key) == "TRUE"
}

#[must_use]
pub fn aspect(system: &System) -> Aspect {
    if get(system, "AspectRatio") == "4:3" {
        Aspect::Standard
    } else {
        Aspect::Wide
    }
}

/// The leading digits, as `_wtoi` reads them, 0 when there are none.
#[must_use]
pub fn int(system: &System, key: &str) -> u32 {
    let value = get(system, key);
    let digits = value
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(value.len());
    value[..digits].parse().unwrap_or(0)
}

pub fn set(system: &mut System, key: &str, value: String) {
    match system.config.iter_mut().find(|(each, _)| each == key) {
        Some((_, old)) => *old = value,
        None => system.config.push((key.to_owned(), value)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn a_voice_finds_its_character_by_its_name() {
        let ini = "[SYSTEM]\r\nCHARA01=zz\r\n[CONFIG]\r\nVoiceTest=x\r\nCHARA01=aa\r\nCHARA02 = BB\r\nCHARA03=others\r\n";
        let codes = characters(ini);
        assert_eq!(codes, ["aa", "BB", "others"]);
        assert_eq!(character(&codes, "v_aa0001"), Some(0));
        assert_eq!(character(&codes, "v_bb_0002"), Some(1));
        assert_eq!(character(&codes, "v_cc0001"), Some(2));
        assert_eq!(character(&codes, "aa0001"), Some(2));
        assert_eq!(character(&[], "v_aa0001"), None);
    }
}
