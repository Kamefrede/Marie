//! Pure-Rust decoders for the game's media: PNG and WebP pictures to RGBA8, Ogg Vorbis to interleaved 16-bit PCM at
//! the caller's output rate.
//! Pictures decode into a buffer the caller owns and reuses, so a steady stream of tiles allocates nothing; Vorbis
//! streams to a callback one packet at a time, from the whole file or from chunks as they arrive.

use std::fmt;
use std::io::{self, Cursor};
use std::ops::ControlFlow;
use std::sync::{Arc, Mutex, PoisonError};

use symphonia::core::audio::GenericAudioBufferRef;
use symphonia::core::codecs::audio::AudioDecoder;
use symphonia::core::codecs::audio::{AudioCodecParameters, AudioDecoderOptions};
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, TrackType};
pub use symphonia::core::io::MediaSource;
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;

mod blur;
mod resample;
pub mod tiles;
pub mod yuv;
pub use blur::blur;
pub use resample::{Resampler, at_screen_pace};

/// The size of a decoded picture. Its pixels are RGBA8, rows packed, `width * 4` bytes per row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
}

/// The format of decoded audio: interleaved signed 16-bit samples.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pcm {
    pub rate: u32,
    pub channels: u16,
}

#[derive(Debug)]
pub enum Error {
    Png(png::DecodingError),
    Webp(image_webp::DecodingError),
    Audio(symphonia::core::errors::Error),
    Unsupported(&'static str),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Png(error) => write!(f, "png: {error}"),
            Self::Webp(error) => write!(f, "webp: {error}"),
            Self::Audio(error) => write!(f, "vorbis: {error}"),
            Self::Unsupported(what) => f.write_str(what),
        }
    }
}

impl std::error::Error for Error {}

impl From<png::DecodingError> for Error {
    fn from(error: png::DecodingError) -> Self {
        Self::Png(error)
    }
}

impl From<image_webp::DecodingError> for Error {
    fn from(error: image_webp::DecodingError) -> Self {
        Self::Webp(error)
    }
}

impl From<symphonia::core::errors::Error> for Error {
    fn from(error: symphonia::core::errors::Error) -> Self {
        Self::Audio(error)
    }
}

/// Decodes a PNG file into `rgba`, replacing its contents.
///
/// # Errors
///
/// When the file is not a PNG this decoder supports.
pub fn decode_png(file: &[u8], rgba: &mut Vec<u8>) -> Result<Image, Error> {
    let png = Png::read(file)?;
    let image = png.image;
    rgba.clear();
    rgba.resize(pixel_count(image)? * 4, 0);
    png.decode_into(rgba, image.width as usize * 4)?;
    Ok(image)
}

/// A PNG file whose header is read: its size is known before its pixels are decoded, so the caller can place them.
pub struct Png<'a> {
    reader: png::Reader<Cursor<&'a [u8]>>,
    channels: usize,
    pub image: Image,
}

impl<'a> Png<'a> {
    /// Reads the header of the PNG `file`.
    ///
    /// # Errors
    ///
    /// When the file is not a PNG this decoder supports.
    pub fn read(file: &'a [u8]) -> Result<Self, Error> {
        let mut decoder = png::Decoder::new(Cursor::new(file));
        decoder.set_transformations(
            png::Transformations::normalize_to_color8() | png::Transformations::ALPHA,
        );
        let reader = decoder.read_info()?;
        let (color, _) = reader.output_color_type();
        let channels = match color {
            png::ColorType::Grayscale => 1,
            png::ColorType::GrayscaleAlpha => 2,
            png::ColorType::Rgb => 3,
            png::ColorType::Rgba => 4,
            png::ColorType::Indexed => {
                return Err(Error::Unsupported("png: palette left unexpanded"));
            }
        };
        let info = reader.info();
        let image = Image {
            width: info.width,
            height: info.height,
        };
        Ok(Self {
            reader,
            channels,
            image,
        })
    }

    /// Decodes the pixels as RGBA8 into `rgba`, rows `stride` bytes apart; bytes past a row's pixels keep their value.
    ///
    /// # Errors
    ///
    /// When `stride` is shorter than a row or `rgba` cannot hold the rows, or the pixel data is corrupt.
    pub fn decode_into(mut self, rgba: &mut [u8], stride: usize) -> Result<(), Error> {
        let pixels = pixel_count(self.image)?;
        let (width, height) = (self.image.width as usize, self.image.height as usize);
        if stride < width * 4 || rgba.len() < stride * height {
            return Err(Error::Unsupported("png: rgba buffer too small"));
        }
        let decoded_len = self
            .reader
            .output_buffer_size()
            .ok_or(Error::Unsupported("png: image too large"))?;
        if decoded_len != pixels * self.channels {
            return Err(Error::Unsupported("png: rows are not tightly packed"));
        }
        self.reader.next_frame(&mut rgba[..decoded_len])?;
        expand_to_rgba(rgba, width, height, self.channels, stride);
        Ok(())
    }
}

/// Decodes a still WebP file into `rgba`, replacing its contents.
///
/// # Errors
///
/// When the file is not a still WebP image.
pub fn decode_webp(file: &[u8], rgba: &mut Vec<u8>) -> Result<Image, Error> {
    let (width, height) = image_webp::WebPDecoder::new(Cursor::new(file))?.dimensions();
    rgba.clear();
    rgba.resize(pixel_count(Image { width, height })? * 4, 0);
    decode_webp_into(file, rgba)
}

/// Decodes a still WebP file into the front of `rgba`, RGBA8 with rows packed.
///
/// # Errors
///
/// When the file is not a still WebP image or `rgba` is too small for it.
pub fn decode_webp_into(file: &[u8], rgba: &mut [u8]) -> Result<Image, Error> {
    let mut decoder = image_webp::WebPDecoder::new(Cursor::new(file))?;
    if decoder.is_animated() {
        return Err(Error::Unsupported("webp: animated"));
    }
    let (width, height) = decoder.dimensions();
    let image = Image { width, height };
    let pixels = pixel_count(image)?;
    if pixels * 4 > rgba.len() {
        return Err(Error::Unsupported("webp: larger than its output buffer"));
    }
    let channels = if decoder.has_alpha() { 4 } else { 3 };
    decoder.read_image(&mut rgba[..pixels * channels])?;
    expand_to_rgba(
        rgba,
        width as usize,
        height as usize,
        channels,
        width as usize * 4,
    );
    Ok(image)
}

/// How long an Ogg Vorbis file plays, in ms, with no decode: the granule of the last page in `tail`, the file's last
/// bytes, over the rate in `head`, its first 64 bytes. None when either does not hold it.
#[must_use]
pub fn vorbis_ms(head: &[u8], tail: &[u8]) -> Option<u64> {
    const PAGE: &[u8] = b"OggS";
    let packet = head
        .strip_prefix(PAGE)
        .and_then(|_| head.get(27 + usize::from(*head.get(26)?)..))?;
    let fields = packet.strip_prefix(b"\x01vorbis")?;
    let rate = u32::from_le_bytes(fields.get(5..9)?.try_into().ok()?);
    let last = tail
        .windows(PAGE.len())
        .rposition(|window| window == PAGE)?;
    let granule = i64::from_le_bytes(tail.get(last + 6..last + 14)?.try_into().ok()?);
    (u64::try_from(granule).ok()? * 1000).checked_div(rate.into())
}

/// Decodes an Ogg Vorbis file packet by packet at the `output` rate, handing each packet's interleaved samples to
/// `on_packet`. Memory stays at one packet's samples, however long the track.
///
/// # Errors
///
/// When the file holds no Vorbis track or a packet fails to decode.
pub fn decode_vorbis(
    file: &[u8],
    output: u32,
    mut on_packet: impl FnMut(&[i16]),
) -> Result<Pcm, Error> {
    let mut end = EndTrim::default();
    let mut pages = file;
    while let Some(len) = page_len(pages) {
        end.page(&pages[..len]);
        pages = &pages[len..];
    }
    decode_source(Box::new(Cursor::new(file)), end, output, |_, samples| {
        on_packet(samples);
        ControlFlow::Continue(())
    })
}

/// Decodes the Vorbis track of the `WebM` in `source` as [`decode_vorbis`] does.
///
/// It reads the file only as far as the packets asked for. `on_packet` gets each packet's format with its samples, and ends the decode by breaking.
///
/// # Errors
///
/// When the file holds no Vorbis track or a packet fails to decode.
#[cfg(feature = "mkv")]
pub fn decode_webm_sound(
    source: impl MediaSource + 'static,
    output: u32,
    on_packet: impl FnMut(Pcm, &[i16]) -> ControlFlow<()>,
) -> Result<Pcm, Error> {
    decode_source(Box::new(source), EndTrim::default(), output, on_packet)
}

fn decode_source(
    source: Box<dyn MediaSource + '_>,
    mut end: EndTrim,
    output: u32,
    mut on_packet: impl FnMut(Pcm, &[i16]) -> ControlFlow<()>,
) -> Result<Pcm, Error> {
    let source = MediaSourceStream::new(source, MediaSourceStreamOptions::default());
    let mut format = symphonia::default::get_probe().probe(
        &Hint::new(),
        source,
        FormatOptions::default(),
        MetadataOptions::default(),
    )?;
    let (mut decoder, track_id) = make_vorbis_decoder(format.as_ref())?;
    let mut converter = Converter::new(output);
    let mut source = None;
    while let Some(mut packet) = format.next_packet()? {
        if packet.track_id != track_id {
            continue;
        }
        end.trim(&mut packet);
        let frames = decoder.decode(&packet)?;
        let from = *source.get_or_insert(source_format(&frames)?);
        let to = from.at(output);
        if on_packet(to, converter.convert(&frames, from)).is_break() {
            return Ok(to);
        }
    }
    let source: Pcm = source.ok_or(Error::Unsupported("ogg: no audio packets"))?;
    let to = source.at(output);
    let tail = converter.finish();
    if !tail.is_empty() {
        // The last samples: whether to go on no longer matters.
        let _ = on_packet(to, tail);
    }
    Ok(to)
}

impl Pcm {
    const fn at(self, rate: u32) -> Self {
        Self { rate, ..self }
    }
}

/// The format a decoded packet comes in, before any rate conversion.
fn source_format(frames: &GenericAudioBufferRef<'_>) -> Result<Pcm, Error> {
    let spec = frames.spec();
    let channels = u16::try_from(spec.channels().count())
        .map_err(|_| Error::Unsupported("ogg: too many channels"))?;
    Ok(Pcm {
        rate: spec.rate(),
        channels,
    })
}

/// Turns decoded packets into 16-bit samples at the output rate. A packet at that rate converts straight to 16 bits;
/// any other is resampled from the decoder's float samples and converted once, so a decode past full scale is
/// clipped after filtering, not before.
struct Converter {
    output: u32,
    resampler: Resampler,
    float: Vec<f32>,
    samples: Vec<i16>,
}

impl Converter {
    const fn new(output: u32) -> Self {
        Self {
            output,
            resampler: Resampler::new(output),
            float: Vec::new(),
            samples: Vec::new(),
        }
    }

    fn convert(&mut self, frames: &GenericAudioBufferRef<'_>, from: Pcm) -> &[i16] {
        if from.rate == self.output {
            self.samples.resize(frames.samples_interleaved(), 0);
            frames.copy_to_slice_interleaved(&mut self.samples);
            return &self.samples;
        }
        self.float.resize(frames.samples_interleaved(), 0.0);
        frames.copy_to_slice_interleaved(&mut self.float);
        self.resampler.process(from, &self.float)
    }

    /// The frames the resampler still holds at the end of a file, so the output lasts as long as the input.
    fn finish(&mut self) -> &[i16] {
        self.resampler.finish()
    }
}

/// Vorbis I: a packet yields at most half the largest block size of 8,192, per channel.
pub const MAX_PACKET_FRAMES: usize = 4_096;

/// What [`VorbisStream::decode_packet`] found.
pub enum Decoded<'a> {
    /// One packet's format, at the output rate, and interleaved samples.
    Packet(Pcm, &'a [i16]),
    /// The next packet's pages have not all arrived.
    Starved,
    /// The stream's last packet was decoded.
    Ended,
}

/// Decodes an Ogg Vorbis stream from chunks as they arrive.
///
/// The output equals [`decode_vorbis`] on the whole file at the same output rate. Only whole Ogg pages reach the demuxer, so a chunk that
/// ends mid-page waits for the next one instead of failing.
///
/// A Vorbis decoder holds about 1.6 MB of Huffman and VQ tables built from the file's setup header (symphonia 0.6.1
/// `CodebookBuilder` tables, 4-8 bits per lookup). [`Self::restart`] leaves them in [`SPARES`] for the next file of any
/// stream, which reuses them when its setup header is byte-equal, as it is for files from one encoder setting.
pub struct VorbisStream {
    feed: Arc<Mutex<Feed>>,
    decoder: Option<Decoder>,
    converter: Converter,
    /// The file's format before rate conversion, from its first packet.
    source: Option<Pcm>,
    /// The resampler's last frames have been handed out.
    flushed: bool,
    /// A packet since the last restart held frames.
    yielded: bool,
}

/// The Vorbis decoder of a file that ended and the setup header it was built from.
struct Spare {
    setup: Box<[u8]>,
    vorbis: Box<dyn AudioDecoder>,
}

/// The decoders no stream is using, oldest first, shared by every stream: seven channels that each keep their own could
/// hold 11 MiB of the Vita's heap.
static SPARES: Mutex<Vec<Spare>> = Mutex::new(Vec::new());

/// One for the music, one for the effects and one for the voices, whose files differ in encoder setting.
const MOST_SPARES: usize = 3;

fn spares() -> std::sync::MutexGuard<'static, Vec<Spare>> {
    SPARES.lock().unwrap_or_else(PoisonError::into_inner)
}

fn keep_spare(spare: Spare) {
    let mut spares = spares();
    if spares.len() == MOST_SPARES {
        spares.remove(0);
    }
    spares.push(spare);
}

/// The last decoder left that was built from `setup`.
fn take_spare(setup: &[u8]) -> Option<Box<dyn AudioDecoder>> {
    let mut spares = spares();
    let found = spares.iter().rposition(|spare| *spare.setup == *setup)?;
    Some(spares.remove(found).vorbis)
}

struct Decoder {
    format: Box<dyn FormatReader>,
    vorbis: Box<dyn AudioDecoder>,
    setup: Box<[u8]>,
    track_id: u32,
    /// The first packet's discard, for [`EndTrim`].
    discard: Option<u64>,
}

/// Where libvorbis, and so the PC, ends a file whose first audio page is also its last: its count of the samples
/// so far includes the first packet's, which it never outputs, so it cuts that many more from the end than the page's
/// granule does (`vorbis_synthesis_blockin`). The PC played `v_rn2153` as ffmpeg's decode, 128 frames short of the
/// granule, and nothing after (leftovers-28 r1, dsound buffer 13); symphonia ends at the granule.
#[derive(Default, Clone, Copy)]
struct EndTrim {
    first_audio: FirstAudio,
    discard: Option<u64>,
}

/// The first Ogg page that ends a packet.
#[derive(Default, Clone, Copy)]
enum FirstAudio {
    #[default]
    Unseen,
    /// It is the last page too, with this granule.
    Last(u64),
    More,
}

impl EndTrim {
    /// Notes one whole Ogg page.
    fn page(&mut self, page: &[u8]) {
        const LAST_PAGE: u8 = 4;
        let (Some(&flags), Some(granule)) = (page.get(5), page.get(6..14)) else {
            return;
        };
        let granule = i64::from_le_bytes(granule.try_into().unwrap_or_default());
        if !matches!(self.first_audio, FirstAudio::Unseen) || granule <= 0 {
            return;
        }
        self.first_audio = if flags & LAST_PAGE == 0 {
            FirstAudio::More
        } else {
            FirstAudio::Last(granule.unsigned_abs())
        };
    }

    /// Trims `packet`'s end to libvorbis's.
    fn trim(&mut self, packet: &mut symphonia::core::packet::Packet) {
        let discard = *self.discard.get_or_insert_with(|| packet.trim_start.get());
        let FirstAudio::Last(granule) = self.first_audio else {
            return;
        };
        let end = i128::from(granule) - i128::from(discard);
        let start = i128::from(packet.pts.get()) + i128::from(packet.trim_start.get());
        let over = start + i128::from(packet.dur.get()) - end;
        let Ok(over) = u64::try_from(over) else {
            return;
        };
        let over = over.min(packet.dur.get());
        packet.trim_end = (packet.trim_end.get() + over).into();
        packet.dur = (packet.dur.get() - over).into();
    }
}

/// The bytes pushed so far. The demuxer reads from `read` up to `complete`, the end of the last whole page.
#[derive(Default)]
struct Feed {
    bytes: Vec<u8>,
    read: usize,
    complete: usize,
    finished: bool,
    /// [`EndTrim`]'s note of the first audio page.
    first_audio: FirstAudio,
}

/// The demuxer's view of a [`Feed`]: a reader that runs dry at the last whole page.
struct FeedSource(Arc<Mutex<Feed>>);

impl io::Read for FeedSource {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut feed = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let start = feed.read;
        let count = (feed.complete - start).min(buf.len());
        buf[..count].copy_from_slice(&feed.bytes[start..start + count]);
        feed.read += count;
        drop(feed);
        Ok(count)
    }
}

impl io::Seek for FeedSource {
    fn seek(&mut self, _: io::SeekFrom) -> io::Result<u64> {
        Err(io::Error::from(io::ErrorKind::Unsupported))
    }
}

impl MediaSource for FeedSource {
    fn is_seekable(&self) -> bool {
        false
    }

    fn byte_len(&self) -> Option<u64> {
        None
    }
}

/// Bytes the demuxer has read are dropped once this many pile up, so a long track holds about one chunk.
const FEED_COMPACT: usize = 64 * 1024;

impl Feed {
    fn push(&mut self, chunk: &[u8]) {
        if self.read >= FEED_COMPACT {
            self.bytes.drain(..self.read);
            self.complete -= self.read;
            self.read = 0;
        }
        self.bytes.extend_from_slice(chunk);
        while let Some(page) = page_len(&self.bytes[self.complete..]) {
            let mut end = EndTrim {
                first_audio: self.first_audio,
                discard: None,
            };
            end.page(&self.bytes[self.complete..self.complete + page]);
            self.first_audio = end.first_audio;
            self.complete += page;
        }
    }
}

/// The length of the Ogg page at the front of `bytes`, when all of it is there.
fn page_len(bytes: &[u8]) -> Option<usize> {
    const HEADER: usize = 27;
    let segments = usize::from(*bytes.get(HEADER - 1)?);
    let table = bytes.get(HEADER..HEADER + segments)?;
    let body: usize = table.iter().map(|&lace| usize::from(lace)).sum();
    let len = HEADER + segments + body;
    (bytes.len() >= len).then_some(len)
}

impl VorbisStream {
    /// A stream that hands out PCM at the `output` rate.
    #[must_use]
    pub fn new(output: u32) -> Self {
        Self {
            feed: Arc::default(),
            decoder: None,
            converter: Converter::new(output),
            source: None,
            flushed: false,
            yielded: false,
        }
    }

    /// Readies the stream for a new file, leaving the decoder's tables for whichever stream opens one next.
    pub fn restart(&mut self) {
        *self.lock() = Feed::default();
        self.source = None;
        self.flushed = false;
        self.yielded = false;
        self.converter.resampler.reset();
        if let Some(decoder) = self.decoder.take() {
            keep_spare(Spare {
                setup: decoder.setup,
                vorbis: decoder.vorbis,
            });
        }
    }

    /// Readies the stream to play its file again from the first sample, as a looping track does at its end. False,
    /// and nothing changed, when the file's last pass yielded no frames: another pass would yield none either.
    #[must_use]
    pub fn rewind(&mut self) -> bool {
        if !self.yielded {
            return false;
        }
        self.restart();
        true
    }

    /// Hands the stream the next chunk of the file.
    pub fn push(&mut self, chunk: &[u8]) {
        self.lock().push(chunk);
    }

    /// Marks the file complete, so a file cut short fails in [`Self::decode`] instead of waiting for more.
    pub fn finish(&mut self) {
        self.lock().finished = true;
    }

    /// The format at the output rate, once the headers have arrived and the first packet decoded.
    #[must_use]
    pub const fn format(&self) -> Option<Pcm> {
        match self.source {
            Some(source) => Some(source.at(self.converter.output)),
            None => None,
        }
    }

    /// Decodes every packet whose pages have arrived, handing each packet's interleaved samples to `on_packet`.
    /// Returns `true` once the stream's last page has been decoded.
    ///
    /// # Errors
    ///
    /// When the stream holds no Vorbis track or a packet fails to decode.
    pub fn decode(&mut self, mut on_packet: impl FnMut(&[i16])) -> Result<bool, Error> {
        loop {
            match self.decode_packet()? {
                Decoded::Packet(_, samples) => on_packet(samples),
                Decoded::Starved => return Ok(false),
                Decoded::Ended => return Ok(true),
            }
        }
    }

    /// Decodes the next packet whose pages have arrived. A packet holds at most [`MAX_PACKET_FRAMES`] frames.
    ///
    /// # Errors
    ///
    /// When the stream holds no Vorbis track or a packet fails to decode.
    pub fn decode_packet(&mut self) -> Result<Decoded<'_>, Error> {
        let (finished, empty) = {
            let feed = self.lock();
            (feed.finished, feed.complete == 0)
        };
        if self.decoder.is_none() {
            // The probe reports an empty source as no format at all, not as a starved one.
            if empty && !finished {
                return Ok(Decoded::Starved);
            }
            match self.open() {
                Ok(decoder) => self.decoder = Some(decoder),
                Err(error) if !finished && is_starved(&error) => {
                    self.lock().read = 0;
                    return Ok(Decoded::Starved);
                }
                Err(error) => return Err(error),
            }
        }
        let Some(stream) = self.decoder.as_mut() else {
            return Ok(Decoded::Starved);
        };
        let mut packet = loop {
            match stream.format.next_packet() {
                Ok(Some(packet)) if packet.track_id == stream.track_id => break packet,
                Ok(Some(_)) => {}
                Ok(None) => return Ok(self.flush()),
                Err(symphonia::core::errors::Error::IoError(error))
                    if !finished && error.kind() == io::ErrorKind::UnexpectedEof =>
                {
                    return Ok(Decoded::Starved);
                }
                Err(error) => return Err(error.into()),
            }
        };
        let mut end = EndTrim {
            first_audio: self
                .feed
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .first_audio,
            discard: stream.discard,
        };
        end.trim(&mut packet);
        stream.discard = end.discard;
        let frames = stream.vorbis.decode(&packet)?;
        let from = match self.source {
            Some(source) => source,
            None => *self.source.insert(source_format(&frames)?),
        };
        let format = from.at(self.converter.output);
        let samples = self.converter.convert(&frames, from);
        self.yielded |= !samples.is_empty();
        Ok(Decoded::Packet(format, samples))
    }

    /// At the end of the file, first the resampler's last frames, then [`Decoded::Ended`].
    fn flush(&mut self) -> Decoded<'_> {
        let Some(format) = self.format() else {
            return Decoded::Ended;
        };
        if self.flushed {
            return Decoded::Ended;
        }
        self.flushed = true;
        let tail = self.converter.finish();
        if tail.is_empty() {
            return Decoded::Ended;
        }
        self.yielded = true;
        Decoded::Packet(format, tail)
    }

    fn open(&self) -> Result<Decoder, Error> {
        let source = MediaSourceStream::new(
            Box::new(FeedSource(Arc::clone(&self.feed))),
            MediaSourceStreamOptions::default(),
        );
        let format = symphonia::default::get_probe().probe(
            &Hint::new(),
            source,
            FormatOptions::default(),
            MetadataOptions::default(),
        )?;
        let (params, track_id) = vorbis_params(format.as_ref())?;
        let setup: Box<[u8]> = params.extra_data.clone().unwrap_or_default();
        let vorbis = if let Some(mut spare) = take_spare(&setup) {
            spare.reset();
            spare
        } else {
            symphonia::default::get_codecs()
                .make_audio_decoder(params, &AudioDecoderOptions::default())?
        };
        Ok(Decoder {
            format,
            vorbis,
            setup,
            track_id,
            discard: None,
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Feed> {
        self.feed.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// True when opening failed only because the headers have not all arrived.
fn is_starved(error: &Error) -> bool {
    matches!(error, Error::Audio(symphonia::core::errors::Error::IoError(error)) if error.kind() == io::ErrorKind::UnexpectedEof)
}

fn make_vorbis_decoder(format: &dyn FormatReader) -> Result<(Box<dyn AudioDecoder>, u32), Error> {
    let (params, track_id) = vorbis_params(format)?;
    let decoder = symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default())?;
    Ok((decoder, track_id))
}

fn vorbis_params(format: &dyn FormatReader) -> Result<(&AudioCodecParameters, u32), Error> {
    let track = format
        .default_track(TrackType::Audio)
        .ok_or(Error::Unsupported("ogg: no audio track"))?;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|params| params.audio())
        .ok_or(Error::Unsupported("ogg: no audio codec parameters"))?;
    Ok((params, track.id))
}

fn pixel_count(image: Image) -> Result<usize, Error> {
    usize::try_from(u64::from(image.width) * u64::from(image.height))
        .map_err(|_| Error::Unsupported("image too large"))
}

/// Spreads `width` x `height` packed `channels`-byte pixels at the front of `rgba` into RGBA8 rows `stride` bytes
/// apart, back to front: a pixel's target never starts before its source, so no pixel is overwritten before it is read.
fn expand_to_rgba(rgba: &mut [u8], width: usize, height: usize, channels: usize, stride: usize) {
    if channels == 4 && stride == width * 4 {
        return;
    }
    for pixel in (0..width * height).rev() {
        let source = pixel * channels;
        let expanded = match channels {
            1 => [rgba[source], rgba[source], rgba[source], 255],
            2 => [rgba[source], rgba[source], rgba[source], rgba[source + 1]],
            3 => [rgba[source], rgba[source + 1], rgba[source + 2], 255],
            _ => [
                rgba[source],
                rgba[source + 1],
                rgba[source + 2],
                rgba[source + 3],
            ],
        };
        let target = pixel / width * stride + pixel % width * 4;
        rgba[target..target + 4].copy_from_slice(&expanded);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streams_that_ended_leave_their_decoders_to_the_next_ones() {
        let file = include_bytes!("../tests/fixtures/tone.ogg");
        let play = |stream: &mut VorbisStream| {
            stream.push(file);
            stream.finish();
            let mut samples = Vec::new();
            assert!(
                stream
                    .decode(|packet| samples.extend_from_slice(packet))
                    .unwrap()
            );
            samples
        };
        let mut streams: Vec<_> = (0..5).map(|_| VorbisStream::new(44_100)).collect();
        let first: Vec<_> = streams.iter_mut().map(play).collect();
        for stream in &mut streams {
            stream.restart();
        }
        assert_eq!(spares().len(), MOST_SPARES);

        let again = play(&mut streams[0]);

        assert_eq!(spares().len(), MOST_SPARES - 1);
        assert!(first.iter().all(|samples| *samples == again));
    }
}
