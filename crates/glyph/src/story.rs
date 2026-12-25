//! The story text's glyphs, drawn for the display itself: light-hinted outlines at a quarter-pixel place across, one
//! texel to a pixel, and the shadow baked with each.
#![forbid(unsafe_code)]

use core::ffi::c_long;

use crate::raster::{self, Bitmap, Outline, Vector};
use crate::{Error, Face, Glyph};

/// The story's upright face and its italic: Literata 3.103 (SIL Open Font License, `fonts/Literata-OFL.txt`) cut at the
/// optical size 24 px has on the Vita, 24 x 72 / 220 points (`fonts/README.md`).
pub const UPRIGHT: &[u8] = include_bytes!("../fonts/Literata-24.ttf");
pub const ITALIC: &[u8] = include_bytes!("../fonts/Literata-Italic-24.ttf");

/// The places across a pixel a glyph is drawn at.
pub const PLACES: i32 = 4;

/// The shadow the owner picked: the letter in black moved by (1.0, 0.5) px, blurred with sigma 0.7, times 0.9, over a
/// glow, the letter stroked 1.5 px to each side, blurred 1.8 px, times 0.5.
const DROP_SIGMA: f32 = 0.7;
const DROP_GAIN: f32 = 0.9;
const GLOW_STROKE: c_long = 96;
const GLOW_BLUR: f32 = 1.8;
const GLOW_GAIN: f32 = 0.5;

/// One glyph at one place: the letter's coverage, and the black under it. A page draws every shadow before any letter.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Baked {
    pub letter: Bitmap,
    pub shadow: Bitmap,
}

/// Draws glyph `index` of `face` at its set size, `quarter` quarter pixels right of a whole one.
///
/// # Errors
/// When the glyph fails to load or rasterise.
pub fn bake(face: &mut Face, index: u32, quarter: i32) -> Result<Baked, Error> {
    let letter = draw(&face.load_light(index)?, quarter, index)?;
    if letter.buffer.is_empty() {
        return Ok(Baked::default());
    }
    let stroked = draw(&face.load_stroked(index, GLOW_STROKE)?, quarter, index)?;
    let shadow = shadow(&letter, &stroked);
    Ok(Baked { letter, shadow })
}

/// An inline picture with the glyphs' shadow, the picture grown 1.5 px standing for its stroke.
#[must_use]
pub fn bake_picture(picture: &Bitmap) -> Baked {
    let letter = Bitmap {
        left: picture.left,
        top: picture.top,
        width: picture.width,
        rows: picture.rows,
        buffer: picture.buffer.clone(),
    };
    let shadow = shadow(&letter, &grown(picture));
    Baked { letter, shadow }
}

/// `bitmap` with each texel the strongest of those within the glow's stroke.
fn grown(bitmap: &Bitmap) -> Bitmap {
    let canvas = Canvas::new(bitmap, 2);
    // Every whole-pixel step within 1.5 px: the eight neighbours.
    let near = [-1, 0, 1];
    let mut buffer = Vec::with_capacity(canvas.cells.len());
    for row in 0..canvas.rows {
        for column in 0..canvas.width {
            let (x, y) = (canvas.left + signed(column), canvas.top - signed(row));
            let around = near
                .iter()
                .flat_map(|dy| near.map(|dx| canvas.at(x + dx, y + dy)));
            buffer.push(byte(around.fold(0.0, f32::max)));
        }
    }
    Bitmap {
        left: canvas.left,
        top: canvas.top,
        width: signed(canvas.width).cast_unsigned(),
        rows: signed(canvas.rows).cast_unsigned(),
        buffer,
    }
}

fn draw(glyph: &Glyph, quarter: i32, index: u32) -> Result<Bitmap, Error> {
    let points: Vec<Vector> = glyph
        .points
        .iter()
        .map(|point| Vector {
            x: point.x + quarter * (64 / PLACES),
            y: point.y,
        })
        .collect();
    raster::render(&Outline {
        points: &points,
        ..glyph.outline()
    })
    .map_err(|_| Error::Raster(index))
}

/// Darkness 0 to 1 over a box around a glyph.
struct Canvas {
    left: i32,
    top: i32,
    width: usize,
    rows: usize,
    cells: Vec<f32>,
}

impl Canvas {
    /// `bitmap` over 255 on a canvas `margin` px larger to each side.
    fn new(bitmap: &Bitmap, margin: usize) -> Self {
        let (width, rows) = (bitmap.width as usize, bitmap.rows as usize);
        let mut canvas = Self {
            left: bitmap.left - signed(margin),
            top: bitmap.top + signed(margin),
            width: width + 2 * margin,
            rows: rows + 2 * margin,
            cells: Vec::new(),
        };
        canvas.cells = vec![0.0; canvas.width * canvas.rows];
        for (row, texels) in bitmap.buffer.chunks_exact(width.max(1)).enumerate() {
            let start = (row + margin) * canvas.width + margin;
            for (cell, &texel) in canvas.cells[start..].iter_mut().zip(texels) {
                *cell = f32::from(texel) / 255.0;
            }
        }
        canvas
    }

    /// Blurs with the odd-sized `kernel` across, then down. The margin holds the kernel's reach.
    fn blur(&mut self, kernel: &[f32]) {
        for step in [1, self.width] {
            let reach = kernel.len() / 2 * step;
            let mut padded = vec![0.0; self.cells.len() + 2 * reach];
            padded[reach..reach + self.cells.len()].copy_from_slice(&self.cells);
            self.cells.fill(0.0);
            // A weight at a time over all the cells: a cell's own sum would wait for each addition before the next.
            for (tap, weight) in kernel.iter().enumerate() {
                for (cell, value) in self.cells.iter_mut().zip(&padded[tap * step..]) {
                    *cell += value * weight;
                }
            }
        }
    }

    /// The value at `x` right of the origin and `y` above it.
    fn at(&self, x: i32, y: i32) -> f32 {
        let (Ok(column), Ok(row)) = (
            usize::try_from(x - self.left),
            usize::try_from(self.top - y),
        ) else {
            return 0.0;
        };
        if column >= self.width || row >= self.rows {
            return 0.0;
        }
        self.cells[row * self.width + column]
    }
}

fn shadow(letter: &Bitmap, stroked: &Bitmap) -> Bitmap {
    let drop_kernel = gaussian(DROP_SIGMA);
    let glow_kernel = box_blur_thrice(GLOW_BLUR);
    let mut drop = Canvas::new(letter, drop_kernel.len() / 2);
    drop.blur(&drop_kernel);
    // One more pixel than the glow's own reach, for the drop's move.
    let mut glow = Canvas::new(stroked, glow_kernel.len() / 2 + 1);
    glow.blur(&glow_kernel);
    let mut dark = Vec::with_capacity(glow.cells.len());
    for (row, cells) in glow.cells.chunks_exact(glow.width).enumerate() {
        let y = glow.top - signed(row);
        for (column, glow_cell) in cells.iter().enumerate() {
            let x = glow.left + signed(column) - 1;
            // Half a pixel down: the mean of the two rows it falls between.
            let moved = f32::midpoint(drop.at(x, y), drop.at(x, y + 1));
            let drop_dark = (moved * DROP_GAIN).min(1.0);
            let glow_dark = glow_cell.min(1.0) * GLOW_GAIN;
            dark.push(byte((1.0 - drop_dark).mul_add(glow_dark - 1.0, 1.0)));
        }
    }
    trimmed(&glow, &dark)
}

/// `dark` over `canvas`'s box without its empty edges.
fn trimmed(canvas: &Canvas, dark: &[u8]) -> Bitmap {
    let rows: Vec<&[u8]> = dark.chunks_exact(canvas.width).collect();
    let inked = |row: &&[u8]| row.iter().any(|&texel| texel != 0);
    let (Some(first), Some(last)) = (rows.iter().position(inked), rows.iter().rposition(inked))
    else {
        return Bitmap::default();
    };
    let rows = &rows[first..=last];
    let starts = rows
        .iter()
        .filter_map(|row| row.iter().position(|&texel| texel != 0));
    let ends = rows
        .iter()
        .filter_map(|row| row.iter().rposition(|&texel| texel != 0));
    let (start, end) = (starts.min().unwrap_or(0), ends.max().unwrap_or(0));
    Bitmap {
        left: canvas.left + signed(start),
        top: canvas.top - signed(first),
        width: signed(end + 1 - start).cast_unsigned(),
        rows: signed(rows.len()).cast_unsigned(),
        buffer: rows
            .iter()
            .flat_map(|row| &row[start..=end])
            .copied()
            .collect(),
    }
}

#[allow(clippy::while_float, reason = "a kernel of a few whole steps")]
fn gaussian(sigma: f32) -> Vec<f32> {
    let (mut kernel, mut at) = (vec![1.0], 1.0_f32);
    while at < (3.0 * sigma).ceil() + 0.5 {
        let weight = (-at * at / (2.0 * sigma * sigma)).exp();
        kernel.insert(0, weight);
        kernel.push(weight);
        at += 1.0;
    }
    let sum: f32 = kernel.iter().sum();
    kernel.iter().map(|weight| weight / sum).collect()
}

/// Three passes of a box with fractional ends, whose spread is a Gaussian's of `radius`: the blur the agreed pictures
/// were drawn with (Pillow's `GaussianBlur`), and one that ends, so a shadow has a small box.
#[allow(clippy::while_float, reason = "a box of a few whole steps")]
fn box_blur_thrice(radius: f32) -> Vec<f32> {
    let variance = radius * radius / 3.0;
    let whole = ((12.0_f32.mul_add(variance, 1.0).sqrt() - 1.0) / 2.0).floor();
    let part = 2.0_f32.mul_add(whole, 1.0) * whole.mul_add(whole + 1.0, -3.0 * variance)
        / (6.0 * (whole + 1.0).mul_add(-(whole + 1.0), variance));
    let size = 2.0_f32.mul_add(whole + part, 1.0);
    let mut one = vec![part / size];
    let mut at = -whole;
    while at < whole + 0.5 {
        one.push(1.0 / size);
        at += 1.0;
    }
    one.push(part / size);
    convolve(&convolve(&one, &one), &one)
}

fn convolve(a: &[f32], b: &[f32]) -> Vec<f32> {
    let mut out = vec![0.0; a.len() + b.len() - 1];
    for (i, x) in a.iter().enumerate() {
        for (j, y) in b.iter().enumerate() {
            out[i + j] += x * y;
        }
    }
    out
}

/// A glyph's side is far below `i32::MAX`.
fn signed(value: usize) -> i32 {
    i32::try_from(value).unwrap_or(i32::MAX)
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the value is 0 to 1"
)]
const fn byte(value: f32) -> u8 {
    value.mul_add(255.0, 0.5) as u8
}
