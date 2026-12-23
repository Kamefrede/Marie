use gfx::{Blend, DrawList, Filter, Pass, Program, Quad, Renderer as _, Source, Target};

/// Texels the cases filter, straight and opaque.
const TEXELS: [[u8; 3]; 5] = [
    [0, 0, 0],
    [255, 255, 255],
    [200, 100, 30],
    [12, 140, 90],
    [128, 128, 128],
];

/// `TEXELS` drawn side by side through `filter` with no blend: each texel's filtered colour.
fn draw(renderer: &mut render_wgpu::Renderer, filter: Filter) -> Vec<[u8; 3]> {
    let rgba: Vec<u8> = TEXELS
        .iter()
        .flat_map(|&[r, g, b]| [r, g, b, 255])
        .collect();
    let texture = renderer.upload(5, 1, &rgba).unwrap();
    let quad = Quad {
        source: Source::Texture(texture),
        uv: [0.0, 0.0, 1.0, 1.0],
        corners: [[0.0, 0.0], [0.0, 1.0], [5.0, 0.0], [5.0, 1.0]],
        colour: [1.0; 4],
        program: Program::Filtered {
            filter,
            premultiply: false,
        },
        blend: Blend::Alpha,
        pc_texels: None,
    };
    let list = DrawList {
        passes: vec![Pass {
            target: Target::Display,
            clear: [0, 0, 0, 255],
            quads: vec![quad],
        }],
    };
    renderer.submit(&list).unwrap();
    let frame = renderer.read_frame().unwrap();
    renderer.free(texture);
    frame
        .as_chunks::<4>()
        .0
        .iter()
        .take(5)
        .map(|&[red, green, blue, _]| [red, green, blue])
        .collect()
}

/// Black and white side by side, drawn through `filter` as one pixel halfway between them: the blend of the two
/// filtered texels, as the PC samples its baked picture.
fn draw_between(renderer: &mut render_wgpu::Renderer, filter: Filter) -> [u8; 3] {
    let texture = renderer
        .upload(2, 1, &[0, 0, 0, 255, 255, 255, 255, 255])
        .unwrap();
    let quad = Quad {
        source: Source::Texture(texture),
        uv: [0.0, 0.0, 1.0, 1.0],
        corners: [[0.0, 0.0], [0.0, 1.0], [1.0, 0.0], [1.0, 1.0]],
        colour: [1.0; 4],
        program: Program::Filtered {
            filter,
            premultiply: false,
        },
        blend: Blend::Alpha,
        pc_texels: None,
    };
    let list = DrawList {
        passes: vec![Pass {
            target: Target::Display,
            clear: [0, 0, 0, 255],
            quads: vec![quad],
        }],
    };
    renderer.submit(&list).unwrap();
    let frame = renderer.read_frame().unwrap();
    renderer.free(texture);
    let [red, green, blue, _] = frame.as_chunks::<4>().0[0];
    [red, green, blue]
}

/// Black and white at col's full weight, blended halfway: the PC's mean of the two baked texels, (0 + 255) / 2,
/// (0 + 254) / 2, (0 + 253) / 2. Filtering the sampled mid grey instead gives 254, 161, 0.
fn between_failure(renderer: &mut render_wgpu::Renderer, hls: [u8; 3]) -> Option<String> {
    let between = draw_between(renderer, Filter::Col { weight: 255, hls });
    let pc = [127.5, 127.0, 126.5];
    let off = between
        .iter()
        .zip(pc)
        .any(|(&got, want)| (f32::from(got) - want).abs() > 1.0);
    off.then(|| format!("between black and white: {between:?}, want {pc:?}"))
}

/// Red 220, green 251, blue 0, whose luminance sum lies just over 213, at col's full weight: the PC's table entry
/// 213. One f32 sum truncates it to 212.
fn luminance_failure(renderer: &mut render_wgpu::Renderer, hls: [u8; 3]) -> Option<String> {
    let filter = Filter::Col { weight: 255, hls };
    let texture = renderer.upload(1, 1, &[220, 251, 0, 255]).unwrap();
    let quad = Quad {
        source: Source::Texture(texture),
        uv: [0.0, 0.0, 1.0, 1.0],
        corners: [[0.0, 0.0], [0.0, 1.0], [1.0, 0.0], [1.0, 1.0]],
        colour: [1.0; 4],
        program: Program::Filtered {
            filter,
            premultiply: false,
        },
        blend: Blend::Alpha,
        pc_texels: None,
    };
    let list = DrawList {
        passes: vec![Pass {
            target: Target::Display,
            clear: [0, 0, 0, 255],
            quads: vec![quad],
        }],
    };
    renderer.submit(&list).unwrap();
    let frame = renderer.read_frame().unwrap();
    renderer.free(texture);
    let [red, green, blue, _] = frame.as_chunks::<4>().0[0];
    let [want_red, want_green, want_blue, _] = filter.table()[213];
    let (got, want) = ([red, green, blue], [want_red, want_green, want_blue]);
    assert_ne!(
        filter.table()[212],
        filter.table()[213],
        "entries 212 and 213 must differ to test"
    );
    (got != want).then(|| format!("luminance 213: {got:?}, want {want:?}"))
}

/// Runs on the main thread (`harness = false`), as `mask` does: Dozen faults at exit when opened from a harness thread.
/// The expected colours are picture-filters-2's model.py of the PC's bake (evidence/picture-filters-3/scripts/expect.py).
fn main() {
    let mut renderer = render_wgpu::Renderer::headless(render_wgpu::Grid::Display).unwrap();
    let orange = [27, 127, 255];
    let dark_slate_gray = [127, 63, 64];
    let cases: [(&str, Filter, [[u8; 3]; 5]); 6] = [
        (
            "inv 100",
            Filter::Inv { weight: 255 },
            [
                [255, 255, 255],
                [0, 0, 0],
                [55, 155, 225],
                [243, 115, 165],
                [127, 127, 127],
            ],
        ),
        (
            "inv 50",
            Filter::Inv { weight: 127 },
            [
                [127, 127, 127],
                [128, 128, 128],
                [128, 127, 127],
                [127, 128, 127],
                [128, 128, 128],
            ],
        ),
        (
            "col orange 20",
            Filter::Col {
                weight: 51,
                hls: orange,
            },
            [
                [0, 0, 0],
                [255, 255, 255],
                [208, 110, 24],
                [47, 136, 72],
                [153, 134, 103],
            ],
        ),
        (
            "col orange 100",
            Filter::Col {
                weight: 255,
                hls: orange,
            },
            [
                [0, 0, 0],
                [255, 254, 253],
                [240, 152, 0],
                [190, 120, 0],
                [254, 161, 0],
            ],
        ),
        (
            "col darkslategray 20",
            Filter::Col {
                weight: 51,
                hls: dark_slate_gray,
            },
            [
                [0, 0, 0],
                [223, 236, 236],
                [169, 95, 38],
                [16, 124, 84],
                [112, 118, 118],
            ],
        ),
        (
            "col darkslategray 100",
            Filter::Col {
                weight: 255,
                hls: dark_slate_gray,
            },
            [
                [0, 0, 0],
                [94, 157, 156],
                [44, 73, 73],
                [35, 58, 58],
                [47, 78, 78],
            ],
        ),
    ];
    let mut failures = Vec::new();
    for (name, filter, expected) in cases {
        let got = draw(&mut renderer, filter);
        if got != expected {
            failures.push(format!("{name}: {got:?}, want {expected:?}"));
        }
    }
    failures.extend(between_failure(&mut renderer, orange));
    failures.extend(luminance_failure(&mut renderer, orange));
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
