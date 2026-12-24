//! The PC's `blur <n>` picture filter (`malie_fabula.exe` `0x50af90`, research/picture-filters.md), baked into a
//! decoded picture's straight RGBA8 bytes as the PC bakes it into its DIB at load.

/// Blurs `rgba`, `width` texels a row, in place.
///
/// A Gaussian of `4 * trunc(n) + 1` integer taps
/// `trunc(exp(-d^2 / 2n^2) * 1024)`, horizontal then vertical. A pass clips each texel's window at the picture's
/// edges and divides by the weights left. Alpha averages every tap; each colour byte only the taps whose alpha is
/// above 0, so a transparent texel's colour never bleeds in. Every division truncates. A texel whose window holds no
/// alpha keeps the bytes the pass would overwrite: the PC's zeroed scratch picture after the first pass, the source
/// after the second.
///
/// # Panics
/// When `rgba` is not `width` texels a row of 4 bytes, or `n` is below 0.
pub fn blur(rgba: &mut [u8], width: usize, n: f32) {
    assert!(n >= 0.0, "blur amount {n} is negative");
    assert!(
        width > 0 && rgba.len().is_multiple_of(width * 4),
        "{} bytes are no rows of {width} texels",
        rgba.len()
    );
    let weights = weights(n);
    let half = weights.len() / 2;
    let row_bytes = width * 4;
    let rows = rgba.len() / row_bytes;
    // A full-screen picture at 1920x1080 is 8 MiB, too much of the Vita's heap to hold twice: of the horizontal pass only the rows the
    // vertical one still reads are kept, row `y` in slot `y % kept`. The vertical pass writes a row once the
    // horizontal one has read it.
    let kept = weights.len().min(rows);
    let mut across = vec![0; kept * row_bytes];
    let mut passed = 0;
    for y in 0..rows {
        while passed < rows.min(y + half + 1) {
            let row = rgba[passed * row_bytes..][..row_bytes].as_chunks::<4>().0;
            let slot = &mut across[passed % kept * row_bytes..][..row_bytes];
            for (x, out) in slot.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                *out = average(&weights, x, width, |x| row[x]).unwrap_or_default();
            }
            passed += 1;
        }
        let row = &mut rgba[y * row_bytes..][..row_bytes];
        for (x, out) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let texel = |y: usize| {
                let at = y % kept * row_bytes + x * 4;
                [across[at], across[at + 1], across[at + 2], across[at + 3]]
            };
            if let Some(blurred) = average(&weights, y, rows, texel) {
                *out = blurred;
            }
        }
    }
}

fn weights(n: f32) -> Vec<u32> {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the PC truncates n to an integer tap count; n is checked non-negative"
    )]
    let half = n as usize * 2;
    let n = f64::from(n);
    (0..=half * 2)
        .map(|tap| {
            let distance = f64::from(u32::try_from(tap.abs_diff(half)).unwrap_or(u32::MAX));
            let weight = (-(distance * distance) / (2.0 * n * n)).exp() * 1024.0;
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "the PC truncates each weight, 0 to 1024"
            )]
            let weight = weight as u32;
            weight
        })
        .collect()
}

/// The `weights` average of the texels around `at` on a line of `len`; `None` when no texel in the window has alpha.
fn average(
    weights: &[u32],
    at: usize,
    len: usize,
    texel: impl Fn(usize) -> [u8; 4],
) -> Option<[u8; 4]> {
    let half = weights.len() / 2;
    let mut alpha = 0;
    let mut alpha_weights = 0;
    let mut colour = [0; 3];
    let mut colour_weights = 0;
    for from in at.saturating_sub(half)..len.min(at + half + 1) {
        let weight = weights[from + half - at];
        let [red, green, blue, tap_alpha] = texel(from).map(u32::from);
        alpha += weight * tap_alpha;
        alpha_weights += weight;
        if tap_alpha > 0 {
            for (sum, value) in colour.iter_mut().zip([red, green, blue]) {
                *sum += weight * value;
            }
            colour_weights += weight;
        }
    }
    if colour_weights == 0 {
        return None;
    }
    let byte = |sum: u32, weights: u32| u8::try_from(sum / weights).unwrap_or(u8::MAX);
    let [red, green, blue] = colour.map(|sum| byte(sum, colour_weights));
    Some([red, green, blue, byte(alpha, alpha_weights)])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// picture-filters-6 `scripts/blur.py`'s test picture: 7 by 5, alpha 0 on every fifth diagonal.
    fn picture() -> Vec<u8> {
        (0..5_u32)
            .flat_map(|y| (0..7_u32).map(move |x| (x, y)))
            .flat_map(|(x, y)| {
                let alpha = if (x + y) % 5 == 0 {
                    0
                } else {
                    (37 * x + 53 * y) % 256
                };
                [
                    (x * 41 + y * 7) % 256,
                    (x * 13 + y * 59) % 256,
                    (x * 97 + y * 31) % 256,
                    alpha,
                ]
            })
            .map(|byte| u8::try_from(byte).unwrap_or(u8::MAX))
            .collect()
    }

    #[test]
    fn weights_are_the_pcs_integer_gaussian() {
        assert_eq!(weights(1.0), [138, 621, 1024, 621, 138]);
        assert_eq!(weights(2.5), [284, 498, 743, 945, 1024, 945, 743, 498, 284]);
    }

    /// `blur.py 1` and `blur.py 2.5` (picture-filters-6 blur-1.txt, blur-2.5.txt). 2.5's nine taps are wider than
    /// the picture's five rows, so most windows are clipped at both edges.
    #[test]
    fn blurs_as_the_pcs_rule() {
        let cases: [(f32, [[u8; 4]; 35]); 2] = [
            (
                1.0,
                [
                    [39, 40, 99, 44],
                    [57, 46, 121, 66],
                    [84, 55, 127, 92],
                    [118, 65, 107, 106],
                    [159, 79, 87, 105],
                    [200, 93, 76, 105],
                    [225, 103, 74, 117],
                    [34, 73, 93, 76],
                    [55, 80, 116, 92],
                    [85, 89, 121, 104],
                    [124, 102, 110, 105],
                    [166, 117, 91, 106],
                    [191, 130, 77, 105],
                    [191, 138, 81, 100],
                    [33, 122, 99, 113],
                    [55, 123, 114, 113],
                    [90, 128, 114, 100],
                    [136, 142, 116, 91],
                    [172, 157, 111, 99],
                    [173, 168, 94, 98],
                    [144, 175, 98, 88],
                    [35, 166, 112, 135],
                    [60, 146, 119, 110],
                    [101, 134, 118, 77],
                    [148, 144, 122, 67],
                    [177, 157, 119, 84],
                    [171, 166, 104, 90],
                    [137, 172, 107, 84],
                    [36, 192, 118, 136],
                    [67, 138, 116, 91],
                    [112, 97, 114, 57],
                    [154, 100, 113, 58],
                    [181, 110, 103, 81],
                    [187, 119, 94, 88],
                    [170, 125, 100, 75],
                ],
            ),
            (
                2.5,
                [
                    [71, 91, 111, 89],
                    [88, 94, 109, 90],
                    [105, 100, 109, 92],
                    [121, 105, 107, 94],
                    [136, 110, 103, 96],
                    [153, 117, 101, 98],
                    [167, 124, 96, 99],
                    [71, 101, 111, 92],
                    [90, 103, 109, 92],
                    [106, 108, 109, 93],
                    [122, 112, 107, 94],
                    [136, 117, 104, 95],
                    [152, 123, 102, 95],
                    [164, 129, 98, 96],
                    [72, 110, 111, 95],
                    [92, 111, 110, 94],
                    [108, 115, 109, 93],
                    [123, 118, 108, 92],
                    [137, 122, 105, 93],
                    [152, 127, 103, 92],
                    [162, 133, 99, 92],
                    [73, 117, 112, 96],
                    [94, 117, 110, 94],
                    [110, 119, 109, 92],
                    [125, 122, 108, 91],
                    [138, 125, 106, 90],
                    [153, 129, 104, 89],
                    [161, 135, 100, 89],
                    [75, 123, 112, 97],
                    [97, 120, 110, 94],
                    [112, 122, 109, 91],
                    [127, 123, 108, 89],
                    [140, 125, 106, 88],
                    [154, 128, 104, 86],
                    [160, 133, 101, 86],
                ],
            ),
        ];
        for (n, expected) in cases {
            let mut rgba = picture();
            blur(&mut rgba, 7, n);
            assert_eq!(rgba, expected.concat(), "blur {n}");
        }
    }

    #[test]
    fn a_window_without_alpha_keeps_its_bytes() {
        let mut rgba = vec![9, 8, 7, 0, 9, 8, 7, 0];
        blur(&mut rgba, 2, 1.0);
        assert_eq!(rgba, [9, 8, 7, 0, 9, 8, 7, 0]);
    }

    /// The same two passes, each over a whole picture.
    fn blur_whole(rgba: &mut [u8], width: usize, n: f32) {
        let weights = weights(n);
        let rows = rgba.len() / width / 4;
        let texel = |picture: &[u8], x: usize, y: usize| {
            let at = (y * width + x) * 4;
            [0, 1, 2, 3].map(|byte| picture[at + byte])
        };
        let places = || (0..rows).flat_map(|y| (0..width).map(move |x| (x, y)));
        let across: Vec<u8> = places()
            .flat_map(|(x, y)| {
                average(&weights, x, width, |x| texel(rgba, x, y)).unwrap_or_default()
            })
            .collect();
        for ((x, y), out) in places().zip(rgba.as_chunks_mut::<4>().0) {
            *out = average(&weights, y, rows, |y| texel(&across, x, y)).unwrap_or(*out);
        }
    }

    #[test]
    fn a_picture_taller_than_the_window_blurs_as_two_whole_passes_do() {
        // Rows 20 to 39 have no alpha, so texels deep inside keep their bytes.
        let picture: Vec<u8> = (0..60_u32 * 9)
            .flat_map(|n| {
                let alpha = if (20..40).contains(&(n / 9)) {
                    0
                } else {
                    n * 53 % 256
                };
                [n * 41 % 256, n * 59 % 256, n * 97 % 256, alpha]
            })
            .map(|byte| u8::try_from(byte).unwrap_or(u8::MAX))
            .collect();
        for n in [0.0, 1.0, 3.0, 8.0] {
            let (mut found, mut expected) = (picture.clone(), picture.clone());
            blur(&mut found, 9, n);
            blur_whole(&mut expected, 9, n);
            assert!(found == expected, "blur {n}");
        }
    }
}
