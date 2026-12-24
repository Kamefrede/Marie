//! A `<cg wipe='shade'>` over two made-up full-screen pictures.
//!
//! The Vita's shade programs are drawn and compared with the desktop's without game data. The old picture is a fine checker under a colour ramp, which a blur step
//! moves the most; the new one is a coarse ramp. The capture is taken at 0 and the overlap runs 1 s.

use gfx::{Blend, CaptureSlot, HEIGHT, Renderer, WIDTH};
use scene::{Content, Layer, Micros, Scene, Tile, Tween};

const DURATION: Micros = 1_000_000;
/// The last frame the overlap still draws: frame 30 is at its end.
pub const LAST_FRAME: u32 = 29;

/// The time of frame `frame`, at 30 per second.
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

/// Uploads both pictures and schedules the shade from the old to the new.
///
/// # Errors
/// A texture the renderer refuses.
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
