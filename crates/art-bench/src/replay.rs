//! One scene change of the game, replayed on any [`gfx::Renderer`].

use std::fmt::Display;

use format::dzi::{self, Dzi};
use gfx::{CaptureSlot, Renderer};
use scene::{Content, Layer, Micros, Scene, Tween};

pub const PICTURE: &str = "data/picture/event/sora_red.dzi";
pub const MASK: &str = "data/picture/mask/mask7.png";
const LEVEL: usize = 0;
const PITCH: u32 = 256;
const SCALE: f32 = 0.5 * 1.2;
const TOP: f32 = 2.0 - (720.0 - 540.0) / 2.0;
const START_FRAME: u32 = 1;
const DURATION: Micros = 700_000;
pub const LAST_FRAME: u32 = 22;
const WHITE_SIDE: u32 = 8;

#[must_use]
pub fn frame_time(frame: u32) -> Micros {
    u64::from(frame) * 1_000_000 / 30
}

pub fn scene<R: Renderer>(
    renderer: &mut R,
    read: &dyn Fn(&str) -> Result<Vec<u8>, String>,
) -> Result<Scene, String>
where
    R::Error: Display,
{
    let mut upload = |width: u32, height: u32, rgba: &[u8]| {
        renderer
            .upload(width, height, rgba)
            .map_err(|error| error.to_string())
    };
    let white = upload(
        WHITE_SIDE,
        WHITE_SIDE,
        &[255; (WHITE_SIDE * WHITE_SIDE * 4) as usize],
    )?;
    let mask_file = read(MASK)?;
    let mask_png = codec::Png::read(&mask_file).map_err(|error| format!("{MASK}: {error}"))?;
    let size = [mask_png.image.width, mask_png.image.height];
    let [width, height] = size.map(|extent| extent + 1);
    let pitch = width as usize * 4;
    let mut rgba = vec![0; pitch * height as usize];
    mask_png
        .decode_into(&mut rgba, pitch)
        .map_err(|error| format!("{MASK}: {error}"))?;
    scene::pad_mask(&mut rgba, pitch, size);
    let mask = scene::Mask {
        texture: upload(width, height, &rgba)?,
        size,
        aspect: format::tf::Aspect::Wide,
    };

    let dzi_bytes = read(PICTURE)?;
    let dzi = Dzi::parse(&dzi_bytes).map_err(|error| format!("{PICTURE}: {error}"))?;
    let level = dzi
        .levels
        .get(LEVEL)
        .ok_or_else(|| format!("{PICTURE} has no level {LEVEL}"))?;
    let mut failure = None;
    let tiles = scene::picture(level, PITCH, |name| {
        let decoded = tile(read, &dzi::tile_stem(PICTURE, name), &mut rgba)
            .and_then(|(width, height)| Ok((upload(width, height, &rgba)?, width, height)));
        decoded.map_err(|error| failure = Some(error)).ok()
    })
    .map_err(|name| failure.unwrap_or_else(|| format!("tile {name}")))?;

    let mut scene = Scene {
        white,
        layers: vec![Layer {
            content: Content::fill([0, 0, 0, 255]),
            scale: [1.0; 2],
            turn: 0.0,
            offset: [0.0, 0.0],
            opacity: Tween::constant(1.0),
            blend: gfx::Blend::Alpha,
            filter: None,
            standard: None,
        }],
        window: Vec::new(),
        overlap: None,
        effect: None,
        aspect: format::tf::Aspect::Wide,
        staged: 0,
    };
    scene.begin_overlap(
        frame_time(START_FRAME),
        frame_time(START_FRAME),
        DURATION,
        CaptureSlot(0),
        Some(mask),
    );
    scene.layers.push(Layer {
        content: Content::Picture(tiles),
        scale: [SCALE; 2],
        turn: 0.0,
        offset: [0.0, TOP],
        opacity: Tween::constant(1.0),
        blend: gfx::Blend::Alpha,
        filter: None,
        standard: None,
    });
    Ok(scene)
}

fn tile(
    read: &dyn Fn(&str) -> Result<Vec<u8>, String>,
    stem: &str,
    rgba: &mut Vec<u8>,
) -> Result<(u32, u32), String> {
    let image = if let Ok(file) = read(&format!("{stem}.webp")) {
        codec::decode_webp(&file, rgba)
    } else {
        codec::decode_png(&read(&format!("{stem}.png"))?, rgba)
    }
    .map_err(|error| format!("{stem}: {error}"))?;
    Ok((image.width, image.height))
}

/// A hash of the draw list's `Debug` text (64-bit FNV-1a), so two platforms can show they drew the same list.
#[must_use]
pub fn list_hash(list: &gfx::DrawList) -> u64 {
    format!("{list:?}")
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        })
}
