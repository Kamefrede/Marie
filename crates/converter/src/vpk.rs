//! The VPK the player installs: the release's own, which this program carries, with the home screen's pictures added.
//!
//! A VPK is a zip archive: its files one after another, then the central directory that lists them, then an end record.
//! PNGs are compressed already, so the new files go in stored, after the last one there.

const LOCAL_HEADER: u32 = 0x0403_4b50;
const DIRECTORY_ENTRY: u32 = 0x0201_4b50;
const END_RECORD: u32 = 0x0605_4b50;
const END_LENGTH: usize = 22;
/// Zip's format 2.0, which every reader takes.
const VERSION: u16 = 20;
/// 1 January 1980, the first day a zip can name: the same inputs give the same VPK.
const DATE: u16 = 0x21;

/// `vpk` with `files`, by their names in it, added.
///
/// # Errors
/// When `vpk` is no plain zip archive, holds one of the names already, or grows past what a plain one holds.
pub fn with_files(vpk: &[u8], files: &[(&str, Vec<u8>)]) -> Result<Vec<u8>, String> {
    let (directory, count) = directory(vpk).ok_or("the VPK this program carries is damaged")?;
    let mut zip = vpk[..directory.start].to_vec();
    let mut entries = vpk[directory].to_vec();
    for (name, bytes) in files {
        if entries
            .windows(name.len())
            .any(|window| window == name.as_bytes())
        {
            return Err(format!("the VPK this program carries has {name} already"));
        }
        let offset = small(zip.len())?;
        let mut fields = Vec::new();
        // No flags, stored, midnight.
        for value in [VERSION, 0, 0, 0, DATE] {
            fields.extend(value.to_le_bytes());
        }
        let size = small(bytes.len())?;
        for value in [crc32fast::hash(bytes), size, size] {
            fields.extend(value.to_le_bytes());
        }
        let name_length = u16::try_from(name.len()).map_err(|_| "a name too long for a VPK")?;
        fields.extend(name_length.to_le_bytes());
        // No extra field.
        fields.extend([0; 2]);

        zip.extend(LOCAL_HEADER.to_le_bytes());
        zip.extend(&fields);
        zip.extend(name.as_bytes());
        zip.extend(bytes);

        entries.extend(DIRECTORY_ENTRY.to_le_bytes());
        entries.extend(VERSION.to_le_bytes());
        entries.extend(&fields);
        // No comment, disk 0, no attributes.
        entries.extend([0; 10]);
        entries.extend(offset.to_le_bytes());
        entries.extend(name.as_bytes());
    }
    let count = u16::try_from(usize::from(count) + files.len()).map_err(|_| "too many files")?;
    let (start, size) = (small(zip.len())?, small(entries.len())?);
    zip.extend(entries);
    zip.extend(END_RECORD.to_le_bytes());
    zip.extend([0; 4]);
    zip.extend(count.to_le_bytes());
    zip.extend(count.to_le_bytes());
    zip.extend(size.to_le_bytes());
    zip.extend(start.to_le_bytes());
    zip.extend([0; 2]);
    Ok(zip)
}

/// Where the central directory lies and how many files it lists. `vita-pack-vpk` writes no comment, so the end record is
/// the last thing in the file.
fn directory(vpk: &[u8]) -> Option<(std::ops::Range<usize>, u16)> {
    let end_at = vpk.len().checked_sub(END_LENGTH)?;
    let end = &vpk[end_at..];
    if end[..4] != END_RECORD.to_le_bytes() {
        return None;
    }
    let number = |at: usize| {
        let bytes = end[at..at + 4].try_into().ok()?;
        usize::try_from(u32::from_le_bytes(bytes)).ok()
    };
    let start = number(16)?;
    let stop = start.checked_add(number(12)?)?;
    (stop == end_at).then_some((start..stop, u16::from_le_bytes([end[10], end[11]])))
}

fn small(length: usize) -> Result<u32, String> {
    u32::try_from(length).map_err(|_| "a VPK over 4 GiB".to_owned())
}

#[cfg(test)]
mod tests {
    use super::with_files;

    /// A zip with no files.
    fn empty() -> Vec<u8> {
        let mut zip = super::END_RECORD.to_le_bytes().to_vec();
        zip.extend([0; 18]);
        zip
    }

    /// Python's own reader lists and checks what was added, in one step and in two.
    #[test]
    fn another_zip_reader_takes_the_files_that_were_added() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-scratch/converter-vpk");
        std::fs::create_dir_all(&dir).unwrap();
        let first = with_files(&empty(), &[("eboot.bin", b"program".to_vec())]).unwrap();
        let added = [
            ("sce_sys/icon0.png", b"bubble".to_vec()),
            ("sce_sys/pic0.png", b"start".to_vec()),
        ];
        let file = dir.join("made.vpk");
        std::fs::write(&file, with_files(&first, &added).unwrap()).unwrap();
        let script = "import sys, zipfile\n\
            z = zipfile.ZipFile(sys.argv[1])\n\
            assert z.testzip() is None\n\
            print([(n, z.read(n).decode()) for n in z.namelist()])";
        let output = std::process::Command::new("python3")
            .args(["-I", "-c", script])
            .arg(&file)
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&output.stdout).trim(),
            "[('eboot.bin', 'program'), ('sce_sys/icon0.png', 'bubble'), ('sce_sys/pic0.png', 'start')]",
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn a_damaged_vpk_or_a_name_it_has_is_refused() {
        assert!(with_files(b"no zip", &[]).is_err());
        let mut cut = with_files(&empty(), &[("eboot.bin", b"program".to_vec())]).unwrap();
        assert!(with_files(&cut, &[("eboot.bin", Vec::new())]).is_err());
        cut.remove(3);
        assert!(with_files(&cut, &[]).is_err());
    }
}
