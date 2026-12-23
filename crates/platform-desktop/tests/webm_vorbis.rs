//! Config's preview sound on the desktop is the `WebM`'s own Vorbis track, read through symphonia's `mkv` reader. The
//! fixture is made by ffmpeg in the test: a 0.7 s stereo sine at 44.1 kHz in libvorbis beside a libvpx picture, as
//! the game's preview carries both.

use std::path::Path;
use std::process::Command;

fn ffmpeg(args: &[&str]) -> Vec<u8> {
    let output = Command::new("ffmpeg")
        .args(["-v", "error", "-y"])
        .args(args)
        .output()
        .expect("ffmpeg runs");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

#[test]
fn a_webms_vorbis_track_decodes_to_its_last_sample() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/test-scratch/webm-vorbis");
    std::fs::create_dir_all(&dir).unwrap();
    let webm = dir.join("preview.webm");
    let webm = webm.to_str().unwrap();
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc=size=160x120:rate=30",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:sample_rate=44100",
        "-t",
        "0.7",
        "-ac",
        "2",
        "-c:v",
        "libvpx",
        "-c:a",
        "libvorbis",
        "-f",
        "webm",
        webm,
    ]);
    let expected = ffmpeg(&["-i", webm, "-map", "0:a:0", "-f", "s16le", "-"]);
    let expected: Vec<i16> = expected
        .as_chunks::<2>()
        .0
        .iter()
        .map(|bytes| i16::from_le_bytes(*bytes))
        .collect();

    let file = std::fs::read(webm).unwrap();
    let mut decoded = Vec::new();
    let pcm =
        codec::decode_vorbis(&file, 44_100, |packet| decoded.extend_from_slice(packet)).unwrap();

    assert_eq!((pcm.rate, pcm.channels), (44_100, 2));
    assert_eq!(decoded.len(), expected.len());
    let worst = decoded
        .iter()
        .zip(&expected)
        .map(|(ours, theirs)| ours.abs_diff(*theirs))
        .max()
        .unwrap();
    assert!(worst <= 2, "worst sample difference {worst}");
}
