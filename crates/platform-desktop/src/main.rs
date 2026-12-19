//! `marie`: the engine on the desktop. Headless for now: `marie <data4.dat> <out dir> <frames>` runs the 18+ script
//! from first boot, advancing every key wait on the next frame, draws each frame through wgpu, and writes the trace
//! (`trace.jsonl`) and the frame each picture change ends on (`change-N.ppm`).

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::BufWriter;
use std::os::unix::fs::FileExt;
use std::path::Path;
use std::process::ExitCode;

use engine::{Engine, Pictures};
use format::cfi::RotateKey;
use format::dzi::{self, Dzi};
use format::exec::Exec;
use gfx::{HEIGHT, Renderer as _, Target, TextureId, WIDTH};
use res::{Source as _, Storage, Vfs};
use scene::{Content, Layer, Tween};
use trace::Writer;

/// The recorder's save tree starts with `g_ex = 1` (the route-clear gate); the reference runs with it set.
const START_GLOBALS: &[(&str, u32)] = &[("g_ex", 1)];
const PICTURE_DIRS: [&str; 2] = ["data/picture/event", "data/picture/bg"];
const LEVEL: usize = 0;
const PITCH: u32 = 256;
/// The picture area: 960x540, 2 px below the top of the 544 px display (architecture §2.5, an assumption).
const AREA_TOP: f32 = 2.0;
const AREA_HEIGHT: f32 = 540.0;

struct Archive(File);

impl Storage for Archive {
    fn read_at(&self, _archive: u8, offset: u64, buf: &mut [u8]) -> Result<(), String> {
        self.0
            .read_exact_at(buf, offset)
            .map_err(|error| format!("data4 at {offset}: {error}"))
    }
}

struct Loader {
    vfs: Vfs<Archive>,
    renderer: render_wgpu::Renderer,
    rgba: Vec<u8>,
    pictures: HashMap<String, Layer>,
    masks: HashMap<String, TextureId>,
}

impl Loader {
    fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        let entry = self
            .vfs
            .lookup(path)
            .ok_or_else(|| format!("{path} is not in data4"))?;
        let len = usize::try_from(entry.read_len()).map_err(|error| error.to_string())?;
        self.vfs.read(entry, 0, len)
    }

    fn upload(&mut self, width: u32, height: u32) -> Result<TextureId, String> {
        self.renderer.upload(width, height, &self.rgba)
    }

    fn tile(&mut self, stem: &str) -> Result<(TextureId, u32, u32), String> {
        let image = if let Ok(file) = self.read(&format!("{stem}.webp")) {
            codec::decode_webp(&file, &mut self.rgba)
        } else {
            codec::decode_png(&self.read(&format!("{stem}.png"))?, &mut self.rgba)
        }
        .map_err(|error| format!("{stem}: {error}"))?;
        Ok((
            self.upload(image.width, image.height)?,
            image.width,
            image.height,
        ))
    }

    fn load_picture(&mut self, name: &str) -> Result<Layer, String> {
        let path = PICTURE_DIRS
            .iter()
            .map(|dir| format!("{dir}/{name}.dzi"))
            .find(|path| self.vfs.lookup(path).is_some())
            .ok_or_else(|| format!("picture {name} not found"))?;
        let bytes = self.read(&path)?;
        let dzi = Dzi::parse(&bytes).map_err(|error| format!("{path}: {error}"))?;
        let level = dzi
            .levels
            .get(LEVEL)
            .ok_or_else(|| format!("{path} has no level {LEVEL}"))?;
        let mut failure = None;
        let tiles = scene::picture(level, PITCH, |tile| {
            self.tile(&dzi::tile_stem(&path, tile))
                .map_err(|error| failure = Some(error))
                .ok()
        })
        .map_err(|tile| failure.unwrap_or_else(|| format!("tile {tile}")))?;
        let scale = to_f32(WIDTH) / to_f32(dzi.width);
        let top = AREA_TOP - (to_f32(dzi.height).mul_add(scale, -AREA_HEIGHT)) / 2.0;
        Ok(Layer {
            content: Content::Picture(tiles),
            scale,
            offset: [0.0, top],
            opacity: Tween::constant(1.0),
        })
    }
}

impl Pictures for Loader {
    fn picture(&mut self, name: &str) -> Result<Layer, String> {
        if let Some(layer) = self.pictures.get(name) {
            return Ok(layer.clone());
        }
        let layer = self.load_picture(name)?;
        self.pictures.insert(name.to_owned(), layer.clone());
        Ok(layer)
    }

    fn mask(&mut self, name: &str) -> Result<TextureId, String> {
        if let Some(&mask) = self.masks.get(name) {
            return Ok(mask);
        }
        let path = format!("data/picture/mask/{name}.png");
        let image = codec::decode_png(&self.read(&path)?, &mut self.rgba)
            .map_err(|error| format!("{path}: {error}"))?;
        let mask = self.upload(image.width, image.height)?;
        self.masks.insert(name.to_owned(), mask);
        Ok(mask)
    }
}

#[allow(clippy::cast_precision_loss, reason = "picture sizes stay below 2^24")]
const fn to_f32(value: u32) -> f32 {
    value as f32
}

fn run(data4: &Path, out: &Path, max_frames: u64) -> Result<(), String> {
    let archive = File::open(data4).map_err(|error| format!("{}: {error}", data4.display()))?;
    let vfs = Vfs::mount(Archive(archive), vec![RotateKey::ACTA_EST_FABULA])?;
    let mut renderer = render_wgpu::Renderer::headless()?;
    let white = renderer.upload(1, 1, &[255; 4])?;
    let mut loader = Loader {
        vfs,
        renderer,
        rgba: Vec::new(),
        pictures: HashMap::new(),
        masks: HashMap::new(),
    };
    let exec =
        Exec::parse(&loader.read("data/system/exec.dat")?).map_err(|error| error.to_string())?;
    fs::create_dir_all(out).map_err(|error| format!("{}: {error}", out.display()))?;
    let trace_path = out.join("trace.jsonl");
    let file =
        File::create(&trace_path).map_err(|error| format!("{}: {error}", trace_path.display()))?;
    let data_len = exec.data.len().to_string();
    let mut writer = Writer::new(
        BufWriter::new(file),
        &[
            ("producer", "marie"),
            ("mode", "compare"),
            ("title", "dies-irae"),
            ("edition", "data4"),
            ("archives", "data4.dat"),
            ("vm_data_len", &data_len),
            ("start", "label:main"),
        ],
    );
    let mut engine = Engine::new(&exec, START_GLOBALS, Vec::new(), white)?;
    let mut written = 0;
    let end = loop {
        if engine.frame >= max_frames {
            break "frame limit".to_owned();
        }
        let frame = engine.frame;
        writer.set_time(engine::frame_time(frame) / 1000, frame);
        if let Some(end) = &engine.end {
            break format!("{end:?}");
        }
        let list = engine.step(&mut writer, &mut loader)?;
        loader.renderer.submit(&list)?;
        let time = engine::frame_time(frame);
        let ended = engine.changes[written..]
            .iter()
            .take_while(|change| change.end <= time && change.frame < frame)
            .count();
        if ended == 0 {
            continue;
        }
        let rgba = loader.renderer.read_frame()?;
        for change in &engine.changes[written..written + ended] {
            let display = list
                .passes
                .iter()
                .filter(|pass| pass.target == Target::Display);
            let quads: usize = display.map(|pass| pass.quads.len()).sum();
            let layers = engine.scene.layers.len();
            println!(
                "change {written} at frame {} ({}): shown frame {frame}, {layers} layers, {quads} display quads, \
                 rgba fnv {:016x}",
                change.frame,
                if change.src == "black" {
                    "fill"
                } else {
                    "picture"
                },
                trace::fnv1a64(&rgba)
            );
            written += 1;
            let rgb: Vec<u8> = rgba
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|pixel| &pixel[..3])
                .copied()
                .collect();
            let mut bytes = format!("P6\n{WIDTH} {HEIGHT}\n255\n").into_bytes();
            bytes.extend_from_slice(&rgb);
            let path = out.join(format!("change-{}.ppm", written - 1));
            fs::write(&path, bytes).map_err(|error| format!("{}: {error}", path.display()))?;
        }
    };
    writer.finish().map_err(|error| error.to_string())?;
    println!(
        "stopped at frame {}: {end}; {} picture changes, {} missing",
        engine.frame,
        engine.changes.len(),
        engine.missing.len()
    );
    for (frame, error) in &engine.missing {
        println!("missing at frame {frame}: {error}");
    }
    for (unknown, count) in &engine.natives.unknown {
        println!("not taken: {unknown:?} x{count}");
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let [_, data4, out, frames] = args.as_slice() else {
        eprintln!("usage: marie <data4.dat> <out dir> <frames>");
        return ExitCode::FAILURE;
    };
    let Ok(frames) = frames.parse() else {
        eprintln!("frames must be a number");
        return ExitCode::FAILURE;
    };
    match run(Path::new(data4), Path::new(out), frames) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
