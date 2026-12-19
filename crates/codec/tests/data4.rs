//! Decodes real `data4` files. Game data stays out of git, so these read an extracted `data4` tree from the folder
//! named by `CODEC_SAMPLES` and pin each output by size and FNV-1a hash.
//! Run: `CODEC_SAMPLES=<dir> cargo test -p codec -- --ignored`.

use std::path::PathBuf;

fn sample(path: &str) -> Vec<u8> {
    let root =
        std::env::var_os("CODEC_SAMPLES").expect("CODEC_SAMPLES names the extracted data4 folder");
    let path = PathBuf::from(root).join(path);
    std::fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

fn pcm_bytes(pcm: &[i16]) -> Vec<u8> {
    pcm.iter().flat_map(|sample| sample.to_le_bytes()).collect()
}

#[test]
#[ignore = "needs extracted data4 files in CODEC_SAMPLES"]
fn webp_tiles_decode_to_pinned_rgba() {
    let expected = [
        (
            "data/picture/event/tex/01_a/0/00.webp",
            256,
            256,
            0x23d8_1dfd_1bda_505a,
        ),
        (
            "data/picture/bg/tex/bg_01a/0/00.webp",
            256,
            256,
            0x16dc_aa5e_7aab_143b,
        ),
        (
            "data/picture/bg/tex/bg_01a/2/00.webp",
            256,
            256,
            0x514c_a810_4145_5394,
        ),
    ];
    let mut rgba = Vec::new();
    let found = expected.map(|(path, ..)| {
        let image = codec::decode_webp(&sample(path), &mut rgba).unwrap();
        (path, image.width, image.height, fnv1a(&rgba))
    });
    assert_eq!(found, expected);
}

#[test]
#[ignore = "needs extracted data4 files in CODEC_SAMPLES"]
fn png_tile_decodes_to_pinned_rgba() {
    let mut rgba = Vec::new();
    let image = codec::decode_png(
        &sample("data/screen/config/tex/fadebgm_no_c/0/00.png"),
        &mut rgba,
    )
    .unwrap();
    assert_eq!(
        (image.width, image.height, fnv1a(&rgba)),
        (256, 256, 0xafb8_fe09_1409_5fe1)
    );
}

#[test]
#[ignore = "needs extracted data4 files in CODEC_SAMPLES"]
fn vorbis_voice_and_bgm_decode_to_pinned_pcm() {
    let expected = [
        (
            "data/voice/ka/v_ka1001.ogg",
            44_100,
            1,
            74_429,
            0x4578_ae3d_2694_98ad,
        ),
        (
            "data/bgm/31.ogg",
            44_100,
            2,
            2 * 7_252_864,
            0x496c_ac35_941b_b255,
        ),
    ];
    let mut pcm = Vec::new();
    let found = expected.map(|(path, ..)| {
        pcm.clear();
        let format = codec::decode_vorbis(&sample(path), 44_100, |samples| {
            pcm.extend_from_slice(samples);
        })
        .unwrap();
        (
            path,
            format.rate,
            format.channels,
            pcm.len(),
            fnv1a(&pcm_bytes(&pcm)),
        )
    });
    assert_eq!(found, expected);
}

#[test]
#[ignore = "needs extracted data4 files in CODEC_SAMPLES"]
fn vorbis_streamed_in_chunks_matches_the_whole_file_decode() {
    // One stream for every file, restarted between them, so a reused decoder and a replaced one are both checked.
    let mut stream = codec::VorbisStream::new(44_100);
    for path in [
        "data/voice/ka/v_ka1001.ogg",
        "data/voice/ka/v_ka1001.ogg",
        "data/bgm/31.ogg",
        // 48 kHz, resampled, so the stream's last frames come from the resampler after the file's last packet.
        "data/voice/si/v_si0015.ogg",
        "data/voice/ka/v_ka1001.ogg",
    ] {
        let file = sample(path);
        let mut whole = Vec::new();
        let whole_format =
            codec::decode_vorbis(&file, 44_100, |samples| whole.extend_from_slice(samples))
                .unwrap();

        // A prime chunk size, so chunks end mid-page and mid-header.
        stream.restart();
        let mut streamed = Vec::new();
        for chunk in file.chunks(4_099) {
            stream.push(chunk);
            stream
                .decode(|samples| streamed.extend_from_slice(samples))
                .unwrap();
        }
        stream.finish();
        let ended = stream
            .decode(|samples| streamed.extend_from_slice(samples))
            .unwrap();

        assert!(ended, "{path}");
        assert_eq!(stream.format(), Some(whole_format), "{path}");
        assert_eq!(streamed.len(), whole.len(), "{path}");
        assert!(streamed == whole, "{path}: samples differ");
    }
}
