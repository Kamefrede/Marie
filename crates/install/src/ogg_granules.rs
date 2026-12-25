//! ffmpeg's Ogg muxer writes page granules from Matroska's whole milliseconds, so some pages claim fewer samples than
//! they hold and a decoder trims the rest.
//!
//! Here they are counted from the packets' block sizes, as an encoder writes them.

pub fn count_granules(ogg: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = ogg.to_vec();
    let mut packet = Vec::new();
    let mut headers: Vec<Vec<u8>> = Vec::new();
    let mut stream: Option<Blocks> = None;
    let mut previous_block = None;
    let mut granule = 0u64;
    let mut start = 0;
    while start < out.len() {
        let page = &out[start..];
        if page.len() < 27 || &page[..4] != b"OggS" {
            return Err(format!("ogg: no page at byte {start}"));
        }
        let segments = usize::from(page[26]);
        let table = page
            .get(27..27 + segments)
            .ok_or("ogg: page cut short")?
            .to_vec();
        let body_start = 27 + segments;
        let body_len: usize = table.iter().map(|&lace| usize::from(lace)).sum();
        let body = page
            .get(body_start..body_start + body_len)
            .ok_or("ogg: page cut short")?;
        let mut ended = false;
        let mut offset = 0;
        for &lace in &table {
            let lace = usize::from(lace);
            packet.extend_from_slice(&body[offset..offset + lace]);
            offset += lace;
            if lace == 255 {
                continue;
            }
            ended = true;
            let whole = std::mem::take(&mut packet);
            match &stream {
                None => {
                    headers.push(whole);
                    if headers.len() == 3 {
                        stream = Some(Blocks::parse(&headers[0], &headers[2])?);
                    }
                }
                Some(blocks) => {
                    let block = blocks.of(&whole)?;
                    if let Some(previous) = previous_block {
                        granule += u64::from(previous / 4 + block / 4);
                    }
                    previous_block = Some(block);
                }
            }
        }
        let len = body_start + body_len;
        let position = if ended { granule } else { u64::MAX };
        let page = &mut out[start..start + len];
        page[6..14].copy_from_slice(&position.to_le_bytes());
        page[22..26].fill(0);
        let crc = crc32(page);
        page[22..26].copy_from_slice(&crc.to_le_bytes());
        start += len;
    }
    if !packet.is_empty() {
        return Err("ogg: last packet cut short".to_owned());
    }
    Ok(out)
}

struct Blocks {
    sizes: [u32; 2],
    mode_long: Vec<bool>,
}

impl Blocks {
    fn parse(identification: &[u8], setup: &[u8]) -> Result<Self, String> {
        if identification.get(..7) != Some(b"\x01vorbis") || setup.get(..7) != Some(b"\x05vorbis") {
            return Err("ogg: not a Vorbis stream".to_owned());
        }
        let exponents = *identification.get(28).ok_or("vorbis: short header")?;
        let sizes = [1 << (exponents & 0x0F), 1 << (exponents >> 4)];
        Ok(Self {
            sizes,
            mode_long: mode_flags(setup)?,
        })
    }

    /// The first bit is 0, then the mode number in `ilog(modes - 1)` bits.
    fn of(&self, packet: &[u8]) -> Result<u32, String> {
        let first = *packet.first().ok_or("vorbis: empty audio packet")?;
        if first & 1 != 0 {
            return Err("vorbis: a header packet among the audio".to_owned());
        }
        let bits = (self.mode_long.len() - 1).bit_width();
        let mode = (usize::from(first) >> 1) & ((1 << bits) - 1);
        let long = *self.mode_long.get(mode).ok_or("vorbis: no such mode")?;
        Ok(self.sizes[usize::from(long)])
    }
}

/// The modes are the setup header's last fields, 41 bits each: block flag (1), window type (16, zero), transform type
/// (16, zero), mapping (8, under 64).
///
/// The mode count less one is in the 6 bits before them, and a framing bit follows. The codebooks are not parsed, so
/// the count is the longest run of such fields, read backwards, that those 6 bits confirm.
fn mode_flags(setup: &[u8]) -> Result<Vec<bool>, String> {
    let mut reader = Backwards::new(setup);
    while reader.left() > 97 {
        if reader.bits(1) == 1 {
            break;
        }
    }
    let after_framing = reader.position;
    let mut count = 0;
    let mut runs = 0;
    while reader.left() >= 97 {
        if reader.bits(8) > 63 || reader.bits(16) != 0 || reader.bits(16) != 0 {
            break;
        }
        reader.bits(1);
        runs += 1;
        if runs > 64 {
            break;
        }
        let mut ahead = reader.clone();
        if ahead.bits(6) as usize + 1 == runs {
            count = runs;
        }
    }
    if count == 0 {
        return Err("vorbis: no mode table in the setup header".to_owned());
    }
    let mut reader = Backwards::new(setup);
    reader.position = after_framing;
    let mut flags = vec![false; count];
    for flag in flags.iter_mut().rev() {
        reader.bits(40);
        *flag = reader.bits(1) == 1;
    }
    Ok(flags)
}

/// Vorbis packs a field's low bit first, so a field read backwards comes most significant bit first.
#[derive(Clone)]
struct Backwards<'a> {
    bytes: &'a [u8],
    /// In bits from the end.
    position: usize,
}

impl<'a> Backwards<'a> {
    const fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, position: 0 }
    }

    const fn left(&self) -> usize {
        self.bytes.len() * 8 - self.position
    }

    fn bits(&mut self, count: usize) -> u32 {
        let mut value = 0;
        for _ in 0..count {
            let index = self.bytes.len() * 8 - 1 - self.position;
            let bit = (self.bytes[index / 8] >> (index % 8)) & 1;
            value = (value << 1) | u32::from(bit);
            self.position += 1;
        }
        value
    }
}

/// CRC-32, polynomial 0x04C11DB7, not reflected, starting from zero.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0u32;
    for &byte in bytes {
        crc ^= u32::from(byte) << 24;
        for _ in 0..8 {
            crc = if crc & 0x8000_0000 == 0 {
                crc << 1
            } else {
                (crc << 1) ^ 0x04C1_1DB7
            };
        }
    }
    crc
}
