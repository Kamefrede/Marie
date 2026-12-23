//! A `WebM` movie decoded on its own thread one VP8 frame at a time, looping as the PC loops a picture that is a
//! movie (research/movie-backend.md, loop flag per caller).

use std::io::{self, Read, Seek, SeekFrom};
use std::sync::{Arc, Mutex, mpsc};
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
#[derive(Clone)]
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

/// A movie's video packet times, demuxed on demand by a reader of its own. The decode thread and the draw list ask
/// the same table, and each demuxes as far as its question needs before the answer, so a count never depends on how
/// far the other got.
pub struct Packets<R: Read + Seek = EntryReader> {
    file: MatroskaFile<R>,
    video: u64,
    scale: u64,
    /// The loop period in microseconds: the file's stated duration, as the PC adds per loop.
    pub length: u64,
    times: Vec<u64>,
    complete: bool,
}

impl<R: Read + Seek> Packets<R> {
    /// How many packets a movie shows at `clock` ([`scene::movie_packet`]), and which packet that is.
    pub fn count(&mut self, clock: u64, once: bool) -> Result<(u64, usize), String> {
        let since = clock % self.length;
        while !self.complete
            && (clock >= self.length || self.times.last().is_none_or(|&time| time <= since))
        {
            match next_video(&mut self.file, self.video, self.scale)? {
                Some((time, _)) => self.times.push(time),
                None => self.complete = true,
            }
        }
        let count = scene::movie_packet(&self.times, self.length, clock, once);
        let packets = self.times.len() as u64;
        let packet = if self.complete {
            count % packets
        } else {
            count
        };
        Ok((
            count,
            usize::try_from(packet).map_err(|error| error.to_string())?,
        ))
    }
}

/// The next packet of track `video` in file order with its time in microseconds, none at the end.
fn next_video<R: Read + Seek>(
    file: &mut MatroskaFile<R>,
    video: u64,
    scale: u64,
) -> Result<Option<(u64, Vec<u8>)>, String> {
    let mut frame = Frame::default();
    while file
        .next_frame(&mut frame)
        .map_err(|error| error.to_string())?
    {
        if frame.track == video {
            return Ok(Some((frame.timestamp * scale, frame.data)));
        }
    }
    Ok(None)
}

pub struct Movie<R: Read + Seek = EntryReader> {
    file: MatroskaFile<R>,
    video: u64,
    scale: u64,
    pub packets: Arc<Mutex<Packets<R>>>,
    decoder: vp8_decoder::Decoder,
    /// The next video packet's index in the file and its data, demuxed but not decoded yet.
    pending: Option<(usize, Vec<u8>)>,
    /// The index of the packet decoded last.
    decoded: Option<usize>,
    pub width: u32,
    pub height: u32,
}

impl<R: Read + Seek + Clone> Movie<R> {
    /// Opens the video track of a `WebM` and decodes its first packet into `rgba`. Reads the headers, the cues, the
    /// last clusters (for the length) and the first packet: never the whole file.
    pub fn open(reader: R, rgba: &mut Vec<u8>) -> Result<Self, String> {
        let mut file = MatroskaFile::open(reader.clone()).map_err(|error| error.to_string())?;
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
        let stated = duration as u64;
        file.seek(stated.saturating_sub(TAIL_US / scale))
            .map_err(|error| error.to_string())?;
        let mut last = None;
        while let Some((time, _)) = next_video(&mut file, video, scale)? {
            last = Some(time);
        }
        let last = last.ok_or("no video frames")?;
        let stated = stated * scale;
        let length = if stated > last {
            stated
        } else {
            last + 1_000_000 / MOVIE_FPS
        };
        let packets = Packets {
            file: MatroskaFile::open(reader).map_err(|error| error.to_string())?,
            video,
            scale,
            length,
            times: Vec::new(),
            complete: false,
        };
        let mut movie = Self {
            file,
            video,
            scale,
            packets: Arc::new(Mutex::new(packets)),
            decoder: vp8_decoder::Decoder::new(),
            pending: None,
            decoded: None,
            width: 0,
            height: 0,
        };
        movie.decode(0, rgba)?;
        Ok(movie)
    }
}

impl<R: Read + Seek> Movie<R> {
    /// Starts again from the first packet with a fresh decoder.
    fn rewind(&mut self) -> Result<(), String> {
        self.file.seek(0).map_err(|error| error.to_string())?;
        self.decoder = vp8_decoder::Decoder::new();
        self.decoded = None;
        self.pending =
            next_video(&mut self.file, self.video, self.scale)?.map(|(_, data)| (0, data));
        Ok(())
    }

    /// Decodes the packet the movie shows at `clock` into `rgba` and returns its count ([`Packets::count`]), and
    /// whether `rgba` holds a new picture: false when that packet was the one decoded last.
    pub fn show(
        &mut self,
        clock: u64,
        once: bool,
        rgba: &mut Vec<u8>,
    ) -> Result<(u64, bool), String> {
        let (count, packet) = self
            .packets
            .lock()
            .map_err(|_| "a movie's packet table was poisoned")?
            .count(clock, once)?;
        Ok((count, self.decode(packet, rgba)?))
    }

    /// Decodes packet `index` into `rgba`, stepping forward from the packet decoded last, or from the first when
    /// `index` lies behind it. False when `index` was the packet decoded last.
    fn decode(&mut self, index: usize, rgba: &mut Vec<u8>) -> Result<bool, String> {
        if self.decoded == Some(index) {
            return Ok(false);
        }
        if self.decoded.is_none_or(|decoded| decoded > index) {
            self.rewind()?;
        }
        loop {
            let (at, packet) = self.pending.take().ok_or("past the last video packet")?;
            self.decoded = Some(at);
            self.pending =
                next_video(&mut self.file, self.video, self.scale)?.map(|(_, data)| (at + 1, data));
            let picture = self
                .decoder
                .decode(&packet)
                .map_err(|error| format!("packet {at}: {error:?}"))?;
            if at < index {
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

/// The PC's `data/shader/yuv.fx` on each pixel. Its chroma samplers magnify bilinearly, so each pixel's chroma
/// is 3/4 of the nearest half-resolution sample and 1/4 of the next one out, per axis, clamped at the edges.
fn to_rgba(picture: &vp8_decoder::Picture<'_>, rgba: &mut Vec<u8>) {
    let [width, height] = [picture.width, picture.height].map(|value| value as usize);
    let [chroma_width, chroma_height] = [width.div_ceil(2), height.div_ceil(2)];
    rgba.clear();
    rgba.reserve(width * height * 4);
    for row in 0..height {
        let [near_row, far_row] = taps(row, chroma_height);
        for column in 0..width {
            let [near_column, far_column] = taps(column, chroma_width);
            let filtered = |plane: &[u8]| {
                let sample = |chroma_row: usize, chroma_column: usize| {
                    i32::from(plane[chroma_row * picture.uv_stride + chroma_column])
                };
                let near = 3 * sample(near_row, near_column) + sample(near_row, far_column);
                let far = 3 * sample(far_row, near_column) + sample(far_row, far_column);
                3 * near + far
            };
            let [red, green, blue] = yuv_to_rgb(
                picture.y[row * picture.y_stride + column],
                filtered(picture.u),
                filtered(picture.v),
            );
            rgba.extend_from_slice(&[red, green, blue, 255]);
        }
    }
}

/// The nearest chroma sample to a pixel and the next one out on its side, clamped to the plane.
fn taps(pixel: usize, chroma_len: usize) -> [usize; 2] {
    let near = pixel / 2;
    let far = if pixel % 2 == 0 {
        near.saturating_sub(1)
    } else {
        (near + 1).min(chroma_len - 1)
    };
    [near, far]
}

/// `yuv.fx`'s matrix: BT.709 coefficients on the samples as stored, with no 16-235 range expansion, chroma centred
/// at 0.5 (127.5 of 255). Chroma `blue` (U) and `red` (V) come in 1/16 of a level (the bilinear weights' unit). Fixed point in 1/2^20 of a
/// level, with chroma doubled so 127.5 stays whole; the render target rounds to the nearest level.
fn yuv_to_rgb(y: u8, blue: i32, red: i32) -> [u8; 3] {
    const RED_V: i32 = 51_603; // 1.57481 * 32,768
    const GREEN_U: i32 = -6_138; // -0.18732 * 32,768
    const GREEN_V: i32 = -15_340; // -0.46813 * 32,768
    const BLUE_U: i32 = 60_804; // 1.8556 * 32,768
    let luma = i32::from(y) << 20;
    let cb = 2 * blue - 255 * 16;
    let cr = 2 * red - 255 * 16;
    let channel =
        |value: i32| u8::try_from(((value + (1 << 19)) >> 20).clamp(0, 255)).unwrap_or(u8::MAX);
    [
        channel(luma + RED_V * cr),
        channel(luma + GREEN_U * cb + GREEN_V * cr),
        channel(luma + BLUE_U * cb),
    ]
}

/// A [`Movie`] decoded on its own thread, one draw ahead of the frame thread, which only uploads.
pub struct Player {
    requests: mpsc::Sender<Request>,
    frames: mpsc::Receiver<Decoded>,
    packets: Arc<Mutex<Packets>>,
    /// The clock the thread is decoding ahead.
    ahead: Option<(u64, bool)>,
    /// The clock shown last.
    shown: Option<u64>,
    spare: Vec<u8>,
}

/// A clock to decode, whether the movie plays once, and the buffer to decode into.
type Request = (u64, bool, Vec<u8>);
/// A clock's packet count, whether the buffer holds a new picture, and the buffer.
type Decoded = (u64, Result<(u64, bool), String>, Vec<u8>);

impl Player {
    pub fn start(mut movie: Movie) -> Self {
        let packets = Arc::clone(&movie.packets);
        let (requests, queue) = mpsc::channel::<Request>();
        let (decoded, frames) = mpsc::channel();
        thread::spawn(move || {
            while let Ok((clock, once, mut rgba)) = queue.recv() {
                let shown = movie.show(clock, once, &mut rgba);
                if decoded.send((clock, shown, rgba)).is_err() {
                    return;
                }
            }
        });
        Self {
            requests,
            frames,
            packets,
            ahead: None,
            shown: None,
            spare: Vec::new(),
        }
    }

    /// Hands `upload` the packet shown at `clock` when it differs from the packet shown last, then starts decoding
    /// the clock one draw later. Waits for the thread when `clock` was not the one decoded ahead, so the shown
    /// packet never depends on timing. Returns the packet count ([`Packets::count`]).
    pub fn show(
        &mut self,
        clock: u64,
        once: bool,
        upload: impl FnOnce(&[u8]) -> Result<(), String>,
    ) -> Result<u64, String> {
        if self.ahead != Some((clock, once)) {
            self.request(clock, once)?;
        }
        let (count, rgba) = loop {
            let (decoded, shown, rgba) =
                self.frames.recv().map_err(|_| "the movie thread stopped")?;
            if decoded == clock {
                let (count, new) = shown?;
                if new {
                    upload(&rgba)?;
                }
                break (count, rgba);
            }
            self.spare = rgba;
        };
        self.spare = rgba;
        let step = self
            .shown
            .and_then(|shown| clock.checked_sub(shown))
            .filter(|&step| step > 0)
            .unwrap_or(1_000_000 / MOVIE_FPS);
        self.shown = Some(clock);
        self.request(clock + step, once)?;
        Ok(count)
    }

    /// The packet count at `clock` ([`Packets::count`]), demuxing here what the thread has not demuxed yet.
    pub fn count(&self, clock: u64, once: bool) -> Result<u64, String> {
        let mut packets = self
            .packets
            .lock()
            .map_err(|_| "a movie's packet table was poisoned")?;
        Ok(packets.count(clock, once)?.0)
    }

    fn request(&mut self, clock: u64, once: bool) -> Result<(), String> {
        let rgba = core::mem::take(&mut self.spare);
        self.requests
            .send((clock, once, rgba))
            .map_err(|_| "the movie thread stopped")?;
        self.ahead = Some((clock, once));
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

    use super::{EntryReader, Movie, TAIL_US, taps, to_rgba, yuv_to_rgb};

    /// Counts the bytes the demuxer reads.
    #[derive(Clone)]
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

    /// The movie as the whole-file demux plays it: every video packet demuxed, then the count at `clock`
    /// ([`scene::movie_packet`] over the file's stated duration) and the packet it names, decoded from the first.
    fn whole_file(webm: &[u8], clock: u64, once: bool) -> (u64, Vec<u8>) {
        let mut file = MatroskaFile::open(Cursor::new(webm)).unwrap();
        let track = file
            .tracks()
            .iter()
            .find(|track| track.track_type() == TrackType::Video)
            .unwrap();
        let video = track.track_number().get();
        let scale = file.info().timestamp_scale().get() / 1000;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let length = file.info().duration().unwrap() as u64 * scale;
        let mut packets = Vec::new();
        let mut frame = Frame::default();
        while file.next_frame(&mut frame).unwrap() {
            if frame.track == video {
                packets.push((frame.timestamp * scale, core::mem::take(&mut frame.data)));
            }
        }
        let times: Vec<u64> = packets.iter().map(|(at, _)| *at).collect();
        let count = scene::movie_packet(&times, length, clock, once);
        let target = usize::try_from(count % times.len() as u64).unwrap();
        let mut decoder = vp8_decoder::Decoder::new();
        let mut rgba = Vec::new();
        for (index, (_, packet)) in packets.iter().enumerate().take(target + 1) {
            let picture = decoder.decode(packet).unwrap();
            if index == target {
                to_rgba(&picture.unwrap(), &mut rgba);
            }
        }
        (count, rgba)
    }

    /// A bilinear sampler at a pixel centre of a half-size plane: even pixels lean on the sample before, odd ones on
    /// the sample after, and the edges clamp.
    #[test]
    fn chroma_taps_follow_the_pcs_bilinear_sampler() {
        let row: Vec<[usize; 2]> = (0..6).map(|pixel| taps(pixel, 3)).collect();
        assert_eq!(row, [[0, 0], [0, 1], [1, 0], [1, 2], [2, 1], [2, 2]]);
    }

    /// Every Y, U and V level converts as `yuv.fx`'s float shader does, rounded to the nearest level.
    #[test]
    fn yuv_matches_the_pc_shader() {
        let mut worst = 0.0f64;
        for y in (0..=255u8).step_by(3) {
            for u in 0..=255u8 {
                for v in (0..=255u8).step_by(5) {
                    let [yf, uf, vf] = [y, u, v].map(|level| f64::from(level) / 255.0);
                    let shader = [
                        1.57481f64.mul_add(vf - 0.5, yf),
                        (-0.18732f64).mul_add(uf - 0.5, (-0.46813f64).mul_add(vf - 0.5, yf)),
                        1.8556f64.mul_add(uf - 0.5, yf),
                    ];
                    for (ours, exact) in yuv_to_rgb(y, i32::from(u) * 16, i32::from(v) * 16)
                        .into_iter()
                        .zip(shader)
                    {
                        worst =
                            worst.max((f64::from(ours) - (exact * 255.0).clamp(0.0, 255.0)).abs());
                    }
                }
            }
        }
        assert!(worst <= 0.5 + 1e-3, "worst {worst}");
    }

    /// The bytes of every packet [`Movie::open`] demuxes for the length: those in the last [`TAIL_US`] of the
    /// file's stated duration.
    fn tail_window(webm: &[u8]) -> u64 {
        let mut file = MatroskaFile::open(Cursor::new(webm)).unwrap();
        let scale = file.info().timestamp_scale().get() / 1000;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let from = (file.info().duration().unwrap() as u64 * scale).saturating_sub(TAIL_US);
        let mut bytes = 0;
        let mut frame = Frame::default();
        while file.next_frame(&mut frame).unwrap() {
            if frame.timestamp * scale >= from {
                bytes += frame.data.len() as u64;
            }
        }
        bytes
    }

    /// Movie start (row 60) and movie packets (row 66): opening a movie reads a sliver of the file, not all of it;
    /// each clock then shows the count and packet the whole-file table gives, across a restart and a loop, and the
    /// draw list's count, demuxed on its own ahead of the decoder, agrees. Needs the PC game folder:
    /// `MARIE_PC=<folder with data1-4.dat> cargo test -p platform-desktop --release -- --ignored movie_streams`.
    #[test]
    #[ignore = "needs the game files"]
    fn movie_streams_and_plays_the_whole_file_frames() {
        let pc = PathBuf::from(std::env::var_os("MARIE_PC").expect("set MARIE_PC"));
        let vfs = Arc::new(crate::archives::mount(&pc.join("data4.dat"), Some(&pc)).unwrap());
        for (name, once, clocks) in [
            (
                "mv_10",
                false,
                &[0, 33_333, 66_667, 1_500_000, 2_966_667, 100_000, 3_166_667][..],
            ),
            (
                "mv_11",
                false,
                &[0, 66_999, 67_000, 6_000_000, 6_033_000, 6_100_000, 200_000][..],
            ),
            (
                "mv_01e",
                true,
                &[0, 3_000, 10_000_000, 36_000, 275_970_666][..],
            ),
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
            // The length comes from the packets of the last TAIL_US, which a short movie spends much of its bytes on.
            let tail = tail_window(&webm);
            assert!(
                read.saturating_sub(tail) * 4 < size,
                "{name}: open read {read} of {size} bytes, {tail} of them the tail window"
            );
            let mut movie =
                Movie::open(EntryReader::new(Arc::clone(&vfs), entry), &mut rgba).unwrap();
            let draw_list =
                Movie::open(EntryReader::new(Arc::clone(&vfs), entry), &mut Vec::new()).unwrap();
            for &clock in clocks {
                let (expected, picture) = whole_file(&webm, clock, once);
                let drawn = draw_list
                    .packets
                    .lock()
                    .unwrap()
                    .count(clock, once)
                    .unwrap()
                    .0;
                assert_eq!(drawn, expected, "{name} draw list count at {clock} us");
                let (count, _) = movie.show(clock, once, &mut rgba).unwrap();
                assert_eq!(count, expected, "{name} count at {clock} us");
                assert_eq!(rgba, picture, "{name} packet at {clock} us");
            }
        }
    }
}
