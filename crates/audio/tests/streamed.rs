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

/// The soak's run-0015: a skip started 13 effects within three grains, and the last one's channel opened with nothing in it.
#[test]
fn an_effect_started_after_many_in_one_grain_waits_for_room_and_never_runs_dry() {
    let tone = include_bytes!("../../codec/tests/fixtures/tone.ogg");
    let (mut feeder, mut mixer) = audio::mixer(RATE, Vec::new(), Volumes::FULL);
    let mut streamed = Streamed::new(Channel::Se, tone.len() as u64, true, RATE);
    let feed = |feeder: &mut audio::Feeder, streamed: &mut Streamed| {
        let fed = streamed
            .feed(feeder, 44_100, |offset| {
                Ok(Cow::Borrowed(&tone[usize::try_from(offset).unwrap()..]))
            })
            .unwrap();
        if fed == Fed::Queued {
            feeder.play(Channel::Se);
        }
        fed
    };
    let mut last = Fed::Queued;
    for _ in 0..3 {
        streamed.restart(tone.len() as u64, true);
        feeder.stop(Channel::Se);
        feeder.start(Channel::Se);
        last = feed(&mut feeder, &mut streamed);
    }
    assert_eq!(last, Fed::Full);
    let mut grain = vec![0; GRAIN * 2];
    mixer.mix(&mut grain);
    assert_eq!(feeder.underruns(), 0);
    assert_eq!(feed(&mut feeder, &mut streamed), Fed::Queued);
    mixer.mix(&mut grain);
    assert_eq!(grain[..], whole(tone)[..grain.len()], "from its start");
    assert_eq!(feeder.underruns(), 0);
}

/// Mixes a grain for every `cost` frames `streams` decode: a decoder `cost / GRAIN` times as fast as the sound plays.
/// Feeds as the Vita's audio thread does until each stream has a second queued.
fn fill_all(
    feeder: &mut audio::Feeder,
    mixer: &mut audio::Mixer,
    streams: &mut [(Streamed, bool)],
    cost: usize,
) {
    let tone = include_bytes!("../../codec/tests/fixtures/tone.ogg");
    let mut grain = vec![0; GRAIN * 2];
    let mut spent = 0;
    for (stream, _) in streams.iter() {
        feeder.start(stream.channel);
    }
    loop {
        let needs: Vec<_> = streams
            .iter()
            .map(|(stream, plays)| (stream.channel, *plays))
            .collect();
        let Some((index, target)) = audio::next_feed(feeder, needs) else {
            return;
        };
        let (stream, plays) = &mut streams[index];
        let before = feeder.queued(stream.channel);
        let fed = stream
            .feed(feeder, target, |offset| {
                Ok(Cow::Borrowed(&tone[usize::try_from(offset).unwrap()..]))
            })
            .unwrap();
        assert_eq!(fed, Fed::Queued);
        spent += feeder.queued(stream.channel) - before;
        feeder.play(stream.channel);
        *plays = true;
        while spent >= cost {
            spent -= cost;
            mixer.mix(&mut grain);
        }
    }
}

/// The Vita's run 06-skip-high: an effect opened with a tenth of a second queued beside a track and the track fading
/// under it, and ran dry while both were filled to their second.
#[test]
fn an_effect_never_runs_dry_while_two_tracks_fill() {
    let tone = include_bytes!("../../codec/tests/fixtures/tone.ogg");
    let (mut feeder, mut mixer) = audio::mixer(RATE, Vec::new(), Volumes::FULL);
    let mut streams = [Channel::Bgm, Channel::FadingBgm, Channel::Se]
        .map(|channel| (Streamed::new(channel, tone.len() as u64, true, RATE), false));
    fill_all(&mut feeder, &mut mixer, &mut streams, GRAIN * 5);
    assert_eq!(feeder.underruns(), 0);
    for (stream, _) in &streams {
        assert!(feeder.queued(stream.channel) >= RATE as usize, "a second");
    }
}

/// Run 09-long-skip, frame 2419 of its second pass: an effect took 5,120 frames to start right after a track had, and
/// the track, one step queued, ran dry for the last 320.
#[test]
fn a_track_just_started_outlasts_the_start_of_an_effect() {
    const START: usize = 5_120;
    let format = codec::Pcm {
        rate: RATE,
        channels: 1,
    };
    let (mut feeder, mut mixer) = audio::mixer(RATE, Vec::new(), Volumes::FULL);
    feeder.start(Channel::Bgm);
    feeder.push(Channel::Bgm, format, &[0; 4_800]).unwrap();
    feeder.play(Channel::Bgm);
    feeder.start(Channel::Se);
    let streams = [(Channel::Bgm, true), (Channel::Se, false)];
    while let Some((0, target)) = audio::next_feed(&feeder, streams) {
        let frames = target - feeder.queued(Channel::Bgm);
        feeder.push(Channel::Bgm, format, &vec![0; frames]).unwrap();
    }
    mixer.mix(&mut vec![0; START * 2]);
    assert_eq!(feeder.underruns(), 0);
}

/// A file that starts is fed before the playing ones are filled up, and after one that could run dry meanwhile.
#[test]
fn the_next_feed_goes_to_the_channel_that_needs_it_most() {
    let format = codec::Pcm {
        rate: RATE,
        channels: 1,
    };
    let (mut feeder, _mixer) = audio::mixer(RATE, Vec::new(), Volumes::FULL);
    let step = audio::feed_step(RATE);
    for (channel, frames) in [
        (Channel::Bgm, step * 5),
        (Channel::Voice, step / 2),
        (Channel::Se, 0),
    ] {
        feeder.start(channel);
        feeder.push(channel, format, &vec![0; frames]).unwrap();
    }
    let (music, voice, effect) = (
        (Channel::Bgm, true),
        (Channel::Voice, true),
        (Channel::Se, false),
    );
    let next = |streams: &[(Channel, bool)]| audio::next_feed(&feeder, streams.iter().copied());
    assert_eq!(next(&[music, effect, voice]), Some((2, step / 2 + step)));
    assert_eq!(next(&[music, effect]), Some((1, step)));
    assert_eq!(next(&[music]), Some((0, step * 6)));
    feeder
        .push(Channel::Bgm, format, &vec![0; step * 5])
        .unwrap();
    assert_eq!(
        audio::next_feed(&feeder, [music]),
        None,
        "it has its second"
    );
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
