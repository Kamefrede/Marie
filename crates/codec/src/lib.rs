//! Pure-Rust decoders for the game's media: PNG and WebP pictures to RGBA8, Ogg Vorbis to interleaved 16-bit PCM.
//! Pictures decode into a buffer the caller owns and reuses, so a steady stream of tiles allocates nothing; Vorbis
//! streams to a callback one packet at a time.

use std::fmt;
use std::io::Cursor;

use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;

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
    let mut decoder = png::Decoder::new(Cursor::new(file));
    decoder.set_transformations(
        png::Transformations::normalize_to_color8() | png::Transformations::ALPHA,
    );
    let mut reader = decoder.read_info()?;
    let (color, _) = reader.output_color_type();
    let channels = match color {
        png::ColorType::Grayscale => 1,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        png::ColorType::Indexed => return Err(Error::Unsupported("png: palette left unexpanded")),
    };
    let info = reader.info();
    let image = Image {
        width: info.width,
        height: info.height,
    };
    let pixels = pixel_count(image)?;
    rgba.clear();
    rgba.resize(pixels * 4, 0);
    let decoded_len = reader
        .output_buffer_size()
        .ok_or(Error::Unsupported("png: image too large"))?;
    if decoded_len != pixels * channels {
        return Err(Error::Unsupported("png: rows are not tightly packed"));
    }
    reader.next_frame(&mut rgba[..decoded_len])?;
    expand_to_rgba(rgba, pixels, channels);
    Ok(image)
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
    expand_to_rgba(rgba, pixels, channels);
    Ok(image)
}

/// Decodes an Ogg Vorbis file packet by packet, handing each packet's interleaved samples to `on_packet`. Memory
/// stays at one packet's samples, however long the track.
///
/// # Errors
///
/// When the file holds no Vorbis track or a packet fails to decode.
pub fn decode_vorbis(file: &[u8], mut on_packet: impl FnMut(&[i16])) -> Result<Pcm, Error> {
    let source = MediaSourceStream::new(
        Box::new(Cursor::new(file)),
        MediaSourceStreamOptions::default(),
    );
    let mut format = symphonia::default::get_probe().probe(
        &Hint::new(),
        source,
        FormatOptions::default(),
        MetadataOptions::default(),
    )?;
    let track = format
        .default_track(TrackType::Audio)
        .ok_or(Error::Unsupported("ogg: no audio track"))?;
    let track_id = track.id;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|params| params.audio())
        .ok_or(Error::Unsupported("ogg: no audio codec parameters"))?;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default())?;
    let mut samples = Vec::new();
    let mut spec = None;
    while let Some(packet) = format.next_packet()? {
        if packet.track_id != track_id {
            continue;
        }
        let frames = decoder.decode(&packet)?;
        samples.resize(frames.samples_interleaved(), 0);
        frames.copy_to_slice_interleaved(&mut samples);
        on_packet(&samples);
        spec.get_or_insert_with(|| frames.spec().clone());
    }
    let spec = spec.ok_or(Error::Unsupported("ogg: no audio packets"))?;
    let channels = u16::try_from(spec.channels().count())
        .map_err(|_| Error::Unsupported("ogg: too many channels"))?;
    Ok(Pcm {
        rate: spec.rate(),
        channels,
    })
}

fn pixel_count(image: Image) -> Result<usize, Error> {
    usize::try_from(u64::from(image.width) * u64::from(image.height))
        .map_err(|_| Error::Unsupported("image too large"))
}

/// Spreads `pixels` packed `channels`-byte pixels at the front of `rgba` into RGBA8, back to front so no pixel is
/// overwritten before it is read.
fn expand_to_rgba(rgba: &mut [u8], pixels: usize, channels: usize) {
    if channels == 4 {
        return;
    }
    for pixel in (0..pixels).rev() {
        let source = pixel * channels;
        let expanded = match channels {
            1 => [rgba[source], rgba[source], rgba[source], 255],
            2 => [rgba[source], rgba[source], rgba[source], rgba[source + 1]],
            _ => [rgba[source], rgba[source + 1], rgba[source + 2], 255],
        };
        rgba[pixel * 4..pixel * 4 + 4].copy_from_slice(&expanded);
    }
}
