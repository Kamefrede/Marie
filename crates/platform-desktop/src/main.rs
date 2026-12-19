//! `marie`: the engine on the desktop. Headless for now: `marie <data4.dat> <out dir> <frames>` runs the 18+ script
//! from first boot, advancing every key wait on the next frame, draws each frame through wgpu, and writes the trace
//! (`trace.jsonl`) and the frame each picture change ends on (`change-N.ppm`). With `--packs <install dir>`, DZI tiles
//! come from the Vita picture packs `tools vita-install` wrote, BC-decoded as the Vita's GPU samples them, so the
//! desktop frames can be compared with the Vita's.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::BufWriter;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use engine::{Engine, Pictures};
use format::cfi::RotateKey;
use format::dzi::{self, Dzi};
use format::exec::Exec;
use format::svg;
use gfx::{HEIGHT, Renderer as _, Target, TextureId, WIDTH};
use res::picture::{self, Kind};
use res::{Source as _, Storage, Vfs};
use scene::{Content, Layer, Tile, Tween};
use trace::Writer;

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
    /// The Vita install folder whose packs replace the lossless DZI tiles.
    packs: Option<PathBuf>,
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
        let (path, kind) = picture::find(name, |path| self.vfs.lookup(path).is_some())
            .ok_or_else(|| format!("picture {name} not found"))?;
        match kind {
            Kind::Svg => self.load_svg(&path),
            Kind::Png => {
                let image = codec::decode_png(&self.read(&path)?, &mut self.rgba)
                    .map_err(|error| format!("{path}: {error}"))?;
                let tile = Tile {
                    texture: self.upload(image.width, image.height)?,
                    x: 0,
                    y: 0,
                    width: image.width,
                    height: image.height,
                };
                Ok(fit(vec![tile], to_f32(image.width), to_f32(image.height)))
            }
            Kind::Dzi => {
                let (tiles, width, height) = self.load_dzi(&path)?;
                Ok(fit(tiles, to_f32(width), to_f32(height)))
            }
            Kind::Movie => Err(format!("movie layer, not yet: {path}")),
        }
    }

    fn load_svg(&mut self, path: &str) -> Result<Layer, String> {
        let bytes = self.read(path)?;
        let shape =
            svg::picture(&bytes).ok_or_else(|| format!("{path}: an SVG shape not read yet"))?;
        let (canvas, href, placement) = match shape {
            svg::Picture::Fill(fill) => {
                return Ok(Layer {
                    content: Content::Fill(fill),
                    scale: 1.0,
                    offset: [0.0, 0.0],
                    opacity: Tween::constant(1.0),
                });
            }
            svg::Picture::Image {
                canvas,
                href,
                scale,
                offset,
            } => (canvas, href, (scale, offset)),
        };
        let dir = path.rsplit_once('/').map_or("", |(dir, _)| dir);
        let image = format!("{dir}/{}", href.trim_start_matches("./"));
        let (tiles, _, _) = self.load_dzi(&image)?;
        let page = fit(Vec::new(), canvas[0], canvas[1]);
        let [left, top] = page.offset;
        Ok(Layer {
            content: Content::Picture(tiles),
            scale: page.scale * placement.0,
            offset: [
                page.scale.mul_add(placement.1[0], left),
                page.scale.mul_add(placement.1[1], top),
            ],
            opacity: Tween::constant(1.0),
        })
    }

    /// The tiles of `path`'s level [`LEVEL`], and the picture's width and height.
    fn load_dzi(&mut self, path: &str) -> Result<(Vec<Tile>, u32, u32), String> {
        let bytes = self.read(path)?;
        let dzi = Dzi::parse(&bytes).map_err(|error| format!("{path}: {error}"))?;
        let level = dzi
            .levels
            .get(LEVEL)
            .ok_or_else(|| format!("{path} has no level {LEVEL}"))?;
        let mut failure = None;
        let mut packed = match &self.packs {
            Some(dir) => Some(pack_tiles(dir, path)?.into_iter().flatten()),
            None => None,
        };
        let tiles = scene::picture(level, PITCH, |tile| {
            if let Some(packed) = packed.as_mut() {
                let rgba = packed
                    .next()
                    .ok_or_else(|| format!("{path}: pack ends before tile {tile}"));
                return rgba
                    .and_then(|rgba| {
                        let (width, height) = (u32::from(rgba.width), u32::from(rgba.height));
                        Ok((
                            self.renderer.upload(width, height, &rgba.texels)?,
                            width,
                            height,
                        ))
                    })
                    .map_err(|error| failure = Some(error))
                    .ok();
            }
            self.tile(&dzi::tile_stem(path, tile))
                .map_err(|error| failure = Some(error))
                .ok()
        })
        .map_err(|tile| failure.unwrap_or_else(|| format!("tile {tile}")))?;
        Ok((tiles, dzi.width, dzi.height))
    }
}

/// The BC-decoded tiles of `dzi`'s pack for level [`LEVEL`] in install folder `dir`, in grid order.
fn pack_tiles(dir: &Path, dzi: &str) -> Result<Vec<Option<install::level::Rgba>>, String> {
    let pack = dir
        .join(dzi.trim_end_matches(".dzi"))
        .join(format!("{LEVEL}.mpk"));
    let file = fs::read(&pack).map_err(|error| format!("{}: {error}", pack.display()))?;
    install::level::decode(&file).map_err(|error| format!("{}: {error}", pack.display()))
}

/// A page of `width` by `height` fit to the display's width and centred in the picture area.
fn fit(tiles: Vec<Tile>, width: f32, height: f32) -> Layer {
    let scale = to_f32(WIDTH) / width;
    let top = AREA_TOP - height.mul_add(scale, -AREA_HEIGHT) / 2.0;
    Layer {
        content: Content::Picture(tiles),
        scale,
        offset: [0.0, top],
        opacity: Tween::constant(1.0),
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

    fn chara(&mut self, name: &str, dress: &str, expression: &str) -> Result<Layer, String> {
        let path = format!("data/picture/chara/{name}/{dress}/{expression}.svg");
        if let Some(layer) = self.pictures.get(&path) {
            return Ok(layer.clone());
        }
        let layer = self.load_svg(&path)?;
        self.pictures.insert(path, layer.clone());
        Ok(layer)
    }
}

#[allow(clippy::cast_precision_loss, reason = "picture sizes stay below 2^24")]
const fn to_f32(value: u32) -> f32 {
    value as f32
}

fn run(data4: &Path, out: &Path, max_frames: u64, packs: Option<PathBuf>) -> Result<(), String> {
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
        packs,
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
    let mut engine = Engine::new(&exec, Vec::new(), white)?;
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
    summarise(&engine, &end);
    Ok(())
}

fn summarise(engine: &Engine<'_>, end: &str) {
    println!(
        "stopped at frame {}: {end}; {} picture changes, {} missing",
        engine.frame,
        engine.changes.len(),
        engine.missing.len()
    );
    for (frame, error) in &engine.missing {
        println!("missing at frame {frame}: {error}");
    }
    for (frame, error) in &engine.missing_masks {
        println!("mask missing at frame {frame}, fading evenly: {error}");
    }
    for (unknown, count) in &engine.natives.unknown {
        println!("not taken: {unknown:?} x{count}");
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let (packs, args) = match args.get(1..) {
        Some([flag, dir, rest @ ..]) if flag == "--packs" => (Some(PathBuf::from(dir)), rest),
        Some(rest) => (None, rest),
        None => (None, &[][..]),
    };
    let [data4, out, frames] = args else {
        eprintln!("usage: marie [--packs <install dir>] <data4.dat> <out dir> <frames>");
        return ExitCode::FAILURE;
    };
    let Ok(frames) = frames.parse() else {
        eprintln!("frames must be a number");
        return ExitCode::FAILURE;
    };
    match run(Path::new(data4), Path::new(out), frames, packs) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
