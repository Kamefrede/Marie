//! Draws a `<cg wipe='shade'>` on the PC's grid from two PC grabs, the old screen and the new, and compares it with a
//! PC grab of the shade at the same blur steps and alpha.
//!
//! Usage: `shade_pc <old.ppm> <new.ppm> <out dir> <steps>:<alpha>:<pc.ppm>...`
//! Prints, per frame, the mean and the worst difference a channel, and writes ours as `ours-<steps>.ppm`.

use std::path::Path;

use gfx::{Blend, CaptureSlot, Renderer as _};
use render_wgpu::{Grid, Renderer};
use scene::{Content, Ease, Layer, Scene, Tile, Tween};

const STEP: u64 = 1_000_000 / 60;
const PC: [u32; 2] = [1280, 720];

fn read_ppm(path: &str) -> Result<Vec<u8>, String> {
    let bytes = std::fs::read(path).map_err(|error| format!("{path}: {error}"))?;
    let header = format!("P6\n{} {}\n255\n", PC[0], PC[1]);
    let body = bytes
        .strip_prefix(header.as_bytes())
        .ok_or_else(|| format!("{path}: not a {}x{} P6", PC[0], PC[1]))?;
    Ok(body
        .as_chunks::<3>()
        .0
        .iter()
        .flat_map(|rgb| [rgb[0], rgb[1], rgb[2], 255])
        .collect())
}

fn write_ppm(path: &Path, rgba: &[u8]) -> Result<(), String> {
    let mut bytes = format!("P6\n{} {}\n255\n", PC[0], PC[1]).into_bytes();
    bytes.extend(
        rgba.as_chunks::<4>()
            .0
            .iter()
            .flat_map(|pixel| [pixel[0], pixel[1], pixel[2]]),
    );
    std::fs::write(path, bytes).map_err(|error| format!("{}: {error}", path.display()))
}

fn picture(texture: gfx::TextureId) -> Layer {
    Layer {
        content: Content::Picture(vec![Tile {
            texture,
            x: 0,
            y: 0,
            width: PC[0],
            height: PC[1],
            shown: PC,
            border: 0,
        }]),
        scale: [0.75; 2],
        turn: 0.0,
        // The PC's grid starts at display row 2.
        offset: [0.0, 2.0],
        opacity: Tween::constant(1.0),
        blend: Blend::Alpha,
        filter: None,
    }
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [old, new, out, frames @ ..] = args.as_slice() else {
        return Err(
            "usage: shade_pc <old.ppm> <new.ppm> <out dir> <steps>:<alpha>:<pc.ppm>...".to_owned(),
        );
    };
    let mut renderer = Renderer::headless(Grid::Pc)?;
    let white = renderer.upload(1, 1, &[255; 4])?;
    let old = renderer.upload(PC[0], PC[1], &read_ppm(old)?)?;
    let new = renderer.upload(PC[0], PC[1], &read_ppm(new)?)?;
    for frame in frames {
        let [steps, alpha, pc] = frame.split(':').collect::<Vec<_>>()[..] else {
            return Err(format!("{frame}: want <steps>:<alpha>:<pc.ppm>"));
        };
        let steps: u64 = steps.parse().map_err(|_| format!("{frame}: steps"))?;
        let alpha = u8::from_str_radix(alpha.trim_start_matches("0x"), 16)
            .map_err(|_| format!("{frame}: alpha in hex"))?;
        let mut scene = Scene {
            white,
            layers: vec![picture(old)],
            window: Vec::new(),
            overlap: None,
            effect: None,
        };
        scene.begin_shade(
            0,
            0,
            1_000_000,
            CaptureSlot(0),
            CaptureSlot(2),
            format::tf::Aspect::Wide,
        );
        scene.layers = vec![picture(new)];
        // A frame takes the steps since the frame before: from the capture, one frame of an odd count's first step,
        // then two a frame, so each frame draws on the one before.
        let mut times = vec![0];
        times.extend(
            (steps % 2..=steps)
                .step_by(2)
                .filter(|&n| n > 0)
                .map(|n| n * STEP),
        );
        let last = times.len() - 1;
        for (index, &time) in times.iter().enumerate() {
            if index == last {
                let overlap = scene.overlap.as_mut().ok_or("the shade ended")?;
                // A constant tween has no length, and the shade would end: hold the PC's alpha over a long one.
                let progress = 1.0 - (f32::from(alpha) + 0.5) / 255.0;
                overlap.progress = Tween {
                    start: 0,
                    duration: 60_000_000,
                    from: progress,
                    to: progress,
                    ease: Ease::Linear,
                };
            }
            renderer.submit(&scene.frame(time))?;
        }
        let ours = renderer.read_frame()?;
        let pc = read_ppm(pc)?;
        let diffs: Vec<i16> = ours
            .as_chunks::<4>()
            .0
            .iter()
            .zip(pc.as_chunks::<4>().0.iter())
            .flat_map(|(a, b)| {
                (0..3).map(move |channel| i16::from(a[channel]) - i16::from(b[channel]))
            })
            .collect();
        let sum = |value: fn(i16) -> i16| {
            diffs
                .iter()
                .map(|&diff| i64::from(value(diff)))
                .sum::<i64>()
        };
        #[allow(clippy::cast_precision_loss, reason = "means for a report")]
        let [mean, signed] =
            [sum(i16::abs), sum(|diff| diff)].map(|total| total as f64 / diffs.len() as f64);
        let worst = diffs
            .iter()
            .map(|diff| diff.unsigned_abs())
            .max()
            .unwrap_or(0);
        let over8 = diffs.iter().filter(|diff| diff.unsigned_abs() > 8).count();
        println!(
            "steps {steps} alpha {alpha:#04x}: mean {mean:.3}, ours minus the PC {signed:+.3}, worst {worst}, channels over 8: {over8}"
        );
        write_ppm(&Path::new(out).join(format!("ours-{steps}.ppm")), &ours)?;
    }
    Ok(())
}
