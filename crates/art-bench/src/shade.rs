//! A `<cg wipe='shade'>` over two generated pictures, so the shade is compared without game data.

use gfx::{Blend, CaptureSlot, HEIGHT, Renderer, WIDTH};
use scene::{Content, Layer, Micros, Scene, Tile, Tween};

const DURATION: Micros = 1_000_000;
pub const LAST_FRAME: u32 = 29;

#[must_use]
pub fn frame_time(frame: u32) -> Micros {
    u64::from(frame) * 1_000_000 / 30
}

fn pixels(texel: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
    (0..HEIGHT)
        .flat_map(|y| (0..WIDTH).map(move |x| (x, y)))
        .flat_map(|(x, y)| texel(x, y))
        .collect()
}

#[allow(clippy::cast_possible_truncation, reason = "each ramp stays below 256")]
const fn old_texel(x: u32, y: u32) -> [u8; 4] {
    let check = if (x / 3 + y / 3) % 2 == 0 { 0 } else { 96 };
    [
        (x * 159 / WIDTH + check) as u8,
        (y * 159 / HEIGHT + check) as u8,
        ((x + y) % 160 + check) as u8,
        255,
    ]
}

#[allow(clippy::cast_possible_truncation, reason = "each ramp stays below 256")]
const fn new_texel(x: u32, y: u32) -> [u8; 4] {
    [(y * 255 / HEIGHT) as u8, 64, (x * 255 / WIDTH) as u8, 255]
}

fn picture(texture: gfx::TextureId) -> Layer {
    Layer {
        content: Content::Picture(vec![Tile {
            texture,
            x: 0,
            y: 0,
            width: WIDTH,
            height: HEIGHT,
            shown: [WIDTH, HEIGHT],
            border: 0,
        }]),
        scale: [1.0; 2],
        turn: 0.0,
        offset: [0.0; 2],
        opacity: Tween::constant(1.0),
        blend: Blend::Alpha,
        filter: None,
        standard: None,
    }
}

pub fn scene<R: Renderer>(renderer: &mut R) -> Result<Scene, R::Error> {
    let white = renderer.upload(1, 1, &[255; 4])?;
    let old = renderer.upload(WIDTH, HEIGHT, &pixels(old_texel))?;
    let new = renderer.upload(WIDTH, HEIGHT, &pixels(new_texel))?;
    let mut scene = Scene {
        white,
        layers: vec![picture(old)],
        window: Vec::new(),
        overlap: None,
        effect: None,
        aspect: format::tf::Aspect::Wide,
        staged: 0,
    };
    scene.begin_shade(0, 0, DURATION, CaptureSlot(0), CaptureSlot(2));
    scene.layers = vec![picture(new)];
    Ok(scene)
}
