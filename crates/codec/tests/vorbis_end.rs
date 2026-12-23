//! A file whose one audio page is also its last ends where libvorbis ends it, the PC's decode: `tone.ogg`'s page
//! granule is 11,025 and its first packet's 128 frames count against it, as ffmpeg's decode of 10,897 frames shows.

use codec::{Decoded, VorbisStream, decode_vorbis};

const TONE: &[u8] = include_bytes!("fixtures/tone.ogg");
const RATE: u32 = 44_100;
const LIBVORBIS_FRAMES: usize = 10_897;

#[test]
fn a_one_page_file_ends_as_libvorbis_ends_it() {
    let mut samples = 0;
    let pcm = decode_vorbis(TONE, RATE, |packet| samples += packet.len()).unwrap();
    assert_eq!(samples / usize::from(pcm.channels), LIBVORBIS_FRAMES);
}

#[test]
fn a_streamed_one_page_file_ends_as_libvorbis_ends_it() {
    let mut stream = VorbisStream::new(RATE);
    for chunk in TONE.chunks(700) {
        stream.push(chunk);
    }
    stream.finish();
    let mut samples = 0;
    let mut channels = 0;
    loop {
        match stream.decode_packet().unwrap() {
            Decoded::Packet(format, packet) => {
                samples += packet.len();
                channels = usize::from(format.channels);
            }
            Decoded::Starved => panic!("the whole file was pushed"),
            Decoded::Ended => break,
        }
    }
    assert_eq!(samples / channels, LIBVORBIS_FRAMES);
}

#[test]
fn a_files_length_is_read_from_its_ends() {
    let head = &TONE[..64];
    let tail = &TONE[TONE.len() / 2..];
    assert_eq!(codec::vorbis_ms(head, TONE), Some(11_025 * 1000 / 44_100));
    assert_eq!(codec::vorbis_ms(head, &tail[tail.len() - 8..]), None);
    assert_eq!(codec::vorbis_ms(&TONE[1..64], TONE), None);
}
