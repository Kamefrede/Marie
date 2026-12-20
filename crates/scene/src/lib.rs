//! The scene model, v0: layers of solid fills and tiled pictures, tweens over frame time, and the overlap transition.
//! [`Scene::frame`] builds the [`DrawList`] for one frame time; the same scene and time give the same list on every
//! platform.

pub mod probe;
pub mod screen;
pub mod text;

use format::dzi::Level;
use gfx::{
    Blend, CaptureSlot, DrawList, HEIGHT, Pass, Program, Quad, Rgba, Source, Target, TextureId,
    WIDTH,
};

/// Frame time in microseconds.
pub type Micros = u64;

/// How a tween's progress runs from 0 to 1 over its duration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ease {
    Linear,
    /// A `<layer>`'s `accel='-1'`: `sin(progress * pi/2)`, fast then slowing. Measured on the PC's `250_a` pan
    /// (tall-pc-2): within 2.4 page units of easeOutSine over 2 s, where linear misses by 68 and easeOutQuad by 19.
    OutSine,
    /// Tweener's default transition, `easeOutExpo`, in the caurina form the PC runs: `1 - 2^(-10 progress)`, scaled by
    /// 1.001 (each logged logo alpha solves to a whole-ms time only with it) until the end, which lands on `to`.
    OutExpo,
}

/// A tween: `from` until `start`, then `ease` to `to` over `duration`, then `to`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tween {
    pub start: Micros,
    pub duration: Micros,
    pub from: f32,
    pub to: f32,
    pub ease: Ease,
}

impl Tween {
    #[must_use]
    pub const fn constant(value: f32) -> Self {
        Self {
            start: 0,
            duration: 0,
            from: value,
            to: value,
            ease: Ease::Linear,
        }
    }

    #[must_use]
    pub fn at(&self, time: Micros) -> f32 {
        if time >= self.start + self.duration {
            return self.to;
        }
        if time <= self.start {
            return self.from;
        }
        let linear = to_f32(time - self.start) / to_f32(self.duration);
        let progress = match self.ease {
            Ease::Linear => linear,
            Ease::OutSine => (linear * core::f32::consts::FRAC_PI_2).sin(),
            Ease::OutExpo => 1.001 * (1.0 - (-10.0 * linear).exp2()),
        };
        (self.to - self.from).mul_add(progress, self.from)
    }
}

/// One tile of a picture: its texture, where it lies in the picture's pixels, and the part of it drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tile {
    pub texture: TextureId,
    pub x: u32,
    pub y: u32,
    /// The texture's size.
    pub width: u32,
    pub height: u32,
    /// The width and height drawn from the texture's top-left: less than its size where a tile padded to the DZI
    /// grid crosses the picture's edge, so the quad covers the image alone, as the PC's does.
    pub shown: [u32; 2],
}

/// What a layer draws.
#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    /// One colour over `rect` (left, top, right, bottom in layer units).
    Fill { colour: Rgba, rect: [f32; 4] },
    /// Tiles of one DZI level, in picture pixels.
    Picture(Vec<Tile>),
    /// A movie in one texture the platform rewrites each frame with the frame [`Scene::movie_frames`] names, counted
    /// at [`MOVIE_FPS`] from `start`; `first` is the first frame's time in the file. A movie `length` long loops, or
    /// plays `once` and holds its last frame.
    Movie {
        tile: Tile,
        start: Micros,
        first: Micros,
        length: Micros,
        once: bool,
    },
}

/// Every game movie runs at 30 frames a second (research/movie-backend.md, movie inventory).
pub const MOVIE_FPS: u64 = 30;

/// The movie frame the PC shows `elapsed` after a movie starts whose first frame is stamped `first`.
///
/// Its decode thread uploads frame k + 1 as soon as the clock reaches frame k's time, one period early (research/drawlist.md, "Movie
/// upload"), so it shows as many frames as have times at or before `elapsed`. Frame times are whole milliseconds on the
/// 30 a second grid from `first`, rounded to nearest (measured: 3, 36, 70, 103 ms for `mv_01e`).
#[must_use]
pub fn movie_frame(elapsed: Micros, first: Micros) -> u64 {
    if elapsed < first {
        return 0;
    }
    let since = elapsed - first;
    let time = |frame: u64| (frame * 2000 / MOVIE_FPS).div_ceil(2) * 1000;
    let mut frame = since * MOVIE_FPS / 1_000_000;
    if time(frame + 1) <= since {
        frame += 1;
    } else if time(frame) > since {
        frame -= 1;
    }
    frame + 1
}

/// The movie packet the PC shows `elapsed` after a movie starts, counted without restarting across loops.
///
/// The count names packet `count % packets.len()` of the file's `packets` (each packet's time, ascending), which loop
/// every `length`.
/// The PC's decoder uploads packet k + 1 as soon as its clock reaches packet k's time, one packet early, and loops on
/// the packets' own times, adding the file's duration per loop (research/drawlist.md, "Movie upload"; `mv_11` has a
/// 67 ms step, so no 30 a second grid fits it). So it shows as many packets as have times at or before `elapsed`.
#[must_use]
pub fn movie_packet(packets: &[Micros], length: Micros, elapsed: Micros) -> u64 {
    if length == 0 {
        return 0;
    }
    let loops = elapsed / length;
    let since = elapsed % length;
    let shown = packets.partition_point(|&time| time <= since);
    loops * packets.len() as u64 + shown as u64
}

impl Layer {
    /// The textures this layer draws from, none for a fill.
    #[must_use]
    pub fn tiles(&self) -> &[Tile] {
        match &self.content {
            Content::Picture(tiles) => tiles,
            Content::Movie { tile, .. } => core::slice::from_ref(tile),
            Content::Fill { .. } => &[],
        }
    }

    /// Starts a movie layer's clock at `time`; any other layer is unchanged.
    pub const fn start_movie(&mut self, time: Micros) {
        if let Content::Movie { start, .. } = &mut self.content {
            *start = time;
        }
    }

    /// Makes a movie layer play once from its start and hold its last frame; any other layer is unchanged.
    pub const fn play_once(&mut self) {
        if let Content::Movie { once, .. } = &mut self.content {
            *once = true;
        }
    }

    /// Ends a movie layer that plays once at `time`, holding the frame it shows then; any other layer is unchanged.
    pub const fn end_movie(&mut self, time: Micros) {
        if let Content::Movie { start, length, .. } = &mut self.content {
            *length = time.saturating_sub(*start);
        }
    }

    /// When a movie layer that plays once ends; `None` for any other layer.
    #[must_use]
    pub const fn movie_end(&self) -> Option<Micros> {
        match self.content {
            Content::Movie {
                start,
                length,
                once: true,
                ..
            } => Some(start + length),
            _ => None,
        }
    }
}

impl Content {
    /// The whole display in one colour.
    #[must_use]
    pub fn fill(colour: Rgba) -> Self {
        Self::Fill {
            colour,
            rect: [0.0, 0.0, to_f32(WIDTH.into()), to_f32(HEIGHT.into())],
        }
    }
}

/// A layer: its content placed by `scale` per axis, negative to mirror, then `offset` (display pixels), at `opacity`,
/// combined by `blend`.
#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    pub content: Content,
    pub scale: [f32; 2],
    pub offset: [f32; 2],
    pub opacity: Tween,
    /// [`Blend::Alpha`], or [`Blend::Screen`] for a screen's `Add` pictures.
    pub blend: Blend,
}

/// The overlap transition: the layers shown before it, captured once into `slot` on its first frame, drawn over the
/// new layers and faded out by `progress` through `mask`, or evenly without one.
///
/// The capture keeps the mask's red channel in its alpha, so the fade samples one texture.
#[derive(Clone, Debug, PartialEq)]
pub struct Overlap {
    pub slot: CaptureSlot,
    pub mask: Option<TextureId>,
    pub progress: Tween,
    pub old: Vec<Layer>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Scene {
    /// A white texture, tinted to draw [`Content::Fill`].
    pub white: TextureId,
    /// Bottom first.
    pub layers: Vec<Layer>,
    pub overlap: Option<Overlap>,
}

impl Scene {
    /// Schedules an overlap from `start` lasting `duration`: the current layers become the old picture, shown until
    /// `start`. The caller then sets the new layers.
    pub fn begin_overlap(
        &mut self,
        start: Micros,
        duration: Micros,
        slot: CaptureSlot,
        mask: Option<TextureId>,
    ) {
        self.overlap = Some(Overlap {
            slot,
            mask,
            progress: Tween {
                start,
                duration,
                from: 0.0,
                to: 1.0,
                ease: Ease::Linear,
            },
            old: core::mem::take(&mut self.layers),
        });
    }

    /// Each drawn movie's texture with the frame it shows at `time` ([`movie_frame`]), counted from its start without
    /// wrapping, and whether it plays once. A movie that plays once holds the
    /// frame shown just before one period before its end: the last frame, or for a skip the frame drawn a period earlier.
    #[must_use]
    pub fn movie_frames(&self, time: Micros) -> Vec<(TextureId, u64, bool)> {
        let old = self.overlap.iter().flat_map(|overlap| &overlap.old);
        self.layers
            .iter()
            .chain(old)
            .filter_map(|layer| match layer.content {
                Content::Movie {
                    tile,
                    start,
                    first,
                    length,
                    once,
                } => {
                    let shown = movie_frame(time.saturating_sub(start), first);
                    let last = movie_frame(length.saturating_sub(1_000_000 / MOVIE_FPS + 1), first);
                    let shown = if once { shown.min(last) } else { shown };
                    Some((tile.texture, shown, once))
                }
                Content::Fill { .. } | Content::Picture(_) => None,
            })
            .collect()
    }

    /// The draw list for frame time `time`.
    #[must_use]
    pub fn frame(&self, time: Micros) -> DrawList {
        let shown = |layers| Pass {
            target: Target::Display,
            clear: [0, 0, 0, 255],
            quads: layer_quads(layers, self.white, time),
        };
        let Some(overlap) = self
            .overlap
            .as_ref()
            .filter(|overlap| time < overlap.progress.start + overlap.progress.duration)
        else {
            return DrawList {
                passes: vec![shown(&self.layers)],
            };
        };
        if time < overlap.progress.start {
            return DrawList {
                passes: vec![shown(&overlap.old)],
            };
        }
        let mut display = shown(&self.layers);
        let full_screen = |source, program, blend, alpha| Quad {
            source,
            uv: [0.0, 0.0, 1.0, 1.0],
            corners: rect(0.0, 0.0, to_f32(WIDTH.into()), to_f32(HEIGHT.into())),
            colour: [1.0, 1.0, 1.0, alpha],
            program,
            blend,
        };
        let mut passes = Vec::with_capacity(2);
        if time == overlap.progress.start {
            let mut quads = layer_quads(&overlap.old, self.white, time);
            quads.extend(overlap.mask.map(|mask| {
                full_screen(
                    Source::Texture(mask),
                    Program::RedAsAlpha,
                    Blend::ReplaceAlpha,
                    1.0,
                )
            }));
            passes.push(Pass {
                target: Target::Capture(overlap.slot),
                clear: [0, 0, 0, 255],
                quads,
            });
        }
        let progress = overlap.progress.at(time);
        let (program, alpha) = match overlap.mask {
            Some(_) => (Program::Mask { progress }, 1.0),
            None => (Program::Texture, 1.0 - progress),
        };
        display.quads.push(full_screen(
            Source::Capture(overlap.slot),
            program,
            Blend::Alpha,
            alpha,
        ));
        passes.push(display);
        DrawList { passes }
    }
}

/// [`Tile::shown`] for a `size` tile at `at` in a `picture`-sized picture: the tile clipped to the picture.
#[must_use]
pub fn shown(at: [u32; 2], size: [u32; 2], picture: [u32; 2]) -> [u32; 2] {
    [0, 1].map(|axis| size[axis].min(picture[axis].saturating_sub(at[axis])))
}

/// The tiles of a DZI level as laid out on its `pitch`-pixel grid. `texture` gives a named tile's texture and its
/// decoded width and height; an unnamed tile is transparent and has none.
///
/// # Errors
/// The first tile name `texture` does not know.
pub fn picture<'a>(
    level: &Level<'a>,
    pitch: u32,
    mut texture: impl FnMut(&'a str) -> Option<(TextureId, u32, u32)>,
) -> Result<Vec<Tile>, &'a str> {
    let mut tiles = Vec::new();
    for (cell, name) in (0..).zip(&level.tiles) {
        let Some(name) = *name else {
            continue;
        };
        let (texture, width, height) = texture(name).ok_or(name)?;
        tiles.push(Tile {
            texture,
            x: cell % level.cols * pitch,
            y: cell / level.cols * pitch,
            width,
            height,
            shown: [width, height],
        });
    }
    Ok(tiles)
}

fn layer_quads(layers: &[Layer], white: TextureId, time: Micros) -> Vec<Quad> {
    let mut quads = Vec::new();
    for layer in layers {
        let opacity = layer.opacity.at(time);
        // The PC draws no window whose alpha is under one 8-bit step: its faded-out logo's last frame drawn is at
        // 0.00427, the next (about 0.0036) is not, and no draw in drawlist-3/4/5's PC runs is under 1/255.
        if opacity * 255.0 < 1.0 {
            continue;
        }
        let quad = |source, uv, corners, colour: [f32; 4]| Quad {
            source,
            uv,
            corners,
            colour,
            program: match layer.blend {
                Blend::Screen => Program::Premultiplied,
                Blend::Alpha | Blend::ReplaceAlpha => Program::Texture,
            },
            blend: layer.blend,
        };
        let [left, top] = layer.offset;
        let [scale_x, scale_y] = layer.scale;
        let place = |[x0, y0, x1, y1]: [f32; 4]| {
            rect(
                scale_x.mul_add(x0, left),
                scale_y.mul_add(y0, top),
                scale_x.mul_add(x1, left),
                scale_y.mul_add(y1, top),
            )
        };
        match &layer.content {
            Content::Fill { colour, rect } => {
                let [r, g, b, a] = colour.map(|channel| f32::from(channel) / 255.0);
                quads.push(quad(
                    Source::Texture(white),
                    [0.0, 0.0, 1.0, 1.0],
                    place(*rect),
                    [r, g, b, a * opacity],
                ));
            }
            Content::Picture(_) | Content::Movie { .. } => {
                quads.extend(layer.tiles().iter().map(|tile| {
                    let [x, y] = [tile.x, tile.y].map(|value| to_f32(value.into()));
                    let [width, height] = tile.shown.map(|value| to_f32(value.into()));
                    let [u, v] = [(width, tile.width), (height, tile.height)]
                        .map(|(shown, size)| shown / to_f32(size.into()));
                    quad(
                        Source::Texture(tile.texture),
                        [0.0, 0.0, u, v],
                        place([x, y, x + width, y + height]),
                        [1.0, 1.0, 1.0, opacity],
                    )
                }));
            }
        }
    }
    quads
}

const fn rect(left: f32, top: f32, right: f32, bottom: f32) -> [[f32; 2]; 4] {
    [[left, top], [left, bottom], [right, top], [right, bottom]]
}

#[allow(clippy::cast_precision_loss, reason = "values stay below 2^24")]
const fn to_f32(value: u64) -> f32 {
    value as f32
}
