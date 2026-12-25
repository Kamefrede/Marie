//! `tools choice-check <data-dir> [<label>...]`: every choice of the script, reached by reading, by a normal, a high and a held skip,
//! by the jump to the next choice and by a load of a save at it, with pictures that load as slowly as the Vita's. By the
//! layers drawn: no option's text without its plate, none over a scene that is not the choice's, and none under a
//! message window once the choice stands. Labels, frames and counts only, never game text.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use engine::{Engine, Found, Input, MaskError, Pictures};
use format::exec::Exec;
use gfx::TextureId;
use natives::{Natives, Wait};
use scene::{Content, Layer};
use trace::{Event, Sink};
use vm::{Stop, Vm};

use crate::archives::Archives;
use crate::engine_sweep::{Measure, start};

/// Frames one picture takes, one after the other, as `marie --vita-pace` has them.
const LOAD_FRAMES: u64 = 4;
/// Frames a picture nothing asks for stays in.
const KEPT_FRAMES: u64 = 90;
/// Frames a choice stands before its settled frame is read: past its fade in and the window's fade out.
const STANDS: u64 = 60;
/// Frames between a reader's presses.
const READ_FRAMES: u64 = 8;
const CAP_FRAMES: u64 = 60_000;
/// Frames the jump may take: `auto` asks for it on a label's first page or not at all.
const JUMP_FRAMES: u64 = 3_000;
const THREADS: usize = 8;
/// Waits and instructions a label may take to its choice.
const WAITS: u32 = 100_000;
const BUDGET: u32 = 10_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    Read,
    Skip,
    HighSkip,
    HeldSkip,
    Jump,
}

const WAYS: [Way; 5] = [
    Way::Read,
    Way::Skip,
    Way::HighSkip,
    Way::HeldSkip,
    Way::Jump,
];

/// [`Measure`]'s pictures, in one after another.
struct Slow<'a> {
    inner: Measure<'a>,
    frame: u64,
    last: u64,
    /// The frame each picture is in on and was last asked for on.
    due: HashMap<String, [u64; 2]>,
}

impl<'a> Slow<'a> {
    fn new(archives: &'a Archives) -> Self {
        Self {
            inner: Measure::new(archives),
            frame: 0,
            last: 0,
            due: HashMap::new(),
        }
    }

    fn loads(&mut self, key: &str) -> bool {
        let next = self.last.max(self.frame) + LOAD_FRAMES;
        let entry = self.due.entry(key.to_owned()).or_insert_with(|| {
            self.last = next;
            [next, 0]
        });
        entry[1] = self.frame;
        self.frame < entry[0]
    }

    fn end_frame(&mut self) {
        self.frame += 1;
        let frame = self.frame;
        self.due
            .retain(|_, [due, asked]| frame < (*due).max(*asked) + KEPT_FRAMES);
    }
}

impl Pictures for Slow<'_> {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        let layer = self.inner.picture(name)?;
        Ok(layer.filter(|_| !self.loads(name)))
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        let mask = self.inner.mask(name)?;
        Ok(mask.filter(|_| !self.loads(name)))
    }

    fn chara(&mut self, name: &str, dress: &str, face: &str) -> Result<Option<Layer>, String> {
        let layer = self.inner.chara(name, dress, face)?;
        Ok(layer.filter(|_| !self.loads(&format!("{name}/{dress}/{face}"))))
    }

    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        let text = self.inner.screen(path)?;
        Ok(text.filter(|_| !self.loads(path)))
    }

    fn screen_picture(&mut self, path: &str) -> Result<Option<Layer>, String> {
        let layer = self.inner.screen_picture(path)?;
        Ok(layer.filter(|_| !self.loads(path)))
    }

    fn story_svg(&mut self, src: &str) -> Result<Option<Found>, String> {
        self.inner.story_svg(src)
    }

    fn story_picture(&mut self, path: &str) -> Result<Option<Layer>, String> {
        let layer = self.inner.story_picture(path)?;
        Ok(layer.filter(|_| !self.loads(path)))
    }

    fn upload(&mut self, width: u32, height: u32, rgba: &[u8]) -> engine::Upload {
        self.inner.upload(width, height, rgba)
    }

    fn uploaded(&mut self, upload: engine::Upload) -> Result<Option<TextureId>, String> {
        self.inner.uploaded(upload)
    }
}

/// The labels a run entered from its own on.
struct Labels {
    target: String,
    entered: Vec<String>,
    /// The script passed the title's label: `g_pro` set before it would open the title.
    past_title: bool,
}

impl Sink for Labels {
    fn event(&mut self, event: &Event<'_>) {
        self.past_title |= matches!(event, Event::Label { name } if *name == "main@title");
        if let Event::Label { name } = event
            && (!self.entered.is_empty() || *name == self.target)
            && self.entered.last().is_none_or(|last| last != name)
        {
            self.entered.push((*name).to_owned());
        }
    }
}

/// What the frames of one choice drew.
#[derive(Debug, Default)]
struct Seen {
    /// Frames the open choice waited for its options.
    waited: u64,
    bare: u64,
    kept: u64,
    /// Frames with options and the window's art over one of them.
    going: u64,
    settled_overlap: bool,
}

fn textures(layers: &[Layer], into: &mut BTreeSet<u32>) {
    for layer in layers {
        match &layer.content {
            Content::Picture(tiles)
            | Content::Holed { tiles, .. }
            | Content::Part { tiles, .. } => {
                into.extend(tiles.iter().map(|tile| tile.texture.0));
            }
            Content::Movie { tile, .. } => {
                into.insert(tile.texture.0);
            }
            _ => {}
        }
    }
}

#[allow(clippy::cast_precision_loss, reason = "picture sizes stay below 2^24")]
const fn to_f32(value: u32) -> f32 {
    value as f32
}

/// Whether the window's art or its text stands over an option.
fn overlaps(engine: &Engine<'_>, count: usize) -> bool {
    let options = engine.choice_screen.tap_targets(count);
    engine.scene.window.iter().any(|layer| {
        let Content::Picture(tiles) = &layer.content else {
            return false;
        };
        tiles.iter().any(|tile| {
            let left = to_f32(tile.x).mul_add(layer.scale[0], layer.offset[0]);
            let top = to_f32(tile.y).mul_add(layer.scale[1], layer.offset[1]);
            let right = to_f32(tile.width).mul_add(layer.scale[0], left);
            let bottom = to_f32(tile.height).mul_add(layer.scale[1], top);
            options
                .iter()
                .any(|(_, [l, t, r, b])| left < *r && right > *l && top < *b && bottom > *t)
        })
    }) || (engine.text_alpha() > 0.0 && !engine.page.is_empty())
}

/// Steps `engine` while its choice of `count` stands to settle.
fn watch(
    engine: &mut Engine<'_>,
    pictures: &mut Slow<'_>,
    sink: &mut Labels,
    count: usize,
) -> Result<Seen, String> {
    let mut seen = Seen::default();
    let mut scenes = Vec::new();
    let opened = engine.frame;
    let mut stood = 0;
    while stood < STANDS {
        // The frame that opened the choice is read first.
        let texts = engine.choice_screen.texts.len();
        let plates = engine.choice_screen.layers.len();
        if texts > plates || (plates > 0 && texts < count) {
            seen.bare += 1;
        }
        if texts > 0 {
            stood += 1;
            let mut drawn = BTreeSet::new();
            textures(&engine.scene.layers[..engine.scene.staged], &mut drawn);
            scenes.push(drawn);
            seen.going += u64::from(overlaps(engine, count));
        } else {
            seen.waited += 1;
        }
        if engine.frame > opened + 2_000 {
            return Err("the options never show".to_owned());
        }
        engine.step(sink, pictures)?;
        while engine.bake_ahead().is_some() {}
        pictures.end_frame();
        engine.audio.clear();
        engine.pages.clear();
    }
    seen.settled_overlap = overlaps(engine, count);
    // A picture still fading out over the settled scene's own is no kept scene.
    if let Some(settled) = scenes.last() {
        let kept = scenes.iter().filter(|drawn| !settled.is_subset(drawn));
        seen.kept = u64::try_from(kept.count()).unwrap_or(u64::MAX);
    }
    Ok(seen)
}

/// Every choice from `label` to the next label, reached by `way`, and by a load at it after a read one.
fn walk(
    exec: &Exec,
    archives: &Archives,
    label: &str,
    way: Way,
    marks: &mut saves::slot::Memory,
) -> Result<Vec<(String, Seen)>, String> {
    let mut engine = start(exec, archives, label, false)?;
    if way == Way::Jump {
        engine.load_system(marks)?;
    }
    engine.pad = engine::Pad::Vita;
    let mode = if way == Way::Jump { "auto" } else { "all" };
    engine.set_config("SkipMode", mode.to_owned());
    let high = matches!(way, Way::HighSkip | Way::HeldSkip);
    engine.set_config(
        "SkipSpeedHigh",
        if high { "TRUE" } else { "FALSE" }.to_owned(),
    );
    let mut pictures = Slow::new(archives);
    let mut sink = Labels {
        target: label.to_owned(),
        entered: Vec::new(),
        past_title: false,
    };
    let mut found = Vec::new();
    let mut past_prologue = false;
    let cap = if way == Way::Jump {
        JUMP_FRAMES
    } else {
        CAP_FRAMES
    };
    while engine.frame < cap && engine.end.is_none() && sink.entered.len() < 2 {
        let entered = !sink.entered.is_empty();
        if entered && (engine.title.is_some() || engine.logo.is_some()) {
            break;
        }
        if !past_prologue && (entered || way == Way::Jump && sink.past_title) {
            engine.load_global(&crate::global_save::bytes(true))?;
            past_prologue = true;
        }
        if let Some(enabled) = engine.choice().map(<[u32]>::to_vec) {
            engine.skip.held = way == Way::HeldSkip;
            let seen = watch(&mut engine, &mut pictures, &mut sink, enabled.len())?;
            found.push((format!("{way:?}"), seen));
            if way == Way::Read {
                let save = engine.save()?;
                let mut loaded = start(exec, archives, label, false)?;
                let mut fresh = Slow::new(archives);
                loaded.load(save, &mut fresh)?;
                let seen = watch(&mut loaded, &mut fresh, &mut sink, enabled.len())?;
                found.push(("Load".to_owned(), seen));
            }
            engine.answer(enabled.first().copied().unwrap_or(0), &mut sink)?;
        }
        let turn = engine.frame.is_multiple_of(READ_FRAMES);
        let input = match way {
            Way::Read => Some(Input::Confirm),
            Way::Skip | Way::HighSkip if !engine.skip.on => Some(Input::Right),
            Way::Jump if engine.yes_no.is_some() => Some(Input::Confirm),
            _ => None,
        };
        if let Some(input) = input.filter(|_| turn && entered) {
            engine.input(input, &mut sink)?;
        }
        engine.skip.held = way == Way::HeldSkip && entered;
        engine.step(&mut sink, &mut pictures)?;
        while engine.bake_ahead().is_some() {}
        pictures.end_frame();
        engine.audio.clear();
        engine.pages.clear();
    }
    if way == Way::HeldSkip {
        engine.store_system(marks)?;
    }
    Ok(found)
}

/// Whether the script opens a choice between `label` and the next one, by its own calls alone.
fn has_choice(exec: &Exec, label: &str) -> Result<bool, String> {
    let mut vm = Vm::new(exec);
    vm.start_label(label).map_err(|error| error.to_string())?;
    let mut natives = Natives::new(exec, Vec::new());
    let mut sink = Labels {
        target: label.to_owned(),
        entered: vec![label.to_owned()],
        past_title: true,
    };
    for _ in 0..WAITS {
        let stop = vm
            .run(&mut natives, &mut sink, BUDGET)
            .map_err(|error| error.to_string())?;
        natives.commands.clear();
        if sink.entered.len() > 1 {
            return Ok(false);
        }
        match stop {
            Stop::Wait(Wait::Unanswered) => return Ok(true),
            Stop::Wait(Wait::Dialog(_) | Wait::ScenarioEnd | Wait::TitlePoint)
            | Stop::Budget
            | Stop::End => return Ok(false),
            Stop::Wait(_) => {}
        }
    }
    Ok(false)
}

/// Runs `job` on each of `items` over [`THREADS`] threads.
fn each<T: Sync>(items: &[T], job: impl Fn(&T) + Sync) {
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..THREADS {
            scope.spawn(|| {
                while let Some(item) = items.get(next.fetch_add(1, Ordering::Relaxed)) {
                    job(item);
                }
            });
        }
    });
}

pub fn run(dir: &Path, only: &[String]) -> Result<(), String> {
    let archives = Archives::open(dir)?;
    let exec = archives.script()?;
    let mut names = HashSet::new();
    let labels: Vec<&str> = exec
        .labels
        .iter()
        .map(|label| label.name.as_str())
        .filter(|name| names.insert(*name))
        .filter(|name| only.is_empty() || only.iter().any(|only| only == name))
        .collect();
    let sites = Mutex::new(BTreeSet::new());
    let failed = Mutex::new(Vec::new());
    each(&labels, |label| match has_choice(&exec, label) {
        Ok(true) => {
            sites.lock().expect("a walk").insert(*label);
        }
        Ok(false) => {}
        Err(error) => failed
            .lock()
            .expect("a walk")
            .push(format!("{label}: {error}")),
    });
    let sites: Vec<&str> = sites.into_inner().expect("walks").into_iter().collect();
    let rows = Mutex::new(BTreeMap::new());
    each(&sites, |label| {
        let mut marks = saves::slot::Memory::default();
        for way in WAYS {
            match walk(&exec, &archives, label, way, &mut marks) {
                Ok(found) => {
                    let mut rows = rows.lock().expect("a walk");
                    for (at, (way, seen)) in found.into_iter().enumerate() {
                        rows.insert((way, *label, at), seen);
                    }
                }
                Err(error) => {
                    let error = format!("{label} {way:?}: {error}");
                    failed.lock().expect("a walk").push(error);
                }
            }
        }
    });
    let rows = rows.into_inner().expect("walks");
    let mut wrong = failed.into_inner().expect("walks");
    let mut ways: BTreeMap<&str, [u64; 7]> = BTreeMap::new();
    for ((way, label, at), seen) in &rows {
        println!("{way} {label} {at}: {seen:?}");
        let sums = ways.entry(way).or_default();
        let flags = [
            1,
            u64::from(seen.bare > 0),
            u64::from(seen.kept > 0),
            u64::from(seen.going > 0),
            u64::from(seen.settled_overlap),
        ];
        for (sum, flag) in sums.iter_mut().zip(flags) {
            *sum += flag;
        }
        sums[5] += seen.waited;
        sums[6] = sums[6].max(seen.waited);
        if seen.bare > 0 || seen.kept > 0 || seen.settled_overlap {
            wrong.push(format!("{way} {label} {at}: {seen:?}"));
        }
    }
    println!("labels with a choice: {}", sites.len());
    for (way, [choices, bare, kept, going, settled, waited, most]) in ways {
        println!(
            "{way}: {choices} choices, {bare} with a text and no plate, {kept} over a kept scene, {going} as the window goes, {settled} under a settled window, waited {waited} frames, {most} at most"
        );
    }
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(wrong.join("\n"))
    }
}
