//! A short movie as picture frames, which the Vita shows as a picture with no player.
//!
//! `tools vita-install` writes a movie of [`SHORT_US`] or less this way. One file: a header, then every frame's swizzled BC1 blocks at the
//! frame's stored power-of-two size, back to back from a 16-byte-aligned offset, so one read lands them in one
//! texture memory and each frame is a texture at `data_offset + k * frame_bytes`. Little-endian throughout.

use std::fmt;

pub const MAGIC: [u8; 4] = *b"MFRM";
pub const VERSION: u16 = 1;
/// The longest movie written as frames.
pub const SHORT_US: u64 = 2_000_000;
const FIXED_LEN: usize = 28;

/// A frames file's header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frames {
    pub width: u16,
    pub height: u16,
    /// The loop period in microseconds, as the desktop's player takes it from the `WebM`.
    pub length: u64,
    /// Each frame's presentation time in microseconds, in file order.
    pub times: Vec<u64>,
    /// The bytes of one frame's blocks, padding included.
    pub frame_bytes: u32,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Truncated,
    NotFrames,
    Version(u16),
    /// The frames run past the end of the file.
    Short,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => write!(f, "frames header truncated"),
            Self::NotFrames => write!(f, "not a movie's frames"),
            Self::Version(version) => write!(
                f,
                "frames version {version}, expected {VERSION}: install the game again with this build's vita-install"
            ),
            Self::Short => write!(f, "the frames run past the end of the file"),
        }
    }
}

impl std::error::Error for Error {}

impl Frames {
    /// Where the first frame's blocks start.
    #[must_use]
    pub const fn data_offset(&self) -> usize {
        (FIXED_LEN + self.times.len() * 8).next_multiple_of(16)
    }

    /// The header, padded to [`Frames::data_offset`].
    #[must_use]
    pub fn header(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.data_offset());
        out.extend(MAGIC);
        out.extend(VERSION.to_le_bytes());
        out.extend(self.width.to_le_bytes());
        out.extend(self.height.to_le_bytes());
        out.extend(
            u16::try_from(self.times.len())
                .unwrap_or(u16::MAX)
                .to_le_bytes(),
        );
        out.extend(self.length.to_le_bytes());
        out.extend(self.frame_bytes.to_le_bytes());
        out.extend([0; 4]);
        for time in &self.times {
            out.extend(time.to_le_bytes());
        }
        out.resize(self.data_offset(), 0);
        out
    }

    /// Parses the header at the start of `file`; `file_len` is the whole file's length, so every frame is checked to
    /// lie inside it.
    ///
    /// # Errors
    /// When the bytes are not a version-[`VERSION`] frames file or its frames run past `file_len`.
    pub fn parse(file: &[u8], file_len: usize) -> Result<Self, Error> {
        let fixed = file.get(..FIXED_LEN).ok_or(Error::Truncated)?;
        if fixed[..4] != MAGIC {
            return Err(Error::NotFrames);
        }
        let u16_at = |at: usize| u16::from_le_bytes([fixed[at], fixed[at + 1]]);
        let version = u16_at(4);
        if version != VERSION {
            return Err(Error::Version(version));
        }
        let count = usize::from(u16_at(10));
        let mut length = [0; 8];
        length.copy_from_slice(&fixed[12..20]);
        let mut frame_bytes = [0; 4];
        frame_bytes.copy_from_slice(&fixed[20..24]);
        let times = file
            .get(FIXED_LEN..FIXED_LEN + count * 8)
            .ok_or(Error::Truncated)?
            .as_chunks::<8>()
            .0
            .iter()
            .map(|&time| u64::from_le_bytes(time))
            .collect();
        let frames = Self {
            width: u16_at(6),
            height: u16_at(8),
            length: u64::from_le_bytes(length),
            times,
            frame_bytes: u32::from_le_bytes(frame_bytes),
        };
        let end = frames.data_offset() + count * frames.frame_bytes as usize;
        if end > file_len {
            return Err(Error::Short);
        }
        Ok(frames)
    }
}

#[cfg(test)]
mod tests {
    use super::{Error, Frames};

    #[test]
    fn a_header_parses_back_and_checks_its_frames_fit() {
        let frames = Frames {
            width: 800,
            height: 450,
            length: 1_668_000,
            times: (0..50).map(|n| n * 33_366).collect(),
            frame_bytes: 262_144,
        };
        let header = frames.header();
        assert_eq!(header.len(), frames.data_offset());
        assert_eq!(frames.data_offset() % 16, 0);
        let whole = header.len() + 50 * 262_144;
        assert_eq!(Frames::parse(&header, whole), Ok(frames));
        assert_eq!(Frames::parse(&header, whole - 1), Err(Error::Short));
    }
}
