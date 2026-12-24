use gfx::{Blend, Source, TextureId};
use scene::{Content, Layer, Scene, Tile, Tween};

fn corners(layer: Layer) -> [[f32; 2]; 4] {
    let scene = Scene {
        white: TextureId(0),
        layers: vec![layer],
        window: Vec::new(),
        overlap: None,
        effect: None,
        aspect: format::tf::Aspect::Wide,
        staged: 0,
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
        shown: [100, 50],
        border: 0,
    };
    let corners = corners(Layer {
        content: Content::Picture(vec![tile]),
        scale: [-2.0, 1.0],
        turn: 0.0,
        offset: [300.0, 10.0],
        opacity: Tween::constant(1.0),
        blend: Blend::Alpha,
        filter: None,
        standard: None,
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
        turn: 0.0,
        offset: [4.0, 0.0],
        opacity: Tween::constant(1.0),
        blend: Blend::Alpha,
        filter: None,
        standard: None,
    });
    assert_eq!(
        corners,
        [[9.0, 10.0], [9.0, 35.0], [59.0, 10.0], [59.0, 35.0]]
    );
}

#[test]
fn a_padded_edge_tile_draws_only_over_its_picture() {
    let at = [256, 0];
    let tile = Tile {
        texture: TextureId(1),
        x: at[0],
        y: at[1],
        width: 256,
        height: 256,
        shown: scene::shown(at, [256, 256], [408, 64]),
        border: 0,
    };
    let scene = Scene {
        white: TextureId(0),
        layers: vec![Layer {
            content: Content::Picture(vec![tile]),
            scale: [1.0; 2],
            turn: 0.0,
            offset: [0.0; 2],
            opacity: Tween::constant(1.0),
            blend: Blend::Alpha,
            filter: None,
            standard: None,
        }],
        window: Vec::new(),
        overlap: None,
        effect: None,
        aspect: format::tf::Aspect::Wide,
        staged: 0,
    };
    let quad = &scene.frame(0).passes[0].quads[0];
    assert_eq!(
        quad.corners,
        [[256.0, 0.0], [256.0, 64.0], [408.0, 0.0], [408.0, 64.0]]
    );
    assert_eq!(quad.uv, [0.0, 0.0, 152.0 / 256.0, 0.25]);
}

#[test]
fn a_layer_under_one_alpha_step_draws_nothing() {
    let quads = |opacity: f32| {
        let scene = Scene {
            white: TextureId(0),
            layers: vec![Layer {
                content: Content::Fill {
                    colour: [255, 255, 255, 255],
                    rect: [0.0, 0.0, 10.0, 10.0],
                },
                scale: [1.0; 2],
                turn: 0.0,
                offset: [0.0; 2],
                opacity: Tween::constant(opacity),
                blend: Blend::Alpha,
                filter: None,
                standard: None,
            }],
            window: Vec::new(),
            overlap: None,
            effect: None,
            aspect: format::tf::Aspect::Wide,
            staged: 0,
        };
        scene.frame(0).passes[0].quads.len()
    };
    assert_eq!(quads(0.0036), 0, "the logo's first alpha the PC skips");
    assert_eq!(quads(0.00427), 1, "the logo's last alpha the PC draws");
    assert_eq!(quads(0.01), 1, "initItem's hidden alpha");
}

#[test]
fn alpha_is_truncated_to_the_byte_the_pc_draws() {
    let tile = Tile {
        texture: TextureId(1),
        x: 0,
        y: 0,
        width: 100,
        height: 50,
        shown: [100, 50],
        border: 0,
    };
    let scene = Scene {
        white: TextureId(0),
        layers: vec![Layer {
            content: Content::Picture(vec![tile]),
            scale: [1.0; 2],
            turn: 0.0,
            offset: [0.0; 2],
            opacity: Tween::constant(0.01),
            blend: Blend::Alpha,
            filter: None,
            standard: None,
        }],
        window: Vec::new(),
        overlap: None,
        effect: None,
        aspect: format::tf::Aspect::Wide,
        staged: 0,
    };
    let alpha = scene.frame(0).passes[0].quads[0].colour[3];
    assert!(alpha.mul_add(255.0, -2.0).abs() < 1e-4, "{alpha}");
}

/// A picture with a hole draws each tile's parts around it, each with the texels that lay there.
#[test]
fn a_holed_picture_draws_nothing_inside_its_hole() {
    let tile = |texture, x| Tile {
        texture: TextureId(texture),
        x,
        y: 0,
        width: 100,
        height: 100,
        shown: [100, 100],
        border: 0,
    };
    let scene = Scene {
        white: TextureId(0),
        layers: vec![Layer {
            content: Content::Holed {
                tiles: vec![tile(1, 0), tile(2, 100), tile(3, 200)],
                hole: [50.0, 25.0, 150.0, 75.0],
            },
            scale: [1.0; 2],
            turn: 0.0,
            offset: [0.0; 2],
            opacity: Tween::constant(1.0),
            blend: Blend::Alpha,
            filter: None,
            standard: None,
        }],
        window: Vec::new(),
        overlap: None,
        effect: None,
        aspect: format::tf::Aspect::Wide,
        staged: 0,
    };
    let frame = scene.frame(0);
    let quads = frame.passes[0].quads.iter();
    let parts: Vec<_> = quads
        .map(|quad| {
            let [[left, top], .., [right, bottom]] = quad.corners;
            let Source::Texture(texture) = quad.source else {
                panic!("a picture samples its textures")
            };
            (texture.0, [left, top, right, bottom], quad.uv)
        })
        .collect();
    assert_eq!(
        parts,
        [
            (1, [0.0, 0.0, 100.0, 25.0], [0.0, 0.0, 1.0, 0.25]),
            (1, [0.0, 75.0, 100.0, 100.0], [0.0, 0.75, 1.0, 1.0]),
            (1, [0.0, 25.0, 50.0, 75.0], [0.0, 0.25, 0.5, 0.75]),
            (2, [100.0, 0.0, 200.0, 25.0], [0.0, 0.0, 1.0, 0.25]),
            (2, [100.0, 75.0, 200.0, 100.0], [0.0, 0.75, 1.0, 1.0]),
            (2, [150.0, 25.0, 200.0, 75.0], [0.5, 0.25, 1.0, 0.75]),
            (3, [200.0, 0.0, 300.0, 100.0], [0.0, 0.0, 1.0, 1.0]),
        ]
    );
}

/// A part of a picture draws the texels inside it alone, across the tiles it covers.
#[test]
fn a_part_of_a_picture_draws_nothing_outside_it() {
    let tile = |texture, x| Tile {
        texture: TextureId(texture),
        x,
        y: 0,
        width: 100,
        height: 100,
        shown: [100, 100],
        border: 0,
    };
    let scene = Scene {
        white: TextureId(0),
        layers: vec![Layer {
            content: Content::Part {
                tiles: vec![tile(1, 0), tile(2, 100), tile(3, 200)],
                part: [50.0, 25.0, 150.0, 75.0],
            },
            scale: [1.0; 2],
            turn: 0.0,
            offset: [0.0; 2],
            opacity: Tween::constant(1.0),
            blend: Blend::Alpha,
            filter: None,
            standard: None,
        }],
        window: Vec::new(),
        overlap: None,
        effect: None,
        aspect: format::tf::Aspect::Wide,
        staged: 0,
    };
    let frame = scene.frame(0);
    let parts: Vec<_> = frame.passes[0]
        .quads
        .iter()
        .map(|quad| (quad.source, quad.corners[0], quad.uv))
        .collect();
    assert_eq!(
        parts,
        [
            (
                Source::Texture(TextureId(1)),
                [50.0, 25.0],
                [0.5, 0.25, 1.0, 0.75]
            ),
            (
                Source::Texture(TextureId(2)),
                [100.0, 25.0],
                [0.0, 0.25, 0.5, 0.75]
            ),
        ]
    );
}
