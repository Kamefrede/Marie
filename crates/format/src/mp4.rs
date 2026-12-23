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

/// The length in microseconds of the first track with a size: what its edit list presents, else its media header
/// (`moov/trak/mdia/mdhd`).
///
/// `tools vita-install`'s encoder writes a media header two frames longer than the edit list presents (`mv_55`:
/// 6,400 ms against 6,366, the webm's and the PC's), so a `<layerwait>` on the movie ended a frame late (main-29).
#[must_use]
pub fn video_length(head: &[u8]) -> Option<u64> {
    if let Some(elst) = edit_list(video_track(head)?) {
        return presented_length(head, elst);
    }
    let mdia = video_media(head)?;
    let mdhd = boxes(mdia).find(|(kind, _)| kind == b"mdhd")?.1;
    let (timescale, duration) = match mdhd.first()? {
        0 => (number(mdhd, 12, 4)?, number(mdhd, 16, 4)?),
        1 => (number(mdhd, 20, 4)?, number(mdhd, 24, 8)?),
        _ => return None,
    };
    (timescale > 0).then(|| duration * 1_000_000 / timescale)
}

/// Each video packet's presentation time in microseconds, ascending, from the first track with a size.
///
/// Decode times from its sample table's `stts`, shifted by `ctts` when the track has one and back by the edit list's
/// media start (`edts/elst`), over the `mdhd` timescale, rounded to nearest. An encoder with B-frames delays every
/// composition time by its reorder depth and writes an edit list that takes the delay back, so the first packet
/// shows at 0 as it does for every player that reads the edit list.
#[must_use]
pub fn video_packet_times(head: &[u8]) -> Option<Vec<u64>> {
    let trak = video_track(head)?;
    let mdia = boxes(trak).find(|(kind, _)| kind == b"mdia")?.1;
    let mdhd = boxes(mdia).find(|(kind, _)| kind == b"mdhd")?.1;
    let timescale = match mdhd.first()? {
        0 => number(mdhd, 12, 4)?,
        1 => number(mdhd, 20, 4)?,
        _ => return None,
    };
    if timescale == 0 {
        return None;
    }
    let minf = boxes(mdia).find(|(kind, _)| kind == b"minf")?.1;
    let stbl = boxes(minf).find(|(kind, _)| kind == b"stbl")?.1;
    let stts = boxes(stbl).find(|(kind, _)| kind == b"stts")?.1;
    let mut ticks = Vec::new();
    let mut decode = 0;
    for (count, delta) in table(stts)? {
        for _ in 0..count {
            ticks.push(decode);
            decode += delta;
        }
    }
    if let Some((_, ctts)) = boxes(stbl).find(|(kind, _)| kind == b"ctts") {
        let mut sample = 0;
        for (count, offset) in table(ctts)? {
            // Version 1 offsets are signed; a negative one only ever undoes a decode delay, so it is read as such.
            let offset = i64::from(i32::from_be_bytes(
                u32::try_from(offset).ok()?.to_be_bytes(),
            ));
            for _ in 0..count {
                let tick = ticks.get_mut(sample)?;
                *tick = tick.checked_add_signed(offset)?;
                sample += 1;
            }
        }
    }
    let skipped = media_start(trak)?;
    ticks.sort_unstable();
    Some(
        ticks
            .into_iter()
            .map(|tick| (tick.saturating_sub(skipped) * 2_000_000 / timescale).div_ceil(2))
            .collect(),
    )
}

/// The `mdia` box of the first track with a size.
fn video_media(head: &[u8]) -> Option<&[u8]> {
    Some(
        boxes(video_track(head)?)
            .find(|(kind, _)| kind == b"mdia")?
            .1,
    )
}

/// The first `trak` box with a size.
fn video_track(head: &[u8]) -> Option<&[u8]> {
    let moov = boxes(head).find(|(kind, _)| kind == b"moov")?.1;
    Some(
        boxes(moov)
            .filter(|(kind, _)| kind == b"trak")
            .find(|(_, trak)| {
                boxes(trak)
                    .find(|(kind, _)| kind == b"tkhd")
                    .is_some_and(|(_, tkhd)| track_size(tkhd).is_some())
            })?
            .1,
    )
}

/// The track's edit list (`edts/elst`) body, if it has one.
fn edit_list(trak: &[u8]) -> Option<&[u8]> {
    let edts = boxes(trak).find(|(kind, _)| kind == b"edts")?.1;
    Some(boxes(edts).find(|(kind, _)| kind == b"elst")?.1)
}

/// The edit list's edits summed, in microseconds: their durations are in the movie header's (`moov/mvhd`) timescale.
fn presented_length(head: &[u8], elst: &[u8]) -> Option<u64> {
    let moov = boxes(head).find(|(kind, _)| kind == b"moov")?.1;
    let mvhd = boxes(moov).find(|(kind, _)| kind == b"mvhd")?.1;
    let timescale = match mvhd.first()? {
        0 => number(mvhd, 12, 4)?,
        1 => number(mvhd, 20, 4)?,
        _ => return None,
    };
    let wide = match elst.first()? {
        0 => 4,
        1 => 8,
        _ => return None,
    };
    let entries = usize::try_from(number(elst, 4, 4)?).ok()?;
    let mut ticks = 0_u64;
    for entry in 0..entries {
        ticks = ticks.checked_add(number(elst, 8 + entry * (2 * wide + 4), wide)?)?;
    }
    (timescale > 0).then(|| ticks * 1_000_000 / timescale)
}

/// The media time, in `mdhd` ticks, the track's edit list starts presenting from: its first edit that is not empty
/// (an empty edit's media time is -1). 0 without an edit list; None when one is cut short.
fn media_start(trak: &[u8]) -> Option<u64> {
    let Some((_, edts)) = boxes(trak).find(|(kind, _)| kind == b"edts") else {
        return Some(0);
    };
    let Some((_, elst)) = boxes(edts).find(|(kind, _)| kind == b"elst") else {
        return Some(0);
    };
    // Version 1 edits hold 8-byte durations and media times, version 0 4-byte ones, each followed by a 4-byte rate.
    let wide = match elst.first()? {
        0 => 4,
        1 => 8,
        _ => return None,
    };
    let entries = usize::try_from(number(elst, 4, 4)?).ok()?;
    for entry in 0..entries {
        let at = 8 + entry * (2 * wide + 4) + wide;
        let media_time = number(elst, at, wide)?;
        let empty = if wide == 4 { u32::MAX.into() } else { u64::MAX };
        if media_time != empty {
            return Some(media_time);
        }
    }
    Some(0)
}

/// The (count, value) entries of an `stts` or `ctts` body: version and flags, an entry count, then the pairs.
fn table(body: &[u8]) -> Option<Vec<(u64, u64)>> {
    let entries = usize::try_from(number(body, 4, 4)?).ok()?;
    (0..entries)
        .map(|entry| {
            let at = 8 + entry * 8;
            Some((number(body, at, 4)?, number(body, at + 4, 4)?))
        })
        .collect()
}

/// The big-endian unsigned number `len` bytes long at `at` in `bytes`.
fn number(bytes: &[u8], at: usize, len: usize) -> Option<u64> {
    let bytes = bytes.get(at..at + len)?;
    Some(
        bytes
            .iter()
            .fold(0, |value, &byte| value << 8 | u64::from(byte)),
    )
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
    use super::{moov_end, video_length, video_packet_times, video_size};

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

    /// Row 8: `mv_55`'s media header holds 6,400 ms, its edit list 6,366 (the webm's and the PC's), and the
    /// `<layerwait>` on it ends on the frame the presented length does.
    #[test]
    fn the_edit_list_gives_the_presented_length() {
        let mut movie = vec![0; 12];
        movie.extend(1_000_u32.to_be_bytes());
        movie.extend(6_367_u32.to_be_bytes());
        movie.extend([0; 80]);
        let mut mdhd = vec![0; 12];
        mdhd.extend(15_360_u32.to_be_bytes());
        mdhd.extend(98_304_u32.to_be_bytes());
        mdhd.extend([0; 4]);
        let mut elst = vec![0; 4];
        elst.extend(1_u32.to_be_bytes());
        elst.extend(6_366_u32.to_be_bytes());
        elst.extend(1_024_u32.to_be_bytes());
        elst.extend(0x0001_0000_u32.to_be_bytes());
        let edts = mp4_box(*b"edts", &mp4_box(*b"elst", &elst));
        let media = mp4_box(*b"mdia", &mp4_box(*b"mdhd", &mdhd));
        let video = mp4_box(*b"trak", &[tkhd(800, 600), edts, media].concat());
        let head = mp4_box(*b"moov", &[mp4_box(*b"mvhd", &movie), video].concat());
        assert_eq!(video_length(&head), Some(6_366_000));
    }

    /// The Vita's packet table (row 66): `mv_11`'s 67 ms step survives the trip through `stts`, and a `ctts` reorder
    /// comes back in presentation order.
    #[test]
    fn the_sample_tables_give_each_packets_time() {
        let mut mdhd = vec![0; 12];
        mdhd.extend(15_360_u32.to_be_bytes());
        mdhd.extend([0; 8]);
        let entries = |pairs: &[(u32, u32)]| {
            let mut body = vec![0; 4];
            body.extend(u32::try_from(pairs.len()).unwrap().to_be_bytes());
            for (count, value) in pairs {
                body.extend(count.to_be_bytes());
                body.extend(value.to_be_bytes());
            }
            body
        };
        // 33 ms is 506.88 ticks at 15,360 a second: the muxer rounds each time to a tick.
        let stts = mp4_box(*b"stts", &entries(&[(2, 512), (1, 1_024), (1, 512)]));
        let track = |stbl: Vec<u8>| {
            let minf = mp4_box(*b"minf", &mp4_box(*b"stbl", &stbl));
            let media = mp4_box(*b"mdia", &[mp4_box(*b"mdhd", &mdhd), minf].concat());
            mp4_box(
                *b"moov",
                &mp4_box(*b"trak", &[tkhd(800, 600), media].concat()),
            )
        };
        assert_eq!(
            video_packet_times(&track(stts)),
            Some(vec![0, 33_333, 66_667, 133_333])
        );
        let reordered = mp4_box(*b"stts", &entries(&[(4, 512)]));
        let ctts = mp4_box(
            *b"ctts",
            &entries(&[(1, 512), (1, 512_u32.wrapping_neg()), (2, 0)]),
        );
        assert_eq!(
            video_packet_times(&track([reordered, ctts].concat())),
            Some(vec![0, 33_333, 66_667, 100_000])
        );
    }

    /// Row 98: `tools vita-install`'s encoder delays every composition time by two frames (`ctts` 1,024 ticks) and writes
    /// an edit list starting at 1,024, so `mv_03`'s first packet shows at 0, not at 67 ms.
    #[test]
    fn the_edit_list_takes_back_the_reorder_delay() {
        let mut mdhd = vec![0; 12];
        mdhd.extend(15_360_u32.to_be_bytes());
        mdhd.extend([0; 8]);
        let entries = |pairs: &[(u32, u32)]| {
            let mut body = vec![0; 4];
            body.extend(u32::try_from(pairs.len()).unwrap().to_be_bytes());
            for (count, value) in pairs {
                body.extend(count.to_be_bytes());
                body.extend(value.to_be_bytes());
            }
            body
        };
        let stbl = [
            mp4_box(*b"stts", &entries(&[(4, 512)])),
            mp4_box(*b"ctts", &entries(&[(4, 1_024)])),
        ]
        .concat();
        let minf = mp4_box(*b"minf", &mp4_box(*b"stbl", &stbl));
        let media = mp4_box(*b"mdia", &[mp4_box(*b"mdhd", &mdhd), minf].concat());
        let edit = |media_time: u32| {
            let mut elst = vec![0; 4];
            elst.extend(2_u32.to_be_bytes());
            for (duration, time) in [(512, u32::MAX), (6_000, media_time)] {
                elst.extend(u32::to_be_bytes(duration));
                elst.extend(time.to_be_bytes());
                elst.extend(0x0001_0000_u32.to_be_bytes());
            }
            mp4_box(*b"edts", &mp4_box(*b"elst", &elst))
        };
        let track = |edts: &[u8]| {
            mp4_box(
                *b"moov",
                &mp4_box(
                    *b"trak",
                    &[tkhd(800, 600), edts.to_vec(), media.clone()].concat(),
                ),
            )
        };
        assert_eq!(
            video_packet_times(&track(&edit(1_024))),
            Some(vec![0, 33_333, 66_667, 100_000])
        );
        assert_eq!(
            video_packet_times(&track(&[])),
            Some(vec![66_667, 100_000, 133_333, 166_667])
        );
    }
}
