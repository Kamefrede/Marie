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
    assert_eq!(scene.movie_frames(99 * FRAME), vec![(MOVIE, 0, false)]);
    assert_eq!(scene.movie_frames(100 * FRAME), vec![(MOVIE, 0, false)]);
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
    assert_eq!(scene.movie_frames(40 * FRAME), vec![(MOVIE, 40, false)]);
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
    assert_eq!(scene.movie_frames(200 * FRAME), vec![(MOVIE, 19, true)]);
}
