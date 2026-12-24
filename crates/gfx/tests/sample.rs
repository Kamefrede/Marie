use gfx::{Blend, PcTexels, Program, Quad, Source, TextureId};

const TEXELS: [u32; 2] = [256, 128];
const TEXELS_F32: [f32; 2] = [256.0, 128.0];

/// A picture quad over all of a `TEXELS` texture with the given corners.
const fn picture(corners: [[f32; 2]; 4]) -> Quad {
    Quad {
        source: Source::Texture(TextureId(0)),
        uv: [0.0, 0.0, 1.0, 1.0],
        corners,
        colour: [1.0; 4],
        program: Program::Texture,
        blend: Blend::Alpha,
        pc_texels: Some(PcTexels {
            size: TEXELS,
            bias_eighths: 0,
        }),
    }
}

/// Texture `[width, height]` drawn at `scale` display units per texel from (10, 20), each axis mirrored where `mirror`.
fn scaled(scale: [f32; 2], mirror: [bool; 2]) -> Quad {
    let [x0, y0] = [10.0, 20.0];
    let [width, height] = [0, 1].map(|axis| TEXELS_F32[axis] * scale[axis]);
    let [x1, y1] = [x0 + width, y0 + height];
    let [left, right] = if mirror[0] { [x1, x0] } else { [x0, x1] };
    let [top, bottom] = if mirror[1] { [y1, y0] } else { [y0, y1] };
    picture([[left, top], [left, bottom], [right, top], [right, bottom]])
}

/// The rectangle's move in texels along u and v, the same at both edges.
fn moved(quad: &Quad, pixel: f32) -> [f32; 2] {
    let [left, top, right, bottom] = quad.sampled_uv(pixel);
    assert!((right - left - 1.0).abs() < 1e-6 && (bottom - top - 1.0).abs() < 1e-6);
    [left * TEXELS_F32[0], top * TEXELS_F32[1]]
}

fn assert_moved(quad: &Quad, pixel: f32, expected: [f32; 2]) {
    let [u, v] = moved(quad, pixel);
    assert!(
        (u - expected[0]).abs() < 1e-4 && (v - expected[1]).abs() < 1e-4,
        "moved {u}, {v}; expected {expected:?}"
    );
}

#[test]
fn a_background_at_half_scale_reads_where_the_pc_does_on_either_grid() {
    // A 1600-unit-wide picture at scale 0.5 on the 960 display: 0.6 display units per texel. On the PC's grid a pixel is
    // 0.75 units, so 1.25 texels per pixel and the PC reads 0.125 texel before marie's centre; on the display 1.667 and
    // 0.333 (picture-softness report).
    let quad = scaled([0.6, 0.6], [false, false]);
    assert_moved(&quad, 0.75, [-0.125, -0.125]);
    assert_moved(&quad, 1.0, [-1.0 / 3.0, -1.0 / 3.0]);
}

#[test]
fn one_texel_per_pixel_reads_at_the_centre() {
    assert_moved(&scaled([1.0, 1.0], [false, false]), 1.0, [0.0, 0.0]);
    assert_moved(&scaled([0.75, 0.75], [false, false]), 0.75, [0.0, 0.0]);
}

#[test]
fn each_axis_moves_by_its_own_scale() {
    // Magnified 2x across (0.5 texels per pixel: +0.25), minified 2x down (2 texels per pixel: -0.5).
    assert_moved(&scaled([2.0, 0.5], [false, false]), 1.0, [0.25, -0.5]);
}

#[test]
fn a_mirrored_axis_reads_the_other_way_along_the_picture() {
    // Mirrored across, the pixel's corner lies further along u: 0.5 + 0.5 x 2 texels.
    assert_moved(&scaled([0.5, 0.5], [true, false]), 1.0, [1.5, -0.5]);
}

#[test]
fn a_quarter_turn_swaps_the_axes() {
    // u runs down the display and v runs right to left, at 2 texels per pixel along u and 1 along v.
    let [x0, y0] = [100.0, 100.0];
    let quad = picture([
        [x0, y0],
        [x0 - 128.0, y0],
        [x0, y0 + 128.0],
        [x0 - 128.0, y0 + 128.0],
    ]);
    // The corner is half a pixel up, -1 texel along u, and half a pixel left, +0.5 along v; each adds half a texel.
    assert_moved(&quad, 1.0, [-0.5, 1.0]);
}

#[test]
fn a_quad_without_texels_keeps_its_rectangle() {
    let quad = Quad {
        pc_texels: None,
        ..scaled([0.6, 0.6], [false, false])
    };
    assert_eq!(quad.sampled_uv(0.75), quad.uv);
}
