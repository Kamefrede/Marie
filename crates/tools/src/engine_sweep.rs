//! `tools engine-sweep <data-dir> <out.txt> [<part>/<parts>]`: runs marie's engine itself, headless, from every named label of the
//! script (with `2/6`, every sixth from the second), and counts what goes wrong; each run's ending goes to `<out>.runs.tsv`. Labels, kinds, counts, ids, hashes and frame numbers only, never game text.
//!
//! Each label runs in its own [`Engine`] as `marie --play --label <label>` does, with the route-clear flag `g_ex` set,
//! `SkipMode` `all`, `SkipSpeedHigh` and the skip held, until the code crosses into another label, the script ends, a
//! stall ([`STALL_FRAMES`] frames with no script event) or the cap ([`CAP_FRAMES`]). Each choice's enabled options are
//! each taken once, by running the label again with the earlier picks replayed. A panic, a debug assertion or an
//! `Err` ends that run, is counted by kind and message, and the next run goes on.
//!
//! Pictures are resolved and measured, never decoded: [`Measure`] finds each name as the desktop's loader does and
//! reads only its header for its size, so the peak bytes are the 4-bytes-a-texel bytes of the pictures each frame
//! draws, without lookahead or eviction.
//!
//! Last, a save check per label: a run without the skip stops at its first page wait, saves, reads the bytes back
//! into a fresh engine, and compares [`SAVE_FRAMES`] frames' draw lists with the unbroken run's, after the load's own
//! fade-in ([`SAVE_SETTLE`] frames).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::panic::{self, AssertUnwindSafe};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Instant;

use engine::{Engine, MaskError, Pictures, Upload};
use format::exec::Exec;
use gfx::{DrawList, TextureId};
use res::picture::{self, Kind};
use scene::{Content, Layer, Tile, Tween};
use trace::{Event, Sink};

use crate::archives::Archives;

/// Frames one run may take before it is cut.
const CAP_FRAMES: u64 = 30_000;
/// Frames with no script event that count as a stall.
const STALL_FRAMES: u64 = 1_800;
/// Runs one label may fork into by its choices.
const LABEL_RUNS: usize = 32;
/// Frames the save check compares after the load.
const SAVE_FRAMES: usize = 30;
/// Frames the load's own fade-in takes before the lists are compared: the window fades in and the page shows whole
/// after a load (`Engine::load`), which the unbroken run does not do.
const SAVE_SETTLE: usize = 60;
/// Frames one save-check walk may take.
const SAVE_RUN_FRAMES: u64 = 30_000;
/// Frames a save-check walk holds at each stop: the load's settle and the compared frames.
const SAVE_HOLD: usize = SAVE_SETTLE + SAVE_FRAMES;
/// The save check saves at every this many stops.
const SAVE_EVERY: usize = 10;
/// Stops after a load at which the save check compares what a save holds.
const SAVE_PAGES: usize = 10;
/// The end of the engine's error for a character whose dress no command has set yet.
const NO_DRESS: &str = ": no dress yet";
/// The save check's answer for a run with no page to save on.
pub const NO_PAGE_WAIT: &str = "no page wait";
/// The label a finished route returns to.
const TITLE: &str = "main@title";
/// The Vita's picture budget.
const BUDGET: usize = 192 << 20;
/// The display's own size, the size an SVG or movie is counted at.
const SCREEN: [u32; 2] = [1280, 720];

/// Pictures found and measured from their headers, each a texture whose id is its key's hash, so two engines that load
/// the same pictures in another order draw the same lists.
pub struct Measure<'a> {
    archives: &'a Archives,
    bytes: HashMap<TextureId, usize>,
    /// A picture's bytes on the Vita with exact copies on: its BC tiles, each as BC3, beside their RGBA8 copies, both
    /// levels of power-of-two tiles (`codec::tiles::cut`). Pictures with no tiles (masks, uploads, SVGs, movies) cost
    /// their [`Measure::bytes`].
    exact: HashMap<TextureId, usize>,
    /// How long a film holds the script; at 0 it is one picture and holds nothing.
    pub film: scene::Micros,
}

impl<'a> Measure<'a> {
    pub fn new(archives: &'a Archives) -> Self {
        Self {
            archives,
            bytes: HashMap::new(),
            exact: HashMap::new(),
            film: 0,
        }
    }

    fn texture(&mut self, key: &str, [width, height]: [u32; 2]) -> TextureId {
        let id = TextureId(fold(trace::fnv1a64(key.as_bytes())));
        let texels = u64::from(width.next_multiple_of(8)) * u64::from(height);
        let bytes = usize::try_from(texels * 4).unwrap_or(usize::MAX);
        self.bytes.insert(id, bytes.next_multiple_of(4096));
        id
    }

    fn size(&self, path: &str, kind: Kind) -> Result<[u32; 2], String> {
        match kind {
            Kind::Png => {
                let file = self.archives.read_head(path, 4096)?;
                let png = codec::Png::read(&file).map_err(|error| format!("{path}: {error}"))?;
                Ok([png.image.width, png.image.height])
            }
            Kind::Dzi => {
                let file = self.archives.read(path)?;
                let dzi =
                    format::dzi::Dzi::parse(&file).map_err(|error| format!("{path}: {error:?}"))?;
                Ok([dzi.width, dzi.height])
            }
            Kind::Svg | Kind::Movie => {
                self.archives.read_head(path, 16)?;
                Ok(SCREEN)
            }
        }
    }

    /// The layer for picture `path`, placed by `place` from its size: on the page, or scaled into the unit square.
    fn layer(&mut self, path: &str, kind: Kind, place: Place) -> Result<Option<Layer>, String> {
        let size = self.size(path, kind)?;
        let texture = self.texture(path, size);
        if matches!(kind, Kind::Png | Kind::Dzi) {
            self.exact.insert(texture, exact_bytes(size));
        }
        let (scale, offset) = place(size);
        let tile = Tile {
            texture,
            x: 0,
            y: 0,
            width: size[0],
            height: size[1],
            shown: size,
            border: 0,
        };
        let content = if matches!(kind, Kind::Movie) && self.film > 0 {
            Content::Movie {
                tile,
                start: 0,
                length: self.film,
                once: true,
            }
        } else {
            Content::Picture(vec![tile])
        };
        Ok(Some(Layer {
            content,
            scale,
            turn: 0.0,
            offset,
            opacity: Tween::constant(1.0),
            blend: gfx::Blend::Alpha,
            filter: None,
            standard: None,
        }))
    }

    fn path_layer(&mut self, path: &str, place: Place) -> Result<Option<Layer>, String> {
        let kind = match path.rsplit_once('.').map(|(_, extension)| extension) {
            Some("png") => Kind::Png,
            Some("dzi") => Kind::Dzi,
            _ => Kind::Svg,
        };
        if !self.archives.exists(path) {
            return Err(format!("{path} not found"));
        }
        self.layer(path, kind, place)
    }
}

/// The Vita's bytes for a `width` x `height` picture with its exact copy shown beside its BC copy, every tile as
/// BC3 (an upper bound: opaque tiles are BC1, half as large).
fn exact_bytes([width, height]: [u32; 2]) -> usize {
    let sides = |extent: u32| {
        (0..extent)
            .step_by(codec::tiles::CONTENT as usize)
            .map(move |at| {
                ((extent - at).min(codec::tiles::CONTENT) + 2 * codec::tiles::BORDER)
                    .next_power_of_two()
                    .max(8)
            })
    };
    let mut bytes = 0;
    for tile_height in sides(height) {
        for tile_width in sides(width) {
            let [width, height] =
                [tile_width, tile_height].map(|side| side.try_into().unwrap_or(u16::MAX));
            for format in [
                format::pack::BlockFormat::Bc3,
                format::pack::BlockFormat::Rgba8,
            ] {
                let tile = format::pack::Tile {
                    width,
                    height,
                    format,
                    offset: 0,
                    compressed_len: 0,
                };
                bytes += tile.texture_len();
            }
        }
    }
    bytes
}

/// Where a picture of a size goes, as `(scale, offset)`.
type Place = fn([u32; 2]) -> ([f32; 2], [f32; 2]);

fn on_page([width, _]: [u32; 2]) -> ([f32; 2], [f32; 2]) {
    engine::place_picture(to_f32(width))
}

fn unit_wide([width, _]: [u32; 2]) -> ([f32; 2], [f32; 2]) {
    ([1.0 / to_f32(width); 2], [0.0; 2])
}

fn unit_square([width, height]: [u32; 2]) -> ([f32; 2], [f32; 2]) {
    ([1.0 / to_f32(width), 1.0 / to_f32(height)], [0.0; 2])
}

const fn fold(hash: u64) -> u32 {
    let bytes = hash.to_le_bytes();
    u32::from_le_bytes([
        bytes[0] ^ bytes[4],
        bytes[1] ^ bytes[5],
        bytes[2] ^ bytes[6],
        bytes[3] ^ bytes[7],
    ])
}

#[allow(clippy::cast_precision_loss, reason = "picture sizes stay below 2^24")]
const fn to_f32(value: u32) -> f32 {
    value as f32
}

impl Pictures for Measure<'_> {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        let (sharp, _) = scene::filter::unblurred(name);
        let (path, kind) = picture::find(sharp, |path| self.archives.exists(path))
            .ok_or_else(|| format!("picture {name} not found"))?;
        // A picture `.svg` wraps the `.dzi` of its stem: its size is that picture's (pages-2, place or size).
        let wrapped = path
            .strip_suffix(".svg")
            .map(|stem| format!("{stem}.dzi"))
            .filter(|dzi| self.archives.exists(dzi));
        if let Some(dzi) = wrapped {
            return self.layer(&dzi, Kind::Dzi, on_page);
        }
        self.layer(&path, kind, on_page)
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        let path = format!("data/picture/mask/{name}.png");
        if !self.archives.exists(&path) {
            return Err(MaskError::Absent);
        }
        let size = self.size(&path, Kind::Png).map_err(MaskError::Failed)?;
        let texture = self.texture(&format!("mask:{path}"), size.map(|extent| extent + 1));
        Ok(Some(scene::Mask {
            texture,
            size,
            aspect: format::tf::Aspect::Wide,
        }))
    }

    fn chara(
        &mut self,
        name: &str,
        dress: &str,
        expression: &str,
    ) -> Result<Option<Layer>, String> {
        self.path_layer(
            &format!("data/picture/chara/{name}/{dress}/{expression}.svg"),
            on_page,
        )
    }

    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        let path = format!("data/{path}");
        let bytes = self.archives.read(&path)?;
        String::from_utf8(bytes)
            .map(Some)
            .map_err(|error| format!("{path}: {error}"))
    }

    fn screen_picture(&mut self, path: &str) -> Result<Option<Layer>, String> {
        self.path_layer(&format!("data/{path}"), unit_wide)
    }

    fn story_svg(&mut self, src: &str) -> Result<Option<engine::Found>, String> {
        let (name, _) = format::screen::split_query(src);
        let Some((path, Kind::Svg)) = picture::find(name, |path| self.archives.exists(path)) else {
            return Ok(Some(engine::Found::Flat));
        };
        let text = String::from_utf8(self.archives.read(&path)?)
            .map_err(|error| format!("{path}: {error}"))?;
        if !format::svg::story(&text) {
            return Ok(Some(engine::Found::Flat));
        }
        let framing = picture::framing(
            &path,
            |path| self.archives.exists(path),
            |path| self.archives.read(path),
        )?;
        let standard =
            framing.map(|framing| format::svg::framed(text.clone(), Some(framing.standard)));
        let text = format::svg::framed(text, framing.map(|framing| framing.wide));
        let dir = path.rsplit_once('/').map_or("", |(dir, _)| dir).to_owned();
        let picture = engine::StoryPicture::read(src, dir, text, standard)?;
        Ok(Some(engine::Found::Svg(Arc::new(picture))))
    }

    fn story_picture(&mut self, path: &str) -> Result<Option<Layer>, String> {
        let stem = path.rsplit_once('.').map_or(path, |(stem, _)| stem);
        let found = ["svg", "png", "dzi"]
            .into_iter()
            .map(|extension| format!("{stem}.{extension}"))
            .find(|candidate| self.archives.exists(candidate))
            .ok_or_else(|| format!("story picture {path} not found"))?;
        self.path_layer(&found, unit_square)
    }

    fn upload(&mut self, width: u32, height: u32, _rgba: &[u8]) -> Upload {
        Upload(
            self.texture(&format!("upload:{width}x{height}"), [width, height])
                .0,
        )
    }

    fn uploaded(&mut self, upload: Upload) -> Result<Option<TextureId>, String> {
        Ok(Some(TextureId(upload.0)))
    }
}

/// What one run's script did, from its events.
#[derive(Default)]
pub struct Log {
    pub target: String,
    pub entered: bool,
    crossed: Option<String>,
    pub events: u64,
    last_msg: Option<u32>,
    last: &'static str,
    unknown: BTreeMap<(String, String), u64>,
    missing: BTreeMap<(String, String), u64>,
    /// Prints each tag's name and attribute names, and each wait, to stderr: labels and names only.
    pub debug: bool,
    /// Whether a run goes on through other labels to the title, not only to the next label.
    pub through: bool,
    /// The labels entered after the target, in order.
    pub labels: Vec<String>,
    /// FNV-1a over each message's hash, each tag and each wait, in order: two runs that show the same thing agree.
    pub digest: u64,
}

impl Log {
    /// The log of a run from `target` on through the labels after it.
    pub fn onward(target: &str) -> Self {
        Self {
            target: target.to_owned(),
            through: true,
            ..Self::default()
        }
    }

    /// The names and pictures the run asked for and did not get.
    pub fn faults(&self) -> Vec<String> {
        let names = self.unknown.keys().chain(self.missing.keys());
        names.map(|(kind, name)| format!("{kind} {name}")).collect()
    }
}

impl Sink for Log {
    fn event(&mut self, event: &Event<'_>) {
        self.events += 1;
        let part = match event {
            Event::Msg { hash, .. } => Some(hash.to_string()),
            Event::Tag { .. } | Event::Wait { .. } | Event::Label { .. } | Event::Choice { .. } => {
                Some(format!("{event:?}"))
            }
            _ => None,
        };
        if let Some(part) = part {
            self.digest = trace::fnv1a64(format!("{}{part}", self.digest).as_bytes());
        }
        if self.debug {
            match event {
                Event::Tag { name, attrs } => {
                    let names: Vec<_> = attrs.iter().map(|(name, _)| *name).collect();
                    eprintln!("  tag {name} {names:?}");
                }
                Event::Wait { begin, kind, .. } => eprintln!("  wait {kind:?} begin {begin}"),
                Event::Label { name } => eprintln!("  label {name}"),
                _ => {}
            }
        }
        self.last = match event {
            Event::Label { name } => {
                if *name == self.target {
                    self.entered = true;
                } else if self.entered && self.crossed.is_none() {
                    if self.through && *name != TITLE {
                        self.labels.push((*name).to_owned());
                    } else {
                        self.crossed = Some((*name).to_owned());
                    }
                }
                "label"
            }
            Event::Msg { index, .. } => {
                self.last_msg = Some(*index);
                "msg"
            }
            Event::Wait { kind, .. } => match kind {
                trace::WaitKind::Key => "key wait",
                trace::WaitKind::Time => "time wait",
            },
            Event::Unknown { kind, name } => {
                *self
                    .unknown
                    .entry(((*kind).to_owned(), (*name).to_owned()))
                    .or_default() += 1;
                "unknown"
            }
            Event::Missing { kind, error } => {
                *self
                    .missing
                    .entry(((*kind).to_owned(), (*error).to_owned()))
                    .or_default() += 1;
                "missing"
            }
            Event::Native { .. } => "native",
            Event::Tag { .. } => "tag",
            Event::Choice { .. } => "choice",
            _ => "other",
        };
    }
}

/// How a run ended.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Ending {
    Crossed,
    End,
    NeverEntered,
    Cap,
    /// No script event for [`STALL_FRAMES`]: the last event's kind.
    Stall(String),
    Err(String),
    Panic(String),
}

impl Ending {
    const fn kind(&self) -> &'static str {
        match self {
            Self::Crossed => "crossed",
            Self::End => "end",
            Self::NeverEntered => "never entered",
            Self::Cap => "cap",
            Self::Stall(_) => "stall",
            Self::Err(_) => "err",
            Self::Panic(_) => "panic",
        }
    }

    fn fault(&self) -> Option<String> {
        match self {
            Self::Stall(at) => Some(format!("stall at {at}")),
            Self::Err(message) => Some(format!("err {message}")),
            Self::Panic(message) => Some(format!("panic {message}")),
            Self::Cap => Some("cap".to_owned()),
            Self::NeverEntered => Some("never entered".to_owned()),
            Self::Crossed | Self::End => None,
        }
    }
}

/// One run of a label with its picks.
struct Outcome {
    ending: Ending,
    frames: u64,
    crossed: Option<String>,
    /// Each choice met past the replayed picks: its key and enabled options.
    choices: Vec<(u64, Vec<u32>)>,
    unknown: BTreeMap<(String, String), u64>,
    missing: BTreeMap<(String, String), u64>,
    late_starts: usize,
    late_layers: usize,
    peak_bytes: usize,
    /// The peak of [`Measure::exact`]'s bytes over the frames.
    peak_exact: usize,
    /// Frames whose [`Measure::exact`] bytes pass [`BUDGET`].
    frames_over_exact: u64,
    peak_quads: usize,
    peak_layers: usize,
    longest_page: usize,
    /// Sound files the run asked for that the archives lack.
    sounds_missing: BTreeSet<String>,
    sounds: usize,
    digest: u64,
    /// The labels a run to the title entered on its way.
    labels: Vec<String>,
    /// Text pages shown before the run ended: how long a PC run of the label takes.
    pages: usize,
}

/// The engine as `marie --play --label <label>` starts it, with `g_ex` 1 and the skip's settings.
pub fn fonts(archives: &Archives) -> Result<scene::story::Fonts, String> {
    let (symbols, pictures) = font_files(archives)?;
    scene::story::Fonts::new(symbols, pictures).map_err(|error| error.to_string())
}

type FontFiles = (
    std::sync::Arc<[u8]>,
    std::sync::Arc<[Option<scene::text::Picture>]>,
);

/// The game's own font and the pictures its messages draw inline.
pub fn font_files(archives: &Archives) -> Result<FontFiles, String> {
    let symbols: std::sync::Arc<[u8]> = archives.read(scene::text::FONT)?.into();
    let pictures = scene::text::pictures(|path| {
        let file = archives.read(&format!("data/{path}")).ok()?;
        let mut rgba = Vec::new();
        let image = codec::decode_png(&file, &mut rgba).ok()?;
        Some(scene::text::picture(image.width, image.height, &rgba))
    });
    Ok((symbols, pictures))
}

pub fn start<'a>(
    exec: &'a Exec,
    archives: &Archives,
    label: &str,
    skip: bool,
) -> Result<Engine<'a>, String> {
    let mut engine = Engine::new(exec, Vec::new(), TextureId(0))?;
    engine.run.fonts = Some(fonts(archives)?);
    if let Ok(table) = archives.read(engine::translation::PATH) {
        engine.run.translation = table;
    }
    if let Ok(ini) = archives.read(audio::system_se::INI) {
        let ini = String::from_utf8_lossy(&ini);
        engine.run.characters = engine::config::characters(&ini);
    }
    engine.run.mode = engine::Mode::Play;
    engine.load_global(&crate::global_save::bytes(false))?;
    let mut store = saves::slot::Memory::default();
    engine.load_system(&mut store)?;
    if skip {
        engine.set_config("SkipMode", "all".to_owned());
        engine.set_config("SkipSpeedHigh", "TRUE".to_owned());
    }
    engine.run.jump = Some(label.to_owned());
    Ok(engine)
}

/// [`start`] with the global flags of a run to the title set.
fn start_with<'a>(
    exec: &'a Exec,
    archives: &Archives,
    label: &str,
    skip: bool,
    through: Option<&[String]>,
) -> Result<Engine<'a>, String> {
    let mut engine = start(exec, archives, label, skip)?;
    engine.load_global(&crate::global_save::flags(through.unwrap_or_default()))?;
    Ok(engine)
}

/// Whether `SWEEP_DEBUG`, a comma-separated label list, names `label`.
fn debugged(label: &str) -> bool {
    std::env::var("SWEEP_DEBUG").is_ok_and(|labels| labels.split(',').any(|debug| debug == label))
}

/// Under `SWEEP_DEBUG`, the standing commands of each checked save with their start times: only stop
/// `SWEEP_DEBUG_STOP`'s when that is set.
fn print_standing(label: &str, stop: usize, save: &saves::Save) {
    if !debugged(label)
        || std::env::var("SWEEP_DEBUG_STOP").is_ok_and(|debug| debug != stop.to_string())
    {
        return;
    }
    for (command, start) in &save.scene {
        eprintln!("{label} stop {stop} standing at {start:?}: {command:?}");
    }
}

/// The first quad two draw lists differ at: pass, index, and each side's source, corners and colour.
pub fn first_quad_difference(loaded: &DrawList, unbroken: &DrawList) -> String {
    let quads = |list: &DrawList| -> Vec<(usize, gfx::Quad)> {
        list.passes
            .iter()
            .enumerate()
            .flat_map(|(pass, drawn)| drawn.quads.iter().map(move |quad| (pass, *quad)))
            .collect()
    };
    let (loaded_quads, unbroken_quads) = (quads(loaded), quads(unbroken));
    let at = loaded_quads
        .iter()
        .zip(&unbroken_quads)
        .position(|(a, b)| a != b)
        .unwrap_or_else(|| loaded_quads.len().min(unbroken_quads.len()));
    let show = |quad: Option<&(usize, gfx::Quad)>| {
        quad.map(|(pass, quad)| {
            format!(
                "pass {pass} {:?} corners {:?} colour {:?} uv {:?} {:?}",
                quad.source, quad.corners, quad.colour, quad.uv, quad.program
            )
        })
    };
    let passes = |list: &DrawList| -> Vec<String> {
        list.passes
            .iter()
            .map(|pass| {
                format!(
                    "{:?} clear {:?} {} quads",
                    pass.target,
                    pass.clear,
                    pass.quads.len()
                )
            })
            .collect()
    };
    format!(
        "quad {at} of {} loaded, {} unbroken: loaded {:?}, unbroken {:?}; passes loaded {:?}, unbroken {:?}",
        loaded_quads.len(),
        unbroken_quads.len(),
        show(loaded_quads.get(at)),
        show(unbroken_quads.get(at)),
        passes(loaded),
        passes(unbroken)
    )
}

pub fn quads(list: &DrawList) -> usize {
    list.passes.iter().map(|pass| pass.quads.len()).sum()
}

fn run_label(exec: &Exec, archives: &Archives, label: &str, picks: &[u32]) -> Outcome {
    run_label_on(exec, archives, label, picks, None)
}

fn run_label_on(
    exec: &Exec,
    archives: &Archives,
    label: &str,
    picks: &[u32],
    through: Option<&[String]>,
) -> Outcome {
    let mut log = Log {
        target: label.to_owned(),
        through: through.is_some(),
        ..Log::default()
    };
    let mut outcome = Outcome {
        ending: Ending::Cap,
        frames: 0,
        crossed: None,
        choices: Vec::new(),
        unknown: BTreeMap::new(),
        missing: BTreeMap::new(),
        late_starts: 0,
        late_layers: 0,
        peak_bytes: 0,
        peak_exact: 0,
        frames_over_exact: 0,
        peak_quads: 0,
        pages: 0,
        peak_layers: 0,
        longest_page: 0,
        sounds_missing: BTreeSet::new(),
        sounds: 0,
        digest: 0,
        labels: Vec::new(),
    };
    let result = panic::catch_unwind(AssertUnwindSafe(|| {
        step_label(
            exec,
            archives,
            label,
            picks,
            through,
            &mut log,
            &mut outcome,
        )
    }));
    outcome.ending = match result {
        Ok(Ok(ending)) => ending,
        Ok(Err(error)) => Ending::Err(error),
        Err(payload) => Ending::Panic(
            payload
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| {
                    payload
                        .downcast_ref::<&str>()
                        .map(|text| (*text).to_owned())
                })
                .unwrap_or_default(),
        ),
    };
    outcome.crossed = log.crossed;
    outcome.digest = log.digest;
    outcome.labels = log.labels;
    outcome.unknown = log.unknown;
    outcome.missing = log.missing;
    outcome
}

fn step_label(
    exec: &Exec,
    archives: &Archives,
    label: &str,
    picks: &[u32],
    through: Option<&[String]>,
    log: &mut Log,
    outcome: &mut Outcome,
) -> Result<Ending, String> {
    let mut engine = start_with(exec, archives, label, true, through)?;
    let mut pictures = Measure::new(archives);
    let mut store = saves::slot::Memory::default();
    let mut answered = 0;
    let mut quiet_since = (0, 0);
    let ending = loop {
        let frame = engine.frame;
        outcome.frames = frame;
        if engine.end.is_some() {
            break Ending::End;
        }
        if log.crossed.is_some() {
            break Ending::Crossed;
        }
        if frame >= CAP_FRAMES {
            break if log.entered {
                Ending::Cap
            } else {
                Ending::NeverEntered
            };
        }
        if log.events != quiet_since.1 {
            quiet_since = (frame, log.events);
        } else if frame - quiet_since.0 >= STALL_FRAMES {
            break Ending::Stall(log.last.to_owned());
        }
        if let Some(enabled) = engine.choice().map(<[u32]>::to_vec) {
            let picked = if let Some(&picked) = picks.get(answered) {
                picked
            } else {
                let key = u64::from(log.last_msg.unwrap_or(u32::MAX)) << 8 | answered as u64;
                outcome.choices.push((key, enabled.clone()));
                enabled.first().copied().unwrap_or(0)
            };
            answered += 1;
            engine.answer(picked, log)?;
        }
        engine.skip.held = log.entered;
        let list = engine.step(log, &mut pictures)?;
        engine.file_io(&mut store, &mut pictures);
        for request in &engine.audio {
            let path = match request {
                engine::Audio::Se { src, .. } => Some(format!("data/se/{src}.ogg")),
                engine::Audio::Music { src: Some(src), .. } => Some(format!("data/bgm/{src}.ogg")),
                engine::Audio::Voice { name, .. } => name
                    .get(2..4)
                    .map(|folder| format!("data/voice/{folder}/{name}.ogg")),
                _ => None,
            };
            if let Some(path) = path {
                outcome.sounds += 1;
                if !archives.exists(&path) {
                    outcome.sounds_missing.insert(path);
                }
            }
        }
        engine.audio.clear();
        for (page, _, _) in engine.pages.drain(..) {
            outcome.pages += 1;
            let units: usize = page
                .iter()
                .filter_map(|&index| exec.message_utf16(index))
                .map(|message| message.len())
                .sum();
            outcome.longest_page = outcome.longest_page.max(units);
        }
        outcome.peak_quads = outcome.peak_quads.max(quads(&list));
        outcome.peak_layers = outcome.peak_layers.max(engine.scene.layers.len());
        let textures: std::collections::HashSet<_> = engine.textures().collect();
        let bytes: usize = textures
            .iter()
            .filter_map(|texture| pictures.bytes.get(texture))
            .sum();
        outcome.peak_bytes = outcome.peak_bytes.max(bytes);
        let exact: usize = textures
            .iter()
            .filter_map(|texture| {
                pictures
                    .exact
                    .get(texture)
                    .or_else(|| pictures.bytes.get(texture))
            })
            .sum();
        outcome.peak_exact = outcome.peak_exact.max(exact);
        outcome.frames_over_exact += u64::from(exact > BUDGET);
    };
    outcome.late_starts = engine.run.late_starts.len();
    outcome.late_layers = engine.run.late_layers.len();
    Ok(ending)
}

/// The save check: `None` when the draw lists after the load equal the unbroken run's, else why not.
fn check_save(
    exec: &Exec,
    archives: &Archives,
    label: &str,
    through: Option<&[String]>,
) -> Option<String> {
    let result = panic::catch_unwind(AssertUnwindSafe(|| {
        save_lists(exec, archives, label, through)
    }));
    match result {
        Ok(Ok(None)) => None,
        Ok(Ok(Some(differs))) => Some(differs),
        Ok(Err(error)) => Some(format!("err {error}")),
        Err(_) => Some("panic".to_owned()),
    }
}

/// Where a run rests: a page wait or a choice, seen through what a save there holds.
struct Rest {
    memory: Vec<u8>,
    log: Vec<saves::LogEntry>,
    /// The standing music and effect, one a channel: the order the save lists them in plays no part.
    sound: [Option<natives::Command>; 2],
    playing: Playing,
}

/// What the mixer plays, folded from the engine's [`engine::Audio`] requests: the music track and the volume it
/// heads for, and the looping effect. The volume is printed, not compared: the PC's load plays the track at 100
/// whatever the save holds (`0x6268f0`), and its rise is the PC's rule too.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Playing {
    music: Option<String>,
    volume: Option<f32>,
    looping_se: Option<(String, f32)>,
}

impl Playing {
    pub fn fold(&mut self, audio: &[engine::Audio]) {
        for request in audio {
            match request {
                engine::Audio::Music { src, volume, .. } => {
                    if let Some(src) = src {
                        self.music = Some(src.clone());
                    }
                    if volume.is_some() {
                        self.volume = *volume;
                    }
                }
                engine::Audio::MusicStop { .. } => {
                    self.music = None;
                    self.volume = None;
                }
                engine::Audio::Se {
                    src,
                    volume,
                    looping,
                    ..
                } => self.looping_se = looping.then(|| (src.clone(), *volume)),
                engine::Audio::SeStop { .. } => self.looping_se = None,
                _ => {}
            }
        }
    }
}

impl Rest {
    /// The script memory without the globals (class 3): the PC's load keeps the session's, and the sweep's loading
    /// engine never ran the boot that sets them.
    fn of(save: &saves::Save, exec: &Exec, playing: &Playing) -> Self {
        let mut memory = save.vm.memory.clone();
        for global in exec
            .variables
            .iter()
            .filter(|variable| variable.class == engine::GLOBAL)
        {
            if let Some(bytes) =
                memory.get_mut(global.address as usize..(global.address + global.size) as usize)
            {
                bytes.fill(0);
            }
        }
        Self {
            memory,
            log: save.log.clone(),
            sound: [
                |command: &natives::Command| matches!(command, natives::Command::Sound { .. }),
                |command: &natives::Command| matches!(command, natives::Command::Se { .. }),
            ]
            .map(|channel| {
                save.scene
                    .iter()
                    .map(|(command, _)| command)
                    .find(|command| channel(command))
                    .cloned()
            }),
            playing: playing.clone(),
        }
    }

    /// The first part that differs, the screen's worst first.
    fn differs(&self, other: &Self) -> Option<&'static str> {
        if self.memory != other.memory {
            return Some("script memory");
        }
        if self.log != other.log {
            return Some("backlog");
        }
        if self.sound != other.sound {
            return Some("standing sound");
        }
        if self.playing.music != other.playing.music {
            return Some("music played");
        }
        (self.playing.looping_se != other.playing.looping_se).then_some("looping effect played")
    }
}

/// One engine walking a label without the skip: at each stop it holds [`SAVE_HOLD`] frames, then turns the page or
/// takes a choice's first option.
struct Walk<'a> {
    engine: Engine<'a>,
    pictures: Measure<'a>,
    log: Log,
    held: usize,
    at_stop: bool,
    stops: usize,
    playing: Playing,
}

/// What one frame of a [`Walk`] met.
enum Step {
    /// A stop reached for the first time, with the save there.
    Stop(Box<saves::Save>),
    Moving,
    Over,
}

impl Walk<'_> {
    fn step(&mut self, store: &mut saves::slot::Memory) -> Result<(Step, DrawList), String> {
        let engine = &mut self.engine;
        if engine.end.is_some() || self.log.crossed.is_some() || engine.frame >= SAVE_RUN_FRAMES {
            return Ok((Step::Over, DrawList::default()));
        }
        let mut met = Step::Moving;
        let stopped = self.log.entered && (engine.choice().is_some() || engine.save().is_ok());
        if stopped && !self.at_stop {
            self.stops += 1;
            self.held = 0;
            met = Step::Stop(Box::new(engine.save()?));
        }
        // A load rests at its stop through the window's fade, when the engine refuses a save.
        self.at_stop = stopped || (self.at_stop && self.held < SAVE_HOLD);
        if self.at_stop {
            self.held += 1;
            if self.held == SAVE_HOLD {
                match engine.choice().and_then(<[u32]>::first) {
                    Some(&first) => engine.answer(first, &mut self.log)?,
                    None => engine.input(engine::Input::Confirm, &mut self.log)?,
                }
            }
        }
        let list = engine.step(&mut self.log, &mut self.pictures)?;
        engine.file_io(store, &mut self.pictures);
        self.playing.fold(&engine.audio);
        engine.audio.clear();
        engine.pages.clear();
        Ok((met, list))
    }
}

/// A load at one stop of the unbroken walk, walked on beside it.
struct Check<'a> {
    stop: usize,
    walk: Walk<'a>,
    expected: Vec<DrawList>,
    frame: usize,
    rests: Vec<Rest>,
}

/// The save check: at every [`SAVE_EVERY`]th stop and at every choice, save, read the bytes back into a fresh engine
/// and walk both on: their draw lists over [`SAVE_FRAMES`] after the load's settle, then what a save holds at each of
/// the next [`SAVE_PAGES`] stops. `None` when all agree, else the first difference.
#[allow(clippy::too_many_lines, reason = "one walk with its checks")]
pub fn save_lists(
    exec: &Exec,
    archives: &Archives,
    label: &str,
    through: Option<&[String]>,
) -> Result<Option<String>, String> {
    let mut store = saves::slot::Memory::default();
    let mut unbroken = Walk {
        engine: start_with(exec, archives, label, false, through)?,
        pictures: Measure::new(archives),
        log: Log {
            target: label.to_owned(),
            through: through.is_some(),
            ..Log::default()
        },
        held: 0,
        at_stop: false,
        stops: 0,
        playing: Playing::default(),
    };
    let mut rests = Vec::new();
    let mut checks: Vec<Check<'_>> = Vec::new();
    let mut differs: Option<String> = None;
    loop {
        let (met, list) = unbroken.step(&mut store)?;
        if matches!(met, Step::Over) {
            break;
        }
        for check in &mut checks {
            if check.expected.len() < SAVE_HOLD {
                check.expected.push(list.clone());
            }
        }
        if let Step::Stop(save) = met {
            rests.push(Rest::of(&save, exec, &unbroken.playing));
            let at_choice = unbroken.engine.choice().is_some();
            if (unbroken.stops - 1).is_multiple_of(SAVE_EVERY) || at_choice {
                print_standing(label, unbroken.stops, &save);
                let bytes = save.to_bytes()?;
                let mut walk = Walk {
                    engine: start_with(exec, archives, label, false, through)?,
                    pictures: Measure::new(archives),
                    log: Log {
                        target: label.to_owned(),
                        entered: true,
                        through: through.is_some(),
                        ..Log::default()
                    },
                    held: 0,
                    at_stop: true,
                    stops: 1,
                    playing: Playing::default(),
                };
                walk.engine
                    .load(saves::Save::from_bytes(&bytes)?, &mut walk.pictures)?;
                checks.push(Check {
                    stop: unbroken.stops,
                    walk,
                    expected: vec![list],
                    frame: 0,
                    rests: Vec::new(),
                });
            }
        }
        for check in &mut checks {
            if check.rests.len() >= SAVE_PAGES
                || check.expected.len() < SAVE_HOLD && check.frame >= check.expected.len()
            {
                continue;
            }
            let (met, list) = check.walk.step(&mut store)?;
            // A load stands the story SVGs, as the PC's does (saves-6); the unbroken walk's still move.
            check.walk.engine.stand_story_svgs(None);
            if check.frame >= SAVE_SETTLE
                && let Some(expected) = check.expected.get(check.frame)
                && check.frame < SAVE_HOLD
                && list != *expected
                && differs.is_none()
            {
                if debugged(label) {
                    eprintln!(
                        "{label} stop {} frame {}: {}",
                        check.stop,
                        check.frame,
                        first_quad_difference(&list, expected)
                    );
                }
                differs = Some(format!(
                    "draw list: stop {} frame {}, {} quads loaded, {} unbroken",
                    check.stop,
                    check.frame,
                    quads(&list),
                    quads(expected)
                ));
            }
            check.frame += 1;
            if let Step::Stop(save) = met {
                check.rests.push(Rest::of(&save, exec, &check.walk.playing));
            }
        }
    }
    if differs.is_none() {
        differs = rests_differ(exec, label, &checks, &rests);
    }
    if rests.is_empty() {
        return Ok(Some(NO_PAGE_WAIT.to_owned()));
    }
    Ok(differs)
}

/// The first stop after a load at which what a save holds differs from the unbroken walk's.
fn rests_differ(exec: &Exec, label: &str, checks: &[Check<'_>], rests: &[Rest]) -> Option<String> {
    for check in checks {
        for (index, rest) in check.rests.iter().enumerate() {
            let Some(expected) = rests.get(check.stop + index) else {
                break;
            };
            if let Some(part) = rest.differs(expected) {
                if debugged(label) {
                    let bytes: Vec<String> = (0..rest.memory.len().min(expected.memory.len()))
                        .filter(|&at| rest.memory[at] != expected.memory[at])
                        .map(|at| {
                            let name = exec.variables.iter().find(|variable| {
                                (variable.address as usize
                                    ..(variable.address + variable.size) as usize)
                                    .contains(&at)
                            });
                            format!(
                                "{at} {:?} {}->{}",
                                name.map(|variable| (&variable.name, variable.class)),
                                expected.memory[at],
                                rest.memory[at]
                            )
                        })
                        .collect();
                    eprintln!(
                        "{label} stop {} + {}: memory bytes {bytes:?}, log {} {} first differing {:?}, sound {:?} {:?}, played {:?} {:?}",
                        check.stop,
                        index + 1,
                        rest.log.len(),
                        expected.log.len(),
                        rest.log
                            .iter()
                            .zip(&expected.log)
                            .position(|(a, b)| a != b)
                            .map(|at| (
                                at,
                                rest.log[at].messages.len(),
                                expected.log[at].messages.len(),
                                rest.log[at].voices.len(),
                                expected.log[at].voices.len(),
                                rest.log[at].speaker.is_some(),
                                expected.log[at].speaker.is_some()
                            )),
                        rest.sound,
                        expected.sound,
                        rest.playing,
                        expected.playing
                    );
                }
                return Some(format!("{part}: stop {} + {}", check.stop, index + 1));
            }
        }
    }
    None
}

/// Every run of one label: its first-pick run, then one run per other enabled option of each choice met.
struct Label {
    runs: Vec<(Vec<u32>, Outcome)>,
    capped: bool,
    save: Option<String>,
}

fn sweep_label(exec: &Exec, archives: &Archives, label: &str) -> Label {
    let mut queue = vec![Vec::new()];
    let mut seen = BTreeSet::new();
    let mut runs = Vec::new();
    let mut capped = false;
    while let Some(picks) = queue.pop() {
        if runs.len() >= LABEL_RUNS {
            capped = true;
            break;
        }
        let outcome = run_label(exec, archives, label, &picks);
        let mut firsts = picks.clone();
        for (key, enabled) in &outcome.choices {
            if seen.insert(*key) {
                for &other in enabled.iter().skip(1) {
                    let mut branch = firsts.clone();
                    branch.push(other);
                    queue.push(branch);
                }
            }
            firsts.push(enabled.first().copied().unwrap_or(0));
        }
        runs.push((picks, outcome));
    }
    let save = check_save(exec, archives, label, None);
    Label { runs, capped, save }
}

/// `tools engine-sweep --through <data-dir> <flags> <label>...`: runs each label with the skip held on to the title,
/// the comma-separated global flags set (`-` for none), and prints how it ended, the labels it entered, what it
/// missed, its digest and its save check.
pub fn run_through(data_dir: &Path, flags: &str, labels: &[String]) -> Result<(), String> {
    let archives = Archives::open(data_dir)?;
    let exec = archives.script()?;
    let flags: Vec<String> = flags
        .split(',')
        .filter(|flag| *flag != "-")
        .map(str::to_owned)
        .collect();
    let through = Some(flags.as_slice());
    for label in labels {
        let outcome = run_label_on(&exec, &archives, label, &[], through);
        println!(
            "{label}: {} ({}), {} frames, {} pages, digest {:016x}, save check {:?}, through {:?} to {:?}, missing {:?}, sounds {} missing {:?}, unknown {:?}",
            outcome.ending.kind(),
            outcome.ending.fault().unwrap_or_default(),
            outcome.frames,
            outcome.pages,
            outcome.digest,
            check_save(&exec, &archives, label, through),
            outcome.labels,
            outcome.crossed,
            outcome.missing.keys().collect::<Vec<_>>(),
            outcome.sounds,
            outcome.sounds_missing,
            outcome.unknown.keys().collect::<Vec<_>>(),
        );
    }
    Ok(())
}

/// `2/6` as (2, 6).
fn parse_part(text: &str) -> Result<(usize, usize), String> {
    text.split_once('/')
        .and_then(|(part, parts)| Some((part.parse().ok()?, parts.parse().ok()?)))
        .filter(|(part, parts)| (1..=*parts).contains(part))
        .ok_or_else(|| format!("not a part, as 2/6: {text}"))
}

/// With `all_ages`, every run plays the versions of the 18+ switch turned off.
pub fn run(data_dir: &Path, out: &Path, part: Option<&str>, all_ages: bool) -> Result<(), String> {
    let started = Instant::now();
    let (part, parts) = parse_part(part.unwrap_or("1/1"))?;
    let archives = Archives::open(data_dir)?;
    let mut exec = archives.script()?;
    if all_ages {
        exec = crate::all_ages::reversed(&exec)?;
    }
    let labels: Vec<&str> = install::walk::named_labels(&exec)
        .into_iter()
        .skip(part - 1)
        .step_by(parts)
        .collect();
    panic::set_hook(Box::new(|_| {}));
    let next = AtomicUsize::new(0);
    let done = Mutex::new(BTreeMap::new());
    let workers = thread::available_parallelism().map_or(4, std::num::NonZero::get);
    thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(&label) = labels.get(index) else {
                        return;
                    };
                    let swept = sweep_label(&exec, &archives, label);
                    done.lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .insert(index, (label, swept));
                }
            });
        }
    });
    let _ = panic::take_hook();
    let done = done
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut runs = String::from("label\tpicks\tending\tframes\tcrossed into\tpages\tdigest\n");
    for (name, label) in done.values() {
        for (picks, outcome) in &label.runs {
            let _ = writeln!(
                runs,
                "{name}\t{picks:?}\t{}\t{}\t{}\t{}\t{:016x}",
                outcome.ending.kind(),
                outcome.frames,
                outcome.crossed.as_deref().unwrap_or("-"),
                outcome.pages,
                outcome.digest
            );
        }
    }
    let path = out.with_extension("runs.tsv");
    std::fs::write(&path, runs).map_err(|error| format!("{}: {error}", path.display()))?;
    let report = table(&done, started.elapsed().as_secs());
    std::fs::write(out, &report).map_err(|error| format!("{}: {error}", out.display()))?;
    print!("{}", report.lines().take(12).collect::<Vec<_>>().join("\n"));
    println!();
    Ok(())
}

#[allow(clippy::too_many_lines, reason = "one table, section by section")]
fn table(done: &BTreeMap<usize, (&str, Label)>, seconds: u64) -> String {
    let mut text = String::new();
    let runs: usize = done.values().map(|(_, label)| label.runs.len()).sum();
    let mut endings: BTreeMap<&str, usize> = BTreeMap::new();
    let mut faults: BTreeMap<String, BTreeSet<&str>> = BTreeMap::new();
    let mut unknown: BTreeMap<(String, String), (u64, BTreeSet<&str>)> = BTreeMap::new();
    let mut missing: BTreeMap<(String, String), (u64, BTreeSet<&str>)> = BTreeMap::new();
    let mut undressed: BTreeMap<(String, String), (u64, BTreeSet<&str>)> = BTreeMap::new();
    let mut crossed_into = BTreeSet::new();
    let mut over_budget = Vec::new();
    let mut late = Vec::new();
    let mut choices = Vec::new();
    let mut saves_ok = 0;
    let mut save_faults: BTreeMap<String, BTreeSet<&str>> = BTreeMap::new();
    let mut peak = (0, "", 0, "", 0, "", 0, "");
    let mut exact_peak = (0, "");
    let mut exact_over = (0, 0);
    for (name, label) in done.values() {
        let mut label_peak = 0;
        for (picks, outcome) in &label.runs {
            *endings.entry(outcome.ending.kind()).or_default() += 1;
            if let Some(fault) = outcome.ending.fault() {
                faults.entry(fault).or_default().insert(name);
            }
            if let Some(into) = &outcome.crossed {
                crossed_into.insert(into.clone());
            }
            for (key, count) in &outcome.unknown {
                let entry = unknown.entry(key.clone()).or_default();
                entry.0 += count;
                entry.1.insert(name);
            }
            for (key, count) in &outcome.missing {
                let table = if key.1.ends_with(NO_DRESS) {
                    &mut undressed
                } else {
                    &mut missing
                };
                let entry = table.entry(key.clone()).or_default();
                entry.0 += count;
                entry.1.insert(name);
            }
            if outcome.late_starts + outcome.late_layers > 0 {
                late.push(format!(
                    "{name} picks {picks:?}: {} late starts, {} late layers",
                    outcome.late_starts, outcome.late_layers
                ));
            }
            for (_, enabled) in &outcome.choices {
                choices.push(format!(
                    "{name} picks {picks:?}: {} options {enabled:?}",
                    enabled.len()
                ));
            }
            label_peak = label_peak.max(outcome.peak_bytes);
            if outcome.peak_exact > exact_peak.0 {
                exact_peak = (outcome.peak_exact, name);
            }
            exact_over.0 += outcome.frames_over_exact;
            exact_over.1 += outcome.frames;
            if outcome.peak_bytes > peak.0 {
                peak.0 = outcome.peak_bytes;
                peak.1 = name;
            }
            if outcome.peak_quads > peak.2 {
                peak.2 = outcome.peak_quads;
                peak.3 = name;
            }
            if outcome.peak_layers > peak.4 {
                peak.4 = outcome.peak_layers;
                peak.5 = name;
            }
            if outcome.longest_page > peak.6 {
                peak.6 = outcome.longest_page;
                peak.7 = name;
            }
        }
        if label_peak > BUDGET {
            over_budget.push(format!("{name} {label_peak}"));
        }
        match &label.save {
            None => saves_ok += 1,
            Some(why) => {
                save_faults
                    .entry(why.split(':').next().unwrap_or_default().to_owned())
                    .or_default()
                    .insert(name);
            }
        }
    }
    let capped: Vec<&str> = done
        .values()
        .filter(|(_, label)| label.capped)
        .map(|(name, _)| *name)
        .collect();
    let _ = writeln!(text, "labels {}, runs {runs}, {seconds} s", done.len());
    let _ = writeln!(text, "endings {endings:?}");
    let _ = writeln!(text, "labels crossed into {}", crossed_into.len());
    let _ = writeln!(text, "faults {}", faults.len());
    let _ = writeln!(
        text,
        "missing kinds {}, characters with no dress yet {}, unknown kinds {}",
        missing.len(),
        undressed.len(),
        unknown.len()
    );
    let _ = writeln!(
        text,
        "labels over {BUDGET} referenced bytes {}",
        over_budget.len()
    );
    let _ = writeln!(
        text,
        "peak referenced bytes {} ({}), quads {} ({}), layers {} ({}), page UTF-16 units with codes {} ({})",
        peak.0, peak.1, peak.2, peak.3, peak.4, peak.5, peak.6, peak.7
    );
    let _ = writeln!(
        text,
        "with exact copies beside BC3: peak bytes {} ({}), frames over {BUDGET} {} of {}",
        exact_peak.0, exact_peak.1, exact_over.0, exact_over.1
    );
    let _ = writeln!(
        text,
        "choices met {}, labels forking past {LABEL_RUNS} runs {}",
        choices.len(),
        capped.len()
    );
    let _ = writeln!(text, "saves equal after load {saves_ok} of {}", done.len());
    let _ = writeln!(text, "runs with late pictures {}", late.len());
    let _ = writeln!(text);
    let _ = writeln!(text, "## faults (kind and message: labels)");
    for (fault, labels) in &faults {
        let _ = writeln!(text, "{fault}: {} {labels:?}", labels.len());
    }
    let _ = writeln!(text, "## save check (why: labels)");
    for (why, labels) in &save_faults {
        let _ = writeln!(text, "{why}: {} {labels:?}", labels.len());
    }
    let _ = writeln!(text, "## missing (kind, error: count, labels)");
    for ((kind, error), (count, labels)) in &missing {
        let _ = writeln!(text, "{kind} {error}: {count} {labels:?}");
    }
    let _ = writeln!(
        text,
        "## characters with no dress yet: an earlier label sets the dress, so a start at this label has none (count, labels)"
    );
    for ((kind, error), (count, labels)) in &undressed {
        let _ = writeln!(text, "{kind} {error}: {count} {labels:?}");
    }
    let _ = writeln!(text, "## not taken (kind, name: count, labels)");
    for ((kind, name), (count, labels)) in &unknown {
        let _ = writeln!(text, "{kind} {name}: {count} {labels:?}");
    }
    let _ = writeln!(text, "## over budget (label bytes)");
    for line in &over_budget {
        let _ = writeln!(text, "{line}");
    }
    let _ = writeln!(text, "## late pictures");
    for line in &late {
        let _ = writeln!(text, "{line}");
    }
    let _ = writeln!(text, "## choices (label, picks before: options)");
    for line in &choices {
        let _ = writeln!(text, "{line}");
    }
    let _ = writeln!(text, "## labels capped at {LABEL_RUNS} runs");
    let _ = writeln!(text, "{capped:?}");
    text
}

#[cfg(test)]
mod tests {
    use super::exact_bytes;

    #[test]
    fn a_picture_s_exact_bytes_hold_both_copies_of_each_power_of_two_tile() {
        let tile = (64 * 64 + 32 * 32) * 16 + (256 * 256 + 128 * 128) * 4;
        assert_eq!(exact_bytes([252, 252]), tile);
        let wide = (64 * 2 + 32) * 16 + (256 * 8 + 128 * 4) * 4;
        let edge = (2 * 2 + 1) * 16 + (8 * 8 + 4 * 4) * 4;
        assert_eq!(exact_bytes([253, 4]), wide + edge);
    }
}
