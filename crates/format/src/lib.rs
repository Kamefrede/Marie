//! Pure parsers over bytes the caller read: the LIBP archive index, the CFI block cipher, `exec.dat`, DZI picture descriptors,
//! an MP4's video size, `.tf` framing sidecars, picture SVGs and the Vita picture pack. No I/O, no unsafe, no threads.

pub mod cfi;
pub mod dzi;
pub mod exec;
pub mod frames;
pub mod global;
pub mod libp;
pub mod mp4;
pub mod pack;
pub mod screen;
pub mod splice;
pub mod svg;
pub mod tf;

use std::fmt;

/// A text format failed to parse at a 1-based line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextError {
    pub line: usize,
    pub what: &'static str,
}

impl fmt::Display for TextError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.what)
    }
}

impl std::error::Error for TextError {}

/// Splits CRLF or LF text into numbered lines, 1-based.
fn lines(bytes: &[u8]) -> Result<impl Iterator<Item = (usize, &str)>, TextError> {
    let text = std::str::from_utf8(bytes).map_err(|_| TextError {
        line: 0,
        what: "not UTF-8",
    })?;
    Ok(text.lines().enumerate().map(|(i, line)| (i + 1, line)))
}
