//! A looping track rewinds at its end, and one that decodes to no frames does not, so the fill loop cannot restart
//! it without end. The fixtures are ffmpeg's libvorbis at 44.1 kHz stereo: `tone.ogg` a 0.25 s sine, `zero.ogg`
//! one sample of silence whose last page's granule position was set to 0 (CRC redone), so it ends with no frames.

use codec::VorbisStream;

/// Frames per pass and whether the stream rewound after each, for `passes` passes over `file`.
fn play(file: &[u8], passes: usize) -> Vec<(usize, bool)> {
    let mut stream = VorbisStream::new(44_100);
    let mut found = Vec::new();
    for _ in 0..passes {
        stream.push(file);
        stream.finish();
        let mut samples = 0;
        let ended = stream.decode(|packet| samples += packet.len()).unwrap();
        assert!(ended);
        let rewound = stream.rewind();
        found.push((samples / 2, rewound));
        if !rewound {
            break;
        }
    }
    found
}

#[test]
fn a_track_rewinds_to_play_its_frames_again() {
    // The page granule less the first packet's 128 frames, as libvorbis ends it (vorbis_end.rs).
    let frames = 10_897;
    assert_eq!(
        play(include_bytes!("fixtures/tone.ogg"), 3),
        [(frames, true); 3]
    );
}

#[test]
fn a_track_with_no_frames_does_not_rewind() {
    assert_eq!(play(include_bytes!("fixtures/zero.ogg"), 3), [(0, false)]);
}
