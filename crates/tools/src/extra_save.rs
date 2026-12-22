//! `tools extra-save <save tree>` marks every CG variant and movie seen in each `cgmode.dat` under a save tree the
//! recorder made, so a PC run shows Extra with everything unlocked (research/screens.md, "Extra, read for the build").
//! The file's layout is the exe's own (`0x67f060` reads it, `0x67f150` writes it): a u32 `SaveDataCode`, a u32 entry
//! count, then per entry a u32 byte length with the top bit set (UTF-16), the UTF-16LE name with its NUL, and a u32
//! seen word. The code is the tree's own and is kept; only the seen words change. A file that does not parse to its
//! last byte is left alone.

use std::path::{Path, PathBuf};

const UTF16_NAME: u32 = 0x8000_0000;

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    let bytes = data.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(bytes.try_into().ok()?))
}

/// The offsets of every entry's seen word, when `data` is a whole `cgmode.dat`.
fn seen_words(data: &[u8]) -> Option<Vec<usize>> {
    let count = u32_at(data, 4)?;
    let mut at = 8usize;
    let mut words = Vec::new();
    for _ in 0..count {
        let length = u32_at(data, at)?;
        if length & UTF16_NAME == 0 {
            return None;
        }
        let name_len = usize::try_from(length & !UTF16_NAME).ok()?;
        at = at.checked_add(4)?.checked_add(name_len)?;
        u32_at(data, at)?;
        words.push(at);
        at += 4;
    }
    (at == data.len()).then_some(words)
}

/// Sets every seen word to 1; returns the number of entries, or `None` when the bytes are not a whole `cgmode.dat`.
fn unlock(data: &mut [u8]) -> Option<usize> {
    let words = seen_words(data)?;
    for &at in &words {
        data[at..at + 4].copy_from_slice(&1u32.to_le_bytes());
    }
    Some(words.len())
}

fn cgmode_files(dir: &Path, found: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = std::fs::read_dir(dir)
        .map_err(|error| format!("cannot read {}: {error}", dir.display()))?;
    for entry in entries {
        let path = entry
            .map_err(|error| format!("cannot read {}: {error}", dir.display()))?
            .path();
        if path.is_dir() {
            cgmode_files(&path, found)?;
        } else if path.file_name().is_some_and(|name| name == "cgmode.dat") {
            found.push(path);
        }
    }
    Ok(())
}

pub fn run(tree: &Path) -> Result<(), String> {
    let mut files = Vec::new();
    cgmode_files(tree, &mut files)?;
    if files.is_empty() {
        return Err(format!(
            "{} holds no cgmode.dat: run the PC on the tree once first, so the file carries the tree's own code",
            tree.display()
        ));
    }
    for path in files {
        let mut data = std::fs::read(&path)
            .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
        let count = unlock(&mut data)
            .ok_or_else(|| format!("{} is not a whole cgmode.dat; left alone", path.display()))?;
        std::fs::write(&path, &data)
            .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
        println!("{}: {count} entries marked seen", path.display());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, seen: u32) -> Vec<u8> {
        let name: Vec<u8> = name
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect();
        let length = u32::try_from(name.len()).unwrap() | UTF16_NAME;
        [length.to_le_bytes().as_slice(), &name, &seen.to_le_bytes()].concat()
    }

    fn file(code: u32, entries: &[(&str, u32)]) -> Vec<u8> {
        let count = u32::try_from(entries.len()).unwrap();
        let body: Vec<u8> = entries
            .iter()
            .flat_map(|&(name, seen)| entry(name, seen))
            .collect();
        [code.to_le_bytes().as_slice(), &count.to_le_bytes(), &body].concat()
    }

    #[test]
    fn a_tree_s_cgmode_files_get_every_word_set_and_keep_their_code() {
        let tree = std::env::temp_dir().join(format!("marie-extra-save-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tree);
        let one = tree.join("appdata/a/save");
        let two = tree.join("appdata/b/save");
        std::fs::create_dir_all(&one).unwrap();
        std::fs::create_dir_all(&two).unwrap();
        let before = file(0xdead_beef, &[("x_01", 0), ("x_01a", 0), ("m_1", 1)]);
        std::fs::write(one.join("cgmode.dat"), &before).unwrap();
        std::fs::write(two.join("cgmode.dat"), &before).unwrap();
        std::fs::write(one.join("global.dat"), b"other").unwrap();

        run(&tree).unwrap();

        let after = file(0xdead_beef, &[("x_01", 1), ("x_01a", 1), ("m_1", 1)]);
        assert_eq!(std::fs::read(one.join("cgmode.dat")).unwrap(), after);
        assert_eq!(std::fs::read(two.join("cgmode.dat")).unwrap(), after);
        assert_eq!(std::fs::read(one.join("global.dat")).unwrap(), b"other");
        std::fs::remove_dir_all(&tree).unwrap();
    }

    #[test]
    fn a_file_that_does_not_parse_to_its_end_is_left_alone() {
        let tree =
            std::env::temp_dir().join(format!("marie-extra-save-bad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tree);
        std::fs::create_dir_all(&tree).unwrap();
        let mut trailing = file(7, &[("x_01", 0)]);
        trailing.push(0);
        std::fs::write(tree.join("cgmode.dat"), &trailing).unwrap();

        assert!(run(&tree).unwrap_err().contains("left alone"));
        assert_eq!(std::fs::read(tree.join("cgmode.dat")).unwrap(), trailing);

        let mut short = file(7, &[("x_01", 0), ("x_02", 0)]);
        short.truncate(short.len() - 2);
        assert_eq!(unlock(&mut short), None);
        std::fs::remove_dir_all(&tree).unwrap();
        assert!(run(&tree).is_err());
    }
}
