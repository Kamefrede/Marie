//! `tools engine-sweep --presses <data-dir> <seed> <runs> <out.txt>`: runs marie's engine headless from random labels
//! and from the title under a seeded stream of the Vita's inputs, and counts what goes wrong: panics (debug assertions
//! among them, the step's check of a drawn texture [`Engine::textures`] does not hold too), `Err`s, and a stall that
//! Cancel and Confirm presses do not end. Each find is cut down to its shortest input list. Labels, kinds, counts and
//! frame numbers only, never game text.

use std::fmt::Write as _;
use std::panic::{self, AssertUnwindSafe};
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Instant;

use engine::{Engine, Input};
use format::exec::Exec;
use gfx::TextureId;

use crate::archives::Archives;
use crate::engine_sweep::{Log, Measure, start};

/// Frames of presses a run takes.
const FRAMES: u64 = 3_000;
/// The most frames between two presses.
const GAP: u64 = 8;
/// Frames of Cancel and Confirm after the presses in which a script event must come, or the run stalled.
const RECOVER: u64 = 1_800;
/// Runs of the engine one find's cutting down may take.
const SHRINK_TRIES: usize = 2_000;
/// Replays of a cut-down list, to tell a find that always comes back from one that does not.
const REPLAYS: usize = 4;
/// The height in SVG px each backlog entry is laid out at.
const ENTRY_HEIGHT: f32 = 40.0;
/// The Vita's display, the space of a tap.
const DISPLAY: [f32; 2] = [960.0, 544.0];

/// One press of the stream, at its frame.
#[derive(Clone, Copy, Debug)]
enum Act {
    Input(Input),
    /// A touch down, a drag and a lift: a flick.
    Flick([f32; 2], [f32; 2]),
    Hold(bool),
    /// A save read back at once into the same engine, as a save and a load from the file screen.
    SaveLoad,
}

struct Rng(u64);

impl Rng {
    const fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    const fn below(&mut self, bound: u64) -> u64 {
        self.next() % bound
    }

    #[allow(clippy::cast_precision_loss, reason = "a coordinate below 2^24")]
    fn point(&mut self) -> [f32; 2] {
        if self.below(2) == 0 {
            // A coarse grid, so the buttons' places are hit again and again.
            let x = self.below(16) as f32 * DISPLAY[0] / 16.0 + 30.0;
            let y = self.below(16) as f32 * DISPLAY[1] / 16.0 + 17.0;
            return [x, y];
        }
        [self.below(960) as f32, self.below(544) as f32]
    }

    fn act(&mut self) -> Act {
        match self.below(24) {
            0..=3 => {
                let [x, y] = self.point();
                Act::Input(Input::Tap { x, y })
            }
            4 => Act::Flick(self.point(), self.point()),
            5 => {
                let [x, y] = self.point();
                Act::Input(Input::Hover { x, y })
            }
            6 => Act::Hold(self.below(2) == 0),
            7 => Act::SaveLoad,
            8 | 9 => Act::Input(Input::Confirm),
            10 => Act::Input(Input::Cancel),
            11 => Act::Input(Input::Menu),
            12 => Act::Input(Input::Back),
            13 => Act::Input(Input::Forward),
            14 => Act::Input(Input::Left),
            15 => Act::Input(Input::Right),
            16 => Act::Input(Input::Skip),
            17 => Act::Input(Input::PagePrev),
            18 => Act::Input(Input::PageNext),
            19 => Act::Input(Input::Hide),
            20 => Act::Input(Input::Auto),
            21 => Act::Input(Input::Voice),
            _ => {
                let [x, y] = self.point();
                Act::Input(Input::Press { x, y })
            }
        }
    }
}

/// What a run found.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Find {
    Panic(String),
    Err(String),
    Stall,
}

impl Find {
    const fn kind(&self) -> &'static str {
        match self {
            Self::Panic(_) => "panic",
            Self::Err(_) => "err",
            Self::Stall => "stall",
        }
    }

    fn same_kind(&self, other: &Self) -> bool {
        self.kind() == other.kind()
    }
}

impl std::fmt::Display for Find {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Panic(message) => write!(f, "panic {message}"),
            Self::Err(message) => write!(f, "err {message}"),
            Self::Stall => write!(
                f,
                "stall: no script event in {RECOVER} frames of Cancel and Confirm"
            ),
        }
    }
}

/// Where a run starts: a label, or the boot to the title.
fn start_at<'a>(
    exec: &'a Exec,
    archives: &Archives,
    label: Option<&str>,
) -> Result<Engine<'a>, String> {
    let mut engine = start(exec, archives, label.unwrap_or_default(), false)?;
    if label.is_none() {
        engine.run.jump = None;
    }
    Ok(engine)
}

/// What `acts` find, and the frame the run ended at.
fn play(
    exec: &Exec,
    archives: &Archives,
    label: Option<&str>,
    acts: &[(u64, Act)],
    debug: bool,
) -> (Option<Find>, u64) {
    let mut frame = 0;
    let result = panic::catch_unwind(AssertUnwindSafe(|| {
        play_acts(exec, archives, label, acts, &mut frame, debug)
    }));
    let found = match result {
        Ok(Ok(found)) => found,
        Ok(Err(error)) => Some(Find::Err(error)),
        Err(payload) => Some(Find::Panic(
            payload
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| {
                    payload
                        .downcast_ref::<&str>()
                        .map(|text| (*text).to_owned())
                })
                .unwrap_or_default(),
        )),
    };
    (found, frame)
}

fn play_acts(
    exec: &Exec,
    archives: &Archives,
    label: Option<&str>,
    acts: &[(u64, Act)],
    frame: &mut u64,
    debug: bool,
) -> Result<Option<Find>, String> {
    let mut engine = start_at(exec, archives, label)?;
    let mut pictures = Measure::new(archives);
    let mut store = saves::slot::Memory::default();
    let mut log = Log::default();
    label.unwrap_or_default().clone_into(&mut log.target);
    log.debug = debug;
    let mut next = acts.iter().peekable();
    let mut last_state = String::new();
    let end = FRAMES + RECOVER;
    let mut events_at_end = None;
    while engine.frame < end && engine.end.is_none() {
        *frame = engine.frame;
        while let Some(&&(frame, act)) = next.peek() {
            if frame > engine.frame {
                break;
            }
            next.next();
            match act {
                Act::Input(input) => engine.input(input, &mut log)?,
                Act::Flick(from, to) => {
                    engine.input(
                        Input::Press {
                            x: from[0],
                            y: from[1],
                        },
                        &mut log,
                    )?;
                    engine.input(Input::Hover { x: to[0], y: to[1] }, &mut log)?;
                    engine.input(Input::Tap { x: to[0], y: to[1] }, &mut log)?;
                }
                Act::Hold(held) => engine.skip.held = held,
                Act::SaveLoad => {
                    if let Ok(save) = engine.save() {
                        engine.load(save, &mut pictures)?;
                    }
                }
            }
        }
        if engine.frame >= FRAMES {
            let events = *events_at_end.get_or_insert(log.events);
            if log.events > events {
                return Ok(None);
            }
            engine.skip.held = false;
            let input = if engine.frame - FRAMES < 300 {
                Input::Cancel
            } else {
                Input::Confirm
            };
            if engine.frame % 10 == 0 {
                engine.input(input, &mut log)?;
            }
        }
        if debug {
            let state = format!(
                "menu {} file {} config {} extra {} backlog {} yes_no {} sweep {} skip {} auto {} choice {}",
                engine.menu.is_some(),
                engine.file.is_some(),
                engine.config.is_some(),
                engine.extra.is_some(),
                engine.backlog_screen.is_some(),
                engine.yes_no.is_some(),
                engine.dialog_sweep.is_some(),
                engine.skip.on,
                engine.auto.on,
                engine.choice().is_some(),
            );
            eprintln!("{}", engine.frame);
            if state != last_state {
                eprintln!("{} {state}", engine.frame);
                last_state = state;
            }
            let kept: std::collections::HashSet<_> = engine.textures().collect();
            if let Some(key) = pictures.keys.get(&TextureId(1_415_169_832)) {
                eprintln!(
                    "{} kept {} watched {key} kept {}",
                    engine.frame,
                    kept.len(),
                    kept.contains(&TextureId(1_415_169_832))
                );
            }
        }
        engine.step(&mut log, &mut pictures)?;
        engine.file_io(&mut store, &mut pictures)?;
        // The platform's part, as vita-app plays it without a font: each entry one line high, no keyboard text.
        if let Some(count) = engine.backlog_wanted().map(|entries| entries.len()) {
            let heights = vec![ENTRY_HEIGHT; count];
            let lines = vec![vec![[0.0, 0.0, 1.0, ENTRY_HEIGHT]]; heights.len()];
            let items = vec![Vec::new(); heights.len()];
            engine.show_backlog(&heights, &lines, &items);
        }
        if engine.text_wanted().is_some() {
            engine.give_text(None);
        }
        engine.audio.clear();
        engine.pages.clear();
    }
    Ok(match events_at_end {
        Some(events) if log.events == events && engine.end.is_none() => Some(Find::Stall),
        _ => None,
    })
}

/// `acts` cut down, chunk by chunk, to a shorter list that still finds the same kind.
fn shrink(
    exec: &Exec,
    archives: &Archives,
    label: Option<&str>,
    mut acts: Vec<(u64, Act)>,
    find: &Find,
) -> Vec<(u64, Act)> {
    let mut tries = 0;
    let mut chunk = acts.len() / 2;
    while chunk > 0 && tries < SHRINK_TRIES {
        let mut at = 0;
        while at < acts.len() && tries < SHRINK_TRIES {
            let mut cut = acts.clone();
            cut.drain(at..(at + chunk).min(cut.len()));
            tries += 1;
            let (found, _) = play(exec, archives, label, &cut, false);
            if found.is_some_and(|found| found.same_kind(find)) {
                acts = cut;
            } else {
                at += chunk;
            }
        }
        chunk /= 2;
    }
    acts
}

struct Found {
    run: u64,
    label: Option<String>,
    find: Find,
    /// The frame the cut-down list finds it at.
    at: u64,
    /// Of [`REPLAYS`] replays of the cut-down list, how many find it again.
    replayed: usize,
    acts: Vec<(u64, Act)>,
}

/// Run `run` of `seed`: its find, cut down and replayed, if any.
fn one_run(
    exec: &Exec,
    archives: &Archives,
    labels: &[&str],
    seed: u64,
    run: u64,
    debug: bool,
) -> Option<Found> {
    let mut rng =
        Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15)
            ^ (run + 1).wrapping_mul(0xff51_afd7_ed55_8ccd));
    rng.next();
    let label = (rng.below(4) != 0).then(|| {
        let index = usize::try_from(rng.below(labels.len() as u64)).unwrap_or(0);
        labels[index]
    });
    let mut acts = Vec::new();
    let mut frame = rng.below(GAP);
    while frame < FRAMES {
        acts.push((frame, rng.act()));
        frame += 1 + rng.below(GAP);
    }
    let (Some(find), at) = play(exec, archives, label, &acts, false) else {
        return None;
    };
    // A find with no press at all is the label's own, which the plain sweep counts.
    if play(exec, archives, label, &[], false).0.is_some() {
        return None;
    }
    if !matches!(find, Find::Stall) {
        acts.retain(|&(frame, _)| frame <= at);
    }
    let acts = shrink(exec, archives, label, acts, &find);
    let replays: Vec<_> = (0..REPLAYS)
        .map(|replay| play(exec, archives, label, &acts, replay == 0 && debug))
        .collect();
    let at = replays.first().map_or(0, |&(_, at)| at);
    let replayed = replays
        .iter()
        .filter(|(found, _)| found.as_ref().is_some_and(|found| found.same_kind(&find)))
        .count();
    Some(Found {
        run,
        label: label.map(str::to_owned),
        find,
        at,
        replayed,
        acts,
    })
}

pub fn run(data_dir: &Path, seed: &str, runs: &str, out: &Path) -> Result<(), String> {
    let seed: u64 = seed
        .parse()
        .map_err(|error| format!("seed {seed}: {error}"))?;
    let runs: u64 = runs
        .parse()
        .map_err(|error| format!("runs {runs}: {error}"))?;
    let started = Instant::now();
    let archives = Archives::open(data_dir)?;
    let exec =
        Exec::parse(&archives.read("data/system/exec.dat")?).map_err(|error| error.to_string())?;
    let labels = crate::script_sweep::named_labels(&exec);
    panic::set_hook(Box::new(|_| {}));
    let next = AtomicUsize::new(0);
    let found = Mutex::new(Vec::new());
    let workers = thread::available_parallelism().map_or(4, std::num::NonZero::get);
    // `PRESSES_DEBUG=<run>` prints that run's screens frame by frame on the first replay of its cut-down list.
    let debug: Option<u64> = std::env::var("PRESSES_DEBUG")
        .ok()
        .and_then(|run| run.parse().ok());
    thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let run = next.fetch_add(1, Ordering::Relaxed) as u64;
                    if run >= runs {
                        return;
                    }
                    let Some(one) =
                        one_run(&exec, &archives, &labels, seed, run, debug == Some(run))
                    else {
                        continue;
                    };
                    found
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .push(one);
                }
            });
        }
    });
    let _ = panic::take_hook();
    let mut found = found
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    found.sort_by(|a, b| (&a.find, a.run).cmp(&(&b.find, b.run)));
    let mut report = format!(
        "engine-sweep --presses seed {seed}: {runs} runs of {FRAMES} frames, {} finds, {} s\n",
        found.len(),
        started.elapsed().as_secs()
    );
    for one in &found {
        let _ = writeln!(
            report,
            "run {} from {} at frame {} ({} of {REPLAYS} replays) {}: {} presses left",
            one.run,
            one.label.as_deref().unwrap_or("title"),
            one.at,
            one.replayed,
            one.find,
            one.acts.len()
        );
        for (frame, act) in &one.acts {
            let _ = writeln!(report, "  {frame} {act:?}");
        }
    }
    std::fs::write(out, &report).map_err(|error| format!("{}: {error}", out.display()))?;
    print!("{}", report.lines().take(20).collect::<Vec<_>>().join("\n"));
    println!();
    Ok(())
}
