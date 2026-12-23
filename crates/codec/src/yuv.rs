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
    use super::{taps, yuv_to_rgb};

    /// A bilinear sampler at a pixel centre of a half-size plane: even pixels lean on the sample before, odd ones on
    /// the sample after, and the edges clamp.
    #[test]
    fn chroma_taps_follow_the_pcs_bilinear_sampler() {
        let row: Vec<[usize; 2]> = (0..6).map(|pixel| taps(pixel, 3)).collect();
        assert_eq!(row, [[0, 0], [0, 1], [1, 0], [1, 2], [2, 1], [2, 2]]);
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
