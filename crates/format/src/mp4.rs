//! The visible size and length of an MP4's video track. `SceAvPlayer` reports the decoder's padded size (600 lines as
//! 608), so a movie is placed by its track header instead.

/// The size in the first track header (`moov/trak/tkhd`) that has one, from the file's leading bytes.
///
/// `tools vita-install` writes `moov` before `mdat` (faststart). None when `head` holds no such header.
#[must_use]
pub fn video_size(head: &[u8]) -> Option<(u32, u32)> {
    let moov = boxes(head).find(|(kind, _)| kind == b"moov")?.1;
    boxes(moov)
        .filter(|(kind, _)| kind == b"trak")
        .filter_map(|(_, trak)| boxes(trak).find(|(kind, _)| kind == b"tkhd"))
        .find_map(|(_, tkhd)| track_size(tkhd))
}

/// The length in microseconds of the first track with a size, from its media header (`moov/trak/mdia/mdhd`).
#[must_use]
pub fn video_length(head: &[u8]) -> Option<u64> {
    let moov = boxes(head).find(|(kind, _)| kind == b"moov")?.1;
    let trak = boxes(moov)
        .filter(|(kind, _)| kind == b"trak")
        .find(|(_, trak)| {
            boxes(trak)
                .find(|(kind, _)| kind == b"tkhd")
                .is_some_and(|(_, tkhd)| track_size(tkhd).is_some())
        })?
        .1;
    let mdia = boxes(trak).find(|(kind, _)| kind == b"mdia")?.1;
    let mdhd = boxes(mdia).find(|(kind, _)| kind == b"mdhd")?.1;
    let number = |at: usize, len: usize| -> Option<u64> {
        let bytes = mdhd.get(at..at + len)?;
        Some(
            bytes
                .iter()
                .fold(0, |value, &byte| value << 8 | u64::from(byte)),
        )
    };
    let (timescale, duration) = match mdhd.first()? {
        0 => (number(12, 4)?, number(16, 4)?),
        1 => (number(20, 4)?, number(24, 8)?),
        _ => return None,
    };
    (timescale > 0).then(|| duration * 1_000_000 / timescale)
}

/// How many of the file's leading bytes hold its whole `moov` box.
///
/// Read from the top-level box headers in `head` alone, so a reader can fetch what [`video_size`] and [`video_length`]
/// need. None when `head` reaches no `moov` header.
#[must_use]
pub fn moov_end(head: &[u8]) -> Option<usize> {
    let mut at = 0_usize;
    loop {
        let len =
            usize::try_from(u32::from_be_bytes(head.get(at..at + 4)?.try_into().ok()?)).ok()?;
        if head.get(at + 4..at + 8)? == b"moov" {
            return at.checked_add(len);
        }
        if len < 8 {
            return None;
        }
        at = at.checked_add(len)?;
    }
}

/// A `tkhd` body's width and height, 16.16 fixed point after the version-sized times and the matrix.
fn track_size(tkhd: &[u8]) -> Option<(u32, u32)> {
    let size_at = match tkhd.first()? {
        0 => 76,
        1 => 88,
        _ => return None,
    };
    let word = |at: usize| Some(u32::from_be_bytes(tkhd.get(at..at + 4)?.try_into().ok()?) >> 16);
    let size = (word(size_at)?, word(size_at + 4)?);
    (size.0 > 0 && size.1 > 0).then_some(size)
}

/// The boxes laid end to end in `bytes` as (type, body), stopping at the first one cut short.
fn boxes(mut bytes: &[u8]) -> impl Iterator<Item = ([u8; 4], &[u8])> {
    std::iter::from_fn(move || {
        let len = usize::try_from(u32::from_be_bytes(bytes.get(..4)?.try_into().ok()?)).ok()?;
        let kind: [u8; 4] = bytes.get(4..8)?.try_into().ok()?;
        let body = bytes.get(8..len)?;
        bytes = &bytes[len..];
        Some((kind, body))
    })
}

#[cfg(test)]
mod tests {
    use super::{moov_end, video_length, video_size};

    fn mp4_box(kind: [u8; 4], body: &[u8]) -> Vec<u8> {
        let len = u32::try_from(body.len() + 8).unwrap_or(u32::MAX);
        [&len.to_be_bytes()[..], &kind, body].concat()
    }

    fn tkhd(width: u32, height: u32) -> Vec<u8> {
        let mut body = vec![0; 76];
        body.extend((width << 16).to_be_bytes());
        body.extend((height << 16).to_be_bytes());
        mp4_box(*b"tkhd", &body)
    }

    #[test]
    fn the_video_track_header_gives_the_unpadded_size() {
        let audio = mp4_box(*b"trak", &tkhd(0, 0));
        let video = mp4_box(*b"trak", &tkhd(800, 600));
        let moov = mp4_box(
            *b"moov",
            &[mp4_box(*b"mvhd", &[0; 100]), audio, video].concat(),
        );
        let head = [mp4_box(*b"ftyp", b"isom"), moov].concat();
        assert_eq!(video_size(&head), Some((800, 600)));
        assert_eq!(video_size(&head[..head.len() - 1]), None);
    }

    #[test]
    fn a_long_moov_ends_past_the_first_read() {
        let moov = mp4_box(*b"moov", &vec![0; 300_000]);
        let file = [
            mp4_box(*b"ftyp", b"isom"),
            moov,
            mp4_box(*b"mdat", &[0; 16]),
        ]
        .concat();
        assert_eq!(moov_end(&file[..64 * 1024]), Some(12 + 300_008));
        assert_eq!(moov_end(&file[..14]), None);
    }

    #[test]
    fn the_video_media_header_gives_the_length() {
        let mut mdhd = vec![0; 12];
        mdhd.extend(15_360_u32.to_be_bytes());
        mdhd.extend((15_360_u32 * 276 + 7_680).to_be_bytes());
        mdhd.extend([0; 4]);
        let media = mp4_box(*b"mdia", &mp4_box(*b"mdhd", &mdhd));
        let audio = mp4_box(*b"trak", &tkhd(0, 0));
        let video = mp4_box(*b"trak", &[tkhd(800, 600), media].concat());
        let head = mp4_box(*b"moov", &[audio, video].concat());
        assert_eq!(video_length(&head), Some(276_500_000));
    }
}
