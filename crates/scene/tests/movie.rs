//! A `<cg>` movie: one texture drawn like a one-tile picture, its frame counted at 30 a second from the layer's start,
//! and still counted while an overlap fades it out as the old picture.

use gfx::{CaptureSlot, Source, TextureId};
use scene::{Content, Layer, Scene, Tile, Tween};

const FRAME: u64 = 1_000_000 / 30;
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
            },
            start: 0,
            first: 0,
            length: 60 * FRAME,
            once: false,
        },
        scale: [1.2; 2],
        offset: [0.0, -88.0],
        opacity: Tween::constant(1.0),
        blend: gfx::Blend::Alpha,
    };
    layer.start_movie(start);
    layer
}

#[test]
fn counts_frames_from_the_layer_start_and_draws_one_quad() {
    let scene = Scene {
        white: TextureId(0),
        layers: vec![movie(100 * FRAME)],
        overlap: None,
    };
    assert_eq!(scene.movie_frames(99 * FRAME), vec![(MOVIE, 1, false)]);
    assert_eq!(scene.movie_frames(100 * FRAME), vec![(MOVIE, 1, false)]);
    assert_eq!(scene.movie_frames(150 * FRAME), vec![(MOVIE, 50, false)]);
    let list = scene.frame(150 * FRAME);
    assert_eq!(list.passes[0].quads.len(), 1);
    assert_eq!(list.passes[0].quads[0].source, Source::Texture(MOVIE));
}

#[test]
fn keeps_counting_while_an_overlap_replaces_it() {
    let mut scene = Scene {
        white: TextureId(0),
        layers: vec![movie(0)],
        overlap: None,
    };
    scene.begin_overlap(30 * FRAME, 30 * FRAME, CaptureSlot(0), None);
    assert_eq!(scene.movie_frames(40 * FRAME), vec![(MOVIE, 41, false)]);
}

#[test]
fn a_movie_played_once_holds_its_last_frame_from_its_end() {
    let mut layer = movie(100 * FRAME);
    layer.play_once();
    assert_eq!(layer.movie_end(), Some(160 * FRAME));
    let mut scene = Scene {
        white: TextureId(0),
        layers: vec![layer],
        overlap: None,
    };
    assert_eq!(scene.movie_frames(159 * FRAME), vec![(MOVIE, 59, true)]);
    assert_eq!(scene.movie_frames(200 * FRAME), vec![(MOVIE, 59, true)]);

    scene.layers[0].end_movie(120 * FRAME);
    assert_eq!(scene.layers[0].movie_end(), Some(120 * FRAME));
    assert_eq!(scene.movie_frames(200 * FRAME), vec![(MOVIE, 20, true)]);
}

/// The PC's frame at each draw (row 66): it uploads frame k + 1 when its clock reaches frame k's whole-millisecond
/// time, so a frame shows one period early. `mv_01e`'s upload times are 3, 36, 70 and 103 ms; `mv_11`'s start at 0.
#[test]
fn shows_each_frame_from_the_time_of_the_frame_before_as_the_pc_does() {
    let frames = |times: &[u64], first| -> Vec<u64> {
        times
            .iter()
            .map(|&us| scene::movie_frame(us, first))
            .collect()
    };
    let mv_01e = [
        0, 2_900, 3_000, 35_900, 36_000, 69_900, 70_000, 102_900, 103_000, 136_000,
    ];
    assert_eq!(frames(&mv_01e, 3_000), [0, 0, 1, 1, 2, 2, 3, 3, 4, 5]);
    let mv_11 = [0, 32_900, 33_000, 66_900, 67_000, 100_000];
    assert_eq!(frames(&mv_11, 0), [1, 1, 2, 2, 3, 4]);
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

/// Row 66: on `mv_01e` (8,280 packets on the rounded 30 a second grid from 3 ms) the packet rule shows what the grid
/// rule showed at every millisecond, which matched the PC on every draw but its decode delay.
#[test]
fn mv_01e_packet_times_show_what_the_grid_showed() {
    let (length, times) = packets("mv_01e");
    assert_eq!(times.len(), 8_280);
    for us in (0..times[times.len() - 1]).step_by(1_000) {
        assert_eq!(
            scene::movie_packet(&times, length, us),
            scene::movie_frame(us, 3_000),
            "at {us} us"
        );
    }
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
        assert_eq!(scene::movie_packet(&times, length, us), pc, "at {us} us");
    }
    let shown = |us| scene::movie_packet(&times, length, us);
    assert_eq!([shown(0), shown(66_999), shown(67_000)], [1, 1, 2]);
    assert_eq!(
        [shown(6_000_000), shown(6_033_000), shown(6_100_000)],
        [180, 181, 182]
    );
}
