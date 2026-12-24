//! `manifest.sha256`, the converter's list of the files it wrote, and the check of a folder against it.
//!
//! A line per file: `<sha256>  <bytes>  <end>  <path>`. The end is [`fnv`] of the file's last [`END`] bytes in hex: a copy
//! that broke after the system set the file's size aside has the right size and a wrong end, and reading a whole file
//! back takes the Vita minutes.

use std::fmt;

use crate::{GAME, PACKS};

pub const MANIFEST: &str = "manifest.sha256";

/// The bytes at a file's end that its line's `end` is of.
pub const END: u64 = 1024;

/// FNV-1a, 64-bit.
#[must_use]
pub fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// One line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line<'a> {
    pub sha256: &'a str,
    pub bytes: u64,
    /// None in a manifest of the layout with a file per picture.
    pub end: Option<u64>,
    pub path: &'a str,
}

impl fmt::Display for Line<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}  {}  ", self.sha256, self.bytes)?;
        if let Some(end) = self.end {
            write!(f, "{end:016x}  ")?;
        }
        f.write_str(self.path)
    }
}

impl<'a> Line<'a> {
    #[must_use]
    pub fn parse(line: &'a str) -> Option<Self> {
        let (sha256, rest) = line.split_once("  ")?;
        let (bytes, rest) = rest.split_once("  ")?;
        let (end, path) = match rest.split_once("  ") {
            Some((end, path)) => (Some(u64::from_str_radix(end, 16).ok()?), path),
            None => (None, rest),
        };
        Some(Self {
            sha256,
            bytes: bytes.parse().ok()?,
            end,
            path,
        })
    }
}

/// Checks the two files the game reads against `manifest`, by their sizes `game` and `packs` and by their last bytes, which `end` reads:
/// it takes a file, an offset and a length.
///
/// # Errors
/// The first file that is not the one listed, and how, for the error log.
pub fn check(
    manifest: &str,
    [game, packs]: [u64; 2],
    end: impl Fn(&str, u64, usize) -> Result<Vec<u8>, String>,
) -> Result<(), String> {
    for (file, bytes) in [(GAME, game), (PACKS, packs)] {
        let line = manifest
            .lines()
            .filter_map(Line::parse)
            .find(|line| line.path == file)
            .ok_or_else(|| format!("{MANIFEST} lists no {file}"))?;
        if line.bytes != bytes {
            return Err(format!(
                "{file}: {bytes} B, the manifest lists {} B",
                line.bytes
            ));
        }
        let len = bytes.min(END);
        let len = usize::try_from(len).map_err(|error| error.to_string())?;
        let read =
            end(file, bytes - len as u64, len).map_err(|error| format!("{file}: {error}"))?;
        if line.end != Some(fnv(&read)) {
            return Err(format!("{file}: its last {len} B are not the converter's"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Line, check, fnv};

    #[test]
    fn a_line_reads_back_and_one_of_the_old_layout_has_no_end() {
        let line = Line {
            sha256: "ab",
            bytes: 7,
            end: Some(0x1f),
            path: "packs.dat",
        };
        assert_eq!(line.to_string(), "ab  7  000000000000001f  packs.dat");
        assert_eq!(Line::parse(&line.to_string()), Some(line));
        let old = Line::parse("ab  5  data/a/0@blur 4.mpk").unwrap();
        assert_eq!((old.end, old.path), (None, "data/a/0@blur 4.mpk"));
        assert_eq!(Line::parse("ab  five  a"), None);
    }

    /// The two files, 3,000 and 40 bytes, checked with `packs` in the second's place.
    fn checked(manifest: &str, packs: &[u8]) -> Result<(), String> {
        let game = vec![1; 3000];
        check(manifest, [3000, packs.len() as u64], |file, at, len| {
            let bytes = if file == crate::GAME { &game } else { packs };
            Ok(bytes[usize::try_from(at).unwrap()..][..len].to_vec())
        })
    }

    #[test]
    fn a_short_file_and_a_whole_size_with_an_unwritten_end_are_both_told() {
        let packs = [2; 40];
        let manifest = format!(
            "ab  3000  {:016x}  game.dat\ncd  40  {:016x}  packs.dat\n",
            fnv(&[1; 1024]),
            fnv(&packs)
        );
        assert_eq!(checked(&manifest, &packs), Ok(()));
        let short = checked(&manifest, &packs[..39]).unwrap_err();
        assert_eq!(short, "packs.dat: 39 B, the manifest lists 40 B");
        let mut unwritten = packs;
        unwritten[30..].fill(0);
        let error = checked(&manifest, &unwritten).unwrap_err();
        assert!(error.starts_with("packs.dat: its last 40 B"), "{error}");
        let old = manifest.lines().next().unwrap();
        assert_eq!(
            checked(old, &packs).unwrap_err(),
            "manifest.sha256 lists no packs.dat"
        );
    }
}
