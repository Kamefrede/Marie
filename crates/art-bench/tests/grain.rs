//! The `grain` step's lanes on the desktop: every lane stays fed across the file's loop, so the step times steady
//! grains and not underruns.

use art_bench::grain::{Grains, Load};

const TONE: &[u8] = include_bytes!("../../codec/tests/fixtures/tone.ogg");

fn run(load: Load) -> u64 {
    let mut grains = Grains::new(TONE, load).expect("lanes start");
    let mut clock = 0;
    for _ in 0..400 {
        let cost = grains
            .grain(|| {
                clock += 1;
                clock
            })
            .expect("a grain");
        assert_eq!((cost.decode_us, cost.mix_us), (1, 1));
    }
    grains.underruns()
}

#[test]
fn one_music_lane_plays_through_its_loop_without_underruns() {
    assert_eq!(run(Load::Music), 0);
}

#[test]
fn two_music_lanes_a_voice_and_four_one_shots_play_without_underruns() {
    assert_eq!(run(Load::Full), 0);
}
