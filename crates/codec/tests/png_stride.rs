//! A PNG decoded into rows wider than its pixels matches the packed decode row for row.

fn grey_png(width: u32, height: u32) -> Vec<u8> {
    let mut file = Vec::new();
    let mut encoder = png::Encoder::new(&mut file, width, height);
    encoder.set_color(png::ColorType::Grayscale);
    let mut writer = encoder.write_header().expect("header");
    let pixels: Vec<u8> = (0..width * height).map(|i| (i * 7 % 251) as u8).collect();
    writer.write_image_data(&pixels).expect("pixels");
    writer.finish().expect("finish");
    file
}

#[test]
fn strided_rows_match_packed_rows() {
    let (width, height) = (13, 5);
    let file = grey_png(width, height);
    let mut packed = Vec::new();
    codec::decode_png(&file, &mut packed).expect("packed decode");
    let stride = 16 * 4;
    let mut strided = vec![0xAA; stride * height as usize];
    let png = codec::Png::read(&file).expect("header");
    assert_eq!(png.image, codec::Image { width, height });
    png.decode_into(&mut strided, stride)
        .expect("strided decode");
    for (row, packed_row) in packed.chunks_exact(width as usize * 4).enumerate() {
        assert_eq!(
            &strided[row * stride..row * stride + packed_row.len()],
            packed_row
        );
    }
}
