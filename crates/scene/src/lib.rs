//! The probe frame both backends draw: a clear colour and one alpha-blended textured quad, plus a CPU reference.
#![no_std]

pub const WIDTH: u32 = 960;
pub const HEIGHT: u32 = 544;

/// RGBA, 0-255 per channel.
pub type Rgba = [u8; 4];

pub const CLEAR: Rgba = [51, 102, 153, 255];

pub const TEXTURE_SIZE: u32 = 64;
/// Each texel covers a square this many pixels wide, so no pixel centre falls on a texel edge.
pub const TEXEL_PIXELS: u32 = 4;
/// The quad's top-left corner in pixels. Its edges lie on pixel edges, so no pixel centre lies on one.
pub const QUAD_ORIGIN: [u32; 2] = [352, 144];
pub const QUAD_SIZE: u32 = TEXTURE_SIZE * TEXEL_PIXELS;

/// One vertex: x, y in normalised device coordinates (x right, y up), then u, v.
pub type Vertex = [f32; 4];

/// The texel at column `u`, row `v`: two colour gradients under an 8-texel checker of two alphas.
#[must_use]
pub const fn texel(u: u32, v: u32) -> Rgba {
    let alpha = if (u / 8 + v / 8) % 2 == 0 { 224 } else { 96 };
    [
        channel(32 + u * 3),
        channel(32 + v * 3),
        channel(200 - u - v),
        alpha,
    ]
}

/// The texture as RGBA bytes, row-major.
#[must_use]
pub fn texture() -> [u8; (TEXTURE_SIZE * TEXTURE_SIZE * 4) as usize] {
    let mut bytes = [0; (TEXTURE_SIZE * TEXTURE_SIZE * 4) as usize];
    for (index, pixel) in bytes.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let index = u32::try_from(index).unwrap_or(u32::MAX);
        *pixel = texel(index % TEXTURE_SIZE, index / TEXTURE_SIZE);
    }
    bytes
}

/// The quad as a four-vertex triangle strip: top-left, bottom-left, top-right, bottom-right.
#[must_use]
pub fn quad() -> [Vertex; 4] {
    let [left, top] = QUAD_ORIGIN.map(to_f32);
    let size = to_f32(QUAD_SIZE);
    strip(left, top, left + size, top + size)
}

/// A strip covering the whole frame, for a backend that clears by drawing.
#[must_use]
pub fn full_frame() -> [Vertex; 4] {
    strip(0.0, 0.0, to_f32(WIDTH), to_f32(HEIGHT))
}

fn strip(left: f32, top: f32, right: f32, bottom: f32) -> [Vertex; 4] {
    let [x0, y0] = ndc(left, top);
    let [x1, y1] = ndc(right, bottom);
    [
        [x0, y0, 0.0, 0.0],
        [x0, y1, 0.0, 1.0],
        [x1, y0, 1.0, 0.0],
        [x1, y1, 1.0, 1.0],
    ]
}

fn ndc(x: f32, y: f32) -> [f32; 2] {
    [x / half(WIDTH) - 1.0, 1.0 - y / half(HEIGHT)]
}

/// The reference colour of the pixel whose top-left corner is (x, y): the texel blended over the clear colour
/// with source alpha, rounded to nearest. The frame's alpha stays 255.
#[must_use]
pub fn reference(x: u32, y: u32) -> Rgba {
    let [left, top] = QUAD_ORIGIN;
    let inside = (left..left + QUAD_SIZE).contains(&x) && (top..top + QUAD_SIZE).contains(&y);
    if !inside {
        return CLEAR;
    }
    let source = texel((x - left) / TEXEL_PIXELS, (y - top) / TEXEL_PIXELS);
    let alpha = u32::from(source[3]);
    let mix = |src: u8, dst: u8| {
        channel((u32::from(src) * alpha + u32::from(dst) * (255 - alpha) + 127) / 255)
    };
    [
        mix(source[0], CLEAR[0]),
        mix(source[1], CLEAR[1]),
        mix(source[2], CLEAR[2]),
        255,
    ]
}

/// Whether the pixel at (x, y) touches the quad's outline, where backends may legitimately disagree.
#[must_use]
pub const fn on_quad_edge(x: u32, y: u32) -> bool {
    let [left, top] = QUAD_ORIGIN;
    let [right, bottom] = [left + QUAD_SIZE, top + QUAD_SIZE];
    let within_x = x + 1 >= left && x <= right;
    let within_y = y + 1 >= top && y <= bottom;
    (within_y && (beside(x, left) || beside(x, right)))
        || (within_x && (beside(y, top) || beside(y, bottom)))
}

/// Whether the pixel at `value` is one of the two whose shared border is the line at `edge`.
const fn beside(value: u32, edge: u32) -> bool {
    value + 1 >= edge && value <= edge
}

#[allow(
    clippy::cast_possible_truncation,
    reason = "callers pass values at most 255"
)]
const fn channel(value: u32) -> u8 {
    value as u8
}

#[allow(clippy::cast_precision_loss, reason = "coordinates stay below 2^24")]
const fn to_f32(value: u32) -> f32 {
    value as f32
}

fn half(extent: u32) -> f32 {
    to_f32(extent) / 2.0
}

#[cfg(test)]
mod tests {
    use super::{CLEAR, QUAD_ORIGIN, on_quad_edge, reference, texel};

    #[test]
    fn corner_is_clear_and_quad_blends_the_texel() {
        assert_eq!(reference(0, 0), CLEAR);
        let [left, top] = QUAD_ORIGIN;
        let source = texel(0, 0);
        assert_eq!(source[3], 224);
        let blended = reference(left, top);
        assert!(blended[0] > source[0].min(CLEAR[0]) && blended[0] < source[0].max(CLEAR[0]));
        assert!(blended[1].abs_diff(source[1]) < 20 && blended[2].abs_diff(source[2]) < 20);
    }

    #[test]
    fn edge_band_is_one_pixel_each_side() {
        let [x, y] = QUAD_ORIGIN;
        assert!(on_quad_edge(x, y + 10) && on_quad_edge(x - 1, y + 10));
        assert!(!on_quad_edge(x + 1, y + 10) && !on_quad_edge(x - 2, y + 10));
    }
}
