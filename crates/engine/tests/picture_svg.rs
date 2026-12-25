//! With no `viewBox`, the PC lays every picture SVG out in the 800x600 page, whatever its root size says.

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

/// The PC squeezes a picture taller than its `<image>` box into the box's rows.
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

/// On the PC an 800x600 one-`<rect>` picture covers the 800x600 page.
#[test]
fn a_one_rect_picture_svg_covers_the_page_not_the_display() {
    let black = "<svg width='800' height='600' m:expand='1'><rect x='0' y='0' width='800' height='600' \
        fill='black'/></svg>";
    let Some(Picture::Fill { rect, .. }) = svg::picture(black.as_bytes(), Transform::IDENTITY)
    else {
        panic!("a one-rect picture SVG");
    };
    let (scale, offset) = engine::place_svg_image([1.0; 2], [0.0; 2]);
    let shown =
        [0, 1, 2, 3].map(|corner| scale[corner % 2].mul_add(rect[corner], offset[corner % 2]));
    let page = [PAGE_LEFT, PAGE_TOP, 960.0, 720.0 + PAGE_TOP];
    assert!(
        shown
            .iter()
            .zip(page)
            .all(|(shown, page)| (shown - page).abs() < 1e-3),
        "{shown:?} against the page's {page:?}"
    );
}

/// An SVG drawn by an `<image>` fills the box with its picture's own texels, not its smaller canvas, as on the PC.
#[test]
fn a_story_svgs_svg_image_fills_its_box_with_its_own_texels() {
    let (scale, offset) = engine::place_svg_picture(true, ([0.5; 2], [0.0; 2]), None, [753, 63]);
    assert_eq!((scale, offset), ([1.0 / 753.0, 1.0 / 63.0], [0.0; 2]));
}
