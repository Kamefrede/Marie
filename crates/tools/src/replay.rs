//! `tools replay`: builds build step 3's scene change (`art_bench::replay`) from `data4`, draws frames 0 to the last
//! one asked for through the wgpu renderer, and writes each asked frame as `desktop/frame-N.ppm` with its quad-edge
//! band as `edges-N.pgm`. It also writes `vita/`, the art benchmark's data folder for the same replay: every
//! archive file the change read, under `replay/` by archive path, and a `plan.txt` naming the same frames.

use std::cell::RefCell;
use std::fs::{self, File};
use std::os::unix::fs::FileExt;
use std::path::Path;

use art_bench::replay;
use format::cfi::RotateKey;
use gfx::{HEIGHT, Renderer as _, Target, WIDTH};
use res::{Source as _, Storage, Vfs};

struct Archive(File);

impl Storage for Archive {
    fn read_at(&self, _archive: u8, offset: u64, buf: &mut [u8]) -> Result<(), String> {
        self.0
            .read_exact_at(buf, offset)
            .map_err(|error| format!("data4 at {offset}: {error}"))
    }
}

pub fn run(data4: &Path, out: &Path, frames: &[u32]) -> Result<(), String> {
    let last_frame = *frames.iter().max().ok_or("no frames asked for")?;
    let archive = File::open(data4).map_err(|error| format!("{}: {error}", data4.display()))?;
    let vfs = Vfs::mount(Archive(archive), vec![RotateKey::ACTA_EST_FABULA])?;
    let read_paths = RefCell::new(Vec::new());
    let read = |path: &str| {
        let entry = vfs
            .lookup(path)
            .ok_or_else(|| format!("{path} is not in data4"))?;
        let len = usize::try_from(entry.read_len()).map_err(|error| error.to_string())?;
        let bytes = vfs.read(entry, 0, len)?;
        read_paths
            .borrow_mut()
            .push((path.to_owned(), bytes.clone()));
        Ok(bytes)
    };
    let mut renderer = render_wgpu::Renderer::headless(render_wgpu::Grid::Display)?;
    let scene = replay::scene(&mut renderer, &read)?;

    let desktop = out.join("desktop");
    let bench = out.join("vita");
    for dir in [&desktop, &bench] {
        fs::create_dir_all(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    }
    for frame in 0..=last_frame {
        let list = scene.frame(replay::frame_time(frame));
        renderer.submit(&list)?;
        if !frames.contains(&frame) {
            continue;
        }
        let rgba = renderer.read_frame()?;
        let rgb: Vec<u8> = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|pixel| &pixel[..3])
            .copied()
            .collect();
        write(
            &desktop.join(format!("frame-{frame}.ppm")),
            &image("P6", &rgb),
        )?;
        write(
            &out.join(format!("edges-{frame}.pgm")),
            &image("P5", &edge_band(&list)),
        )?;
        println!(
            "frame {frame}: {} passes, {} quads, draw list {:016x}",
            list.passes.len(),
            list.passes
                .iter()
                .map(|pass| pass.quads.len())
                .sum::<usize>(),
            replay::list_hash(&list)
        );
    }
    let files = read_paths.into_inner();
    for (path, bytes) in &files {
        let to = bench.join("replay").join(path);
        if let Some(dir) = to.parent() {
            fs::create_dir_all(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
        }
        write(&to, bytes)?;
    }
    let frames: Vec<String> = frames.iter().map(u32::to_string).collect();
    write(
        &bench.join("plan.txt"),
        format!("replay replay {}\n", frames.join(" ")).as_bytes(),
    )?;
    println!(
        "{} archive files copied for the Vita into {}",
        files.len(),
        bench.display()
    );
    Ok(())
}

/// `tools shade`: draws `art_bench::shade` through wgpu, writes each asked frame as `desktop/shade-N.ppm`, and the art
/// benchmark's `vita/plan.txt` for the same frames.
pub fn run_shade(out: &Path, frames: &[u32]) -> Result<(), String> {
    let last_frame = *frames.iter().max().ok_or("no frames asked for")?;
    let mut renderer = render_wgpu::Renderer::headless(render_wgpu::Grid::Display)?;
    let scene = art_bench::shade::scene(&mut renderer)?;
    let desktop = out.join("desktop");
    let bench = out.join("vita");
    for dir in [&desktop, &bench] {
        fs::create_dir_all(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    }
    for frame in 0..=last_frame {
        renderer.submit(&scene.frame(art_bench::shade::frame_time(frame)))?;
        if !frames.contains(&frame) {
            continue;
        }
        let rgb: Vec<u8> = renderer
            .read_frame()?
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|pixel| &pixel[..3])
            .copied()
            .collect();
        write(
            &desktop.join(format!("shade-{frame}.ppm")),
            &image("P6", &rgb),
        )?;
    }
    let frames: Vec<String> = frames.iter().map(u32::to_string).collect();
    write(
        &bench.join("plan.txt"),
        format!("shade {}\n", frames.join(" ")).as_bytes(),
    )
}

/// 255 for each pixel whose centre lies within one pixel of a display-pass quad's edge, 0 elsewhere: where two
/// rasterisers may disagree about coverage.
fn edge_band(list: &gfx::DrawList) -> Vec<u8> {
    let (width, height) = (WIDTH as usize, HEIGHT as usize);
    let mut band = vec![0; width * height];
    let display = list
        .passes
        .iter()
        .filter(|pass| pass.target == Target::Display);
    for quad in display.flat_map(|pass| &pass.quads) {
        let [[left, top], .., [right, bottom]] = quad.corners;
        let near = |centre: f32, edge: f32| (centre - edge).abs() <= 1.0;
        let within = |centre: f32, low: f32, high: f32| centre >= low - 1.0 && centre <= high + 1.0;
        for (y, row) in band.chunks_exact_mut(width).enumerate() {
            let cy = centre(y);
            if !within(cy, top, bottom) {
                continue;
            }
            for (x, pixel) in row.iter_mut().enumerate() {
                let cx = centre(x);
                let on_vertical = near(cx, left) || near(cx, right);
                let on_horizontal = within(cx, left, right) && (near(cy, top) || near(cy, bottom));
                if on_vertical || on_horizontal {
                    *pixel = 255;
                }
            }
        }
    }
    band
}

#[allow(clippy::cast_precision_loss, reason = "pixel indices stay below 2^24")]
fn centre(index: usize) -> f32 {
    index as f32 + 0.5
}

fn image(magic: &str, pixels: &[u8]) -> Vec<u8> {
    let mut bytes = format!("{magic}\n{WIDTH} {HEIGHT}\n255\n").into_bytes();
    bytes.extend_from_slice(pixels);
    bytes
}

fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    fs::write(path, bytes).map_err(|error| format!("{}: {error}", path.display()))
}
