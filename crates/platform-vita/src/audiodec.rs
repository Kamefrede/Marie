//! Hardware audio decoding through `SceAudiodec`: MP3 and ADTS AAC streams to interleaved 16-bit PCM.

use vitasdk_sys::{
    SCE_AUDIODEC_ALIGNMENT_SIZE, SCE_AUDIODEC_TYPE_AAC, SCE_AUDIODEC_TYPE_MP3,
    SCE_AUDIODEC_WORD_LENGTH_16BITS, SceAudiodecCtrl, SceAudiodecInfo, SceAudiodecInfoAac,
    SceAudiodecInfoMp3, SceAudiodecInitParam, SceAudiodecInitStreamParam, sceAudiodecCreateDecoder,
    sceAudiodecDecode, sceAudiodecDeleteDecoder, sceAudiodecInitLibrary, sceAudiodecTermLibrary,
};

use crate::{Error, check};

const ALIGN: usize = SCE_AUDIODEC_ALIGNMENT_SIZE as usize;
const ADTS_RATES: [u32; 13] = [
    96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025, 8_000,
    7_350,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioCodec {
    /// MPEG audio layer III frames, without ID3 tags.
    Mp3,
    /// AAC-LC frames, each behind an ADTS header.
    AacAdts,
}

impl AudioCodec {
    const fn sce_type(self) -> u32 {
        match self {
            Self::Mp3 => SCE_AUDIODEC_TYPE_MP3,
            Self::AacAdts => SCE_AUDIODEC_TYPE_AAC,
        }
    }
}

/// One codec's decoder library, initialised for a single stream at a time. Terminates the library on drop.
pub struct AudioDecoder {
    codec: AudioCodec,
}

impl AudioDecoder {
    /// Initialises the decoder library for `codec`.
    ///
    /// # Errors
    ///
    /// When the library fails to initialise.
    pub fn new(codec: AudioCodec) -> Result<Self, Error> {
        let stream = SceAudiodecInitStreamParam {
            size: struct_size::<SceAudiodecInitStreamParam>(),
            totalStreams: 1,
        };
        let mut param = match codec {
            AudioCodec::Mp3 => SceAudiodecInitParam { mp3: stream },
            AudioCodec::AacAdts => SceAudiodecInitParam { aac: stream },
        };
        // SAFETY: `param` is a fully initialised union whose active member matches `codec`.
        check("sceAudiodecInitLibrary", unsafe {
            sceAudiodecInitLibrary(codec.sce_type(), &raw mut param)
        })?;
        Ok(Self { codec })
    }

    /// Decodes a whole stream frame by frame, handing each frame's interleaved samples to `on_frame`, which must
    /// copy what it keeps. Returns the sample rate and channel count read from the first frame header.
    ///
    /// # Errors
    ///
    /// When the first header is not a frame of this codec, or the decoder rejects a frame.
    pub fn decode(
        &mut self,
        stream: &[u8],
        on_frame: impl FnMut(&[i16]),
    ) -> Result<(u32, u32), Error> {
        let header = Header::parse(self.codec, stream)?;
        let mut info = header.info();
        // SAFETY: SceAudiodecCtrl is a plain C struct; all-zero is its documented initial state.
        let mut ctrl: SceAudiodecCtrl = unsafe { core::mem::zeroed() };
        ctrl.size = struct_size::<SceAudiodecCtrl>();
        ctrl.wordLength = SCE_AUDIODEC_WORD_LENGTH_16BITS;
        ctrl.pInfo = &raw mut info;
        // SAFETY: `ctrl` and the `info` it points at stay alive and unmoved until the decoder is deleted below.
        check("sceAudiodecCreateDecoder", unsafe {
            sceAudiodecCreateDecoder(&raw mut ctrl, self.codec.sce_type())
        })?;
        let decoded = decode_frames(&mut ctrl, stream, on_frame);
        // SAFETY: the decoder was created above and is deleted once.
        unsafe { sceAudiodecDeleteDecoder(&raw mut ctrl) };
        decoded.map(|()| (header.rate, header.channels))
    }
}

impl Drop for AudioDecoder {
    fn drop(&mut self) {
        // SAFETY: the library was initialised for this codec in `new`.
        unsafe { sceAudiodecTermLibrary(self.codec.sce_type()) };
    }
}

// A whole song does not fit in memory as PCM (an 11-minute stereo track is 128 MB), so frames are handed out one
// at a time. Each frame is copied to the start of an aligned buffer: SceAudiodec wants pEs on a 256-byte boundary, and
// frames sit at arbitrary offsets in the stream.
fn decode_frames(
    ctrl: &mut SceAudiodecCtrl,
    stream: &[u8],
    mut on_frame: impl FnMut(&[i16]),
) -> Result<(), Error> {
    let max_es = ctrl.maxEsSize as usize;
    let max_pcm = ctrl.maxPcmSize as usize;
    let mut es = Aligned::new(max_es);
    let mut frame_pcm = Aligned::new(max_pcm);
    let mut samples = Vec::with_capacity(max_pcm / 2);
    let mut offset = 0;
    while offset < stream.len() {
        let rest = &stream[offset..];
        let copied = rest.len().min(max_es);
        let es_bytes = es.bytes();
        es_bytes[..copied].copy_from_slice(&rest[..copied]);
        es_bytes[copied..].fill(0);
        ctrl.pEs = es_bytes.as_mut_ptr();
        ctrl.pPcm = frame_pcm.bytes().as_mut_ptr().cast();
        // SAFETY: pEs has maxEsSize readable bytes, pPcm has maxPcmSize writable bytes, both 256-byte aligned.
        check("sceAudiodecDecode", unsafe { sceAudiodecDecode(ctrl) })?;
        let consumed = ctrl.inputEsSize as usize;
        if consumed == 0 || consumed > copied {
            return Err(Error::Invalid(
                "audiodec consumed no input or more than one frame",
            ));
        }
        offset += consumed;
        let produced = &frame_pcm.bytes()[..(ctrl.outputPcmSize as usize).min(max_pcm)];
        samples.clear();
        samples.extend(
            produced
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&pair| i16::from_le_bytes(pair)),
        );
        on_frame(&samples);
    }
    Ok(())
}

/// What the decoder needs to know before the first frame, read from that frame's header.
struct Header {
    codec: AudioCodec,
    rate: u32,
    channels: u32,
    /// MP3 only: the MPEG version field, whose four values `SceAudiodec` numbers the same way.
    mpeg_version: u32,
}

impl Header {
    fn parse(codec: AudioCodec, stream: &[u8]) -> Result<Self, Error> {
        let Some(&[b0, b1, b2, b3]) = stream.first_chunk::<4>() else {
            return Err(Error::Invalid("audio stream shorter than a frame header"));
        };
        match codec {
            AudioCodec::Mp3 => {
                if b0 != 0xFF || b1 & 0xE0 != 0xE0 {
                    return Err(Error::Invalid("mp3 stream does not start with a frame"));
                }
                let mpeg_version = u32::from((b1 >> 3) & 0x03);
                let base_rate = [44_100, 48_000, 32_000]
                    .get(usize::from((b2 >> 2) & 0x03))
                    .ok_or(Error::Invalid("mp3 sample rate reserved"))?;
                let rate = match mpeg_version {
                    3 => *base_rate,
                    2 => base_rate / 2,
                    0 => base_rate / 4,
                    _ => return Err(Error::Invalid("mp3 version reserved")),
                };
                let channels = if b3 >> 6 == 0x03 { 1 } else { 2 };
                Ok(Self {
                    codec,
                    rate,
                    channels,
                    mpeg_version,
                })
            }
            AudioCodec::AacAdts => {
                if b0 != 0xFF || b1 & 0xF0 != 0xF0 {
                    return Err(Error::Invalid(
                        "aac stream does not start with an ADTS header",
                    ));
                }
                let rate = *ADTS_RATES
                    .get(usize::from((b2 >> 2) & 0x0F))
                    .ok_or(Error::Invalid("aac sample rate index reserved"))?;
                let channels = u32::from(((b2 & 0x01) << 2) | (b3 >> 6));
                Ok(Self {
                    codec,
                    rate,
                    channels,
                    mpeg_version: 0,
                })
            }
        }
    }

    fn info(&self) -> SceAudiodecInfo {
        match self.codec {
            AudioCodec::Mp3 => SceAudiodecInfo {
                mp3: SceAudiodecInfoMp3 {
                    size: struct_size::<SceAudiodecInfoMp3>(),
                    ch: self.channels,
                    version: self.mpeg_version,
                },
            },
            AudioCodec::AacAdts => SceAudiodecInfo {
                aac: SceAudiodecInfoAac {
                    size: struct_size::<SceAudiodecInfoAac>(),
                    isAdts: 1,
                    ch: self.channels,
                    samplingRate: self.rate,
                    isSbr: 0,
                },
            },
        }
    }
}

/// A heap buffer whose usable bytes start on a 256-byte boundary, as `SceAudiodec` requires.
struct Aligned {
    storage: Vec<u8>,
    start: usize,
    len: usize,
}

impl Aligned {
    fn new(len: usize) -> Self {
        let storage = vec![0; len + ALIGN];
        let start = storage.as_ptr().align_offset(ALIGN);
        Self {
            storage,
            start,
            len,
        }
    }

    fn bytes(&mut self) -> &mut [u8] {
        &mut self.storage[self.start..self.start + self.len]
    }
}

/// The `size` field the SCE structs open with: the struct's size, which is a few dozen bytes.
fn struct_size<T>() -> u32 {
    u32::try_from(size_of::<T>()).unwrap_or(u32::MAX)
}
