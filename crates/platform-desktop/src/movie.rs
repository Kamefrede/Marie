//! A `WebM` movie decoded on its own thread one VP8 frame at a time, looping as the PC loops a picture that is a
//! movie (research/movie-backend.md, loop flag per caller).

use std::io::Cursor;
use std::sync::mpsc;
use std::thread;

use matroska_demuxer::{Frame, MatroskaFile, TrackType};
use scene::MOVIE_FPS;

pub struct Movie {
    /// Each video packet with its presentation time in microseconds.
    packets: Vec<(u64, Vec<u8>)>,
    /// The movie's length and loop period in microseconds: the last packet's time plus one frame.
    pub period: u64,
    decoder: vp8_decoder::Decoder,
    /// The next packet [`Movie::show`] decodes.
    next: usize,
    pub width: u32,
    pub height: u32,
}

impl Movie {
    /// Demuxes the video track of `webm` and decodes its first frame into `rgba`.
    pub fn open(webm: Vec<u8>, rgba: &mut Vec<u8>) -> Result<Self, String> {
        let mut file = MatroskaFile::open(Cursor::new(webm)).map_err(|error| error.to_string())?;
        let track = file
            .tracks()
            .iter()
            .find(|track| track.track_type() == TrackType::Video)
            .ok_or("no video track")?;
        if track.codec_id() != "V_VP8" {
            return Err(format!("video codec {} is not VP8", track.codec_id()));
        }
        let video = track.track_number().get();
        let scale = file.info().timestamp_scale().get();
        let mut packets = Vec::new();
        let mut frame = Frame::default();
        while file
            .next_frame(&mut frame)
            .map_err(|error| error.to_string())?
        {
            if frame.track == video {
                packets.push((
                    frame.timestamp * scale / 1000,
                    core::mem::take(&mut frame.data),
                ));
            }
        }
        let last = packets.last().ok_or("no video frames")?.0;
        let period = last + 1_000_000 / MOVIE_FPS;
        let mut movie = Self {
            packets,
            period,
            decoder: vp8_decoder::Decoder::new(),
            next: 0,
            width: 0,
            height: 0,
        };
        movie.show(0, rgba)?;
        Ok(movie)
    }

    /// Decodes the packet shown at movie frame `slot` ([`MOVIE_FPS`] a second, looping) into `rgba`. False when
    /// that packet was the last one decoded, leaving `rgba` as it is. Steps forward from the last packet decoded, and
    /// restarts from the first when the packet lies behind it.
    pub fn show(&mut self, slot: u64, rgba: &mut Vec<u8>) -> Result<bool, String> {
        let time = slot * 1_000_000 / MOVIE_FPS % self.period;
        // Matroska stores milliseconds, so a frame's time is rounded either way; the packet nearest the slot wins.
        let half_frame = 1_000_000 / MOVIE_FPS / 2;
        let target = self
            .packets
            .partition_point(|(at, _)| *at <= time + half_frame)
            .saturating_sub(1);
        if target + 1 == self.next {
            return Ok(false);
        }
        if target < self.next {
            self.decoder = vp8_decoder::Decoder::new();
            self.next = 0;
        }
        while self.next <= target {
            let (_, packet) = &self.packets[self.next];
            self.next += 1;
            let picture = self
                .decoder
                .decode(packet)
                .map_err(|error| format!("packet {}: {error:?}", self.next - 1))?;
            if self.next <= target {
                continue;
            }
            let picture = picture.ok_or("a hidden frame")?;
            self.width = picture.width;
            self.height = picture.height;
            to_rgba(&picture, rgba);
        }
        Ok(true)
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
