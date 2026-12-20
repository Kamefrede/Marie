//! A `WebM` movie decoded on its own thread one VP8 frame at a time, looping as the PC loops a picture that is a
//! movie (research/movie-backend.md, loop flag per caller).

use std::io::{self, Read, Seek, SeekFrom};
use std::sync::{Arc, mpsc};
use std::thread;

use format::libp::Entry;
use matroska_demuxer::{Frame, MatroskaFile, TrackType};
use res::{Source as _, Vfs};
use scene::MOVIE_FPS;

use crate::archives::Archives;

/// How much of the file one archive read fetches; a multiple of the cipher's 16-byte block.
const CHUNK: u64 = 256 * 1024;
/// How far before the file's stated duration [`Movie::open`] looks for the last packet.
const TAIL_US: u64 = 2_000_000;

/// An archive entry read on demand, one decrypted [`CHUNK`] at a time, so a movie streams instead of being read whole.
pub struct EntryReader {
    vfs: Arc<Vfs<Archives>>,
    entry: Entry,
    position: u64,
    chunk_start: u64,
    chunk: Vec<u8>,
}

impl EntryReader {
    pub const fn new(vfs: Arc<Vfs<Archives>>, entry: Entry) -> Self {
        Self {
            vfs,
            entry,
            position: 0,
            chunk_start: 0,
            chunk: Vec::new(),
        }
    }
}

impl Read for EntryReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let size = u64::from(self.entry.size);
        if self.position >= size {
            return Ok(0);
        }
        let cached = self.chunk_start..self.chunk_start + self.chunk.len() as u64;
        if !cached.contains(&self.position) {
            let start = self.position / CHUNK * CHUNK;
            let len = CHUNK.min(self.entry.read_len() - start);
            let len = usize::try_from(len).map_err(io::Error::other)?;
            self.chunk = self
                .vfs
                .read(self.entry, start, len)
                .map_err(io::Error::other)?;
            self.chunk_start = start;
        }
        let from = usize::try_from(self.position - self.chunk_start).map_err(io::Error::other)?;
        let count = (self.chunk.len() - from).min(buf.len());
        buf[..count].copy_from_slice(&self.chunk[from..from + count]);
        self.position += count as u64;
        Ok(count)
    }
}

impl Seek for EntryReader {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let base = match to {
            SeekFrom::Start(offset) => Some(offset),
            SeekFrom::End(delta) => u64::from(self.entry.size).checked_add_signed(delta),
            SeekFrom::Current(delta) => self.position.checked_add_signed(delta),
        };
        self.position = base.ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        Ok(self.position)
    }
}

pub struct Movie<R: Read + Seek = EntryReader> {
    file: MatroskaFile<R>,
    video: u64,
    /// Nanoseconds per Matroska timestamp unit, over 1000: the factor to microseconds.
    scale: u64,
    /// The movie's length and loop period in microseconds: the last packet's time plus one frame.
    pub period: u64,
    /// The first packet's time in microseconds.
    pub first: u64,
    decoder: vp8_decoder::Decoder,
    /// The next video packet and its presentation time in microseconds, demuxed but not decoded yet.
    pending: Option<(u64, Vec<u8>)>,
    /// The time of the packet decoded last.
    decoded: Option<u64>,
    pub width: u32,
    pub height: u32,
}

impl<R: Read + Seek> Movie<R> {
    /// Opens the video track of a `WebM` and decodes its first frame into `rgba`. Reads the headers, the cues, the
    /// last clusters (for the length) and the first packet: never the whole file.
    pub fn open(reader: R, rgba: &mut Vec<u8>) -> Result<Self, String> {
        let mut file = MatroskaFile::open(reader).map_err(|error| error.to_string())?;
        let track = file
            .tracks()
            .iter()
            .find(|track| track.track_type() == TrackType::Video)
            .ok_or("no video track")?;
        if track.codec_id() != "V_VP8" {
            return Err(format!("video codec {} is not VP8", track.codec_id()));
        }
        let video = track.track_number().get();
        let scale = file.info().timestamp_scale().get() / 1000;
        let duration = file.info().duration().unwrap_or(0.0);
        // A stated duration is a float of whole timestamp units; truncation only moves the scan's start.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let tail = (duration as u64).saturating_sub(TAIL_US / scale);
        file.seek(tail).map_err(|error| error.to_string())?;
        let mut last = None;
        let mut frame = Frame::default();
        while file
            .next_frame(&mut frame)
            .map_err(|error| error.to_string())?
        {
            if frame.track == video {
                last = Some(frame.timestamp * scale);
            }
        }
        let period = last.ok_or("no video frames")? + 1_000_000 / MOVIE_FPS;
        let mut movie = Self {
            file,
            video,
            scale,
            period,
            first: 0,
            decoder: vp8_decoder::Decoder::new(),
            pending: None,
            decoded: None,
            width: 0,
            height: 0,
        };
        movie.rewind()?;
        movie.first = movie.pending.as_ref().map_or(0, |(at, _)| *at);
        movie.show(0, rgba)?;
        Ok(movie)
    }

    /// Starts again from the first packet with a fresh decoder.
    fn rewind(&mut self) -> Result<(), String> {
        self.file.seek(0).map_err(|error| error.to_string())?;
        self.decoder = vp8_decoder::Decoder::new();
        self.decoded = None;
        self.pending = self.demux()?;
        Ok(())
    }

    /// The next video packet in file order, none at the end.
    fn demux(&mut self) -> Result<Option<(u64, Vec<u8>)>, String> {
        let mut frame = Frame::default();
        while self
            .file
            .next_frame(&mut frame)
            .map_err(|error| error.to_string())?
        {
            if frame.track == self.video {
                return Ok(Some((frame.timestamp * self.scale, frame.data)));
            }
        }
        Ok(None)
    }

    /// Decodes the packet shown at movie frame `slot` ([`MOVIE_FPS`] a second, looping) into `rgba`. False when
    /// that packet was the last one decoded, leaving `rgba` as it is. Steps forward from the last packet decoded, and
    /// restarts from the first when the packet lies behind it.
    pub fn show(&mut self, slot: u64, rgba: &mut Vec<u8>) -> Result<bool, String> {
        let time = slot * 1_000_000 / MOVIE_FPS % self.period;
        // Matroska stores milliseconds, so a frame's time is rounded either way; the packet nearest the slot wins.
        let until = time + 1_000_000 / MOVIE_FPS / 2;
        if self.decoded.is_some_and(|at| at > until) {
            self.rewind()?;
        }
        if self.pending.as_ref().is_none_or(|(at, _)| *at > until) && self.decoded.is_some() {
            return Ok(false);
        }
        loop {
            let (at, packet) = self.pending.take().ok_or("no video frames")?;
            self.decoded = Some(at);
            self.pending = self.demux()?;
            let picture = self
                .decoder
                .decode(&packet)
                .map_err(|error| format!("packet at {at} us: {error:?}"))?;
            if self
                .pending
                .as_ref()
                .is_some_and(|(next, _)| *next <= until)
            {
                continue;
            }
            let picture = picture.ok_or("a hidden frame")?;
            self.width = picture.width;
            self.height = picture.height;
            to_rgba(&picture, rgba);
            return Ok(true);
        }
    }
}

/// BT.601 limited range, as ffmpeg reads a VP8 stream that names no colour space; each chroma sample covers 2x2 pixels.
fn to_rgba(picture: &vp8_decoder::Picture<'_>, rgba: &mut Vec<u8>) {
    let [width, height] = [picture.width, picture.height].map(|value| value as usize);
    rgba.clear();
    rgba.reserve(width * height * 4);
    for row in 0..height {
        for column in 0..width {
            let luma = 298 * (i32::from(picture.y[row * picture.y_stride + column]) - 16);
            let chroma = row / 2 * picture.uv_stride + column / 2;
            let cb = i32::from(picture.u[chroma]) - 128;
            let cr = i32::from(picture.v[chroma]) - 128;
            let channel =
                |value: i32| u8::try_from(((value + 128) >> 8).clamp(0, 255)).unwrap_or(u8::MAX);
            rgba.extend_from_slice(&[
                channel(luma + 409 * cr),
                channel(luma - 100 * cb - 208 * cr),
                channel(luma + 516 * cb),
                255,
            ]);
        }
    }
}

/// A [`Movie`] decoded on its own thread, one movie frame ahead of the frame thread, which only uploads.
pub struct Player {
    requests: mpsc::Sender<(u64, Vec<u8>)>,
    frames: mpsc::Receiver<Decoded>,
    /// The slot the thread is decoding ahead.
    ahead: Option<u64>,
    spare: Vec<u8>,
}

/// A slot's frame, the buffer it was decoded into, and whether the buffer holds a new picture.
type Decoded = (u64, Result<bool, String>, Vec<u8>);

impl Player {
    pub fn start(mut movie: Movie) -> Self {
        let (requests, queue) = mpsc::channel::<(u64, Vec<u8>)>();
        let (decoded, frames) = mpsc::channel();
        thread::spawn(move || {
            while let Ok((slot, mut rgba)) = queue.recv() {
                let shown = movie.show(slot, &mut rgba);
                if decoded.send((slot, shown, rgba)).is_err() {
                    return;
                }
            }
        });
        Self {
            requests,
            frames,
            ahead: None,
            spare: Vec::new(),
        }
    }

    /// Hands `upload` movie frame `slot` when it differs from the frame shown last, then starts decoding the next
    /// slot. Waits for the thread when the slot was not the one decoded ahead, so the shown frame never depends on
    /// timing.
    pub fn show(
        &mut self,
        slot: u64,
        upload: impl FnOnce(&[u8]) -> Result<(), String>,
    ) -> Result<(), String> {
        if self.ahead != Some(slot) {
            self.request(slot)?;
        }
        let rgba = loop {
            let (decoded, shown, rgba) =
                self.frames.recv().map_err(|_| "the movie thread stopped")?;
            if decoded == slot {
                if shown? {
                    upload(&rgba)?;
                }
                break rgba;
            }
            self.spare = rgba;
        };
        self.request(slot + 1)?;
        self.spare = rgba;
        Ok(())
    }

    fn request(&mut self, slot: u64) -> Result<(), String> {
        let rgba = core::mem::take(&mut self.spare);
        self.requests
            .send((slot, rgba))
            .map_err(|_| "the movie thread stopped")?;
        self.ahead = Some(slot);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::io::{self, Cursor, Read, Seek, SeekFrom};
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    use matroska_demuxer::{Frame, MatroskaFile, TrackType};
    use res::Source as _;
    use scene::MOVIE_FPS;

    use super::{EntryReader, Movie, to_rgba};

    /// Counts the bytes the demuxer reads.
    struct Counted(Cursor<Vec<u8>>, Arc<AtomicU64>);

    impl Read for Counted {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let count = self.0.read(buf)?;
            self.1.fetch_add(count as u64, Ordering::Relaxed);
            Ok(count)
        }
    }

    impl Seek for Counted {
        fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
            self.0.seek(to)
        }
    }

    /// The movie as the desktop played it before streaming: every video packet demuxed, then decoded up to the packet
    /// nearest each slot.
    fn whole_file(webm: &[u8], slot: u64) -> Vec<u8> {
        let mut file = MatroskaFile::open(Cursor::new(webm)).unwrap();
        let track = file
            .tracks()
            .iter()
            .find(|track| track.track_type() == TrackType::Video)
            .unwrap();
        let video = track.track_number().get();
        let scale = file.info().timestamp_scale().get() / 1000;
        let mut packets = Vec::new();
        let mut frame = Frame::default();
        while file.next_frame(&mut frame).unwrap() {
            if frame.track == video {
                packets.push((frame.timestamp * scale, core::mem::take(&mut frame.data)));
            }
        }
        let period = packets.last().unwrap().0 + 1_000_000 / MOVIE_FPS;
        let time = slot * 1_000_000 / MOVIE_FPS % period;
        let target = packets
            .partition_point(|(at, _)| *at <= time + 1_000_000 / MOVIE_FPS / 2)
            .saturating_sub(1);
        let mut decoder = vp8_decoder::Decoder::new();
        let mut rgba = Vec::new();
        for (index, (_, packet)) in packets.iter().enumerate().take(target + 1) {
            let picture = decoder.decode(packet).unwrap();
            if index == target {
                to_rgba(&picture.unwrap(), &mut rgba);
            }
        }
        rgba
    }

    /// Movie start (row 60): opening a movie reads a sliver of the file, not all of it, and plays the frames the
    /// whole-file demux played, across a restart and a loop. Needs the PC game folder:
    /// `MARIE_PC=<folder with data1-4.dat> cargo test -p platform-desktop --release -- --ignored movie_streams`.
    #[test]
    #[ignore = "needs the game files"]
    fn movie_streams_and_plays_the_whole_file_frames() {
        let pc = PathBuf::from(std::env::var_os("MARIE_PC").expect("set MARIE_PC"));
        let vfs = Arc::new(crate::archives::mount(&pc.join("data4.dat"), Some(&pc)).unwrap());
        for (name, slots) in [
            ("mv_10", &[0, 1, 2, 45, 89, 3, 95][..]),
            ("mv_01e", &[0, 1, 300, 2][..]),
        ] {
            let path = format!("data/picture/event/{name}.webm");
            let entry = vfs.lookup(&path).unwrap();
            let webm = vfs
                .read(entry, 0, usize::try_from(entry.read_len()).unwrap())
                .unwrap();
            let webm = webm[..usize::try_from(entry.size).unwrap()].to_vec();
            let size = webm.len() as u64;
            let mut rgba = Vec::new();
            let read = Arc::new(AtomicU64::new(0));
            Movie::open(
                Counted(Cursor::new(webm.clone()), Arc::clone(&read)),
                &mut rgba,
            )
            .unwrap();
            let read = read.load(Ordering::Relaxed);
            assert!(
                read * 4 < size || size < 1_000_000,
                "{name}: open read {read} of {size} bytes"
            );
            let mut movie =
                Movie::open(EntryReader::new(Arc::clone(&vfs), entry), &mut rgba).unwrap();
            assert_eq!(rgba, whole_file(&webm, 0), "{name} frame 0");
            for &slot in slots {
                movie.show(slot, &mut rgba).unwrap();
                assert_eq!(rgba, whole_file(&webm, slot), "{name} slot {slot}");
            }
        }
    }
}
