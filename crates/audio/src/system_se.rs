//! The screen sounds' clips: `malie.ini`'s `[SYSTEMSE]` names each key's file, and each is decoded whole at boot.

use crate::Clip;

/// The ini the PC reads its screen sounds from (`FreeMalie_LoadSetup`), as the merged archives name it.
pub const INI: &str = "data/system/malie.ini";

/// The clips for `keys`, in order, with one line per key that has no clip. A key the ini does not name, or whose file
/// does not read or decode, gets an empty clip, which plays nothing.
pub fn load(
    keys: &[&str],
    rate: u32,
    mut read: impl FnMut(&str) -> Result<Vec<u8>, String>,
) -> (Vec<Clip>, Vec<String>) {
    let ini = read(INI);
    let mut problems = Vec::new();
    let clips = keys
        .iter()
        .map(|key| {
            let clip = match &ini {
                Ok(ini) => path(&String::from_utf8_lossy(ini), key)
                    .ok_or_else(|| format!("{INI} names no [SYSTEMSE] {key}"))
                    .and_then(|path| decode(&path, rate, &mut read)),
                Err(error) => Err(format!("{key}: {error}")),
            };
            clip.unwrap_or_else(|problem| {
                problems.push(problem);
                Clip {
                    channels: 1,
                    samples: Box::default(),
                }
            })
        })
        .collect();
    (clips, problems)
}

/// The archive path `key` names in the ini's `[SYSTEMSE]`: `.\data\system\se\ok.ogg` is `data/system/se/ok.ogg`.
fn path(ini: &str, key: &str) -> Option<String> {
    let mut in_section = false;
    for line in ini.lines().map(str::trim) {
        if line.starts_with('[') {
            in_section = line.eq_ignore_ascii_case("[SYSTEMSE]");
            continue;
        }
        let Some((name, value)) = line.split_once('=') else {
            continue;
        };
        if in_section && name.trim().eq_ignore_ascii_case(key) {
            return Some(value.trim().trim_start_matches(".\\").replace('\\', "/"));
        }
    }
    None
}

fn decode(
    path: &str,
    rate: u32,
    read: &mut impl FnMut(&str) -> Result<Vec<u8>, String>,
) -> Result<Clip, String> {
    let file = read(path)?;
    let mut samples = Vec::new();
    let format = codec::decode_vorbis(&file, rate, |packet| samples.extend_from_slice(packet))
        .map_err(|error| format!("{path}: {error}"))?;
    Clip::new(format, samples, rate).map_err(|error| format!("{path}: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const INI_TEXT: &str = "[SYSTEM]\r\nOK=nope\r\n[SYSTEMSE]\r\nOK=.\\data\\system\\se\\ok.ogg\r\nfocus = .\\data\\system\\se\\focus.ogg\r\n[OTHER]\r\nMOUSEOVER=.\\x.ogg\r\n";

    #[test]
    fn a_key_takes_its_systemse_path_only() {
        assert_eq!(
            path(INI_TEXT, "OK").as_deref(),
            Some("data/system/se/ok.ogg")
        );
        assert_eq!(
            path(INI_TEXT, "FOCUS").as_deref(),
            Some("data/system/se/focus.ogg")
        );
        assert_eq!(path(INI_TEXT, "MOUSEOVER"), None);
    }

    #[test]
    fn a_missing_clip_is_empty_and_reported_once() {
        let (clips, problems) = load(&["OK", "MOUSEOVER"], 44_100, |path| match path {
            INI => Ok(INI_TEXT.as_bytes().to_vec()),
            _ => Err(format!("{path} is not mounted")),
        });
        assert_eq!(clips.iter().map(Clip::frames).collect::<Vec<_>>(), [0, 0]);
        assert_eq!(
            problems,
            [
                "data/system/se/ok.ogg is not mounted",
                "data/system/malie.ini names no [SYSTEMSE] MOUSEOVER"
            ]
        );
    }
}
