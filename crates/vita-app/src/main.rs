//! Marie on the Vita: the engine runs the 18+ script from first boot, as the desktop's headless `marie` does,
//! advancing every key wait on the next frame, and draws each frame with GXM.
//!
//! It reads `ux0:data/marie-bench/`: `data4.dat` (exec.dat, the SVGs, DZIs, PNG pictures and the masks), and the picture packs
//! `tools vita-install` wrote under `install/`. It writes into `out/`: the trace (`trace.jsonl`), the frame each
//! picture change ends on (`change-N.ppm`), the frame times (`frames.csv`) and `done.txt` last. `frames.txt`, when
//! present, holds the frame limit.

#[cfg(target_os = "vita")]
mod vita {
    use std::collections::HashMap;
    use std::fs::{self, File};
    use std::io::{BufWriter, Write as _};
    use std::sync::mpsc;

    use engine::{Engine, Pictures};
    use format::cfi::RotateKey;
    use format::dzi::Dzi;
    use format::exec::Exec;
    use format::libp::Entry;
    use format::pack::{BlockFormat, EMPTY};
    use format::svg;
    use gfx::{HEIGHT, Renderer as _, Target, TextureId, WIDTH};
    use platform_vita::{
        Archives, Renderer, TexelFormat, TextureMemory, exit_process, log, place_current_thread,
        process_time_us,
    };
    use res::pack::{PackLoad, Plain};
    use res::picture::{self, Kind};
    use res::{Queue, Source as _, Vfs};
    use scene::{Content, Layer, Tile, Tween};
    use trace::Writer;

    const DIR: &str = "ux0:data/marie-bench";
    const OUT: &str = "ux0:data/marie-bench/out";
    const DEFAULT_FRAMES: u64 = 3000;
    const LEVEL: usize = 0;
    const PITCH: u32 = 256;
    const AREA_TOP: f32 = 2.0;
    const AREA_HEIGHT: f32 = 540.0;
    /// Architecture §3.1: the frame thread on core 0 above every worker, the I/O thread on core 1.
    const CORE_0: i32 = 0x10000;
    const CORE_1: i32 = 0x20000;
    const FRAME_PRIORITY: i32 = 96;
    const IO_PRIORITY: i32 = 140;
    const CHUNK: u32 = 256 * 1024;

    pub fn main() {
        match run() {
            Ok(summary) => log(&format!("marie: end ok, {summary}")),
            Err(error) => log(&format!("marie: end fatal {error}")),
        }
        if let Err(error) = fs::write(format!("{OUT}/done.txt"), "done\n") {
            log(&format!("marie: done.txt: {error}"));
        }
        exit_process();
    }

    struct Loader {
        vfs: Vfs<Archives>,
        renderer: Renderer,
        rgba: Vec<u8>,
        pictures: HashMap<String, Layer>,
        masks: HashMap<String, TextureId>,
        /// Microseconds spent loading in the current frame.
        load_us: u64,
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

        fn load_picture(&mut self, name: &str) -> Result<Layer, String> {
            let (path, kind) = picture::find(name, |path| self.vfs.lookup(path).is_some())
                .ok_or_else(|| format!("picture {name} not found"))?;
            match kind {
                Kind::Svg => self.load_svg(&path),
                Kind::Png => {
                    let image = codec::decode_png(&self.read(&path)?, &mut self.rgba)
                        .map_err(|error| format!("{path}: {error}"))?;
                    let tile = Tile {
                        texture: self
                            .renderer
                            .upload(image.width, image.height, &self.rgba)
                            .map_err(|error| error.to_string())?,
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

        /// The tiles of `path`'s level [`LEVEL`] from its pack, and the picture's width and height.
        fn load_dzi(&mut self, path: &str) -> Result<(Vec<Tile>, u32, u32), String> {
            let bytes = self.read(path)?;
            let dzi = Dzi::parse(&bytes).map_err(|error| format!("{path}: {error}"))?;
            if dzi.levels.get(LEVEL).is_none() {
                return Err(format!("{path} has no level {LEVEL}"));
            }
            let stem = path.trim_end_matches(".dzi");
            let pack_path = format!("{DIR}/install/{stem}/{LEVEL}.mpk");
            let file = read_pack(&pack_path)?;
            let tiles = self.upload_pack(&pack_path, &file)?;
            Ok((tiles, dzi.width, dzi.height))
        }

        /// LZ4-inflates every tile of the pack `file` into texture memory and lays them on the level's grid. Each
        /// tile is declared at its stored (power-of-two) size, so the quad samples the whole texture: the padding
        /// lies past the picture's right or bottom edge.
        fn upload_pack(&mut self, path: &str, file: &[u8]) -> Result<Vec<Tile>, String> {
            let mut load = PackLoad::new(file.len());
            let header = format::pack::Pack::parse(file, file.len())
                .map_err(|error| format!("{path}: {error:?}"))?;
            let bytes: usize = header
                .tiles
                .iter()
                .map(|tile| tile.texture_len().next_multiple_of(16))
                .sum();
            let mut memory =
                TextureMemory::new(bytes.max(16)).map_err(|error| error.to_string())?;
            load.push(file, memory.bytes())
                .map_err(|error| format!("{path}: {error}"))?;
            if !load.done() {
                return Err(format!("{path} ended before its last tile"));
            }
            let layouts: Vec<(usize, u32, u32, TexelFormat)> = load
                .placed()
                .iter()
                .map(|placed| {
                    let format = match placed.tile.format {
                        BlockFormat::Bc1 => TexelFormat::Bc1,
                        BlockFormat::Bc3 => TexelFormat::Bc3,
                    };
                    (
                        placed.offset,
                        u32::from(placed.tile.width),
                        u32::from(placed.tile.height),
                        format,
                    )
                })
                .collect();
            let textures = self
                .renderer
                .upload_in(memory, &layouts)
                .map_err(|error| error.to_string())?;
            let cols = u32::from(header.cols);
            let mut tiles = Vec::new();
            for (cell, &slot) in (0..).zip(&header.grid) {
                if slot == EMPTY {
                    continue;
                }
                let slot = usize::from(slot);
                let (_, width, height, format) = layouts[slot];
                let (width, height) = format.stored_size(width, height);
                tiles.push(Tile {
                    texture: textures[slot],
                    x: cell % cols * PITCH,
                    y: cell / cols * PITCH,
                    width,
                    height,
                });
            }
            Ok(tiles)
        }
    }

    /// Reads a pack file in `CHUNK` reads, served by an I/O thread on its core and priority (architecture §3.1).
    fn read_pack(path: &str) -> Result<Vec<u8>, String> {
        let len = fs::metadata(path)
            .map_err(|error| format!("{path}: {error}"))?
            .len();
        let size = u32::try_from(len).map_err(|_| format!("{path} is over 4 GiB"))?;
        let source = Plain(Archives::open(&[path.to_owned()]).map_err(|error| error.to_string())?);
        let entry = Entry {
            archive: 0,
            offset: 0,
            size,
        };
        let queue = Queue::new(CHUNK);
        let (sender, receiver) = mpsc::channel();
        std::thread::scope(|scope| {
            let queue = &queue;
            let source = &source;
            scope.spawn(move || {
                if let Err(error) = place_current_thread(CORE_1, IO_PRIORITY) {
                    log(&format!("marie: I/O thread placement: {error}"));
                }
                queue.serve(source, process_time_us, |chunk| {
                    drop(sender.send(chunk));
                });
            });
            let now = process_time_us();
            queue.request(0, entry, now, 0, now);
            let mut file = Vec::with_capacity(usize::try_from(size).unwrap_or(0));
            let read = loop {
                let Ok(chunk) = receiver.recv() else {
                    break Err("the I/O thread stopped".to_owned());
                };
                match chunk.bytes {
                    Ok(bytes) => file.extend_from_slice(&bytes),
                    Err(error) => break Err(format!("{path}: {error}")),
                }
                if chunk.last {
                    break Ok(());
                }
            };
            queue.close();
            read.map(|()| file)
        })
    }

    impl Pictures for Loader {
        fn picture(&mut self, name: &str) -> Result<Layer, String> {
            if let Some(layer) = self.pictures.get(name) {
                return Ok(layer.clone());
            }
            let started = process_time_us();
            let layer = self.load_picture(name);
            self.load_us += process_time_us() - started;
            let layer = layer?;
            self.pictures.insert(name.to_owned(), layer.clone());
            Ok(layer)
        }

        fn mask(&mut self, name: &str) -> Result<TextureId, String> {
            if let Some(&mask) = self.masks.get(name) {
                return Ok(mask);
            }
            let started = process_time_us();
            let path = format!("data/picture/mask/{name}.png");
            let image = codec::decode_png(&self.read(&path)?, &mut self.rgba)
                .map_err(|error| format!("{path}: {error}"))?;
            let mask = self
                .renderer
                .upload(image.width, image.height, &self.rgba)
                .map_err(|error| error.to_string())?;
            self.load_us += process_time_us() - started;
            self.masks.insert(name.to_owned(), mask);
            Ok(mask)
        }

        fn chara(&mut self, name: &str, dress: &str, expression: &str) -> Result<Layer, String> {
            let path = format!("data/picture/chara/{name}/{dress}/{expression}.svg");
            if let Some(layer) = self.pictures.get(&path) {
                return Ok(layer.clone());
            }
            let started = process_time_us();
            let layer = self.load_svg(&path);
            self.load_us += process_time_us() - started;
            let layer = layer?;
            self.pictures.insert(path, layer.clone());
            Ok(layer)
        }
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

    #[allow(clippy::cast_precision_loss, reason = "picture sizes stay below 2^24")]
    const fn to_f32(value: u32) -> f32 {
        value as f32
    }

    fn max_frames() -> u64 {
        fs::read_to_string(format!("{DIR}/frames.txt"))
            .ok()
            .and_then(|text| text.trim().parse().ok())
            .unwrap_or(DEFAULT_FRAMES)
    }

    fn create(path: &str) -> Result<BufWriter<File>, String> {
        File::create(path)
            .map(BufWriter::new)
            .map_err(|error| format!("{path}: {error}"))
    }

    /// Logs picture change `index` and writes the frame it ended on.
    fn write_change(
        log: &mut impl std::io::Write,
        index: usize,
        started: u64,
        shown: u64,
        layers: usize,
        quads: usize,
        rgba: &[u8],
    ) -> Result<(), String> {
        writeln!(
            log,
            "change {index} at frame {started}: shown frame {shown}, {layers} layers, {quads} display quads, \
             rgba fnv {:016x}",
            trace::fnv1a64(rgba)
        )
        .map_err(|error| error.to_string())?;
        let mut ppm = format!("P6\n{WIDTH} {HEIGHT}\n255\n").into_bytes();
        ppm.extend(rgba.as_chunks::<4>().0.iter().flat_map(|pixel| &pixel[..3]));
        let path = format!("{OUT}/change-{index}.ppm");
        fs::write(&path, ppm).map_err(|error| format!("{path}: {error}"))
    }

    fn new_loader() -> Result<(Loader, TextureId), String> {
        let archives =
            Archives::open(&[format!("{DIR}/data4.dat")]).map_err(|error| error.to_string())?;
        let vfs = Vfs::mount(archives, vec![RotateKey::ACTA_EST_FABULA])?;
        let mut renderer = Renderer::new().map_err(|error| error.to_string())?;
        let white = renderer
            .upload(1, 1, &[255; 4])
            .map_err(|error| error.to_string())?;
        let loader = Loader {
            vfs,
            renderer,
            rgba: Vec::new(),
            pictures: HashMap::new(),
            masks: HashMap::new(),
            load_us: 0,
        };
        Ok((loader, white))
    }

    /// Places the frame thread and makes the output folder.
    fn prepare() -> Result<(), String> {
        let placed =
            place_current_thread(CORE_0, FRAME_PRIORITY).map_err(|error| error.to_string())?;
        log(&format!(
            "marie: frame thread at mask {:#x}, priority {}",
            placed.0, placed.1
        ));
        match fs::create_dir(OUT) {
            Err(error) if error.kind() != std::io::ErrorKind::AlreadyExists => {
                return Err(format!("mkdir {OUT}: {error}"));
            }
            _ => {}
        }
        Ok(())
    }

    fn run() -> Result<String, String> {
        prepare()?;
        let (mut loader, white) = new_loader()?;
        let exec = Exec::parse(&loader.read("data/system/exec.dat")?)
            .map_err(|error| error.to_string())?;
        let data_len = exec.data.len().to_string();
        let mut writer = Writer::new(
            create(&format!("{OUT}/trace.jsonl"))?,
            &[
                ("producer", "marie-vita"),
                ("mode", "compare"),
                ("title", "dies-irae"),
                ("edition", "data4"),
                ("archives", "data4.dat"),
                ("vm_data_len", &data_len),
                ("start", "label:main"),
            ],
        );
        let mut times = create(&format!("{OUT}/frames.csv"))?;
        writeln!(times, "frame,step_us,load_us,submit_us").map_err(|error| error.to_string())?;
        let mut changes = create(&format!("{OUT}/changes.txt"))?;
        let mut engine = Engine::new(&exec, Vec::new(), white)?;
        let max_frames = max_frames();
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
            loader.load_us = 0;
            let started = process_time_us();
            let list = engine.step(&mut writer, &mut loader)?;
            let stepped = process_time_us();
            loader
                .renderer
                .submit(&list)
                .map_err(|error| error.to_string())?;
            let submitted = process_time_us();
            writeln!(
                times,
                "{frame},{},{},{}",
                stepped - started - loader.load_us,
                loader.load_us,
                submitted - stepped
            )
            .map_err(|error| error.to_string())?;
            let time = engine::frame_time(frame);
            let ended = engine.changes[written..]
                .iter()
                .take_while(|change| change.end <= time && change.frame < frame)
                .count();
            if ended == 0 {
                continue;
            }
            let rgba = loader
                .renderer
                .read_frame()
                .map_err(|error| error.to_string())?;
            let quads: usize = list
                .passes
                .iter()
                .filter(|pass| pass.target == Target::Display)
                .map(|pass| pass.quads.len())
                .sum();
            let layers = engine.scene.layers.len();
            for change in &engine.changes[written..written + ended] {
                write_change(
                    &mut changes,
                    written,
                    change.frame,
                    frame,
                    layers,
                    quads,
                    &rgba,
                )?;
                written += 1;
            }
        };
        writer
            .finish()
            .and_then(|mut out| out.flush())
            .map_err(|error| error.to_string())?;
        for (frame, error) in &engine.missing {
            writeln!(changes, "missing at frame {frame}: {error}")
                .map_err(|error| error.to_string())?;
        }
        times.flush().map_err(|error| error.to_string())?;
        changes.flush().map_err(|error| error.to_string())?;
        Ok(format!(
            "stopped at frame {}: {end}; {} picture changes, {} missing",
            engine.frame,
            engine.changes.len(),
            engine.missing.len()
        ))
    }
}

#[cfg(target_os = "vita")]
fn main() {
    vita::main();
}

#[cfg(not(target_os = "vita"))]
fn main() {
    eprintln!("vita-app runs on the Vita only");
}
