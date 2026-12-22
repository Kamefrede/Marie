//! The bordered tiles sample exactly as the whole picture does, trilinear, at every scale (row 74, design B).

use codec::tiles::{self, BORDER, CONTENT, Level};

fn picture(width: u32, height: u32) -> Level {
    let rgba = (0..width * height)
        .flat_map(|n| {
            let (x, y) = (n % width, n / width);
            [
                x * 37 + y * 11,
                x * y + 3 * y,
                (x ^ y) * 29,
                255 - (x + y) % 7,
            ]
            .map(|value| u8::try_from(value % 256).unwrap())
        })
        .collect();
    Level {
        width,
        height,
        rgba,
    }
}

fn lerp(from: f64, to: f64, weight: f64) -> f64 {
    (to - from).mul_add(weight, from)
}

/// Bilinear at texel coordinates `at`, texel centres at half integers, clamped to the edge.
fn bilinear(level: &Level, at: [f64; 2]) -> [f64; 4] {
    let texel = |column: i64, row: i64| {
        let column = usize::try_from(column.clamp(0, i64::from(level.width) - 1)).unwrap();
        let row = usize::try_from(row.clamp(0, i64::from(level.height) - 1)).unwrap();
        let start = (row * level.width as usize + column) * 4;
        std::array::from_fn::<f64, 4, _>(|channel| f64::from(level.rgba[start + channel]))
    };
    let corner = at.map(|coordinate| coordinate - 0.5);
    let floor = corner.map(f64::floor);
    let weight = [corner[0] - floor[0], corner[1] - floor[1]];
    #[expect(
        clippy::cast_possible_truncation,
        reason = "texel indices of a small test picture"
    )]
    let [left, top] = floor.map(|coordinate| coordinate as i64);
    let near = [texel(left, top), texel(left + 1, top)];
    let far = [texel(left, top + 1), texel(left + 1, top + 1)];
    std::array::from_fn(|channel| {
        let upper = lerp(near[0][channel], near[1][channel], weight[0]);
        let lower = lerp(far[0][channel], far[1][channel], weight[0]);
        lerp(upper, lower, weight[1])
    })
}

fn trilinear(levels: [&Level; 2], at: [f64; 2], lod: f64) -> [f64; 4] {
    let near = bilinear(levels[0], at);
    let far = bilinear(levels[1], at.map(|coordinate| coordinate / 2.0));
    std::array::from_fn(|channel| lerp(near[channel], far[channel], lod))
}

#[test]
fn tiles_sample_as_the_whole_picture_at_every_scale() {
    for (width, height) in [(601, 433), (1600, 1200), (252, 256), (5, 3)] {
        let whole = picture(width, height);
        let level1 = tiles::box_level(&whole);
        let cut = tiles::cut(&whole);
        let columns_of_tiles = width.div_ceil(CONTENT) as usize;
        for texels_per_pixel in [1.0, 1.25, 1.6667, 2.0, 0.75, 1.1] {
            let lod = f64::log2(texels_per_pixel).clamp(0.0, 1.0);
            let pixels = [width, height].map(|side| (f64::from(side) / texels_per_pixel).ceil());
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a small pixel count"
            )]
            let [columns, rows] = pixels.map(|side| side as u32);
            for row in 0..rows {
                for column in 0..columns {
                    let u = (f64::from(column) + 0.5) * texels_per_pixel;
                    let v = (f64::from(row) + 0.5) * texels_per_pixel;
                    if u >= f64::from(width) || v >= f64::from(height) {
                        continue;
                    }
                    #[expect(
                        clippy::cast_possible_truncation,
                        clippy::cast_sign_loss,
                        reason = "a texel coordinate inside a small picture"
                    )]
                    let slot = [u, v].map(|at| at as usize / CONTENT as usize);
                    let tile = &cut[slot[1] * columns_of_tiles + slot[0]];
                    let shift = |start: u32| f64::from(BORDER) - f64::from(start);
                    let got = trilinear(
                        [&tile.levels[0], &tile.levels[1]],
                        [u + shift(tile.x), v + shift(tile.y)],
                        lod,
                    );
                    let want = trilinear([&whole, &level1], [u, v], lod);
                    let off = got
                        .iter()
                        .zip(want)
                        .map(|(got, want)| (got - want).abs())
                        .fold(0.0, f64::max);
                    assert!(
                        off < 1e-9,
                        "{width}x{height} at {texels_per_pixel}: ({u}, {v}) off by {off}"
                    );
                }
            }
        }
    }
}

#[test]
fn tiles_cover_the_picture_once_in_whole_blocks() {
    let whole = picture(1600, 1200);
    let cut = tiles::cut(&whole);
    assert_eq!(cut.len(), 7 * 5);
    let covered: u32 = cut.iter().map(|tile| tile.shown[0] * tile.shown[1]).sum();
    assert_eq!(covered, 1600 * 1200);
    for tile in &cut {
        let [near, far] = &tile.levels;
        assert!(near.width.is_power_of_two() && near.width >= 8 && near.width <= tiles::TILE);
        assert_eq!([far.width, far.height], [near.width / 2, near.height / 2]);
    }
}

#[test]
fn the_box_level_rounds_half_up() {
    let level = Level {
        width: 2,
        height: 2,
        rgba: [
            [0, 1, 2, 255],
            [0, 1, 1, 255],
            [0, 0, 1, 255],
            [1, 0, 1, 255],
        ]
        .concat(),
    };
    assert_eq!(tiles::box_level(&level).rgba, [0, 1, 1, 255]);
}
