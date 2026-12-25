//! A `<cg>` movie: one texture drawn like a one-tile picture, its clock running from the layer's start, and still
//! running while an overlap fades it out as the old picture.

use gfx::{CaptureSlot, Source, TextureId};
use scene::{Content, Layer, Scene, Tile, Tween};

const FRAME: u64 = 1_000_000 / 30;
/// How far a movie's clock runs ahead for packet times rounded to the ms.
const HALF_MS: u64 = 500;
const MOVIE: TextureId = TextureId(4);

const fn movie(start: u64) -> Layer {
    let mut layer = Layer {
        content: Content::Movie {
            tile: Tile {
                texture: MOVIE,
                x: 0,
                y: 0,
                width: 800,
                height: 600,
                shown: [800, 600],
                border: 0,
            },
            start: 0,
            length: 60 * FRAME,
            once: false,
        },
        scale: [1.2; 2],
        turn: 0.0,
        offset: [0.0, -88.0],
        opacity: Tween::constant(1.0),
        blend: gfx::Blend::Alpha,
        filter: None,
        standard: None,
    };
    layer.start_movie(start);
    layer
}

#[test]
fn runs_its_clock_from_the_layer_start_and_draws_one_quad() {
    let scene = Scene {
        white: TextureId(0),
        layers: vec![movie(100 * FRAME)],
        window: Vec::new(),
        overlap: None,
        effect: None,
        aspect: format::tf::Aspect::Wide,
        staged: 0,
    };
    assert_eq!(
        scene.movie_clocks(99 * FRAME),
        vec![(MOVIE, HALF_MS, false)]
    );
    assert_eq!(
        scene.movie_clocks(100 * FRAME),
        vec![(MOVIE, HALF_MS, false)]
    );
    assert_eq!(
        scene.movie_clocks(150 * FRAME),
        vec![(MOVIE, 50 * FRAME + HALF_MS, false)]
    );
    let list = scene.frame(150 * FRAME);
    assert_eq!(list.passes[0].quads.len(), 1);
    assert_eq!(list.passes[0].quads[0].source, Source::Texture(MOVIE));
}

#[test]
fn keeps_counting_while_an_overlap_replaces_it() {
    let mut scene = Scene {
        white: TextureId(0),
        layers: vec![movie(0)],
        window: Vec::new(),
        overlap: None,
        effect: None,
        aspect: format::tf::Aspect::Wide,
        staged: 0,
    };
    scene.begin_overlap(30 * FRAME, 30 * FRAME, 30 * FRAME, CaptureSlot(0), None);
    assert_eq!(
        scene.movie_clocks(40 * FRAME),
        vec![(MOVIE, 40 * FRAME + HALF_MS, false)]
    );
}

#[test]
fn a_movie_played_once_stops_its_clock_a_period_before_its_end() {
    let mut layer = movie(100 * FRAME);
    layer.play_once();
    assert_eq!(layer.movie_end(), Some(160 * FRAME));
    let mut scene = Scene {
        white: TextureId(0),
        layers: vec![layer],
        window: Vec::new(),
        overlap: None,
        effect: None,
        aspect: format::tf::Aspect::Wide,
        staged: 0,
    };
    let held = 59 * FRAME - 1;
    assert_eq!(
        scene.movie_clocks(158 * FRAME),
        vec![(MOVIE, 58 * FRAME + HALF_MS, true)]
    );
    assert_eq!(scene.movie_clocks(159 * FRAME), vec![(MOVIE, held, true)]);
    assert_eq!(scene.movie_clocks(200 * FRAME), vec![(MOVIE, held, true)]);

    scene.layers[0].end_movie(120 * FRAME);
    assert_eq!(scene.layers[0].movie_end(), Some(120 * FRAME));
    assert_eq!(
        scene.movie_clocks(200 * FRAME),
        vec![(MOVIE, 19 * FRAME - 1, true)]
    );
}

/// `mv_03` started on a frame whose time rounds down, and each third packet's time rounds up: one picture in three was
/// passed over (Vita, 2026-12-25).
#[test]
fn each_packet_of_a_30_fps_film_is_due_on_a_frame_of_its_own_whatever_frame_it_starts_on() {
    let frame_time = |frame: u64| frame * 1_000_000 / 30;
    let exact: Vec<u64> = (0..180).map(|k| (k * 1_000_000 + 15) / 30).collect();
    let rounded: Vec<u64> = (0..180).map(|k| (k * 1_000 + 15) / 30 * 1_000).collect();
    for packets in [exact, rounded] {
        for start in 100..103 {
            let mut scene = Scene {
                white: TextureId(0),
                layers: vec![movie(frame_time(start))],
                window: Vec::new(),
                overlap: None,
                effect: None,
                aspect: format::tf::Aspect::Wide,
                staged: 0,
            };
            scene.layers[0].play_once();
            let due = (0..60).map(|frame| {
                let (_, clock, once) = scene.movie_clocks(frame_time(start + frame))[0];
                scene::movie_packet(&packets, 6_000_000, clock, once)
            });
            // The film of `movie` lasts 60 frames, and its clock stops one before the end.
            let expected = (1..60).chain([59]);
            assert!(due.eq(expected), "from frame {start}");
        }
    }
}

/// A movie's packet table from `tests/packets`: its duration and its packet times, in us.
fn packets(name: &str) -> (u64, Vec<u64>) {
    let path = format!("{}/tests/packets/{name}.txt", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(path).unwrap();
    let mut ms = text
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| line.parse::<u64>().unwrap() * 1000);
    let length = ms.next().unwrap();
    (length, ms.collect())
}

/// Row 66: on `mv_01e` (8,280 packets on the rounded 30 a second grid from 3 ms) each packet shows from the time of
/// the one before, as the PC's uploads at 3, 36, 70 and 103 ms showed; played once, it holds its last packet.
#[test]
fn mv_01e_shows_each_packet_from_the_time_of_the_one_before() {
    let (length, times) = packets("mv_01e");
    assert_eq!(times.len(), 8_280);
    let shown = |us| scene::movie_packet(&times, length, us, true);
    let draws = [
        0, 2_900, 3_000, 35_900, 36_000, 69_900, 70_000, 102_900, 103_000, 136_000,
    ];
    assert_eq!(draws.map(shown), [0, 0, 1, 1, 2, 2, 3, 3, 4, 5]);
    assert_eq!(shown(length - 1_000_000 / 30 - 1), 8_279);
    assert_eq!(shown(10 * length), 8_279);
}

/// Row 66: `mv_11` (180 packets, an empty 33 ms slot, 6,033 ms long) shows what the PC's never-restarting stream shows:
/// packet j of loop n at n x 6,033 ms + its time, each from the time of the one before.
#[test]
fn mv_11_loops_on_its_own_packet_times_as_the_pc_does() {
    let (length, times) = packets("mv_11");
    assert_eq!((length, times.len()), (6_033_000, 180));
    let stream: Vec<u64> = (0..3)
        .flat_map(|loop_| times.iter().map(move |time| loop_ * length + time))
        .collect();
    for us in (0..2 * length).step_by(500) {
        let pc = stream.partition_point(|&time| time <= us) as u64;
        assert_eq!(
            scene::movie_packet(&times, length, us, false),
            pc,
            "at {us} us"
        );
    }
    let shown = |us| scene::movie_packet(&times, length, us, false);
    assert_eq!([shown(0), shown(66_999), shown(67_000)], [1, 1, 2]);
    assert_eq!(
        [shown(6_000_000), shown(6_033_000), shown(6_100_000)],
        [180, 181, 182]
    );
}

/// Row 98: a frame stamped behind the shown packet counts a new loop only when it falls back by more than half the
/// file; one packet early stays in the loop, so the picture does not stall a round.
#[test]
fn mv_11_counts_a_loop_only_on_a_fall_back_past_half_the_file() {
    let (_, times) = packets("mv_11");
    let count = times.len() as u64;
    let at = |packet: usize| times[packet];
    assert_eq!(scene::movie_shown(&times, 10, at(11)), 11);
    assert_eq!(scene::movie_shown(&times, 10, at(9)), 9);
    assert_eq!(scene::movie_shown(&times, count + 10, at(9)), count + 9);
    assert_eq!(scene::movie_shown(&times, count - 1, at(0)), count);
    assert_eq!(
        scene::movie_shown(&times, 2 * count - 2, at(1)),
        2 * count + 1
    );
    assert_eq!(scene::movie_shown(&times, 100, at(0)), count);
    assert_eq!(scene::movie_shown(&times, 80, at(0)), 0);
}

/// A player handing out `mv_11`'s packets in order, up to `ahead` packets past the last the layer's clock has reached
/// (negative: behind it), and the last one again after that, as the emulator does. Plays `frames` engine frames from a
/// first take that `stalls`, and gives the second takes that came back with no new packet (each a GPU wait for
/// nothing) and the frames that end behind the clock.
fn play(ahead: isize, stalls: bool, frames: u64) -> (u32, u64) {
    let (length, times) = packets("mv_11");
    let (mut shown, mut empty_gap, mut next) = (0, 0, 1);
    let (mut waits, mut behind) = (0, 0);
    for frame in 0..frames {
        let clock = frame * FRAME;
        let count = scene::movie_packet(&times, length, clock, false);
        scene::take_movie_frames::<()>(&times, count, &mut shown, &mut empty_gap, 0, |second| {
            let reached = times.partition_point(|&time| time <= clock);
            let new = !(stalls && frame == 0) && next < reached.saturating_add_signed(ahead);
            next += usize::from(new);
            waits += u32::from(second && !new);
            Ok(Some(times[next - 1]))
        })
        .unwrap();
        behind += u64::from(count > shown);
    }
    (waits, behind)
}

/// Row 98: a level player never has the packet one ahead, so after one empty second take no frame waits for the GPU
/// again while the picture trails by one packet; nor does one whose clock lags a few packets, as `mv_11`'s in the emulator.
/// A player a packet ahead whose first take stalls, as `mv_03`'s from a late save, still catches up with a second take.
#[test]
fn an_empty_second_take_is_tried_again_only_one_packet_further_behind() {
    assert_eq!(play(0, true, 150).0, 1);
    assert_eq!(play(0, false, 150), (1, 150));
    let (waits, behind) = play(-3, false, 150);
    assert_eq!(behind, 150);
    assert!(waits <= 3, "{waits} waits");
    assert_eq!(play(1, true, 150), (0, 1));
}

/// The pictures shown of a film whose player hands out two packets every second frame, as the Vita's does for one with no
/// sound track.
fn shown_of_pairs(trail: u64) -> usize {
    let (_, times) = packets("mv_01e");
    let (mut shown, mut empty_gap, mut next) = (0, 0, 1);
    let mut pictures = std::collections::BTreeSet::new();
    for frame in 1..=100 {
        let handed_out = frame / 2 * 2;
        scene::take_movie_frames::<()>(&times, frame, &mut shown, &mut empty_gap, trail, |_| {
            if next > handed_out {
                return Ok(None);
            }
            let packet = usize::try_from(next).unwrap();
            next += 1;
            Ok(Some(times[packet]))
        })
        .unwrap();
        pictures.insert(shown);
    }
    pictures.len()
}

#[test]
fn a_film_with_no_sound_shows_every_picture_its_player_hands_out_in_pairs() {
    assert_eq!(shown_of_pairs(0), 51);
    assert_eq!(shown_of_pairs(1), 100);
}

/// A short looping movie's frame at each 30 fps engine frame across its loop's seam: packet times of the installed
/// `mv_54` (a 67 ms first step, then 33 ms in whole ms; 49 packets, 1,666 ms long). The frame after the last is frame
/// 0 of the next loop, and the frames file has one frame per packet, so no frame repeats or vanishes at the seam
/// beyond the PC's own rule within a loop.
#[test]
fn a_short_movies_frame_wraps_to_frame_0_at_the_loops_seam() {
    let mut times = vec![0];
    times.extend((2..50u64).map(|n| (n * 100_000 / 3 + 500) / 1000 * 1000));
    assert_eq!(times[..5], [0, 67_000, 100_000, 133_000, 167_000]);
    let length = 1_666_000;
    let frame_at = |elapsed| scene::movie_packet_index(&times, length, elapsed, false);
    assert_eq!(frame_at(0), 1);
    assert_eq!(frame_at(length - 1), 0);
    assert_eq!(frame_at(length), 1);
    assert_eq!(frame_at(length + 67_000), 2);
    let shown: Vec<usize> = (45..55u64)
        .map(|frame| frame_at(frame * 1_000_000 / 30))
        .collect();
    // 46 twice and no 47 are the PC's rule on whole-ms times against a 33,333 us frame, within the loop.
    assert_eq!(shown, [45, 46, 46, 48, 0, 1, 1, 2, 3, 4]);
    assert_eq!(
        scene::movie_packet_index(&times, length, 10 * length, true),
        48
    );
}

/// `mv_54`'s loop seams as the PC drew them (movies-4, a Wine trace from `ma_13_13_r2`): the drawn packet's time runs
/// on across loops, `k * 1,666 ms` plus the packet's own time, so a loop is the file's 1,666 ms with no drift over four
/// loops. Over the second seam it drew 1,567, 1,600, 1,633, then 3,332 (packet 0 of loop 2, 33 ms after the last
/// packet) and 3,399 (packet 1, 67 ms later); the fourth loop's packet 1 came at 6,731. Each drawn packet is the one
/// ours shows from the moment the clock reaches the packet before it, the PC's one-early upload.
#[test]
fn a_short_movies_seam_follows_the_pcs_drawn_packets() {
    let mut times = vec![0];
    times.extend((2..50u64).map(|n| (n * 100_000 / 3 + 500) / 1000 * 1000));
    let length = 1_666_000;
    let index_of = |time_ms: u64| {
        times
            .iter()
            .position(|&time| time == time_ms % 1_666 * 1000)
            .expect("a packet time")
    };
    let pc_drawn = [
        3_233, 3_266, 3_299, 3_332, 3_399, 3_432, 3_465, 4_965, 5_065, 6_731,
    ];
    for drawn in pc_drawn {
        let index = index_of(drawn);
        let loop_start = drawn / 1_666 * length;
        let previous = if index == 0 {
            loop_start - (length - times[times.len() - 1])
        } else {
            loop_start + times[index - 1]
        };
        assert_eq!(
            scene::movie_packet_index(&times, length, previous, false),
            index,
            "PC drew {drawn} ms"
        );
    }
}

/// Row 8: `mv_12` (24 packets, 833 ms), `mv_25` and `mv_54` (49 packets, 1,666 ms) all start 0, 67, 100 ms: no packet
/// at 33 ms. The PC's decode thread uploads packet 0, sleeps until its time, which has come, and uploads the 67 ms
/// packet at once (research/drawlist.md, "Movie upload"), so its first drawn packet is the 67 ms one in 3 of 3 runs
/// (reader-18, leftovers-19 i6), held until its clock reaches 67 ms. Ours shows it from clock 0, and again at each
/// loop's start.
#[test]
fn a_short_movie_draws_its_67_ms_packet_first_and_at_each_loops_start() {
    for (count, length) in [(24u64, 833_000), (49, 1_666_000)] {
        let mut times = vec![0];
        times.extend((2..=count).map(|n| (n * 100_000 / 3 + 500) / 1000 * 1000));
        assert_eq!(times[times.len() - 1], length - 33_000);
        let shown = |elapsed| times[scene::movie_packet_index(&times, length, elapsed, false)];
        for loop_start in [0, length, 5 * length] {
            assert_eq!(shown(loop_start), 67_000);
            assert_eq!(shown(loop_start + 66_999), 67_000, "held to its own time");
            assert_eq!(shown(loop_start + 67_000), 100_000);
        }
    }
}
