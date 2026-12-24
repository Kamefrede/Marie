//! Generated scenes that time the GPU cost of a character crossfade and of a filtered picture (rows 17 and 82).
//!
//! The pictures are generated at the size they show on the display, so each texel is sampled about once, as a
//! scene drawn from a DZI level near the display's scale is: a 960x720 background (the 1600x1200 picture area at 0.6,
//! centred on the 540 px area as `replay` places it) and 480x720 characters, opaque inside an ellipse and transparent
//! around it, in 256-texel tiles. Real pictures differ in content, not in the pixels each pass covers.

use std::fmt::Display;

use gfx::{CaptureSlot, Filter, Renderer};
use scene::{Content, Crossfade, Layer, Scene, Tile, Tween};

const PITCH: u32 = 256;
const BACKGROUND: [u32; 2] = [960, 720];
const CHARACTER: [u32; 2] = [480, 720];
const TOP: f32 = 2.0 - (720.0 - 540.0) / 2.0;
/// Left edges of the first, second and third character: the PC's l, c and r places, overlapping as theirs do.
const PLACES: [f32; 3] = [240.0, 0.0, 480.0];

/// What a `picture` step draws its background through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variant {
    Plain,
    Inv,
    Col,
}

impl Variant {
    /// # Errors
    /// When `name` is not `plain`, `inv` or `col`.
    pub fn parse(name: &str) -> Result<Self, String> {
        match name {
            "plain" => Ok(Self::Plain),
            "inv" => Ok(Self::Inv),
            "col" => Ok(Self::Col),
            _ => Err(format!("unknown picture variant {name}")),
        }
    }

    const fn filter(self) -> Option<Filter> {
        match self {
            Self::Plain => None,
            Self::Inv => Some(Filter::Inv { weight: 255 }),
            // A sepia-like tint at half weight: hue, lightness and saturation bytes as the PC stores them.
            Self::Col => Some(Filter::Col {
                weight: 128,
                hls: [20, 128, 100],
            }),
        }
    }
}

/// A full scene: the background, then `characters` (1 to 3) characters.
///
/// Each character is halfway through a picture crossfade when `fading`, else drawn still. The frame's display pass is the same either way; a fade adds one capture
/// pass per character.
///
/// # Errors
/// A texture the renderer refuses, or a character count outside 1 to 3.
pub fn characters<R: Renderer>(
    renderer: &mut R,
    characters: usize,
    fading: bool,
) -> Result<Scene, String>
where
    R::Error: Display,
{
    if !(1..=PLACES.len()).contains(&characters) {
        return Err(format!("{characters} characters; 1 to 3 fit"));
    }
    let mut scene = background(renderer, Variant::Plain)?;
    for (index, &left) in PLACES.iter().take(characters).enumerate() {
        let new = character(renderer, left, 2 * index + 1)?;
        if !fading {
            scene.layers.push(new);
            continue;
        }
        let old = character(renderer, left, 2 * index)?;
        let slot = u8::try_from(index).map_err(|error| error.to_string())?;
        scene.layers.push(Layer {
            content: Content::Crossfade(Crossfade {
                slot: CaptureSlot(slot),
                progress: Tween::constant(0.5),
                old: vec![old],
                new: vec![new],
                rule: None,
            }),
            ..still(Content::Picture(Vec::new()), [0.0, 0.0])
        });
    }
    Ok(scene)
}

/// The background alone, drawn through `variant`'s filter.
///
/// # Errors
/// A texture the renderer refuses.
pub fn background<R: Renderer>(renderer: &mut R, variant: Variant) -> Result<Scene, String>
where
    R::Error: Display,
{
    let white = upload(renderer, 8, 8, &[255; 8 * 8 * 4])?;
    let tiles = tiles(renderer, BACKGROUND, |x, y| {
        let [x, y] = [x, y].map(|value| u8::try_from(value % 256).unwrap_or(0));
        [x, y, x ^ y, 255]
    })?;
    let mut layer = still(Content::Picture(tiles), [0.0, TOP]);
    layer.filter = variant.filter();
    Ok(Scene {
        white,
        layers: vec![layer],
        window: Vec::new(),
        overlap: None,
        effect: None,
        aspect: format::tf::Aspect::Wide,
        staged: 0,
    })
}

fn character<R: Renderer>(renderer: &mut R, left: f32, seed: usize) -> Result<Layer, String>
where
    R::Error: Display,
{
    let [width, height] = CHARACTER.map(f64::from);
    let shade = u8::try_from(40 * seed % 256).unwrap_or(0);
    let tiles = tiles(renderer, CHARACTER, |x, y| {
        let dx = (f64::from(x) - width / 2.0) / (width / 2.0);
        let dy = (f64::from(y) - height / 2.0) / (height / 2.0);
        if dx.mul_add(dx, dy * dy) <= 1.0 {
            [shade, 255 - shade, 128, 255]
        } else {
            [0; 4]
        }
    })?;
    Ok(still(Content::Picture(tiles), [left, TOP]))
}

const fn still(content: Content, offset: [f32; 2]) -> Layer {
    Layer {
        content,
        scale: [1.0; 2],
        turn: 0.0,
        offset,
        opacity: Tween::constant(1.0),
        blend: gfx::Blend::Alpha,
        filter: None,
        standard: None,
    }
}

/// Uploads a `size` picture in `PITCH` tiles, each texel's RGBA from `texel(x, y)` in picture pixels.
fn tiles<R: Renderer>(
    renderer: &mut R,
    size: [u32; 2],
    texel: impl Fn(u32, u32) -> [u8; 4],
) -> Result<Vec<Tile>, String>
where
    R::Error: Display,
{
    let mut tiles = Vec::new();
    for y in (0..size[1]).step_by(PITCH as usize) {
        for x in (0..size[0]).step_by(PITCH as usize) {
            let [width, height] = [size[0] - x, size[1] - y].map(|left| left.min(PITCH));
            let rgba: Vec<u8> = (y..y + height)
                .flat_map(|row| (x..x + width).map(move |column| (column, row)))
                .flat_map(|(column, row)| texel(column, row))
                .collect();
            tiles.push(Tile {
                texture: upload(renderer, width, height, &rgba)?,
                x,
                y,
                width,
                height,
                shown: [width, height],
                border: 0,
            });
        }
    }
    Ok(tiles)
}

fn upload<R: Renderer>(
    renderer: &mut R,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> Result<gfx::TextureId, String>
where
    R::Error: Display,
{
    renderer
        .upload(width, height, rgba)
        .map_err(|error| error.to_string())
}
