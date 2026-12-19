use gfx::{Blend, TextureId};
use scene::{Content, Layer, Scene, Tile, Tween};

fn corners(layer: Layer) -> [[f32; 2]; 4] {
    let scene = Scene {
        white: TextureId(0),
        layers: vec![layer],
        overlap: None,
    };
    scene.frame(0).passes[0].quads[0].corners
}

#[test]
fn a_negative_x_scale_mirrors_a_picture_about_its_offset() {
    let tile = Tile {
        texture: TextureId(1),
        x: 0,
        y: 0,
        width: 100,
        height: 50,
    };
    let corners = corners(Layer {
        content: Content::Picture(vec![tile]),
        scale: [-2.0, 1.0],
        offset: [300.0, 10.0],
        opacity: Tween::constant(1.0),
        blend: Blend::Alpha,
    });
    assert_eq!(
        corners,
        [[300.0, 10.0], [300.0, 60.0], [100.0, 10.0], [100.0, 60.0]]
    );
}

#[test]
fn a_fill_covers_only_its_rect() {
    let corners = corners(Layer {
        content: Content::Fill {
            colour: [255, 0, 0, 255],
            rect: [10.0, 20.0, 110.0, 70.0],
        },
        scale: [0.5; 2],
        offset: [4.0, 0.0],
        opacity: Tween::constant(1.0),
        blend: Blend::Alpha,
    });
    assert_eq!(
        corners,
        [[9.0, 10.0], [9.0, 35.0], [59.0, 10.0], [59.0, 35.0]]
    );
}
