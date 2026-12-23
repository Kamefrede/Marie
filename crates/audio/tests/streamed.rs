//! A looping file fed by [`audio::Streamed`], the loop the desktop, the Vita and the art benchmark share, mixed
//! across its end: the output is the file then its start again, sample for sample, so the seam has no gap and no
//! step the file does not hold.
//! Track 14: `CODEC_SAMPLES=<dir> cargo test -p audio -- --ignored`, the folder holding an extracted
//! `data/bgm/14.ogg`.

use std::borrow::Cow;

use audio::{Channel, Fed, Streamed, Volumes};
use codec::{Decoded, VorbisStream};

const RATE: u32 = 44_100;
/// The Vita's grain and the desktop's frame, in frames.
const GRAIN: usize = 1_470;

/// The file decoded in one go, as stereo frames.
fn whole(ogg: &[u8]) -> Vec<i16> {
    let mut stream = VorbisStream::new(RATE);
    stream.push(ogg);
    stream.finish();
    let mut samples = Vec::new();
    loop {
        match stream.decode_packet().unwrap() {
            // The mixer spreads mono to both sides.
            Decoded::Packet(format, packet) if format.channels == 1 => {
                samples.extend(packet.iter().flat_map(|&sample| [sample, sample]));
            }
            Decoded::Packet(_, packet) => samples.extend_from_slice(packet),
            Decoded::Ended => return samples,
            Decoded::Starved => panic!("the whole file was pushed"),
        }
    }
}

/// Mixes `frames` stereo frames of `ogg` looping, read `chunk` bytes at a time, kept `target` frames ahead.
fn looped(ogg: &[u8], chunk: usize, target: usize, frames: usize) -> Vec<i16> {
    let (mut feeder, mut mixer) = audio::mixer(RATE, Vec::new(), Volumes::FULL);
    feeder.start(Channel::Bgm);
    let mut streamed = Streamed::new(Channel::Bgm, ogg.len() as u64, true, RATE);
    let mut out = Vec::new();
    let mut grain = vec![0; GRAIN * 2];
    while out.len() < frames * 2 {
        let fed = streamed
            .feed(&mut feeder, target, |offset| {
                let start = usize::try_from(offset).unwrap();
                Ok(Cow::Borrowed(&ogg[start..ogg.len().min(start + chunk)]))
            })
            .unwrap();
        assert_eq!(fed, Fed::Queued);
        feeder.play(Channel::Bgm);
        mixer.mix(&mut grain);
        out.extend_from_slice(&grain);
    }
    assert_eq!(feeder.underruns(), 0);
    out.truncate(frames * 2);
    out
}

fn plays_across_its_end(ogg: &[u8], chunk: usize, target: usize) {
    let file = whole(ogg);
    let side = 2_000 * 2;
    let out = looped(ogg, chunk, target, file.len() / 2 + 2_000);
    let seam = file.len();
    assert_eq!(out[..seam], file[..], "the first pass");
    assert_eq!(
        out[seam - side..seam],
        file[seam - side..],
        "before the seam"
    );
    assert_eq!(out[seam..seam + side], file[..side], "after the seam");
}

#[test]
fn a_looping_file_plays_its_start_right_after_its_end() {
    let tone = include_bytes!("../../codec/tests/fixtures/tone.ogg");
    plays_across_its_end(tone, 1_000, GRAIN);
    plays_across_its_end(tone, 64 * 1024, 44_100);
}

#[test]
#[ignore = "needs an extracted data/bgm/14.ogg in CODEC_SAMPLES"]
fn track_14_plays_its_start_right_after_its_end() {
    let root =
        std::env::var_os("CODEC_SAMPLES").expect("CODEC_SAMPLES names the extracted data4 folder");
    let ogg = std::fs::read(std::path::Path::new(&root).join("data/bgm/14.ogg")).unwrap();
    // The Vita's chunk and its fill to a second, then the desktop's.
    plays_across_its_end(&ogg, 16 * 1024, 44_100);
    plays_across_its_end(&ogg, 64 * 1024, 44_100);
}
