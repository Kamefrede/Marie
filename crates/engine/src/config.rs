//! Config's items as the PC keeps them, in the system file's `config` section.
//!
//! Each sits by its registry key name, its value the registry's string. A key the player never set reads as the PC's
//! fresh-install default (research/screens.md, "Config's items, keys and defaults").

use format::tf::Aspect;
use saves::system::System;

/// Every item the four pages set, with the default a fresh install runs on, given data4's `malie.ini` as shipped.
/// The sound channels sit in the PC's `Sound` section by `malie.ini [SOUNDDEFAULTVOLUME]`'s names (`0x629910` reads
/// them at boot, 100 for a missing key); the ini leaves out the master's `MASTER`, so it starts at 100.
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

/// The colour of text read and options picked before under `EnableReadColor`: the owner's pick, lighter than data4's
/// `malie.ini [SYSTEM] ReadColor`, `#ae1dac`, which is hard to read on a choice's button.
pub const READ_COLOUR: [f32; 3] = [214.0 / 255.0, 150.0 / 255.0, 1.0];

/// The voice page's boxes with a character, `chara01_chk` on.
///
/// data4's `malie.ini [CONFIG]` names 22, and the PC draws only those (dialog-19's run). The PC keeps each as the mute flag of the
/// character's `Sound` entry (`0x6293e0`, a box shows on when it is clear, `0x58045e`); ours are on until the player turns them off.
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

/// The characters data4's `malie.ini [SOUNDDEFAULTVOLUME]` gives a volume: `CHARA01` to `CHARA16`, 100 each.
const CHARACTERS_AT_FULL: usize = 16;

/// A character's own voice volume, with no slider in this Config: the ini's, or 80 for one it leaves out, as the PC's
/// loader reads them (`0x629ae0`, default `0x50`). With the voice's 90 the first 16 play at 90 (main-12's voices: -40
/// hundredths of a dB) and the rest at 72 (sound-volume run 1, characters 17 and 22: -313).
fn character_volume(character: Option<usize>) -> f32 {
    if character.is_some_and(|index| index < CHARACTERS_AT_FULL) {
        100.0
    } else {
        80.0
    }
}

/// Whether `character`'s box on Config's voice page is off.
#[must_use]
pub fn muted(system: &System, character: Option<usize>) -> bool {
    character
        .and_then(|index| CHARAS.get(index))
        .is_some_and(|key| !flag(system, key))
}

/// The mixer's kind volumes from the sound page, for a voice of `character` (an index into [`characters`]) under
/// which a voice of `fading` fades out.
///
/// The PC's kind volume (`0x626ac0`, the mixer's callback each tick, `0x64a7d0`) is the lane's slider times the
/// master's over 100, linear; a voice's lane is its character's volume times the voice slider's over 100, and 0 while
/// the character's box is off (a new voice of that character does not start, reader-12 `mute`). No system voice sounds:
/// the PC plays one by `0x6262a0`, `skip` once in kind 2 (`0x64aab0`) and the rest as a story voice (`0x626e80`, the
/// character's lane), but the data's `systemvoice.csv` names no file, so none starts even with `SystemVoice` 1
/// (leftovers-20 i7).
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

/// The character codes of `malie.ini [CONFIG] CHARA<nn>`, in the file's order; the last is the PC's `others`.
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

/// The character voice `name` belongs to, an index into `codes`; `None` when `codes` is empty.
///
/// As the PC's `0x627170` and `0x629350` find it: the letters after a leading `v_`, matched against `codes` without case
/// (`_wcsicmp`), else the last code, `others`.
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

/// Display Aspect Ratio: the stage's shape.
#[must_use]
pub fn aspect(system: &System) -> Aspect {
    if get(system, "AspectRatio") == "4:3" {
        Aspect::Standard
    } else {
        Aspect::Wide
    }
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

    /// A voice's character is the letters after `v_` in its name, matched without case; an unknown or absent code is `others`.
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
