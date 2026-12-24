//! A save slot's 213x160 thumbnail, drawn from `codec::tiles::whole`'s two levels where the file screen places it at
//! 960x544, against the PC's read (leftovers-5 `thumb_model.py`): a 256x256 texture of 2 levels, linear in min, mag
//! and mip, at the LOD of the larger texels-per-pixel, sampled at the pixel's corner half a texel on. Made-up noise,
//! the hardest case for a one-level upload (max 136 of 255 off there).

use codec::tiles::{Level, whole};
use gfx::{HEIGHT, Renderer as _, WIDTH};
use saves::slot::Thumbnail;
use scene::{Content, Layer, Scene, Tile, Tween};

const THUMB: [u32; 2] = [213, 160];
/// The file screen's `item_thumbnl` on the PC's 1280x720 page, and that page's place on the display.
const RECT: [f32; 4] = [143.0, 190.0, 197.0, 111.0];
const SCALE: f32 = 0.75;
const TOP: f32 = 2.0;

fn noise() -> Vec<u8> {
    let mut seed: u32 = 12_345;
    (0..THUMB[0] * THUMB[1])
        .flat_map(|_| {
            let mut channel = || {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345) & 0x7fff_ffff;
                u8::try_from(seed >> 23 & 255).unwrap()
            };
            [channel(), channel(), channel(), 255]
        })
        .collect()
}

/// Level `level`'s red at texel coordinate `at`, texel centres at `i + 0.5`, wrapping as the PC's sampler.
fn bilinear(level: &Level, at: [f64; 2]) -> f64 {
    let [left, top] = at.map(|coordinate| (coordinate - 0.5).floor());
    let [across, down] = [at[0] - 0.5 - left, at[1] - 0.5 - top];
    #[allow(
        clippy::cast_possible_truncation,
        reason = "texel indices on a 256-texel texture"
    )]
    let texel = |column: f64, row: f64| {
        let column = (column as i64).rem_euclid(i64::from(level.width));
        let row = (row as i64).rem_euclid(i64::from(level.height));
        f64::from(level.rgba[usize::try_from((row * i64::from(level.width) + column) * 4).unwrap()])
    };
    let upper = texel(left, top).mul_add(1.0 - across, texel(left + 1.0, top) * across);
    let lower = texel(left, top + 1.0).mul_add(1.0 - across, texel(left + 1.0, top + 1.0) * across);
    upper.mul_add(1.0 - down, lower * down)
}

/// A save made in 4:3 lists the stage between its bars: the capture is the whole display, and the slot is 16:9.
fn a_4_3_save_keeps_its_bars(renderer: &mut render_wgpu::Renderer) {
    let white = renderer.upload(1, 1, &[255; 4]).unwrap();
    let page = Layer {
        content: Content::Fill {
            colour: [255; 4],
            rect: [0.0, 0.0, 800.0, 600.0],
        },
        scale: [1.2; 2],
        turn: 0.0,
        offset: [0.0, -88.0],
        opacity: Tween::constant(1.0),
        blend: gfx::Blend::Alpha,
        filter: None,
        standard: None,
    };
    let mut scene = Scene::new(white);
    scene.layers = vec![page];
    scene.staged = 1;
    let mut lit = |aspect| {
        scene.aspect = aspect;
        renderer.submit(&scene.frame(0)).unwrap();
        let frame = renderer.read_frame().unwrap();
        let Thumbnail(rgba) = Thumbnail::scaled(WIDTH as usize, HEIGHT as usize, &frame);
        let row = &rgba[80 * THUMB[0] as usize * 4..][..THUMB[0] as usize * 4];
        let reds: Vec<u8> = row.iter().step_by(4).copied().collect();
        [0, 255].map(|level| {
            let lit = |red: &u8| *red != 0 && *red >= level;
            (reds.iter().position(lit), reds.iter().rposition(lit))
        })
    };
    assert_eq!(lit(format::tf::Aspect::Wide), [(Some(0), Some(212)); 2]);
    // The 120 px bars are 26.6 of its 213 columns: 26 black, one mixed on each side.
    assert_eq!(
        lit(format::tf::Aspect::Standard),
        [(Some(26), Some(186)), (Some(27), Some(185))]
    );
}

/// Runs on the main thread (`harness = false`), as `mask` does: Dozen faults at exit when opened from a harness thread.
fn main() {
    let mut renderer = render_wgpu::Renderer::headless(render_wgpu::Grid::Display).unwrap();
    a_4_3_save_keeps_its_bars(&mut renderer);
    let rgba = noise();
    let levels = whole(THUMB[0], THUMB[1], &rgba).unwrap();
    let [level, boxed] = &levels;
    let texture = renderer
        .upload_levels(&[
            (level.width, level.height, &level.rgba),
            (boxed.width, boxed.height, &boxed.rgba),
        ])
        .unwrap();
    let white = renderer.upload(1, 1, &[255; 4]).unwrap();
    let [left, top, width, height] = RECT;
    let thumbnail = Layer {
        content: Content::Picture(vec![Tile {
            texture,
            x: 0,
            y: 0,
            width: level.width,
            height: level.height,
            shown: THUMB,
            border: 0,
        }]),
        scale: [width * SCALE / 213.0, height * SCALE / 160.0],
        turn: 0.0,
        offset: [left * SCALE, top.mul_add(SCALE, TOP)],
        opacity: Tween::constant(1.0),
        blend: gfx::Blend::Alpha,
        filter: None,
        standard: None,
    };
    let scene = Scene {
        white,
        layers: vec![thumbnail],
        window: Vec::new(),
        overlap: None,
        effect: None,
        aspect: format::tf::Aspect::Wide,
        staged: 0,
    };
    renderer.submit(&scene.frame(0)).unwrap();
    let frame = renderer.read_frame().unwrap();

    let (left, top) = (f64::from(left * SCALE), f64::from(top.mul_add(SCALE, TOP)));
    let (width, height) = (f64::from(width * SCALE), f64::from(height * SCALE));
    let (across, down) = (213.0 / width, 160.0 / height);
    let lod = across.max(down).log2().clamp(0.0, 1.0);
    let (mut worst, mut over, mut count) = (0, 0, 0);
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "pixels on the display"
    )]
    for y in top.ceil() as usize..(top + height).ceil() as usize {
        for x in left.ceil() as usize..(left + width).ceil() as usize {
            #[allow(clippy::cast_precision_loss, reason = "pixels on the display")]
            let (u, v) = (
                (x as f64 - left).mul_add(across, 0.5),
                (y as f64 - top).mul_add(down, 0.5),
            );
            let near = bilinear(level, [u, v]);
            let far = bilinear(boxed, [u / 2.0, v / 2.0]);
            let pc = (far - near).mul_add(lod, near).round();
            let got = f64::from(frame[(y * WIDTH as usize + x) * 4]);
            let off = (pc - got).abs();
            worst = worst.max(off as u32);
            over += usize::from(off > 1.0);
            count += 1;
        }
    }
    println!("{count} px, max |PC - ours| {worst} of 255, {over} px over 1 (LOD {lod:.3})");
    assert!(worst <= 2, "the thumbnail reads {worst} of 255 off the PC");
}
