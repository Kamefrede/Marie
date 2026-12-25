use gfx::{Blend, DrawList, Pass, Program, Quad, Renderer as _, Source, Target, WIDTH};

const SIDE: u32 = 256;

const fn quad(texture: gfx::TextureId, side: f32, program: Program, blend: Blend) -> Quad {
    Quad {
        source: Source::Texture(texture),
        uv: [0.0, 0.0, 1.0, 1.0],
        corners: [[0.0, 0.0], [0.0, side], [side, 0.0], [side, side]],
        colour: [1.0; 4],
        program,
        blend,
        pc_texels: None,
    }
}

fn draw(renderer: &mut render_wgpu::Renderer, quads: Vec<Quad>) -> Vec<u8> {
    let list = DrawList {
        passes: vec![Pass {
            target: Target::Display,
            clear: [0, 0, 0, 255],
            quads,
        }],
    };
    renderer.submit(&list).unwrap();
    renderer.read_frame().unwrap()
}

fn weight(renderer: &mut render_wgpu::Renderer, mask: u8, sweep: i16) -> u8 {
    let texture = renderer.upload(1, 1, &[0, 0, 0, mask]).unwrap();
    let frame = draw(
        renderer,
        vec![quad(
            texture,
            8.0,
            Program::MaskWeight { sweep },
            Blend::Sum,
        )],
    );
    renderer.free(texture);
    frame[0]
}

/// The PC game's two mask draws, each rounded to the 8-bit target. Also whether the second sum's fraction sits within
/// [`SOURCE_STEP`] above a half, where a blend unit that keeps 12 fractional bits of its source rounds down.
fn two_step(new: u8, old: u8, weight: u8) -> (u8, bool) {
    let [new, old, weight] = [new, old, weight].map(u32::from);
    let faded = (2 * new * (255 - weight) + 255) / 510;
    let sum_x255 = faded * 255 + weight * old;
    let truncatable = (0.5..0.5 + SOURCE_STEP).contains(&(f64::from(sum_x255 % 255) / 255.0));
    let sum = ((2 * sum_x255 + 255) / 510).min(255);
    (u8::try_from(sum).unwrap(), truncatable)
}

/// One step of a blend source kept to 12 fractional bits, in bytes. D3D12 on an NVIDIA GPU blends that way.
const SOURCE_STEP: f64 = 255.0 / 4096.0;

const fn byte(index: u32, salt: u32) -> u8 {
    index
        .wrapping_add(salt)
        .wrapping_mul(2_654_435_761)
        .to_be_bytes()[0]
}

fn two_step_block(renderer: &mut render_wgpu::Renderer, sweep: i16) {
    let pixels = SIDE * SIDE;
    let new: Vec<u8> = (0..pixels)
        .flat_map(|i| [byte(i, 1), byte(i, 2), byte(i, 3), 255])
        .collect();
    let old: Vec<u8> = (0..pixels)
        .flat_map(|i| [byte(i, 4), byte(i, 5), byte(i, 6), byte(i, 7)])
        .collect();
    let new_texture = renderer.upload(SIDE, SIDE, &new).unwrap();
    let old_texture = renderer.upload(SIDE, SIDE, &old).unwrap();
    let side = f32::from(u16::try_from(SIDE).unwrap());
    let frame = draw(
        renderer,
        vec![
            quad(new_texture, side, Program::Texture, Blend::Alpha),
            quad(
                old_texture,
                side,
                Program::MaskWeight { sweep },
                Blend::Fade,
            ),
            quad(old_texture, side, Program::Mask { sweep }, Blend::Sum),
        ],
    );
    renderer.free(new_texture);
    renderer.free(old_texture);
    let (mut wrong, mut truncated) = (0, 0);
    for y in 0..SIDE {
        for x in 0..SIDE {
            let texel = usize::try_from((y * SIDE + x) * 4).unwrap();
            let pixel = usize::try_from((y * WIDTH + x) * 4).unwrap();
            let mask = i16::from(old[texel + 3]);
            let w = u8::try_from((255 - mask + sweep).clamp(0, 255)).unwrap();
            for channel in 0..3 {
                let (expected, truncatable) =
                    two_step(new[texel + channel], old[texel + channel], w);
                match frame[pixel + channel] {
                    got if got == expected => {}
                    got if truncatable && got + 1 == expected => truncated += 1,
                    _ => wrong += 1,
                }
            }
        }
    }
    assert_eq!(
        wrong, 0,
        "sweep {sweep}: {wrong} channel values off the two-step model"
    );
    println!(
        "sweep {sweep}: {truncated} of {} channel values one below, a 12-bit source",
        pixels * 3
    );
}

/// On the main thread (`harness = false`): under WSL, a process that opened Dozen from a test-harness thread faults at
/// exit.
fn main() {
    let mut renderer = render_wgpu::Renderer::headless(render_wgpu::Grid::Display).unwrap();
    // (mask byte, sweep byte, expected byte)
    let cases = [
        (255, 255, 255),
        (0, -255, 0),
        (0, 0, 255),
        (255, 0, 0),
        (51, 0, 204),
        (51, -127, 77),
        (204, 127, 178),
        (0, -127, 128),
        (255, 127, 127),
        (255, 101, 101),
        (1, -254, 0),
        (128, 1, 128),
    ];
    for (mask, sweep, expected) in cases {
        let got = weight(&mut renderer, mask, sweep);
        assert_eq!(got, expected, "mask {mask} sweep {sweep}");
    }
    for sweep in [-255, -128, 0, 77, 255] {
        two_step_block(&mut renderer, sweep);
    }
}
