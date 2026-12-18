//! Renders synthetic outlines and requires FreeType 2.7.1's exact bytes. The expected files came from the 2.7.1
//! smooth renderer (32-bit build) through `FT_Outline_Get_Bitmap`, placed as `ftsmooth.c` places a glyph; FreeType
//! 2.15.0 renders all three differently. Each file holds i32 left, top, width and rows (little endian), then the
//! coverage bytes, top row first.

use glyph::raster::{Bitmap, EVEN_ODD_FILL, Outline, TAG_CUBIC, TAG_ON, Vector, render};

fn expected(bytes: &[u8]) -> Bitmap {
    let word = |at: usize| i32::from_le_bytes(bytes[at..at + 4].try_into().expect("four bytes"));
    let size = |at: usize| u32::try_from(word(at)).expect("a size");
    Bitmap {
        left: word(0),
        top: word(4),
        width: size(8),
        rows: size(12),
        buffer: bytes[16..].to_vec(),
    }
}

fn points(coordinates: &[(i32, i32)]) -> Vec<Vector> {
    coordinates.iter().map(|&(x, y)| Vector { x, y }).collect()
}

#[test]
fn tilted_square_matches_freetype_2_7_1() {
    let points = points(&[(-37, 201), (1307, -101), (1609, 1243), (265, 1545)]);
    let outline = Outline {
        points: &points,
        tags: &[TAG_ON; 4],
        contours: &[3],
        flags: 0,
    };
    assert_eq!(
        render(&outline),
        Ok(expected(include_bytes!("expected/square.bin")))
    );
}

/// Two cubic circles, the inner one wound the other way, as a CFF "o" is built.
#[test]
fn cubic_ring_matches_freetype_2_7_1() {
    let (cx, cy) = (1203, -211);
    let mut coordinates = Vec::new();
    let mut tags = Vec::new();
    let mut contours = Vec::new();
    for (contour, radius) in [(0, 1050), (1, 582)] {
        let handle = radius * 5523 / 10000;
        let circle = [
            (0, radius),
            (handle, radius),
            (radius, handle),
            (radius, 0),
            (radius, -handle),
            (handle, -radius),
            (0, -radius),
            (-handle, -radius),
            (-radius, -handle),
            (-radius, 0),
            (-radius, handle),
            (-handle, radius),
        ];
        let (shift_x, shift_y) = if contour == 0 { (0, 0) } else { (17, -29) };
        for step in 0..12 {
            let at = if contour == 0 { step } else { (12 - step) % 12 };
            let (x, y) = circle[at];
            coordinates.push((cx + x + shift_x, cy + y + shift_y));
            tags.push(if at % 3 == 0 { TAG_ON } else { TAG_CUBIC });
        }
        contours.push(u16::try_from(coordinates.len() - 1).expect("a small outline"));
    }
    let points = points(&coordinates);
    let outline = Outline {
        points: &points,
        tags: &tags,
        contours: &contours,
        flags: 0,
    };
    assert_eq!(
        render(&outline),
        Ok(expected(include_bytes!("expected/ring.bin")))
    );
}

/// All off-curve conic points, so every on-curve point is implicit, filled even-odd: the TrueType path the game's CFF
/// fonts never take.
#[test]
fn conic_blob_matches_freetype_2_7_1() {
    let points = points(&[
        (300, -40),
        (900, 100),
        (1000, 700),
        (620, 1100),
        (100, 900),
        (-80, 400),
    ]);
    let outline = Outline {
        points: &points,
        tags: &[0; 6],
        contours: &[5],
        flags: EVEN_ODD_FILL,
    };
    assert_eq!(
        render(&outline),
        Ok(expected(include_bytes!("expected/conic.bin")))
    );
}
