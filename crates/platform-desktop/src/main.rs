//! `marie`: the engine on the desktop. Headless by default: `marie <data4.dat> <out dir> <frames>` runs the 18+ script
//! from first boot, advancing every key wait on the next frame, draws each frame through wgpu, and writes the trace
//! (`trace.jsonl`) and the frame each picture change ends on (`change-N.ppm`). With `--packs <install dir>`, DZI tiles
//! come from the Vita picture packs `tools vita-install` wrote, BC-decoded as the Vita's GPU samples them, so the
//! desktop frames can be compared with the Vita's. `pictures.txt` lists every DZI the run read, lookahead requests
//! included, and every movie a picture names: the install set `tools vita-install --pictures` converts for a device
//! folder that covers the same run.
//! `audio.wav` is the run's sound mix, one frame's 1/30 s per frame, and `audio.csv` where each sound starts in it.
//! Pictures and sound read `data4` alone, or with `--pc <PC game dir>` that copy's `data1`-`data3` merged under it.
//! A choice stops the run unless `--choices` answers it through [`Engine::answer`], as the player's pick does: `first`
//! takes the first enabled option, a picks file the n-th enabled option of each choice in order, as the PC's cursor
//! counts: it moves over the enabled options alone. With `--choices`, a title waiting for a
//! press gets the player's confirm on New Game, so a sweep from first boot runs on past the prologue's title return.
//! `--global <save>` loads a PC global save (`tools global-save`, or the PC's own) into the script's global variables;
//! with `g_pro` set the title waits for a press instead of playing the prologue. `--shots <frame,...>` writes those frames as `shot-<frame>.ppm`. `--inputs <file>` gives
//! the player's input, one `<frame> <input>` line each, taken before that frame's step: `confirm`, `back`, `forward`,
//! `hover <x> <y>` or `tap <x> <y>` in display pixels; `text <words>` answers the comment box's ask for a text as
//! the Vita's keyboard does, and a bare `text` closes it with none; `r down` holds the skip button from its frame until an `r up`, as the Vita's `inputs.txt`. `--config <key>=<value>` sets a Config item over the system file's, and `--skip-from <frame>` holds the skip button from that frame on, and `--skip-after-page <ms>` from that long after the first `_ms_page` or `_ms_pause` call (with `--at-pages` or `--at-frames`), and `--skip-until <label> <message> <segment>` lets it go at that page's call, then clicks each page 1 s after its call. `--play` runs in play mode: key waits hold until an input
//! advances them, and an open choice takes its cursor and pick from the inputs instead of stopping the run.
//! `--save-at <frame> <file>` writes a save (`saves`) at the first key wait or open choice at or after that frame, or
//! at the unanswered choice the run stops at before it; `--load <file>` starts from one instead of first boot.
//! `--drawlist <file> --at-ms <times>` (or `--at-ms-file <file>`, the same list in a file: a list past 128 KiB, one
//! argument's limit on Linux) writes the draw list at each engine time in the PC recorder's `dl_quad` and
//! `dl_frame` records (research/drawlist.md), with every picture load finished on the frame that asks for it so the
//! same time gives the same list on every run; the run stops after the last time. With `--at-shots` each time's list is
//! also drawn and written as `at-<us>.ppm`, the frame at that exact engine time; the run then draws every frame on the
//! PC's 1280x720 grid (`render_wgpu::Grid::Pc`), so its shots and captures pair pixel for pixel with a PC grab. `--label <name>` plays that label
//! where the first boot's scenario would start, with the same fresh state, as the PC recorder's `MARIE_RECORDER_LABEL`
//! does, so both sides' draw lists of a label compare like for like. `--drawlist <file> --at-pages` writes, for each
//! `_ms_page` and `_ms_pause` call, a `page_key` line keyed as the PC recorder's `page` record and the list of the frame
//! after the call, for `tools page-fold`; no frame is drawn on the GPU, so a route runs at the engine's own pace.
//! `--page-times <pc.jsonl>` after it holds each page the PC's records hold as long as the PC did, under the skip.
//!
//! `marie --window [--saves <dir>] <game dir>` plays the game in a window instead ([`window`]), from the folder with its
//! `data1.dat` to `data4.dat`. It writes its saves and nothing else.

mod archives;
mod clock;
mod drawlist;
mod movie;
mod reveal;
mod sound;
mod window;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::{self, File};
use std::io::{BufWriter, Write as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::thread;
use std::time::Instant;

use engine::residency::{PICTURE_BUDGET, PICTURE_ESTIMATE, Residency};
use engine::{Engine, Found, Input, MaskError, Pictures, StoryPicture, Upload};
use format::dzi::{self, Dzi};
use format::exec::Exec;
use format::svg;
use format::tf::{Aspect, Transform};
use gfx::{DrawList, Renderer as _, Target, TextureId};
use res::picture::{self, Kind};
use res::{Source as _, Vfs};
use scene::page::{BAKES_AHEAD, Story};
use scene::story::{Fonts, Page};
use scene::text::{FONT, Item, Labels, Picture};
use scene::{Content, Layer, Tile, Tween};
use trace::Writer;

use crate::archives::Archives;
use crate::movie::{EntryReader, Movie, Player};

const LEVEL: usize = 0;
const PITCH: u32 = 256;
/// A decoded tile in CPU memory, waiting for the frame thread to upload it.
struct Pixels {
    /// What the texture holds, as the draw list names it: `dzi:<file>#<level>/<tile>`, `png:<file>`,
    /// `movie:<file>` or `mask:<file>`.
    name: String,
    rgba: Vec<u8>,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    /// [`Tile::shown`].
    shown: [u32; 2],
    /// [`Tile::border`].
    border: u32,
    /// The second level of a bordered picture tile, sampled trilinear.
    box_level: Option<codec::tiles::Level>,
    /// A picture tile's place in its picture, for the draw list.
    cell: Option<trace::drawlist::Cell>,
}

/// A layer as a worker decodes it: tiles not yet uploaded.
struct Decoded {
    /// A picture SVG's fill colour over its rect in the SVG's user units, which `scale` and `offset` place.
    fill: Option<([u8; 4], [f32; 4])>,
    /// The movie whose first frame `tiles` holds.
    movie: Option<Movie>,
    /// The bytes this picture's texture memory takes on the Vita.
    vita_bytes: usize,
    tiles: Vec<Pixels>,
    scale: [f32; 2],
    offset: [f32; 2],
    /// What the picture's `4:3` line changes of that place.
    standard: Option<scene::Reframe>,
}

/// What a worker loads, keyed by the name the engine asks for.
#[derive(Clone)]
enum Job {
    Picture(String),
    Mask(String),
    Chara(String),
    /// A screen's DZI, one unit wide.
    Screen(String),
    /// A screen's movie at its own size.
    ScreenMovie(String),
    /// A story SVG's image, in the unit square.
    Story(String),
}

impl Job {
    fn key(&self) -> String {
        match self {
            Self::Picture(name) => format!("picture:{name}"),
            Self::Mask(name) => format!("mask:{name}"),
            Self::Chara(path) | Self::Screen(path) => path.clone(),
            Self::Story(path) => format!("story:{path}"),
            Self::ScreenMovie(path) => format!("movie:{path}"),
        }
    }
}

enum Slot {
    Loading,
    Layer(Layer),
    Mask(scene::Mask),
    Failed(String),
}

/// Decode workers: read from the archive and decode off the frame thread. The frame thread only queues jobs and
/// uploads what is done (architecture §3.2).
const WORKERS: usize = 4;

struct Loader {
    renderer: render_wgpu::Renderer,
    vfs: Arc<Vfs<Archives>>,
    slots: HashMap<String, Slot>,
    /// The story SVGs read, by source.
    story_svgs: HashMap<String, Arc<StoryPicture>>,
    jobs: Option<mpsc::Sender<Job>>,
    done: mpsc::Receiver<(String, Result<Decoded, String>)>,
    workers: Vec<thread::JoinHandle<()>>,
    dzis: Arc<Mutex<BTreeSet<String>>>,
    /// The loaded pictures, counted in the bytes they would take in the Vita's texture memory and held to the Vita's
    /// picture budget, so eviction is tested off hardware.
    residency: Residency,
    /// Set while the engine's lookahead asks for pictures.
    ahead: bool,
    /// Whether an asked load is waited for, so every run draws the same: a window goes on without it, as the Vita does.
    waits: bool,
    /// Under `--vita-pace`, the frame each picture still loading is in on, and the decodes done before theirs.
    paced: Option<Paced>,
    frame: u64,
    /// Every resident movie by the texture it draws into.
    movies: HashMap<TextureId, Player>,
    /// Every resident movie's file below the archive root, by the texture it draws into.
    movie_paths: HashMap<TextureId, String>,
    /// Every uploaded texture's [`Pixels::name`] and [`Pixels::cell`].
    names: HashMap<TextureId, trace::drawlist::Named>,
    /// The textures of the engine's own uploads, made as it asks.
    uploads: HashMap<Upload, Result<TextureId, String>>,
    /// The number of the last upload.
    uploaded: u32,
    /// The engine's own uploads it freed, each with the frame it freed it in: the GPU may draw it until that frame ends.
    freed: Vec<(u64, TextureId)>,
    /// The copies baked ahead since the last `frames.csv` row, and their bytes.
    baked_ahead: [usize; 2],
    /// The files the frame thread read itself, and their bytes.
    read: [usize; 2],
}

/// Loads and bakes held to about what the Vita does, by frame count, so a run that waits for them is the same each time.
#[derive(Default)]
struct Paced {
    due: BTreeMap<String, u64>,
    early: Vec<(String, Result<Decoded, String>)>,
}

/// How fast pictures load and copies bake.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Pace {
    /// All on the frame that asks.
    #[default]
    AtOnce,
    Vita,
}

/// The frames a picture takes under `--vita-pace`, one after the other as on the Vita's one worker.
const PACED_LOAD_FRAMES: u64 = 4;

impl Paced {
    fn ask(&mut self, key: &str, frame: u64) {
        let last = self.due.values().copied().max().unwrap_or(frame);
        self.due
            .insert(key.to_owned(), last.max(frame) + PACED_LOAD_FRAMES);
    }

    /// The decodes due by `frame`, waiting for those `done` has not brought yet.
    fn take_due(
        &mut self,
        frame: u64,
        done: &mpsc::Receiver<(String, Result<Decoded, String>)>,
    ) -> Vec<(String, Result<Decoded, String>)> {
        let mut due = Vec::new();
        while let Some(key) = self
            .due
            .iter()
            .find_map(|(key, &at)| (at <= frame).then(|| key.clone()))
        {
            let early = self.early.iter().position(|(early, _)| *early == key);
            if let Some(at) = early {
                due.push(self.early.swap_remove(at));
                self.due.remove(&key);
            } else if let Ok(decoded) = done.recv() {
                self.early.push(decoded);
            } else {
                break;
            }
        }
        due
    }
}

impl Loader {
    fn set_pace(&mut self, pace: Pace) {
        self.waits = pace == Pace::AtOnce;
        self.paced = (pace == Pace::Vita).then(Paced::default);
    }

    fn read(&mut self, path: &str) -> Result<Vec<u8>, String> {
        let bytes = read(&self.vfs, path)?;
        self.read[0] += 1;
        self.read[1] += bytes.len();
        Ok(bytes)
    }

    fn start(
        vfs: &Arc<Vfs<Archives>>,
        packs: Option<&Arc<Vfs<Archives>>>,
        renderer: render_wgpu::Renderer,
    ) -> Self {
        let (jobs, queue) = mpsc::channel::<Job>();
        let queue = Arc::new(Mutex::new(queue));
        let (finished, done) = mpsc::channel();
        let dzis = Arc::new(Mutex::new(BTreeSet::new()));
        let workers = (0..WORKERS)
            .map(|_| {
                let vfs = Arc::clone(vfs);
                let packs = packs.map(Arc::clone);
                let queue = Arc::clone(&queue);
                let finished = finished.clone();
                let dzis = Arc::clone(&dzis);
                thread::spawn(move || {
                    let mut rgba = Vec::new();
                    loop {
                        let job = queue.lock().unwrap_or_else(PoisonError::into_inner).recv();
                        let Ok(job) = job else {
                            return;
                        };
                        let decoded = decode(&vfs, packs.as_deref(), &dzis, &job, &mut rgba);
                        if finished.send((job.key(), decoded)).is_err() {
                            return;
                        }
                    }
                })
            })
            .collect();
        Self {
            renderer,
            vfs: Arc::clone(vfs),
            slots: HashMap::new(),
            story_svgs: HashMap::new(),
            jobs: Some(jobs),
            done,
            workers,
            dzis,
            residency: Residency::new(picture_budget()),
            ahead: false,
            waits: true,
            paced: None,
            frame: 0,
            movies: HashMap::new(),
            movie_paths: HashMap::new(),
            names: HashMap::new(),
            uploads: HashMap::new(),
            uploaded: 0,
            freed: Vec::new(),
            baked_ahead: [0; 2],
            read: [0; 2],
        }
    }

    /// Uploads every finished decode, then returns `job`'s slot, queueing it first if it is new and waiting for it when [`Self::waits`], so
    /// a load finishes on the frame that asks and every run of the same engine time draws the same list. None when a
    /// lookahead asks for a new picture past the budget.
    fn poll(&mut self, job: Job) -> Option<&Slot> {
        if let Some(paced) = &mut self.paced {
            for done in paced.take_due(self.frame, &self.done) {
                self.finish(done);
            }
        } else {
            while let Ok(done) = self.done.try_recv() {
                self.finish(done);
            }
        }
        let key = job.key();
        if self.ahead {
            if !self.residency.admit_ahead(&key, PICTURE_ESTIMATE) {
                return None;
            }
        } else {
            self.residency.ask(&key);
        }
        if !self.slots.contains_key(&key) {
            self.residency.request(&key, PICTURE_ESTIMATE);
            if let Some(paced) = &mut self.paced {
                paced.ask(&key, self.frame);
            }
            let queued = self.jobs.as_ref().map(|jobs| jobs.send(job));
            let slot = match queued {
                Some(Ok(())) => Slot::Loading,
                _ => Slot::Failed("the decode workers have stopped".to_owned()),
            };
            self.slots.insert(key.clone(), slot);
        }
        while self.waits && matches!(self.slots.get(&key), Some(Slot::Loading)) {
            let Ok(done) = self.done.recv() else {
                self.slots.insert(
                    key.clone(),
                    Slot::Failed("the decode workers have stopped".to_owned()),
                );
                break;
            };
            self.finish(done);
        }
        self.slots.get(&key)
    }

    fn finish(&mut self, (key, decoded): (String, Result<Decoded, String>)) {
        let slot = match decoded.and_then(|decoded| self.upload(&key, decoded)) {
            Ok(slot) => slot,
            Err(error) => {
                self.residency.failed(&key);
                Slot::Failed(error)
            }
        };
        self.slots.insert(key, slot);
    }

    /// Ends the frame: pictures past the budget that `engine` no longer draws are evicted.
    fn end_frame(&mut self, referenced: impl IntoIterator<Item = TextureId>) {
        for key in self.residency.end_frame(self.frame, referenced) {
            self.slots.remove(&key);
        }
        self.frame += 1;
    }

    /// Bakes `texture`'s copy through `filter` ahead of the frame that draws it, when the copy fits beside the pinned
    /// pictures ([`Residency::admit_copy`]). A copy not baked ahead is baked by the draw that names it.
    /// Returns the copy's bytes, 0 when it is left to the draw.
    fn bake_ahead(&mut self, texture: TextureId, filter: gfx::Filter) -> usize {
        let Some(bytes) = self.renderer.copy_bytes(texture) else {
            return 0;
        };
        if !self.residency.admit_copy(texture, filter, bytes)
            || self.renderer.bake_ahead(texture, filter).is_err()
        {
            return 0;
        }
        self.baked_ahead[0] += 1;
        self.baked_ahead[1] += bytes;
        bytes
    }

    /// Draws `list`, counting each filtered picture's copy with the picture ([`Residency::copy`]).
    fn submit(&mut self, list: &DrawList) -> Result<(), String> {
        for quad in list.passes.iter().flat_map(|pass| &pass.quads) {
            let (gfx::Program::Filtered { filter, .. }, gfx::Source::Texture(picture)) =
                (quad.program, quad.source)
            else {
                continue;
            };
            if let Some(bytes) = self.renderer.copy_bytes(picture) {
                self.residency.copy(picture, filter, bytes);
            }
        }
        self.renderer.submit(list)
    }

    /// Frees the evicted textures the GPU finished drawing: those of the frames before the last ended one.
    fn free(&mut self) {
        let Some(completed) = self.frame.checked_sub(2) else {
            return;
        };
        for texture in self.residency.fenced(completed) {
            self.movies.remove(&texture);
            self.movie_paths.remove(&texture);
            self.names.remove(&texture);
            self.renderer.free(texture);
        }
        let (done, drawing) = std::mem::take(&mut self.freed)
            .into_iter()
            .partition(|(frame, _)| *frame <= completed);
        self.freed = drawing;
        for (_, texture) in done {
            self.renderer.free(texture);
        }
    }

    fn upload(&mut self, key: &str, decoded: Decoded) -> Result<Slot, String> {
        if key.starts_with("mask:") {
            let tile = decoded.tiles.first().ok_or("a mask with no pixels")?;
            let texture = self.renderer.upload(tile.width, tile.height, &tile.rgba)?;
            self.names.insert(texture, named(tile.name.clone(), None));
            self.residency
                .insert(key, decoded.vita_bytes, vec![texture], self.frame);
            return Ok(Slot::Mask(scene::Mask {
                texture,
                size: tile.shown,
                aspect: Aspect::Wide,
            }));
        }
        let content = if let Some((colour, rect)) = decoded.fill {
            Content::Fill { colour, rect }
        } else if let Some(movie) = decoded.movie {
            let first = decoded.tiles.first().ok_or("a movie with no frame")?;
            let texture = self
                .renderer
                .upload(first.width, first.height, &first.rgba)?;
            self.names.insert(texture, named(first.name.clone(), None));
            let length = movie
                .packets
                .lock()
                .map_err(|_| "a movie's packet table was poisoned")?
                .length;
            self.movies.insert(texture, Player::start(movie));
            if let Some(path) = first.name.strip_prefix("movie:") {
                self.movie_paths.insert(texture, path.to_owned());
            }
            Content::Movie {
                tile: Tile {
                    texture,
                    x: 0,
                    y: 0,
                    width: first.width,
                    height: first.height,
                    shown: [first.width, first.height],
                    border: 0,
                },
                start: 0,
                length,
                once: false,
            }
        } else {
            let mut tiles = Vec::with_capacity(decoded.tiles.len());
            for tile in decoded.tiles {
                let texture = match &tile.box_level {
                    Some(level) => self.renderer.upload_levels(&[
                        (tile.width, tile.height, &tile.rgba),
                        (level.width, level.height, &level.rgba),
                    ])?,
                    None => self.renderer.upload(tile.width, tile.height, &tile.rgba)?,
                };
                self.names.insert(texture, named(tile.name, tile.cell));
                tiles.push(Tile {
                    texture,
                    x: tile.x,
                    y: tile.y,
                    width: tile.width,
                    height: tile.height,
                    shown: tile.shown,
                    border: tile.border,
                });
            }
            Content::Picture(tiles)
        };
        let layer = Layer {
            content,
            scale: decoded.scale,
            turn: 0.0,
            offset: decoded.offset,
            opacity: Tween::constant(1.0),
            blend: gfx::Blend::Alpha,
            filter: None,
            standard: decoded.standard,
        };
        let textures = layer.tiles().iter().map(|tile| tile.texture).collect();
        self.residency
            .insert(key, decoded.vita_bytes, textures, self.frame);
        Ok(Slot::Layer(layer))
    }

    /// Writes the packet each movie shows at its clock in `clocks` into its texture, when the texture holds another.
    /// Returns the first movie's file and clock.
    fn play_movies(
        &mut self,
        clocks: Vec<(TextureId, u64, bool)>,
    ) -> Result<Option<(String, u64)>, String> {
        let first = clocks.iter().find_map(|&(texture, clock, _)| {
            self.movie_paths
                .get(&texture)
                .map(|path| (path.clone(), clock))
        });
        for (texture, clock, once) in clocks {
            let Some(player) = self.movies.get_mut(&texture) else {
                continue;
            };
            let renderer = &mut self.renderer;
            player.show(clock, once, |rgba| renderer.update(texture, rgba))?;
        }
        Ok(first)
    }

    fn layer(&mut self, job: Job) -> Result<Option<Layer>, String> {
        match self.poll(job) {
            None | Some(Slot::Loading) => Ok(None),
            Some(Slot::Layer(layer)) => Ok(Some(layer.clone())),
            Some(Slot::Mask(_)) => Err("a mask asked for as a picture".to_owned()),
            Some(Slot::Failed(error)) => Err(error.clone()),
        }
    }

    /// Stops the workers once their current job is done, and returns every DZI they read.
    fn stop(mut self) -> BTreeSet<String> {
        self.jobs = None;
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
        std::mem::take(&mut *self.dzis.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// The pictures message text draws inline, loaded once as the PC loads them at start.
fn text_pictures(vfs: &Vfs<Archives>) -> Arc<[Option<Picture>]> {
    scene::text::pictures(|path| {
        let file = read(vfs, &format!("data/{path}")).ok()?;
        let mut rgba = Vec::new();
        let image = codec::decode_png(&file, &mut rgba).ok()?;
        Some(scene::text::picture(image.width, image.height, &rgba))
    })
}

fn mask_path(name: &str) -> String {
    format!("data/picture/mask/{name}.png")
}

fn read(vfs: &Vfs<Archives>, path: &str) -> Result<Vec<u8>, String> {
    let entry = vfs
        .lookup(path)
        .ok_or_else(|| format!("{path} is not in data4"))?;
    let len = usize::try_from(entry.read_len()).map_err(|error| error.to_string())?;
    vfs.read(entry, 0, len)
}

/// Hands `engine` the table of voice pauses in `packs`, the Vita install. The PC's own files hold none: auto then leaves
/// a screen by its letters' share.
fn take_voice_pauses(
    packs: Option<&Arc<Vfs<Archives>>>,
    engine: &mut Engine<'_>,
) -> Result<(), String> {
    let Some(vfs) = packs else {
        return Ok(());
    };
    let taken = vfs.lookup(engine::voice_pauses::FILE).is_some()
        && engine.take_voice_pauses(&read(vfs, engine::voice_pauses::FILE)?);
    if taken {
        println!("{} voice pauses", engine.run.voice_pauses.len());
    } else {
        println!("no voice pauses of this script in {}", res::GAME);
    }
    Ok(())
}

/// With `packs`, DZI tiles come from that Vita install's packs instead of the lossless tiles. Every DZI read
/// joins `dzis`.
fn decode(
    vfs: &Arc<Vfs<Archives>>,
    packs: Option<&Vfs<Archives>>,
    dzis: &Mutex<BTreeSet<String>>,
    job: &Job,
    rgba: &mut Vec<u8>,
) -> Result<Decoded, String> {
    match job {
        Job::Picture(name) => decode_picture(vfs, packs, dzis, name, rgba),
        Job::Chara(path) => decode_svg(vfs, packs, dzis, path, rgba),
        Job::Story(path) => decode_unit(vfs, packs, dzis, path, rgba),
        Job::ScreenMovie(path) => decode_movie(
            vfs,
            dzis,
            path,
            Some(engine::config_screen::PREVIEW_BOX),
            rgba,
        ),
        Job::Screen(path) => {
            let (tiles, vita_bytes, width, _) = decode_dzi(vfs, packs, dzis, path, rgba)?;
            Ok(Decoded {
                fill: None,
                movie: None,
                vita_bytes,
                tiles,
                scale: [1.0 / to_f32(width); 2],
                offset: [0.0, 0.0],
                standard: None,
            })
        }
        Job::Mask(name) => {
            let path = mask_path(name);
            let file = read(vfs, &path)?;
            let png = codec::Png::read(&file).map_err(|error| format!("{path}: {error}"))?;
            let size = [png.image.width, png.image.height];
            let [width, height] = size.map(|extent| extent + 1);
            let pitch = width as usize * 4;
            rgba.clear();
            rgba.resize(pitch * height as usize, 0);
            png.decode_into(rgba, pitch)
                .map_err(|error| format!("{path}: {error}"))?;
            scene::pad_mask(rgba, pitch, size);
            Ok(Decoded {
                fill: None,
                movie: None,
                vita_bytes: vita_rgba_bytes(width, height),
                tiles: vec![Pixels {
                    shown: size,
                    border: 0,
                    box_level: None,
                    ..whole(format!("mask:{path}"), rgba, width, height)
                }],
                scale: [1.0; 2],
                offset: [0.0, 0.0],
                standard: None,
            })
        }
    }
}

const fn named(texture: String, cell: Option<trace::drawlist::Cell>) -> trace::drawlist::Named {
    trace::drawlist::Named { texture, cell }
}

fn whole(name: String, rgba: &[u8], width: u32, height: u32) -> Pixels {
    Pixels {
        name,
        rgba: rgba.to_vec(),
        x: 0,
        y: 0,
        width,
        height,
        shown: [width, height],
        border: 0,
        box_level: None,
        cell: None,
    }
}

fn decode_picture(
    vfs: &Arc<Vfs<Archives>>,
    packs: Option<&Vfs<Archives>>,
    dzis: &Mutex<BTreeSet<String>>,
    name: &str,
    rgba: &mut Vec<u8>,
) -> Result<Decoded, String> {
    let (sharp, blur) = scene::filter::unblurred(name);
    let (path, kind) = picture::find(sharp, |path| vfs.lookup(path).is_some())
        .ok_or_else(|| format!("picture {name} not found"))?;
    if blur.is_some() && kind == Kind::Movie {
        return Err(format!("picture {name}: {path} is not blurred"));
    }
    match kind {
        Kind::Svg => decode_svg_in(vfs, packs, dzis, &path, blur, rgba, false),
        Kind::Png => {
            let image = codec::decode_png(&read(vfs, &path)?, rgba)
                .map_err(|error| format!("{path}: {error}"))?;
            if let Some(amount) = blur {
                codec::blur(rgba, image.width as usize, amount);
            }
            let tile = whole(
                format!("png:{path}{}", &name[sharp.len()..]),
                rgba,
                image.width,
                image.height,
            );
            let bytes = vita_rgba_bytes(image.width, image.height);
            Ok(placed(
                vec![tile],
                bytes,
                engine::place_picture(to_f32(image.width)),
            ))
        }
        Kind::Dzi => {
            let (tiles, bytes, width, _) = decode_dzi_blurred(vfs, packs, dzis, &path, blur, rgba)?;
            Ok(placed(tiles, bytes, engine::place_picture(to_f32(width))))
        }
        Kind::Movie => decode_movie(vfs, dzis, &path, None, rgba),
    }
}

/// Opens movie `path` and decodes its first frame into `rgba`, placed as a full-screen movie. With `fit`, every frame
/// is drawn into that box ([`Movie::open`]).
fn decode_movie(
    vfs: &Arc<Vfs<Archives>>,
    dzis: &Mutex<BTreeSet<String>>,
    path: &str,
    fit: Option<(u16, u16)>,
    rgba: &mut Vec<u8>,
) -> Result<Decoded, String> {
    dzis.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(path.to_owned());
    let entry = vfs
        .lookup(path)
        .ok_or_else(|| format!("{path} is not in data4"))?;
    let movie = Movie::open(EntryReader::new(Arc::clone(vfs), entry), fit, rgba)
        .map_err(|error| format!("{path}: {error}"))?;
    let tile = whole(format!("movie:{path}"), rgba, movie.width, movie.height);
    let bytes = vita_rgba_bytes(movie.width, movie.height);
    let [width, height] = [movie.width, movie.height].map(to_f32);
    let mut decoded = placed(vec![tile], bytes, engine::place_movie(width, height));
    decoded.movie = Some(movie);
    Ok(decoded)
}

fn decode_svg(
    vfs: &Vfs<Archives>,
    packs: Option<&Vfs<Archives>>,
    dzis: &Mutex<BTreeSet<String>>,
    path: &str,
    rgba: &mut Vec<u8>,
) -> Result<Decoded, String> {
    decode_svg_in(vfs, packs, dzis, path, None, rgba, false)
}

/// A picture SVG placed on the display's page by its `.tf`, or with `unit` its canvas in the unit square. `blur` blurs its one
/// image's DZI before the placement, as the PC blurs `<image>.dzi@filter` (a fill stays as it is).
fn decode_svg_in(
    vfs: &Vfs<Archives>,
    packs: Option<&Vfs<Archives>>,
    dzis: &Mutex<BTreeSet<String>>,
    path: &str,
    blur: Option<f32>,
    rgba: &mut Vec<u8>,
    unit: bool,
) -> Result<Decoded, String> {
    let bytes = read(vfs, path)?;
    let framing = if unit {
        None
    } else {
        picture::framing(
            path,
            |path| vfs.lookup(path).is_some(),
            |path| read(vfs, path),
        )?
    };
    let wide = framing.map_or(Transform::IDENTITY, |framing| framing.wide);
    let shape =
        svg::picture(&bytes, wide).ok_or_else(|| format!("{path}: an SVG shape not read yet"))?;
    let (href, placement, size) = match shape {
        svg::Picture::Fill {
            colour,
            canvas,
            rect,
        } => {
            let (scale, offset) = engine::place_svg_canvas(unit, canvas);
            return Ok(Decoded {
                fill: Some((colour, rect)),
                movie: None,
                vita_bytes: 0,
                tiles: Vec::new(),
                scale,
                offset,
                standard: None,
            });
        }
        svg::Picture::Image {
            href,
            scale,
            offset,
            size,
        } => (href, (scale, offset), size),
    };
    let dir = path.rsplit_once('/').map_or("", |(dir, _)| dir);
    let image = format!("{dir}/{}", href.trim_start_matches("./"));
    let (tiles, vita_bytes, width, height) =
        decode_dzi_blurred(vfs, packs, dzis, &image, blur, rgba)?;
    let texels = [width, height];
    let (scale, offset) = engine::place_svg_picture(unit, placement, size, texels);
    Ok(Decoded {
        fill: None,
        movie: None,
        vita_bytes,
        tiles,
        scale,
        offset,
        standard: framing
            .and_then(|framing| engine::reframe(&bytes, &framing, texels, (scale, offset))),
    })
}

/// A story SVG's image `path` in the unit square: its stem through the picture search order's `.svg`, `.png` then
/// `.dzi` (**assumed** from the archive: `dead/NN_1.png` hrefs exist only as `.svg` and `.dzi`).
fn decode_unit(
    vfs: &Vfs<Archives>,
    packs: Option<&Vfs<Archives>>,
    dzis: &Mutex<BTreeSet<String>>,
    path: &str,
    rgba: &mut Vec<u8>,
) -> Result<Decoded, String> {
    let stem = path.rsplit_once('.').map_or(path, |(stem, _)| stem);
    let found = ["svg", "png", "dzi"]
        .into_iter()
        .map(|extension| format!("{stem}.{extension}"))
        .find(|candidate| vfs.lookup(candidate).is_some())
        .ok_or_else(|| format!("story picture {path} not found"))?;
    let unit = |tiles, vita_bytes, width: u32, height: u32| Decoded {
        fill: None,
        movie: None,
        vita_bytes,
        tiles,
        scale: [1.0 / to_f32(width), 1.0 / to_f32(height)],
        offset: [0.0; 2],
        standard: None,
    };
    match found.rsplit_once('.').map(|(_, extension)| extension) {
        Some("svg") => decode_svg_in(vfs, packs, dzis, &found, None, rgba, true),
        Some("png") => {
            let image = codec::decode_png(&read(vfs, &found)?, rgba)
                .map_err(|error| format!("{found}: {error}"))?;
            let tile = whole(format!("png:{found}"), rgba, image.width, image.height);
            let bytes = vita_rgba_bytes(image.width, image.height);
            Ok(unit(vec![tile], bytes, image.width, image.height))
        }
        _ => {
            let (tiles, bytes, width, height) = decode_dzi(vfs, packs, dzis, &found, rgba)?;
            Ok(unit(tiles, bytes, width, height))
        }
    }
}

/// The tiles of `path`'s level [`LEVEL`], and the picture's width and height.
fn decode_dzi(
    vfs: &Vfs<Archives>,
    packs: Option<&Vfs<Archives>>,
    dzis: &Mutex<BTreeSet<String>>,
    path: &str,
    rgba: &mut Vec<u8>,
) -> Result<(Vec<Pixels>, usize, u32, u32), String> {
    decode_dzi_blurred(vfs, packs, dzis, path, None, rgba)
}

/// [`decode_dzi`], the assembled picture blurred by `blur` before it is cut, as the PC blurs its DIB at load.
fn decode_dzi_blurred(
    vfs: &Vfs<Archives>,
    packs: Option<&Vfs<Archives>>,
    dzis: &Mutex<BTreeSet<String>>,
    path: &str,
    blur: Option<f32>,
    rgba: &mut Vec<u8>,
) -> Result<(Vec<Pixels>, usize, u32, u32), String> {
    let bytes = read(vfs, path)?;
    dzis.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(path.to_owned());
    let dzi = Dzi::parse(&bytes).map_err(|error| format!("{path}: {error}"))?;
    let level = dzi
        .levels
        .get(LEVEL)
        .ok_or_else(|| format!("{path} has no level {LEVEL}"))?;
    let picture = [dzi.width, dzi.height];
    if let Some(packs) = packs {
        let pack = blur.map_or_else(
            || LEVEL.to_string(),
            |amount| scene::filter::blurred(&LEVEL.to_string(), amount),
        );
        let (slots, cols, vita_bytes) = pack_tiles(packs, path, &pack)?;
        let empty: Arc<[u32]> = (0..)
            .zip(&slots)
            .filter_map(|(slot, levels)| levels.is_none().then_some(slot))
            .collect();
        let pixels = (0..)
            .zip(slots)
            .filter_map(|(slot, levels)| Some((slot, levels?)))
            .map(|(slot, [level, box_level])| {
                let [column, row] = [slot % cols, slot / cols];
                let [x, y] = [column, row].map(|at| at * codec::tiles::CONTENT);
                let shown = [
                    (picture[0] - x).min(codec::tiles::CONTENT),
                    (picture[1] - y).min(codec::tiles::CONTENT),
                ];
                Pixels {
                    name: format!("dzi:{path}#{pack}/cut-{column}_{row}"),
                    rgba: level.rgba,
                    x,
                    y,
                    width: level.width,
                    height: level.height,
                    shown,
                    border: codec::tiles::BORDER,
                    box_level: Some(box_level),
                    cell: Some(cell([x, y], shown, picture, &empty)),
                }
            })
            .collect();
        return Ok((pixels, vita_bytes, dzi.width, dzi.height));
    }
    let mut whole_picture = codec::tiles::Level {
        width: dzi.width,
        height: dzi.height,
        rgba: vec![0; dzi.width as usize * dzi.height as usize * 4],
    };
    for (cell, name) in (0..).zip(&level.tiles) {
        let Some(name) = *name else {
            continue;
        };
        let at = [cell % level.cols * PITCH, cell / level.cols * PITCH];
        let stem = dzi::tile_stem(path, name);
        let image = match read(vfs, &format!("{stem}.webp")) {
            Ok(file) => codec::decode_webp(&file, rgba),
            Err(_) => codec::decode_png(&read(vfs, &format!("{stem}.png"))?, rgba),
        }
        .map_err(|error| format!("{stem}: {error}"))?;
        blit(&mut whole_picture, at, image.width, image.height, rgba);
    }
    let (pixels, vita_bytes) = cut_assembled(whole_picture, path, blur);
    Ok((pixels, vita_bytes, dzi.width, dzi.height))
}

/// `whole_picture`, picture `path` assembled, blurred by `blur` as the PC blurs its DIB at load, cut into tiles; with
/// the bytes vita-app's texture memory for them takes.
fn cut_assembled(
    mut whole_picture: codec::tiles::Level,
    path: &str,
    blur: Option<f32>,
) -> (Vec<Pixels>, usize) {
    let suffix = blur.map_or_else(String::new, |amount| scene::filter::blurred("", amount));
    let picture = [whole_picture.width, whole_picture.height];
    let mut vita_bytes = 0;
    let mut pixels = Vec::new();
    if let Some(amount) = blur {
        codec::blur(
            &mut whole_picture.rgba,
            whole_picture.width as usize,
            amount,
        );
    }
    let tiles = codec::tiles::cut(&whole_picture);
    let empty: Arc<[u32]> = (0..)
        .zip(&tiles)
        .filter_map(|(slot, tile)| install::level::is_empty(&tile.levels[0]).then_some(slot))
        .collect();
    for tile in tiles {
        let [level, box_level] = tile.levels;
        if install::level::is_empty(&level) {
            continue;
        }
        vita_bytes += vita_levels_bytes(&[&level, &box_level]);
        let [column, row] = [tile.x, tile.y].map(|at| at / codec::tiles::CONTENT);
        pixels.push(Pixels {
            name: format!("dzi:{path}#{LEVEL}/cut-{column}_{row}{suffix}"),
            rgba: level.rgba,
            x: tile.x,
            y: tile.y,
            width: level.width,
            height: level.height,
            shown: tile.shown,
            border: codec::tiles::BORDER,
            box_level: Some(box_level),
            cell: Some(cell([tile.x, tile.y], tile.shown, picture, &empty)),
        });
    }
    (pixels, vita_bytes)
}

fn cell(
    [x, y]: [u32; 2],
    [width, height]: [u32; 2],
    size: [u32; 2],
    empty: &Arc<[u32]>,
) -> trace::drawlist::Cell {
    trace::drawlist::Cell {
        texels: [x, y, x + width, y + height],
        size,
        pitch: codec::tiles::CONTENT,
        empty: Arc::clone(empty),
    }
}

/// The BC-decoded levels of `dzi`'s pack `level` (`0`, or `0@blur <n>`) in the Vita install `packs`, one per grid slot, the grid's
/// columns, and the bytes vita-app's texture memory for the pack takes: each tile at 16-byte alignment, in one 4
/// KiB-aligned block.
fn pack_tiles(packs: &Vfs<Archives>, dzi: &str, level: &str) -> Result<PackTiles, String> {
    let pack = format!("{}/{level}.mpk", dzi.trim_end_matches(".dzi"));
    let file = read(packs, &pack)?;
    let header =
        format::pack::Pack::parse(&file, file.len()).map_err(|error| format!("{pack}: {error}"))?;
    let bytes: usize = header
        .tiles
        .iter()
        .map(|tile| tile.texture_len().next_multiple_of(16))
        .sum();
    let slots = install::level::decode(&file).map_err(|error| format!("{pack}: {error}"))?;
    Ok((
        slots,
        u32::from(header.cols),
        bytes.max(16).next_multiple_of(VITA_PAGE),
    ))
}

type PackTiles = (Vec<Option<[codec::tiles::Level; 2]>>, u32, usize);

/// vita-app's uncached texture blocks are allocated in 4 KiB pages.
const VITA_PAGE: usize = 4096;

/// [`PICTURE_BUDGET`], or `MARIE_PICTURE_BUDGET_MIB` MiB when set, so a run can make eviction happen early.
fn picture_budget() -> usize {
    std::env::var("MARIE_PICTURE_BUDGET_MIB")
        .ok()
        .and_then(|mib| mib.parse::<usize>().ok())
        .map_or(PICTURE_BUDGET, |mib| mib << 20)
}

/// The bytes an RGBA texture takes on the Vita: rows padded to 8 texels, in its own 4 KiB-aligned block.
fn vita_rgba_bytes(width: u32, height: u32) -> usize {
    let texels = u64::from(width.next_multiple_of(8)) * u64::from(height);
    usize::try_from(texels * 4).map_or(usize::MAX, |bytes| bytes.next_multiple_of(VITA_PAGE))
}

/// The bytes a texture of `levels` takes on the Vita: each level's rows padded to 8 texels, in one 4 KiB-aligned block.
fn vita_levels_bytes(levels: &[&codec::tiles::Level]) -> usize {
    let texels: u64 = levels
        .iter()
        .map(|level| u64::from(level.width.next_multiple_of(8)) * u64::from(level.height))
        .sum();
    usize::try_from(texels * 4).map_or(usize::MAX, |bytes| bytes.next_multiple_of(VITA_PAGE))
}

/// Copies the `width` x `height` RGBA `image` into `picture` at `at`, clipped to the picture.
fn blit(picture: &mut codec::tiles::Level, at: [u32; 2], width: u32, height: u32, image: &[u8]) {
    let columns = width.min(picture.width.saturating_sub(at[0])) as usize;
    for row in 0..height.min(picture.height.saturating_sub(at[1])) {
        let from = (row * width) as usize * 4;
        let to = ((at[1] + row) * picture.width + at[0]) as usize * 4;
        picture.rgba[to..to + columns * 4].copy_from_slice(&image[from..from + columns * 4]);
    }
}

/// `tiles` placed at `(scale, offset)`.
const fn placed(
    tiles: Vec<Pixels>,
    vita_bytes: usize,
    (scale, offset): ([f32; 2], [f32; 2]),
) -> Decoded {
    Decoded {
        fill: None,
        movie: None,
        vita_bytes,
        tiles,
        scale,
        offset,
        standard: None,
    }
}

impl Pictures for Loader {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        self.layer(Job::Picture(name.to_owned()))
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        match self.poll(Job::Mask(name.to_owned())) {
            None | Some(Slot::Loading) => Ok(None),
            Some(Slot::Mask(mask)) => Ok(Some(*mask)),
            Some(Slot::Layer(_)) => Err(MaskError::Failed(format!(
                "mask {name} decoded as a picture"
            ))),
            Some(Slot::Failed(error)) => {
                let error = error.clone();
                if self.vfs.lookup(&mask_path(name)).is_none() {
                    Err(MaskError::Absent)
                } else {
                    Err(MaskError::Failed(error))
                }
            }
        }
    }

    fn chara(
        &mut self,
        name: &str,
        dress: &str,
        expression: &str,
    ) -> Result<Option<Layer>, String> {
        self.layer(Job::Chara(format!(
            "data/picture/chara/{name}/{dress}/{expression}.svg"
        )))
    }

    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        let path = format!("data/{path}");
        let bytes = self.read(&path)?;
        String::from_utf8(bytes)
            .map(Some)
            .map_err(|error| format!("{path}: {error}"))
    }

    fn screen_picture(&mut self, path: &str) -> Result<Option<Layer>, String> {
        self.layer(Job::Screen(format!("data/{path}")))
    }

    fn screen_movie(&mut self, path: &str) -> Result<Option<Layer>, String> {
        self.layer(Job::ScreenMovie(format!("data/{path}")))
    }

    fn story_svg(&mut self, src: &str) -> Result<Option<Found>, String> {
        if let Some(picture) = self.story_svgs.get(src) {
            return Ok(Some(Found::Svg(Arc::clone(picture))));
        }
        let (name, _) = format::screen::split_query(src);
        let Some((path, Kind::Svg)) = picture::find(name, |path| self.vfs.lookup(path).is_some())
        else {
            return Ok(Some(Found::Flat));
        };
        let text =
            String::from_utf8(self.read(&path)?).map_err(|error| format!("{path}: {error}"))?;
        if !svg::story(&text) {
            return Ok(Some(Found::Flat));
        }
        let framing = picture::framing(
            &path,
            |path| self.vfs.lookup(path).is_some(),
            |path| read(&self.vfs, path),
        )?;
        let standard = framing.map(|framing| svg::framed(text.clone(), Some(framing.standard)));
        let text = svg::framed(text, framing.map(|framing| framing.wide));
        let dir = path.rsplit_once('/').map_or("", |(dir, _)| dir).to_owned();
        let picture = Arc::new(StoryPicture::read(src, dir, text, standard)?);
        self.story_svgs.insert(src.to_owned(), Arc::clone(&picture));
        Ok(Some(Found::Svg(picture)))
    }

    fn story_picture(&mut self, path: &str) -> Result<Option<Layer>, String> {
        self.layer(Job::Story(path.to_owned()))
    }

    fn upload(&mut self, width: u32, height: u32, rgba: &[u8]) -> Upload {
        let texture = codec::tiles::whole(width, height, rgba).and_then(|[level, boxed]| {
            self.renderer.upload_levels(&[
                (level.width, level.height, &level.rgba),
                (boxed.width, boxed.height, &boxed.rgba),
            ])
        });
        self.uploaded += 1;
        let upload = Upload(self.uploaded);
        self.uploads.insert(upload, texture);
        upload
    }

    fn uploaded(&mut self, upload: Upload) -> Result<Option<TextureId>, String> {
        self.uploads.get(&upload).cloned().transpose()
    }

    fn free(&mut self, upload: Upload) {
        if let Some(Ok(texture)) = self.uploads.remove(&upload) {
            self.freed.push((self.frame, texture));
        }
    }

    fn look_ahead(&mut self, on: bool) {
        if on {
            self.residency.begin_look_ahead();
        }
        self.ahead = on;
    }

    fn bakes_ahead(&self) -> bool {
        true
    }
}

#[allow(clippy::cast_precision_loss, reason = "picture sizes stay below 2^24")]
const fn to_f32(value: u32) -> f32 {
    value as f32
}

/// Writes an RGBA frame `grid`'s size as a binary PPM.
fn write_ppm(path: &Path, grid: render_wgpu::Grid, rgba: &[u8]) -> Result<(), String> {
    let [width, height] = grid.size();
    let mut bytes = format!("P6\n{width} {height}\n255\n").into_bytes();
    bytes.extend(rgba.as_chunks::<4>().0.iter().flat_map(|pixel| &pixel[..3]));
    fs::write(path, bytes).map_err(|error| format!("{}: {error}", path.display()))
}

fn create(path: &Path) -> Result<BufWriter<File>, String> {
    File::create(path)
        .map(BufWriter::new)
        .map_err(|error| format!("{}: {error}", path.display()))
}

/// The run's work so far: layouts, the letters in them, glyphs baked, files the frame thread read and their bytes.
fn work(engine: &Engine<'_>, text: &TextLog, loader: &Loader) -> [usize; 5] {
    let drawn = text.story.work();
    let split = engine.run.fonts.as_ref().map_or_default(|fonts| fonts.work);
    let bakes = text.story.bakes;
    let [files, bytes] = loader.read;
    [
        drawn.layouts + split.layouts,
        drawn.letters + split.letters,
        bakes.ahead + bakes.late,
        files,
        bytes,
    ]
}

/// `frames.csv`, and the run's [`work`] up to its last row.
struct FrameTimes {
    csv: BufWriter<File>,
    worked: [usize; 5],
}

impl FrameTimes {
    fn new(out: &Path, worked: [usize; 5]) -> Result<Self, String> {
        let path = out.join("frames.csv");
        let mut csv = BufWriter::new(
            File::create(&path).map_err(|error| format!("{}: {error}", path.display()))?,
        );
        writeln!(
        csv,
        "frame,step_us,vita_bytes,vm_us,apply_us,ahead_us,draw_us,stage_us,dialogs_us,text_us,commands,layouts,letters,baked,\
         files,file_bytes,copies_ahead,copies_ahead_bytes,copies_drawn,copies_drawn_bytes"
    )
    .map_err(|error| error.to_string())?;
        Ok(Self { csv, worked })
    }

    fn write(
        &mut self,
        frame: u64,
        [step_us, text_us]: [u128; 2],
        engine: &Engine<'_>,
        text: &TextLog,
        loader: &mut Loader,
    ) -> Result<(), String> {
        let baked_ahead = std::mem::take(&mut loader.baked_ahead);
        let drawn = std::mem::take(&mut loader.renderer.drawn_bakes);
        let drawn_bytes: usize = drawn
            .iter()
            .filter_map(|&(picture, _)| loader.renderer.copy_bytes(picture))
            .sum();
        let now = work(engine, text, loader);
        let done: [usize; 5] = std::array::from_fn(|kind| now[kind] - self.worked[kind]);
        self.worked = now;
        let times = engine.times;
        writeln!(
            self.csv,
            "{frame},{step_us},{},{},{},{},{},{},{},{text_us},{},{},{},{},{},{drawn_bytes}",
            loader.residency.resident(),
            times.vm_us,
            times.apply_us,
            times.ahead_us,
            times.draw_us,
            times.stage_us,
            times.dialogs_us,
            times.commands,
            done.map(|count| count.to_string()).join(","),
            baked_ahead[0],
            baked_ahead[1],
            drawn.len(),
        )
        .map_err(|error| error.to_string())
    }
}

/// Bakes the next copy the lookahead asked for, and all of those a page waits for, or under
/// `--vita-pace` as many as the Vita has time for on blocks it kept ([`engine::time_to_bake`]).
fn bake_ahead(engine: &mut Engine<'_>, loader: &mut Loader) {
    let mut bytes = 0;
    while let Some((texture, filter)) = engine.bake_ahead() {
        bytes += loader.bake_ahead(texture, filter);
        let busy = loader.paced.is_some() && !engine::time_to_bake(0, bytes);
        if busy || !engine.page_awaits_bakes() {
            break;
        }
    }
}

fn run(
    data4: &Path,
    out: &Path,
    max_frames: u64,
    packs: Option<&Arc<Vfs<Archives>>>,
    pc: Option<&Path>,
    mut choices: Option<Choices>,
    options: &Options,
) -> Result<(), String> {
    let vfs = Arc::new(archives::mount(data4, pc)?);
    let mut renderer = render_wgpu::Renderer::headless(options.grid())?;
    let white = renderer.upload(1, 1, &[255; 4])?;
    let exec = install::script(&vfs)?;
    fs::create_dir_all(out).map_err(|error| format!("{}: {error}", out.display()))?;
    let text_out = Box::new(create(&out.join("text.jsonl"))?);
    let mut loader = Loader::start(&vfs, packs, renderer);
    loader.set_pace(options.pace);
    let mut recorder = options
        .drawlist
        .as_ref()
        .map(|(path, times)| drawlist::Recorder::new(path, times.clone()))
        .transpose()?;
    let mut pages = at_pages(options)?;
    let mut writer = trace_writer(&exec, out, &start_point(options))?;
    let mut engine = start(&exec, white, options, &mut loader)?;
    take_voice_pauses(packs, &mut engine)?;
    let mut text = TextLog::new(&vfs, text_out, &mut engine, &mut loader.renderer)?;
    let mut save_at = options.save_at.clone();
    let mut frames = FrameTimes::new(out, work(&engine, &text, &loader))?;
    let mut sound = sound::Sound::new(out, Arc::clone(&vfs))?;
    let mut written = 0;
    let mut store = saves::dir::Dir::new(out.join("saves"), clock::local_seconds);
    load_system(&mut engine, &mut store, options)?;
    let end = loop {
        if engine.frame >= max_frames {
            break "frame limit".to_owned();
        }
        if recorder.as_ref().is_some_and(drawlist::Recorder::done) {
            break "every --at-ms time written".to_owned();
        }
        let frame = engine.frame;
        writer.set_time(engine::frame_time(frame) / 1000, frame);
        if let Some(end) = &engine.end {
            break format!("{end:?}");
        }
        try_save(&engine, &mut save_at)?;
        if !take_input(&mut engine, choices.as_mut(), options, &mut writer)? {
            if let Some((_, path)) = save_at.take() {
                write_save(&engine, &path)?;
            }
            break "unanswered choice".to_owned();
        }
        steer(pages.as_mut(), &mut engine, &mut writer)?;
        capture_and_file_io(&mut engine, &mut store, &mut loader)?;
        text.open_backlog(&exec, &mut engine)?;
        let started = Instant::now();
        let mut sink = drawlist::PageSink {
            pages: pages.as_mut(),
            inner: &mut writer,
        };
        let mut list = engine.step(&mut sink, &mut loader)?;
        bake_ahead(&mut engine, &mut loader);
        engine.file_io(&mut store, &mut loader);
        // `file_io` can load a save after the step built `list`, which still draws what stood before it.
        loader.end_frame(engine.textures().chain(list.textures()));
        let step_us = started.elapsed().as_micros();
        let movie = loader.play_movies(engine.scene.movie_clocks(engine::frame_time(frame)))?;
        let audio = std::mem::take(&mut engine.audio);
        engine.sounding = sound.frame(frame, movie, audio, sound::WAV_FRAME)?;
        text.pages(&exec, &mut engine)?;
        let typeset = Instant::now();
        let texts = text.draw(&exec, &engine, &mut list, &mut loader.renderer)?;
        let drawn_us = typeset.elapsed().as_micros();
        let at_lists = match &mut recorder {
            Some(recorder) => record_at(
                recorder,
                &engine,
                frame,
                &list,
                (&text, &texts),
                &loader,
                white,
            )?,
            None => Vec::new(),
        };
        let typeset = Instant::now();
        text.prepare(&exec, &engine, &mut loader.renderer)?;
        let text_us = drawn_us + typeset.elapsed().as_micros();
        draw_or_record(pages.as_mut(), &engine, &list, &text, &mut loader, white)?;
        frames.write(frame, [step_us, text_us], &engine, &text, &mut loader)?;
        print_memory(frame, &text, &loader);
        if pages.is_none() {
            write_changes(&engine, &list, &mut loader.renderer, out, &mut written)?;
        }
        write_shots(options, frame, &at_lists, &mut loader.renderer, out)?;
    };
    engine.close_system(&mut store);
    keep_last_page(&mut engine);
    text.pages(&exec, &mut engine)?;
    writer.finish().map_err(|error| error.to_string())?;
    recorder.map(drawlist::Recorder::finish).transpose()?;
    pages.map(drawlist::Pages::finish).transpose()?;
    frames.csv.flush().map_err(|error| error.to_string())?;
    println!("{text}");
    sound.finish()?;
    summarise(&engine, &end);
    print_writes_in_flight(&loader.renderer.in_flight);
    write_pictures(out, &loader.stop())
}

/// Sets the skip button as `--at-pages`' writer steers it, and clicks when it asks to.
fn steer(
    pages: Option<&mut drawlist::Pages>,
    engine: &mut Engine<'_>,
    writer: &mut impl trace::Sink,
) -> Result<(), String> {
    let frame = engine.frame;
    let click = pages.is_some_and(|pages| pages.steer(&mut engine.skip, frame));
    if click {
        engine.input(Input::Confirm, writer)?;
    }
    Ok(())
}

/// A minute of engine time.
const MEMORY_FRAMES: u64 = 60 * 30;

/// Prints what the run holds after every [`MEMORY_FRAMES`]th frame, so a long one shows what grows.
fn print_memory(frame: u64, text: &TextLog, loader: &Loader) {
    if !frame.is_multiple_of(MEMORY_FRAMES) {
        return;
    }
    let resident = fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            let line = status.lines().find(|line| line.starts_with("VmRSS:"))?;
            Some(line["VmRSS:".len()..].trim().to_owned())
        });
    println!(
        "frame {frame}: {} pages, process {}, {} textures, {} picture bytes, {:?}",
        text.pages,
        resident.as_deref().unwrap_or("unknown"),
        loader.renderer.textures_alive(),
        loader.residency.resident(),
        text.story.bakes
    );
}

/// `--at-pages`' writer, holding pages as long as `--page-times`' PC records did.
fn at_pages(options: &Options) -> Result<Option<drawlist::Pages>, String> {
    let Some(path) = &options.at_pages else {
        return Ok(None);
    };
    let holds = match &options.page_times {
        Some(times) => drawlist::page_holds(
            &fs::read_to_string(times).map_err(|error| format!("{}: {error}", times.display()))?,
        ),
        None => HashMap::new(),
    };
    drawlist::Pages::new(
        path,
        holds,
        options.every_frame,
        options.skip_after_page,
        options.skip_until.clone(),
    )
    .map(Some)
}

/// The `--at-ms` lists of the times frame `frame`, which drew `list`, shows, written by `recorder`.
fn record_at(
    recorder: &mut drawlist::Recorder,
    engine: &Engine<'_>,
    frame: u64,
    list: &DrawList,
    (text, texts): (&TextLog, &[Vec<gfx::Quad>]),
    loader: &Loader,
    white: TextureId,
) -> Result<Vec<(u64, DrawList)>, String> {
    let glyphs = text.glyph_codes();
    let movies = &loader.movies;
    let count = |texture, clock, once| {
        movies
            .get(&texture)
            .map(|player: &Player| player.count(clock, once))
            .transpose()
    };
    let shown = drawlist::Shown {
        list,
        scene_at: |time, prev, prevprev| engine.scene_at(time, prev, prevprev),
        window_at: |at, prev, prevprev| text.window_quads(engine, at, prev, prevprev),
        texts_at: |marks: &[scene::Mark]| text.quads_at(marks, texts),
    };
    recorder.frame(frame, &shown, count, |quad| {
        name_quad(quad, white, &loader.names, &glyphs)
    })
}

/// Writes the list of the frame `engine` last drew when it made a page call (once it shows the page whole), under
/// `--at-pages`, which draws nothing; draws it otherwise. Then frees what the frame before it held.
fn draw_or_record(
    pages: Option<&mut drawlist::Pages>,
    engine: &Engine,
    list: &DrawList,
    text: &TextLog,
    loader: &mut Loader,
    white: TextureId,
) -> Result<(), String> {
    let frame = engine.frame - 1;
    match pages {
        Some(pages) => {
            let glyphs = text.glyph_codes();
            pages.frame(frame, list, engine.page_shows_whole(), |quad| {
                name_quad(quad, white, &loader.names, &glyphs)
            })?;
            loader.renderer.flush_writes();
        }
        None => loader.submit(list)?,
    }
    loader.free();
    Ok(())
}

/// Scales the display's frame into `store` as a save's thumbnail when the engine asks for it, then reads what the Save
/// and Load screen waits for.
fn capture_and_file_io(
    engine: &mut Engine,
    store: &mut saves::dir::Dir,
    loader: &mut Loader,
) -> Result<(), String> {
    if std::mem::take(&mut engine.wants_thumbnail) {
        let [width, height] = loader.renderer.grid().size();
        let rgba = loader.renderer.read_frame()?;
        store.frame = Some(saves::slot::Thumbnail::scaled(
            width as usize,
            height as usize,
            &rgba,
        ));
    }
    engine.file_io(store, loader);
    Ok(())
}

/// Writes frame `frame` as `shot-<frame>.ppm` when `--shots` names it, then, with `--at-shots`, draws each `--at-ms`
/// time's list and writes it as `at-<us>.ppm`. Called after the frame's own list, so a capture the frame takes is the
/// one its later times sample.
fn write_shots(
    options: &Options,
    frame: u64,
    at_lists: &[(u64, DrawList)],
    renderer: &mut render_wgpu::Renderer,
    out: &Path,
) -> Result<(), String> {
    if options.shots.contains(&frame) {
        let rgba = renderer.read_frame()?;
        write_ppm(
            &out.join(format!("shot-{frame}.ppm")),
            renderer.grid(),
            &rgba,
        )?;
    }
    if !options.at_shots {
        return Ok(());
    }
    for (time, at) in at_lists {
        renderer.submit(at)?;
        let rgba = renderer.read_frame()?;
        write_ppm(&out.join(format!("at-{time}.ppm")), renderer.grid(), &rgba)?;
    }
    Ok(())
}

/// A quad's texture by what it holds: a loaded picture's [`Pixels::name`], `fill` for the white texture fills tint,
/// `glyph:<code point>` for a glyph atlas cell.
fn name_quad(
    quad: &gfx::Quad,
    white: TextureId,
    names: &HashMap<TextureId, trace::drawlist::Named>,
    glyphs: &GlyphCodes,
) -> Option<trace::drawlist::Named> {
    let gfx::Source::Texture(texture) = quad.source else {
        return None;
    };
    if texture == white {
        return Some(named("fill".to_owned(), None));
    }
    if let Some(name) = names.get(&texture) {
        return Some(name.clone());
    }
    let (size, cells) = glyphs.get(&texture)?;
    let cell = [quad.uv[0], quad.uv[1]].map(|uv| {
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "atlas texels, below 2^24"
        )]
        let texel = (uv * to_f32(*size)).round() as u32;
        texel
    });
    cells
        .get(&cell)
        .map(|code| named(format!("glyph:{code}"), None))
}

/// Each glyph atlas texture's side in texels and its glyphs' code points by cell origin.
type GlyphCodes = HashMap<TextureId, (u32, HashMap<[u32; 2], u32>)>;

/// Prints and writes, as `change-N.ppm`, the frame each picture change ended on, for the changes that ended by the
/// frame `engine` last stepped, which drew `list`.
fn write_changes(
    engine: &Engine<'_>,
    list: &DrawList,
    renderer: &mut render_wgpu::Renderer,
    out: &Path,
    written: &mut usize,
) -> Result<(), String> {
    let frame = engine.frame - 1;
    let time = engine::frame_time(frame);
    let ended = engine
        .run
        .changes
        .since(*written)
        .iter()
        .take_while(|change| change.end <= time && change.frame < frame)
        .count();
    if ended == 0 {
        return Ok(());
    }
    let rgba = renderer.read_frame()?;
    for change in &engine.run.changes.since(*written)[..ended] {
        let display = list
            .passes
            .iter()
            .filter(|pass| pass.target == Target::Display);
        let quads: usize = display.map(|pass| pass.quads.len()).sum();
        let layers = engine.scene.layers.len() + engine.scene.window.len();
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
        write_ppm(
            &out.join(format!("change-{written}.ppm")),
            renderer.grid(),
            &rgba,
        )?;
        *written += 1;
    }
    Ok(())
}

/// Reads the system file, then sets `--config`'s items over it.
fn load_system(
    engine: &mut Engine<'_>,
    store: &mut saves::dir::Dir,
    options: &Options,
) -> Result<(), String> {
    engine.load_system(store)?;
    for (key, value) in &options.config {
        engine.set_config(key, value.clone());
    }
    if let Some(every) = options.seen_every {
        let gallery = engine.run.gallery.clone();
        let names = gallery.cgs.iter().flatten().chain(&gallery.movies);
        for name in names.step_by(every) {
            engine.mark_gallery_seen(name);
        }
    }
    Ok(())
}

/// The engine at first boot, or from the save `--load` names, in the run's mode.
fn start<'a>(
    exec: &'a Exec,
    white: TextureId,
    options: &Options,
    loader: &mut Loader,
) -> Result<Engine<'a>, String> {
    let mut engine = Engine::new(exec, Vec::new(), white)?;
    match read(&loader.vfs, engine::translation::PATH) {
        Ok(table) => engine.run.translation = table,
        Err(error) => engine.run.missing.push((0, error)),
    }
    match read(&loader.vfs, audio::system_se::INI) {
        Ok(ini) => {
            let ini = String::from_utf8_lossy(&ini);
            engine.run.characters = engine::config::characters(&ini);
        }
        Err(error) => engine.run.missing.push((0, error)),
    }
    let (gallery, errors) = engine::extra::Gallery::read(
        |path| loader.vfs.lookup(path).is_some(),
        |path| read(&loader.vfs, path),
    );
    engine.run.gallery = gallery;
    engine
        .run
        .missing
        .extend(errors.into_iter().map(|error| (0, error)));
    if options.play {
        engine.run.mode = engine::Mode::Play;
    }
    if options.marks {
        engine.show_marks(loader);
    }
    if let Some(save) = &options.global {
        let bytes = fs::read(save).map_err(|error| format!("{}: {error}", save.display()))?;
        engine
            .load_global(&bytes)
            .map_err(|error| format!("{}: {error}", save.display()))?;
    }
    if let Some(label) = &options.label {
        if !exec.labels.iter().any(|known| known.name == *label) {
            return Err(format!("exec.dat has no label {label}"));
        }
        engine.run.jump = Some(label.clone());
    }
    if let Some(path) = &options.load {
        let bytes = fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
        let save = saves::Save::from_bytes(&bytes)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        engine.load(save, loader)?;
    }
    Ok(engine)
}

/// Where the run starts, as the trace header's `start`: `save:<file name>` with `--load`, `label:<name>` with `--label`,
/// else first boot's `label:main`. `tools drawlist-diff` anchors only traces that start at the same point.
fn start_point(options: &Options) -> String {
    if let Some(save) = &options.load {
        let name = save.file_name().unwrap_or(save.as_os_str());
        return format!("save:{}", name.to_string_lossy());
    }
    format!("label:{}", options.label.as_deref().unwrap_or("main"))
}

fn trace_writer(exec: &Exec, out: &Path, start: &str) -> Result<Writer<BufWriter<File>>, String> {
    let path = out.join("trace.jsonl");
    let file = File::create(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    let data_len = exec.data.len().to_string();
    Ok(Writer::new(
        BufWriter::new(file),
        &[
            ("producer", "marie"),
            ("mode", "compare"),
            ("title", "dies-irae"),
            ("edition", "data4"),
            ("archives", "data4.dat"),
            ("vm_data_len", &data_len),
            ("start", start),
        ],
    ))
}

/// Lists every DZI and movie the run read in `pictures.txt`: the install set `tools vita-install --pictures` converts.
fn write_pictures(out: &Path, dzis: &BTreeSet<String>) -> Result<(), String> {
    let mut list = String::new();
    for dzi in dzis {
        list.push_str(dzi);
        list.push('\n');
    }
    let path = out.join("pictures.txt");
    fs::write(&path, list).map_err(|error| format!("{}: {error}", path.display()))?;
    println!(
        "{} DZIs and movies read, listed in pictures.txt",
        dzis.len()
    );
    Ok(())
}

/// Draws the story text and the screens' labels, and writes each page's reveal as the PC recorder's reveal events, so
/// `tools text-timeline` compares it with a PC run's.
struct TextLog {
    story: Story,
    labels: Labels,
    out: Box<dyn std::io::Write>,
    pages: u32,
    reveal: reveal::RevealLog,
}

impl std::fmt::Display for TextLog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (pages, bakes) = (self.pages, self.story.bakes);
        write!(f, "{pages} text pages in text.jsonl, {bakes:?}")
    }
}

impl TextLog {
    /// Gives `engine` the fonts it splits pages with.
    fn new(
        vfs: &Vfs<Archives>,
        out: Box<dyn std::io::Write>,
        engine: &mut Engine<'_>,
        renderer: &mut render_wgpu::Renderer,
    ) -> Result<Self, String> {
        let font: Arc<[u8]> = read(vfs, FONT)?.into();
        let pictures = text_pictures(vfs);
        engine.run.fonts = Some(
            Fonts::new(Arc::clone(&font), Arc::clone(&pictures))
                .map_err(|error| format!("{FONT}: {error}"))?,
        );
        Ok(Self {
            story: Story::new(Arc::clone(&font), pictures, renderer)?,
            labels: Labels::new(font, renderer).map_err(|error| format!("{FONT}: {error}"))?,
            out,
            pages: 0,
            reveal: reveal::RevealLog::default(),
        })
    }

    /// Lays the backlog's entries out when the engine opens it, and hands their heights back before the step.
    fn open_backlog(&mut self, exec: &Exec, engine: &mut Engine) -> Result<(), String> {
        let Some(entries) = engine.backlog_wanted() else {
            return Ok(());
        };
        let laid = self.story.open_log(
            exec,
            entries.map(engine::backlog::logged),
            engine.backlog_moves(),
        )?;
        engine.show_backlog(&laid.heights, &laid.lines, &laid.items, laid.missing);
        Ok(())
    }

    /// Bakes a few glyphs of the pages the lookahead found and of the backlog, ahead of the frames that show them.
    fn prepare(
        &mut self,
        exec: &Exec,
        engine: &Engine<'_>,
        renderer: &mut render_wgpu::Renderer,
    ) -> Result<(), String> {
        let log = engine.run.backlog.entries().map(engine::backlog::logged);
        self.story
            .prepare(exec, &engine.ahead, log, BAKES_AHEAD, renderer)
    }

    /// Each sheet the shown text and labels sample: its side in texels and its glyphs by cell origin.
    fn glyph_codes(&self) -> GlyphCodes {
        let (texture, size, cells) = self.story.letters();
        let (labels, atlas) = self.labels.atlas();
        let label_cells = atlas
            .slots()
            .map(|(key, slot)| ([slot.x, slot.y], key.code))
            .collect();
        HashMap::from([
            (texture, (size, cells)),
            (labels, (atlas.size(), label_cells)),
        ])
    }

    /// Writes the pages `engine` cleared: each one's characters, by which `tools text-timeline` finds the PC's page, and its
    /// reveal.
    fn pages(&mut self, exec: &Exec, engine: &mut Engine<'_>) -> Result<(), String> {
        for (messages, ..) in engine.pages.drain(..) {
            if messages.is_empty() {
                continue;
            }
            let items: Vec<Item> = messages
                .iter()
                .filter_map(|&index| exec.message_utf16(index))
                .flat_map(|units| scene::text::items(&units).0)
                .collect();
            let codes = Page::new(&items).codes();
            self.pages += 1;
            let page = self.pages;
            let glyphs: Vec<String> = codes.iter().map(|code| format!("[{code}]")).collect();
            let glyphs = glyphs.join(",");
            let shown = format!("{{\"ev\":\"text_page\",\"page\":{page},\"glyphs\":[{glyphs}]}}");
            for line in std::iter::once(shown).chain(self.reveal.finish(page, codes.len())) {
                writeln!(self.out, "{line}").map_err(|error| error.to_string())?;
            }
        }
        Ok(())
    }

    /// Draws the page `engine` showed on the frame it last stepped and the open screens' texts at their marks, and logs
    /// the page's reveal. Returns each screen's label quads, in the marks' order.
    fn draw(
        &mut self,
        exec: &Exec,
        engine: &Engine<'_>,
        list: &mut DrawList,
        renderer: &mut render_wgpu::Renderer,
    ) -> Result<Vec<Vec<gfx::Quad>>, String> {
        let reveal = engine.reveal();
        self.story.colour = engine.text_colour();
        self.story.open_face = engine.open_face();
        self.story.hurries = engine.skip.on;
        self.story.cursor = engine.cursor();
        self.story.show(
            exec,
            &engine.shown(),
            engine.screen().unwrap_or(0..usize::MAX),
        )?;
        let shown = (reveal, engine.text_alpha());
        let labels = self
            .story
            .draw(list, &engine.marks, shown, &mut self.labels, renderer)?;
        let frame = engine.frame.saturating_sub(1);
        self.reveal
            .frame(self.pages + 1, frame, self.story.records(), reveal);
        Ok(labels)
    }

    /// Every text's quads but the page's at `marks`, a time inside the frame that drew `drawn`; those when a text changed.
    fn quads_at(&self, marks: &[scene::Mark], drawn: &[Vec<gfx::Quad>]) -> Vec<Vec<gfx::Quad>> {
        self.story
            .quads_at(marks, &self.labels)
            .unwrap_or_else(|| drawn.to_vec())
    }

    /// The page and name plate quads [`Self::draw`] last drew, with the page faded for a record whose two tween passes
    /// before ran at `prev` and `prevprev`, and its glyphs revealed as at `reveal`.
    fn window_quads(
        &self,
        engine: &Engine<'_>,
        reveal: u64,
        prev: u64,
        prevprev: u64,
    ) -> Vec<gfx::Quad> {
        let window_alpha = engine.text_alpha_at(prev, prevprev);
        let mut quads = Vec::new();
        self.story
            .extend(&mut quads, engine.reveal_at(reveal), window_alpha);
        quads
    }
}

/// Prints each texture written while the frame before still read it, with how often and after which submits first. A film's
/// texture is one: the Vita gives each film frame memory of its own.
fn print_writes_in_flight(in_flight: &gfx::InFlight) {
    let mut writes: BTreeMap<gfx::TextureId, Vec<u64>> = BTreeMap::new();
    for &(submits, texture) in &in_flight.writes {
        writes.entry(texture).or_default().push(submits);
    }
    println!("writes into a frame in flight: {}", in_flight.writes.len());
    for (texture, submits) in writes {
        let first = &submits[..submits.len().min(60)];
        println!(
            "texture {}: {} after submits {first:?}",
            texture.0,
            submits.len()
        );
    }
}

fn summarise(engine: &Engine<'_>, end: &str) {
    println!(
        "stopped at frame {}: {end}; {} picture changes, {} missing",
        engine.frame,
        engine.run.changes.count(),
        engine.run.missing.len()
    );
    for (frame, error) in &engine.run.missing {
        println!("missing at frame {frame}: {error}");
    }
    for late in &engine.run.late_starts {
        println!(
            "late start: change {} at frame {}, {} frames late",
            late.change, late.frame, late.frames
        );
    }
    for (frame, what, frames) in &engine.run.late_layers {
        println!("late layer at frame {frame}: {what}, {frames} frames late");
    }
    println!(
        "late starts: {} of {} changes, {} late layers",
        engine.run.late_starts.len(),
        engine.run.changes.count(),
        engine.run.late_layers.len()
    );
    for (frame, error) in &engine.run.missing_masks {
        println!("mask missing at frame {frame}, fading evenly: {error}");
    }
    for (frame, name) in &engine.run.absent_masks {
        println!("mask {name} at frame {frame} is in no archive, fading evenly as the PC");
    }
    for (unknown, count) in &engine.natives.unknown {
        println!("not taken: {unknown:?} x{count}");
    }
}

/// How a run answers the script's choices, in the player's place.
enum Choices {
    /// The first enabled option.
    First,
    /// The n-th enabled option of each choice in order, from a picks file; past the last, a choice stops the run.
    /// The PC's choice keeps only the enabled options in its cursor's list (`0x64ada0` drops a word with no enabled
    /// bit), so Down n+1 times from no focus lands on the n-th enabled one (`0x652090`).
    Listed(std::vec::IntoIter<u32>),
}

impl Choices {
    /// `first`, or a file of enabled-option counts separated by whitespace.
    fn parse(arg: &str) -> Result<Self, String> {
        if arg == "first" {
            return Ok(Self::First);
        }
        let text = fs::read_to_string(arg).map_err(|error| format!("{arg}: {error}"))?;
        let picks = text
            .split_whitespace()
            .map(|pick| {
                pick.parse()
                    .map_err(|_| format!("{arg}: {pick} is not an option index"))
            })
            .collect::<Result<Vec<u32>, _>>()?;
        Ok(Self::Listed(picks.into_iter()))
    }

    /// The option to answer the choice of `enabled` options with; an error when the pick is past the last of them.
    fn pick(&mut self, enabled: &[u32]) -> Result<Option<u32>, String> {
        let nth = match self {
            Self::First => 0,
            Self::Listed(picks) => match picks.next() {
                Some(nth) => nth,
                None => return Ok(None),
            },
        };
        let option = usize::try_from(nth).ok().and_then(|nth| enabled.get(nth));
        match option {
            Some(&option) => Ok(Some(option)),
            None => Err(format!(
                "pick {nth}: the choice has {} enabled options",
                enabled.len()
            )),
        }
    }
}

/// Writes a save to the file in `save_at` once its frame is reached and the engine takes one, then clears it.
/// Ends the run's text log with the page on show.
fn keep_last_page(engine: &mut Engine<'_>) {
    let boxes = engine.text_boxes();
    engine
        .pages
        .push((std::mem::take(&mut engine.page), engine.align, boxes));
}

fn try_save(engine: &Engine<'_>, save_at: &mut Option<(u64, PathBuf)>) -> Result<(), String> {
    if save_at.as_ref().is_none_or(|(at, _)| engine.frame < *at) || engine.save().is_err() {
        return Ok(());
    }
    if let Some((_, path)) = save_at.take() {
        write_save(engine, &path)?;
    }
    Ok(())
}

fn write_save(engine: &Engine<'_>, path: &Path) -> Result<(), String> {
    let save = engine.save()?;
    fs::write(path, save.to_bytes()?).map_err(|error| format!("{}: {error}", path.display()))?;
    let at = if engine.choice().is_some() {
        "a choice"
    } else {
        "a key wait"
    };
    println!(
        "saved at frame {} ({at}) to {}",
        engine.frame,
        path.display()
    );
    Ok(())
}

/// Answers an open choice from `choices`, then takes the frame's scripted inputs. With `choices`, a title waiting
/// for a press takes the player's confirm on its focused button, New Game, as the title-play run's inputs do. False
/// when a choice stays open that only an input could answer, outside play mode.
fn take_input(
    engine: &mut Engine<'_>,
    choices: Option<&mut Choices>,
    options: &Options,
    writer: &mut impl trace::Sink,
) -> Result<bool, String> {
    if choices.is_some() && engine.title.is_some() {
        engine.input(Input::Confirm, writer)?;
    }
    if let Some(enabled) = engine.choice() {
        let picked = match choices {
            Some(choices) => choices.pick(enabled)?,
            None => None,
        };
        match picked {
            Some(picked) => engine.answer(picked, writer)?,
            None if options.play => {}
            None => return Ok(false),
        }
    }
    let frame = engine.frame;
    let hold = options.holds.iter().rfind(|(at, _)| *at <= frame);
    engine.skip.held =
        options.skip_from.is_some_and(|from| frame >= from) || hold.is_some_and(|&(_, down)| down);
    let pressed = options.holds.contains(&(frame, true));
    let press = pressed.then_some(engine::r_hold::R_PRESS);
    let scripted = options.inputs.iter().filter(|(at, _)| *at == frame);
    let scripted = scripted.map(|&(_, input)| input);
    for input in scripted.chain(press.into_iter().flatten()) {
        engine.input(input, writer)?;
    }
    for (_, text) in options.texts.iter().filter(|(at, _)| *at == frame) {
        engine.give_text(text.clone());
    }
    Ok(true)
}

const USAGE: &str = "usage: marie --window [--saves <dir>] [--packs <install dir>] [--global <save>] [--load <file>] [--label <name>] \
                     [--config <key>=<value>] [--seen-every <n>] <game dir>\n       marie [--packs <install dir>] [--pc <PC game dir>] [--choices first|<picks file>] \
                     [--global <save>] [--inputs <file>] [--play] [--marks] [--shots <frame,...>] \
                     [--save-at <frame> <file>] [--load <file>] [--label <name>] [--config <key>=<value>] [--seen-every <n>] [--skip-from <frame>] [--skip-after-page <ms> [--skip-until <label> <message> <segment>]] [--drawlist <file> --at-ms <ms[@prev[@prevprev[@reveal]]],...|from..to[:step]>|--at-ms-file <file> [--at-shots]|--at-pages [--page-times <pc.jsonl>]|--at-frames --page-times <pc.jsonl>] <data4.dat> <out dir> <frames>";

#[derive(Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "one per flag of the command line"
)]
struct Options {
    /// `--saves`: the folder the window's saves go to.
    saves: Option<PathBuf>,
    global: Option<PathBuf>,
    shots: Vec<u64>,
    /// `--at-shots`: draw each `--at-ms` time's list and write the frame.
    at_shots: bool,
    inputs: Vec<(u64, Input)>,
    /// The inputs file's `<frame> r down` and `<frame> r up` lines: the skip button's hold, as the Vita's script has it.
    holds: Vec<(u64, bool)>,
    /// The inputs file's `<frame> text [<words>]` lines: the text the platform hands the comment box, or none.
    texts: Vec<(u64, Option<String>)>,
    play: bool,
    /// `--marks`: the window shows the marks of auto, the skip and the page wait, which the PC has none of.
    marks: bool,
    save_at: Option<(u64, PathBuf)>,
    load: Option<PathBuf>,
    /// `--label`: the label the first boot's scenario start plays instead.
    label: Option<String>,
    /// `--config <key>=<value>`: Config items set over the system file's, as Config's click sets them.
    config: Vec<(String, String)>,
    /// `--skip-from <frame>`: the skip button is held from that frame on. Needs `--play`. A press before the story
    /// shows, in the logo or the title, skips nothing: a screen takes it.
    skip_from: Option<u64>,
    /// Whether pictures load and copies bake at about the Vita's pace.
    pace: Pace,
    /// `--skip-after-page <ms>`: the skip button is held from that long after the first `_ms_page` or `_ms_pause` call
    /// on, as the PC recordings' plans hold Ctrl (`on-call _ms_page max 1 after 300`, the same for `_ms_pause`). Needs
    /// `--at-pages` or `--at-frames`.
    skip_after_page: Option<u64>,
    /// `--skip-until <label> <message> <segment>`: under `--skip-after-page`, the page whose call lets the skip button
    /// go, as a PC plan's `until-call _ms_page <n>` releases Ctrl; every page from it on is clicked 1 s after its call,
    /// as the plan's `on-call _ms_page from <n+1> after 1000 revealed` clicks.
    skip_until: Option<drawlist::Key>,
    /// `--drawlist` and `--at-ms`: where the records go, and each engine time in us with its two passes before.
    drawlist: Option<(PathBuf, Vec<[u64; 4]>)>,
    /// `--drawlist <file> --at-pages`: where each page call's frame goes, drawn by no GPU.
    at_pages: Option<PathBuf>,
    /// `--at-pages --page-times <pc.jsonl>`: the PC's page records, whose pages ours holds as long as the PC did.
    page_times: Option<PathBuf>,
    /// `--at-frames --page-times <pc.jsonl>`: `--at-pages` paced as the PC's pages, with every frame's list written,
    /// so a page's moving pictures can be followed on the frames around it.
    every_frame: bool,
    /// `--seen-every <n>`: every nth name the Extra gallery lists marked seen over the system file's, so a desktop run
    /// shows Extra's unlocked tiles; 1 marks them all.
    seen_every: Option<usize>,
}

impl Options {
    /// The PC's grid with `--at-shots`, whose frames pair pixel for pixel with a PC grab; the display's otherwise.
    const fn grid(&self) -> render_wgpu::Grid {
        if self.at_shots {
            render_wgpu::Grid::Pc
        } else {
            render_wgpu::Grid::Display
        }
    }
}

fn parse_frames(list: &str) -> Result<Vec<u64>, String> {
    list.split(',')
        .map(str::parse)
        .collect::<Result<_, _>>()
        .map_err(|_| "--shots takes frame numbers separated by commas".to_owned())
}

fn parse_count(value: &str, flag: &str) -> Result<usize, String> {
    value
        .parse()
        .ok()
        .filter(|&count| count > 0)
        .ok_or_else(|| format!("{flag} takes a count above 0"))
}

/// What an inputs file holds, each line at its frame.
#[derive(Debug)]
struct Script {
    inputs: Vec<(u64, Input)>,
    texts: Vec<(u64, Option<String>)>,
    holds: Vec<(u64, bool)>,
}

fn parse_inputs(path: &str) -> Result<Script, String> {
    let text = fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?;
    parse_script(&text).map_err(|error| format!("{path}: {error}"))
}

fn parse_script(text: &str) -> Result<Script, String> {
    let (text, holds) = engine::r_hold::split(text)?;
    let mut inputs = String::new();
    let mut texts = Vec::new();
    for line in text.lines() {
        let mut words = line.split_whitespace();
        let (Some(frame), Some("text")) = (words.next(), words.next()) else {
            inputs.push_str(line);
            inputs.push('\n');
            continue;
        };
        let frame = frame
            .parse()
            .map_err(|_| format!("not an input line: {line}"))?;
        let words: Vec<&str> = words.collect();
        texts.push((frame, (!words.is_empty()).then(|| words.join(" "))));
    }
    Ok(Script {
        inputs: Input::parse_script(&inputs)?,
        texts,
        holds,
    })
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match cli(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

/// `--drawlist <path>`'s `--at-ms <times>`, `--at-ms-file <file>` or `--at-pages` from `args`, and the args after it.
fn drawlist_flags<'a>(
    options: &mut Options,
    path: PathBuf,
    args: &'a [String],
) -> Result<&'a [String], String> {
    match args {
        [at, times, rest @ ..] if at == "--at-ms" => {
            options.drawlist = Some((path, drawlist::parse_times(times)?));
            Ok(rest)
        }
        [at, times, file, rest @ ..] if at == "--at-pages" && times == "--page-times" => {
            options.at_pages = Some(path);
            options.page_times = Some(PathBuf::from(file));
            Ok(rest)
        }
        [at, times, file, rest @ ..] if at == "--at-frames" && times == "--page-times" => {
            options.at_pages = Some(path);
            options.page_times = Some(PathBuf::from(file));
            options.every_frame = true;
            Ok(rest)
        }
        [at, rest @ ..] if at == "--at-pages" => {
            options.at_pages = Some(path);
            Ok(rest)
        }
        [at, file, rest @ ..] if at == "--at-ms-file" => {
            let times = std::fs::read_to_string(file)
                .map_err(|error| format!("--at-ms-file {file}: {error}"))?;
            options.drawlist = Some((path, drawlist::parse_times(times.trim())?));
            Ok(rest)
        }
        _ => Err(USAGE.to_owned()),
    }
}

/// Refuses the headless run's options among `flags` for a window, which the player steers and which writes no records.
fn refuse_headless(flags: &[String]) -> Result<(), String> {
    const PLAYERS: [&str; 8] = [
        "--window",
        "--saves",
        "--packs",
        "--global",
        "--load",
        "--label",
        "--config",
        "--seen-every",
    ];
    flags
        .iter()
        .find(|flag| flag.starts_with("--") && !PLAYERS.contains(&flag.as_str()))
        .map_or(Ok(()), |flag| Err(format!("--window takes no {flag}")))
}

/// Refuses the options that cannot work together.
fn check(options: &Options) -> Result<(), String> {
    if options.at_pages.is_some() && !options.play {
        return Err("--at-pages and --at-frames need --play: without it every page record holds the segment before".to_owned());
    }
    if options.skip_from.is_some() && !options.play {
        return Err(
            "--skip-from needs --play: a compare run turns its own pages, one a frame at most"
                .to_owned(),
        );
    }
    if options.saves.is_some() {
        return Err("--saves needs --window: a headless run saves in its out dir".to_owned());
    }
    if options.skip_until.is_some() && options.skip_after_page.is_none() {
        return Err(
            "--skip-until needs --skip-after-page, which holds the skip it lets go".to_owned(),
        );
    }
    if options.skip_after_page.is_some() && options.at_pages.is_none() {
        return Err(
            "--skip-after-page needs --at-pages or --at-frames, which see the page calls"
                .to_owned(),
        );
    }
    Ok(())
}

#[allow(clippy::too_many_lines, reason = "one arm per flag")]
fn cli(all: &[String]) -> Result<(), String> {
    let mut args = all;
    let mut packs = None;
    let mut pc = None;
    let mut choices = None;
    let mut options = Options::default();
    let mut window = false;
    loop {
        match args {
            [flag, rest @ ..] if flag == "--window" => {
                window = true;
                args = rest;
            }
            [flag, dir, rest @ ..] if flag == "--saves" => {
                options.saves = Some(PathBuf::from(dir));
                args = rest;
            }
            [flag, dir, rest @ ..] if flag == "--packs" => {
                packs = Some(Arc::new(archives::mount_install(Path::new(dir))?));
                args = rest;
            }
            [flag, dir, rest @ ..] if flag == "--pc" => {
                pc = Some(PathBuf::from(dir));
                args = rest;
            }
            [flag, policy, rest @ ..] if flag == "--choices" => {
                choices = Some(Choices::parse(policy)?);
                args = rest;
            }
            [flag, save, rest @ ..] if flag == "--global" => {
                options.global = Some(PathBuf::from(save));
                args = rest;
            }
            [flag, path, rest @ ..] if flag == "--inputs" => {
                let script = parse_inputs(path)?;
                (options.inputs, options.texts, options.holds) =
                    (script.inputs, script.texts, script.holds);
                args = rest;
            }
            [flag, frame, path, rest @ ..] if flag == "--save-at" => {
                let frame = frame
                    .parse()
                    .map_err(|_| "--save-at takes a frame number and a file")?;
                options.save_at = Some((frame, PathBuf::from(path)));
                args = rest;
            }
            [flag, path, rest @ ..] if flag == "--drawlist" => {
                args = drawlist_flags(&mut options, PathBuf::from(path), rest)?;
            }
            [flag, path, rest @ ..] if flag == "--load" => {
                options.load = Some(PathBuf::from(path));
                args = rest;
            }
            [flag, label, rest @ ..] if flag == "--label" => {
                options.label = Some(label.clone());
                args = rest;
            }
            [flag, rest @ ..] if flag == "--at-shots" => {
                options.at_shots = true;
                args = rest;
            }
            [flag, item, rest @ ..] if flag == "--config" => {
                let (key, value) = item.split_once('=').ok_or("--config takes <key>=<value>")?;
                options.config.push((key.to_owned(), value.to_owned()));
                args = rest;
            }
            [flag, frame, rest @ ..] if flag == "--skip-from" => {
                options.skip_from = Some(
                    frame
                        .parse()
                        .map_err(|_| "--skip-from takes a frame number")?,
                );
                args = rest;
            }
            [flag, ms, rest @ ..] if flag == "--skip-after-page" => {
                options.skip_after_page = Some(
                    ms.parse()
                        .map_err(|_| "--skip-after-page takes milliseconds")?,
                );
                args = rest;
            }
            [flag, label, message, segment, rest @ ..] if flag == "--skip-until" => {
                let message = message
                    .parse()
                    .map_err(|_| "--skip-until takes <label> <message> <segment>")?;
                let segment = segment
                    .parse()
                    .map_err(|_| "--skip-until takes <label> <message> <segment>")?;
                options.skip_until = Some(drawlist::Key::new(label.clone(), message, segment));
                args = rest;
            }
            [flag, every, rest @ ..] if flag == "--seen-every" => {
                options.seen_every = Some(parse_count(every, "--seen-every")?);
                args = rest;
            }
            [flag, rest @ ..] if flag == "--vita-pace" => {
                options.pace = Pace::Vita;
                args = rest;
            }
            [flag, rest @ ..] if flag == "--marks" => {
                options.marks = true;
                args = rest;
            }
            [flag, rest @ ..] if flag == "--play" => {
                options.play = true;
                args = rest;
            }
            [flag, list, rest @ ..] if flag == "--shots" => {
                options.shots = parse_frames(list)?;
                args = rest;
            }
            _ => break,
        }
    }
    if window {
        refuse_headless(&all[..all.len() - args.len()])?;
        let [game] = args else {
            return Err(USAGE.to_owned());
        };
        let saves = options.saves.take();
        return window::run(Path::new(game), packs.as_ref(), saves, &options);
    }
    check(&options)?;
    let [data4, out, frames] = args else {
        return Err(USAGE.to_owned());
    };
    let frames = frames.parse().map_err(|_| "frames must be a number")?;
    run(
        Path::new(data4),
        Path::new(out),
        frames,
        packs.as_ref(),
        pc.as_deref(),
        choices,
        &options,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pick_counts_the_enabled_options_as_the_pcs_cursor_does() {
        let enabled = [1, 3];
        let mut picks = Choices::Listed(vec![1, 0, 2].into_iter());
        assert_eq!(picks.pick(&enabled), Ok(Some(3)));
        assert_eq!(picks.pick(&enabled), Ok(Some(1)));
        assert!(picks.pick(&enabled).is_err());
        assert_eq!(picks.pick(&enabled), Ok(None));
        assert_eq!(Choices::First.pick(&enabled), Ok(Some(1)));
    }

    #[test]
    fn at_pages_without_play_is_refused() {
        let args = |words: &[&str]| {
            words
                .iter()
                .map(|&word| word.to_owned())
                .collect::<Vec<_>>()
        };
        for at in ["--at-pages", "--at-frames --page-times pc.jsonl"] {
            let mut words = vec!["--drawlist", "dl"];
            words.extend(at.split(' '));
            words.extend(["data4.dat", "out", "1"]);
            let error = cli(&args(&words)).unwrap_err();
            assert!(error.contains("need --play"), "{at}: {error}");
        }
    }

    #[test]
    fn skip_from_without_play_is_refused() {
        let args = ["--skip-from", "30", "data4.dat", "out", "1"].map(str::to_owned);
        let error = cli(&args).unwrap_err();
        assert!(error.contains("needs --play"), "{error}");
    }

    #[test]
    fn a_window_refuses_the_headless_runs_options() {
        let args = ["--window", "--shots", "3", "game"].map(str::to_owned);
        assert_eq!(cli(&args), Err("--window takes no --shots".to_owned()));
    }

    #[test]
    fn a_script_gives_its_inputs_texts_and_skip_holds() {
        let text = "3 confirm\n4 text ab 12\n5 r down\n\n9 text\n12 r up\n";
        let script = parse_script(text).unwrap();
        assert_eq!(script.inputs, [(3, Input::Confirm)]);
        assert_eq!(script.texts, [(4, Some("ab 12".to_owned())), (9, None)]);
        assert_eq!(script.holds, [(5, true), (12, false)]);
        assert!(parse_script("x text ab").is_err());
    }

    #[test]
    fn a_glyph_is_named_by_its_own_atlas_side() {
        let [white, page, backlog] = [TextureId(1), TextureId(2), TextureId(3)];
        let glyphs: GlyphCodes = [
            (page, (256, [([128, 64], 0x41)].into())),
            (backlog, (512, [([128, 64], 0x42)].into())),
        ]
        .into();
        let quad = |texture, side: f32| gfx::Quad {
            source: gfx::Source::Texture(texture),
            uv: [128.0 / side, 64.0 / side, 140.0 / side, 80.0 / side],
            corners: [[0.0; 2]; 4],
            colour: [1.0; 4],
            program: gfx::Program::Texture,
            blend: gfx::Blend::Alpha,
            pc_texels: None,
        };
        let name = |texture, side| {
            name_quad(&quad(texture, side), white, &HashMap::new(), &glyphs)
                .map(|named| named.texture)
        };
        assert_eq!(name(page, 256.0).as_deref(), Some("glyph:65"));
        assert_eq!(name(backlog, 512.0).as_deref(), Some("glyph:66"));
    }

    /// A picture wider and taller than one tile, so a blur that ran per tile would differ at the seams.
    fn picture() -> codec::tiles::Level {
        let [width, height] = [codec::tiles::CONTENT * 2 + 3, codec::tiles::CONTENT + 5];
        let rgba = (0..width * height)
            .flat_map(|texel| {
                let [x, y] = [texel % width, texel / width];
                let alpha = if (x / 7 + y / 5) % 3 == 0 { 0 } else { 255 };
                [x * 3, y * 5, x ^ y, alpha].map(|byte| u8::try_from(byte % 256).unwrap())
            })
            .collect();
        codec::tiles::Level {
            width,
            height,
            rgba,
        }
    }

    #[test]
    fn a_blurred_picture_is_codec_blur_over_the_assembled_picture() {
        let sharp = picture();
        let mut want = sharp.clone();
        codec::blur(&mut want.rgba, want.width as usize, 2.0);
        let (tiles, _) = cut_assembled(sharp, "p.dzi", Some(2.0));
        assert!(tiles.len() > 1);
        assert!(tiles.iter().all(|tile| tile.name.ends_with("@blur 2")));
        assert!(
            assemble(&tiles).rgba == want.rgba,
            "the tiles hold codec::blur of the whole picture"
        );
    }

    /// The picture `tiles` cut, joined again from each tile's shown texels.
    fn assemble(tiles: &[Pixels]) -> codec::tiles::Level {
        let [width, height] = [0, 1].map(|axis| {
            tiles
                .iter()
                .map(|tile| [tile.x, tile.y][axis] + tile.shown[axis])
                .max()
                .unwrap_or(0)
        });
        let mut rgba = vec![0; (width * height) as usize * 4];
        for tile in tiles {
            for row in 0..tile.shown[1] {
                let from = ((row + tile.border) * tile.width + tile.border) as usize * 4;
                let to = ((tile.y + row) * width + tile.x) as usize * 4;
                let bytes = tile.shown[0] as usize * 4;
                rgba[to..to + bytes].copy_from_slice(&tile.rgba[from..from + bytes]);
            }
        }
        codec::tiles::Level {
            width,
            height,
            rgba,
        }
    }

    /// A blurred picture SVG the script shows (picture-filters-8's pair-kinds.txt), from `data4`.
    #[test]
    #[ignore = "needs the r18 data4.dat in MARIE_DATA4"]
    fn a_picture_svg_under_a_blur_places_its_dzi_blurred() {
        let data4 = std::env::var_os("MARIE_DATA4").expect("set MARIE_DATA4");
        let vfs = Arc::new(archives::mount(Path::new(&data4), None).unwrap());
        let dzis = Mutex::new(BTreeSet::new());
        let mut rgba = Vec::new();
        let sharp = decode_picture(&vfs, None, &dzis, "bg_30b", &mut rgba).unwrap();
        let blurred = decode_picture(&vfs, None, &dzis, "bg_30b@blur 3", &mut rgba).unwrap();
        assert_eq!((sharp.scale, sharp.offset), (blurred.scale, blurred.offset));
        let mut want = assemble(&sharp.tiles);
        codec::blur(&mut want.rgba, want.width as usize, 3.0);
        assert!(
            blurred
                .tiles
                .iter()
                .all(|tile| tile.name.ends_with("@blur 3"))
        );
        assert!(
            assemble(&blurred.tiles).rgba == want.rgba,
            "the SVG's tiles hold codec::blur of its whole DZI"
        );
    }
}
