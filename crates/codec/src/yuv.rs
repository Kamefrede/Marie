//! A movie frame's YUV 4:2:0 planes to RGBA8 as the PC's `data/shader/yuv.fx` draws them: the desktop's player and
//! `tools vita-install`'s short movies, made picture frames, share it.

/// One decoded frame's planes: Y at full size, U and V at half size rounded up.
pub struct Planes<'a> {
    pub width: usize,
    pub height: usize,
    pub y: &'a [u8],
    pub y_stride: usize,
    pub u: &'a [u8],
    pub v: &'a [u8],
    pub uv_stride: usize,
}

/// The PC's `data/shader/yuv.fx` on each pixel.
///
/// Its chroma samplers magnify bilinearly, so each pixel's chroma
/// is 3/4 of the nearest half-resolution sample and 1/4 of the next one out, per axis, clamped at the edges.
pub fn to_rgba(picture: &Planes<'_>, rgba: &mut Vec<u8>) {
    let [width, height] = [picture.width, picture.height];
    let [chroma_width, chroma_height] = [width.div_ceil(2), height.div_ceil(2)];
    rgba.clear();
    rgba.reserve(width * height * 4);
    for row in 0..height {
        let [near_row, far_row] = taps(row, chroma_height);
        for column in 0..width {
            let [near_column, far_column] = taps(column, chroma_width);
            let filtered = |plane: &[u8]| {
                let sample = |chroma_row: usize, chroma_column: usize| {
                    i32::from(plane[chroma_row * picture.uv_stride + chroma_column])
                };
                let near = 3 * sample(near_row, near_column) + sample(near_row, far_column);
                let far = 3 * sample(far_row, near_column) + sample(far_row, far_column);
                3 * near + far
            };
            let [red, green, blue] = yuv_to_rgb(
                picture.y[row * picture.y_stride + column],
                filtered(picture.u),
                filtered(picture.v),
            );
            rgba.extend_from_slice(&[red, green, blue, 255]);
        }
    }
}

/// The PC's movie preview drawn into a `to_width` x `to_height` box.
///
/// The vertex fill `0x508db0` maps the texel rect
/// `[0, -1, width, height - 1]` plus half a texel across the quad, and `yuv.fx`'s samplers (Y, U and V alike: `MinFilter
/// = Point`, one level, `AddressU`/`AddressV = Clamp`) minify by point sampling. So box pixel `i` reads the Y texel
/// `floor(x)` and the chroma texel `floor(x / 2)` at `x = 0.5 + i * width / to_width` across, and `y = -0.5 + j *
/// height / to_height` down, each clamped to its plane.
pub fn point_sample(picture: &Planes<'_>, to_width: usize, to_height: usize, rgba: &mut Vec<u8>) {
    let [width, height] = [picture.width, picture.height];
    let [chroma_width, chroma_height] = [width.div_ceil(2), height.div_ceil(2)];
    #[allow(clippy::cast_precision_loss)]
    let position = |at: usize, from: usize, to: usize, offset: f64| {
        (at as f64).mul_add(from as f64 / to as f64, offset)
    };
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let texel = |position: f64, len: usize| (position.floor().max(0.0) as usize).min(len - 1);
    rgba.clear();
    rgba.reserve(to_width * to_height * 4);
    for row in 0..to_height {
        let down = position(row, height, to_height, -0.5);
        let [y_row, chroma_row] = [texel(down, height), texel(down / 2.0, chroma_height)];
        for column in 0..to_width {
            let across = position(column, width, to_width, 0.5);
            let [y_column, chroma_column] =
                [texel(across, width), texel(across / 2.0, chroma_width)];
            let chroma = |plane: &[u8]| {
                i32::from(plane[chroma_row * picture.uv_stride + chroma_column]) * 16
            };
            let [red, green, blue] = yuv_to_rgb(
                picture.y[y_row * picture.y_stride + y_column],
                chroma(picture.u),
                chroma(picture.v),
            );
            rgba.extend_from_slice(&[red, green, blue, 255]);
        }
    }
}

/// The nearest chroma sample to a pixel and the next one out on its side, clamped to the plane.
fn taps(pixel: usize, chroma_len: usize) -> [usize; 2] {
    let near = pixel / 2;
    let far = if pixel % 2 == 0 {
        near.saturating_sub(1)
    } else {
        (near + 1).min(chroma_len - 1)
    };
    [near, far]
}

/// `yuv.fx`'s matrix: BT.709 coefficients on the samples as stored.
///
/// No 16-235 range expansion, chroma centred at 0.5 (127.5 of 255). Chroma `blue` (U) and `red` (V) come in 1/16 of a level, the bilinear weights' unit. Fixed point in 1/2^20 of a
/// level, with chroma doubled so 127.5 stays whole; the render target rounds to the nearest level.
fn yuv_to_rgb(y: u8, blue: i32, red: i32) -> [u8; 3] {
    const RED_V: i32 = 51_603; // 1.57481 * 32,768
    const GREEN_U: i32 = -6_138; // -0.18732 * 32,768
    const GREEN_V: i32 = -15_340; // -0.46813 * 32,768
    const BLUE_U: i32 = 60_804; // 1.8556 * 32,768
    let luma = i32::from(y) << 20;
    let cb = 2 * blue - 255 * 16;
    let cr = 2 * red - 255 * 16;
    let channel =
        |value: i32| u8::try_from(((value + (1 << 19)) >> 20).clamp(0, 255)).unwrap_or(u8::MAX);
    [
        channel(luma + RED_V * cr),
        channel(luma + GREEN_U * cb + GREEN_V * cr),
        channel(luma + BLUE_U * cb),
    ]
}

#[cfg(test)]
mod tests {
    use super::{Planes, point_sample, taps, yuv_to_rgb};

    /// A bilinear sampler at a pixel centre of a half-size plane: even pixels lean on the sample before, odd ones on
    /// the sample after, and the edges clamp.
    #[test]
    fn chroma_taps_follow_the_pcs_bilinear_sampler() {
        let row: Vec<[usize; 2]> = (0..6).map(|pixel| taps(pixel, 3)).collect();
        assert_eq!(row, [[0, 0], [0, 1], [1, 0], [1, 2], [2, 1], [2, 2]]);
    }

    /// Config's preview box reads one Y texel and one chroma texel each, where the PC's quad lands: half a texel right,
    /// one row up (clamped), and no blending of the chroma between its samples.
    #[test]
    fn the_preview_point_samples_luma_and_chroma_where_the_pcs_quad_lands() {
        let (width, height) = (800, 600);
        let (chroma_width, chroma_height) = (400, 300);
        let level = |row: usize, column: usize, [a, b]: [usize; 2]| {
            u8::try_from((row * a + column * b) % 251).unwrap()
        };
        let plane = |columns: usize, rows: usize, steps: [usize; 2]| -> Vec<u8> {
            (0..rows)
                .flat_map(|row| (0..columns).map(move |column| level(row, column, steps)))
                .collect()
        };
        let y = plane(width, height, [7, 13]);
        let u = plane(chroma_width, chroma_height, [5, 3]);
        let v = plane(chroma_width, chroma_height, [11, 1]);
        let picture = Planes {
            width,
            height,
            y: &y,
            y_stride: width,
            u: &u,
            v: &v,
            uv_stride: chroma_width,
        };
        let (to_width, to_height) = (144, 82);
        let mut rgba = Vec::new();
        point_sample(&picture, to_width, to_height, &mut rgba);
        assert_eq!(rgba.len(), to_width * to_height * 4);
        // 0.5 + 800/144 = 6.06 across; -0.5 + 600/82 = 6.82 down; row -0.5 clamps to 0; chroma at half of each.
        for ((column, row), (y_column, y_row), (chroma_column, chroma_row)) in [
            ((0, 0), (0, 0), (0, 0)),
            ((1, 1), (6, 6), (3, 3)),
            ((2, 1), (11, 6), (5, 3)),
            ((143, 81), (794, 592), (397, 296)),
        ] {
            let chroma =
                |plane: &[u8]| i32::from(plane[chroma_row * chroma_width + chroma_column]) * 16;
            let expected = yuv_to_rgb(y[y_row * width + y_column], chroma(&u), chroma(&v));
            let at = (row * to_width + column) * 4;
            assert_eq!(rgba[at..at + 3], expected, "box pixel ({column}, {row})");
        }
    }

    /// Every Y, U and V level converts as `yuv.fx`'s float shader does, rounded to the nearest level.
    #[test]
    fn yuv_matches_the_pc_shader() {
        let mut worst = 0.0f64;
        for y in (0..=255u8).step_by(3) {
            for u in 0..=255u8 {
                for v in (0..=255u8).step_by(5) {
                    let [yf, uf, vf] = [y, u, v].map(|level| f64::from(level) / 255.0);
                    let shader = [
                        1.57481f64.mul_add(vf - 0.5, yf),
                        (-0.18732f64).mul_add(uf - 0.5, (-0.46813f64).mul_add(vf - 0.5, yf)),
                        1.8556f64.mul_add(uf - 0.5, yf),
                    ];
                    for (ours, exact) in yuv_to_rgb(y, i32::from(u) * 16, i32::from(v) * 16)
                        .into_iter()
                        .zip(shader)
                    {
                        worst =
                            worst.max((f64::from(ours) - (exact * 255.0).clamp(0.0, 255.0)).abs());
                    }
                }
            }
        }
        assert!(worst <= 0.5 + 1e-3, "worst {worst}");
    }
}
