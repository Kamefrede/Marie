//! A picture SVG's root size scales nothing: with no `viewBox`, the PC lays every picture SVG out in the 800x600 page
//! (pages-13: a `<cg>` whose SVG declares a 400x300 root and draws a 1600x906 image at `scale(0.5)` fills the
//! screen's width on the PC; marie drew it twice as large).

use format::svg::{self, Picture};
use format::tf::Transform;

/// The page's left and top on the display: 800x600 fit to 960 wide, centred in the 540 px area 2 px down.
const PAGE_LEFT: f32 = 0.0;
const PAGE_TOP: f32 = -88.0;

fn placed(svg: &str) -> ([f32; 2], [f32; 2]) {
    let Some(Picture::Image { scale, offset, .. }) =
        svg::picture(svg.as_bytes(), Transform::IDENTITY)
    else {
        panic!("a picture SVG with one image");
    };
    engine::place_svg_image(scale, offset)
}

#[test]
fn a_half_size_root_still_lays_its_image_out_in_the_page() {
    let half_root = "<svg width='400' height='300'><g transform='scale(0.5) translate(0 0)'>\
        <image x='0' y='144' width='1600' height='906' xlink:href='./a.dzi'/></g></svg>";
    let (scale, offset) = placed(half_root);
    assert_eq!(scale, [0.6; 2], "1600 texels across the display's 960 px");
    let top = 1.2f32.mul_add(72.0, PAGE_TOP);
    assert_eq!(offset[0], PAGE_LEFT);
    assert!(
        (offset[1] - top).abs() < 1e-3,
        "{} against {top}",
        offset[1]
    );
}

/// pages-14: the PC draws a 1600x1200 picture under a 1600x906 `<image>` box into the box's rows (PC run of
/// `ma_11_12_m`: texture coordinates 0 to 1 over the box's 906 rows), not 1200 rows below its top.
#[test]
fn a_picture_taller_than_its_box_is_squeezed_into_the_box() {
    let svg = "<svg width='400' height='300'><g transform='scale(0.5) translate(0 0)'>\
        <image x='0' y='144' width='1600' height='906' xlink:href='./a.dzi'/></g></svg>";
    let Some(Picture::Image {
        scale,
        offset,
        size,
        ..
    }) = svg::picture(svg.as_bytes(), Transform::IDENTITY)
    else {
        panic!("a picture SVG with one image");
    };
    let texels: [u16; 2] = [1600, 1200];
    let (page_scale, _) = engine::place_svg_image(scale, offset);
    let stretch = engine::image_box_scale(size, texels.map(u32::from));
    let drawn = [0, 1].map(|axis| page_scale[axis] * stretch[axis] * f32::from(texels[axis]));
    assert!(
        (drawn[0] - 960.0).abs() < 1e-3,
        "{} px wide against the display's 960",
        drawn[0]
    );
    let box_height = 906.0 * 0.6;
    assert!(
        (drawn[1] - box_height).abs() < 1e-3,
        "{} px tall against the box's {box_height}",
        drawn[1]
    );
}
