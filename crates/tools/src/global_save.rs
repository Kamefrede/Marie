//! Writes the Amantes amentes global save that `malie_fabula.exe`'s route-clear gate reads: one 4-byte record `g_ex`
//! set to 1 (research/pc-data.md "Route-clear gate"). The layout is the engine's own writer's: a u32 record count,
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

fn bytes() -> Vec<u8> {
    [
        1u32.to_le_bytes().as_slice(),
        &record("g_ex", &1u32.to_le_bytes()),
    ]
    .concat()
}

/// Creates `path` with the save. An existing file is never touched, except with `replace_own` when its bytes are
/// exactly the save this tool writes; another file is refused either way.
pub fn run(path: &Path, replace_own: bool) -> Result<(), String> {
    let save = bytes();
    if replace_own {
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

        run(&path, false).unwrap();
        let written = std::fs::read(&path).unwrap();
        let expected: &[u8] = &[
            1, 0, 0, 0, // record count
            10, 0, 0, 0x80, // name: 10 bytes of UTF-16
            b'g', 0, b'_', 0, b'e', 0, b'x', 0, 0, 0, // "g_ex\0"
            4, 0, 0, 0, // value size
            1, 0, 0, 0, // g_ex = 1
        ];
        assert_eq!(written, expected);

        assert!(run(&path, false).unwrap_err().contains("not overwriting"));
        run(&path, true).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), expected);

        std::fs::write(&path, b"player save").unwrap();
        assert!(run(&path, false).unwrap_err().contains("not overwriting"));
        assert!(run(&path, true).unwrap_err().contains("not overwriting"));
        assert_eq!(std::fs::read(&path).unwrap(), b"player save");

        std::fs::remove_file(&path).unwrap();
        run(&path, true).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), expected);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
