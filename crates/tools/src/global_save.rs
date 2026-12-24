//! Writes the Amantes amentes global save that `malie_fabula.exe`'s route-clear gate reads: one 4-byte record `g_ex`
//! set to 1 (research/pc-data.md "Route-clear gate"), and with `--g-pro` a second, `g_pro` set to 1, which `title.nut`
//! reads to skip the first-boot prologue. The layout is the engine's own writer's: a u32 record count,
//! then per record a u32 name length in bytes with the top bit set (UTF-16), the UTF-16LE name with its NUL, a u32
//! value size and the value, all little-endian.

use std::fs::OpenOptions;
use std::io::{ErrorKind, Write};
use std::path::Path;

const UTF16_NAME: u32 = 0x8000_0000;

fn record(name: &str, value: &[u8]) -> Vec<u8> {
    let name: Vec<u8> = name
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    let name_len = u32::try_from(name.len()).expect("a flag name fits in u32");
    let value_len = u32::try_from(value.len()).expect("a flag value fits in u32");
    [
        (name_len | UTF16_NAME).to_le_bytes().as_slice(),
        &name,
        &value_len.to_le_bytes(),
        value,
    ]
    .concat()
}

#[derive(Clone, Default)]
pub struct Options {
    pub replace_own: bool,
    pub g_pro: bool,
    /// Further global flags to set, as `extra/story.csv` names them.
    pub flags: Vec<String>,
}

impl Options {
    pub fn parse(flags: &[String]) -> Result<Self, String> {
        let mut options = Self::default();
        let mut flags = flags.iter();
        while let Some(flag) = flags.next() {
            match flag.as_str() {
                "--replace-own" => options.replace_own = true,
                "--g-pro" => options.g_pro = true,
                "--flag" => options
                    .flags
                    .push(flags.next().ok_or("--flag takes a flag's name")?.clone()),
                _ => return Err(format!("unknown global-save flag: {flag}")),
            }
        }
        Ok(options)
    }
}

pub fn bytes(g_pro: bool) -> Vec<u8> {
    flags(&own_flags(g_pro))
}

fn own_flags(g_pro: bool) -> Vec<String> {
    let names: &[&str] = if g_pro { &["g_ex", "g_pro"] } else { &["g_ex"] };
    names.iter().map(|&name| name.to_owned()).collect()
}

/// A global save with each of `names` set to 1.
pub fn flags(names: &[impl AsRef<str>]) -> Vec<u8> {
    let ones: Vec<(&str, u32)> = names.iter().map(|name| (name.as_ref(), 1)).collect();
    flags_of(&ones)
}

/// [`flags`] with a value for each.
pub fn flags_of(values: &[(&str, u32)]) -> Vec<u8> {
    let records: Vec<Vec<u8>> = values
        .iter()
        .map(|(name, value)| record(name, &value.to_le_bytes()))
        .collect();
    let count = u32::try_from(records.len()).expect("a few records");
    [count.to_le_bytes().to_vec(), records.concat()].concat()
}

/// Creates `path` with the save. An existing file is never touched, except with `replace_own` when its bytes are
/// exactly the save this tool writes with the same options; another file is refused either way.
pub fn run(path: &Path, options: &Options) -> Result<(), String> {
    let save = flags(&[own_flags(options.g_pro), options.flags.clone()].concat());
    if options.replace_own {
        match std::fs::read(path) {
            Ok(existing) if existing == save => {
                return std::fs::write(path, &save)
                    .map_err(|error| format!("cannot write {}: {error}", path.display()));
            }
            Ok(_) => {
                return Err(format!(
                    "{} exists and is not this tool's save; not overwriting it",
                    path.display()
                ));
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(format!("cannot read {}: {error}", path.display())),
        }
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| {
            if error.kind() == ErrorKind::AlreadyExists {
                format!("{} exists; not overwriting a save", path.display())
            } else {
                format!("cannot create {}: {error}", path.display())
            }
        })?;
    file.write_all(&save)
        .map_err(|error| format!("cannot write {}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_the_g_ex_record_and_replaces_only_its_own_save() {
        let dir = std::env::temp_dir().join(format!("marie-global-save-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("global.dat");
        let _ = std::fs::remove_file(&path);

        let own = Options::default();
        let replace = Options {
            replace_own: true,
            g_pro: false,
            ..Options::default()
        };
        run(&path, &own).unwrap();
        let written = std::fs::read(&path).unwrap();
        let expected: &[u8] = &[
            1, 0, 0, 0, // record count
            10, 0, 0, 0x80, // name: 10 bytes of UTF-16
            b'g', 0, b'_', 0, b'e', 0, b'x', 0, 0, 0, // "g_ex\0"
            4, 0, 0, 0, // value size
            1, 0, 0, 0, // g_ex = 1
        ];
        assert_eq!(written, expected);

        assert!(run(&path, &own).unwrap_err().contains("not overwriting"));
        run(&path, &replace).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), expected);

        std::fs::write(&path, b"player save").unwrap();
        assert!(run(&path, &own).unwrap_err().contains("not overwriting"));
        assert!(
            run(&path, &replace)
                .unwrap_err()
                .contains("not overwriting")
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"player save");

        std::fs::remove_file(&path).unwrap();
        run(&path, &replace).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), expected);

        let g_pro = Options {
            replace_own: true,
            g_pro: true,
            ..Options::default()
        };
        assert!(run(&path, &g_pro).unwrap_err().contains("not overwriting"));
        std::fs::remove_file(&path).unwrap();
        run(&path, &g_pro).unwrap();
        let written = std::fs::read(&path).unwrap();
        assert_eq!(&written[..4], &[2, 0, 0, 0]);
        assert_eq!(&written[4..expected.len()], &expected[4..]);
        let g_pro_record: &[u8] = &[
            12, 0, 0, 0x80, // name: 12 bytes of UTF-16
            b'g', 0, b'_', 0, b'p', 0, b'r', 0, b'o', 0, 0, 0, // "g_pro\0"
            4, 0, 0, 0, // value size
            1, 0, 0, 0, // g_pro = 1
        ];
        assert_eq!(&written[expected.len()..], g_pro_record);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
