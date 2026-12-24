//! `tools engine-sweep --presses <data-dir> <seed> <runs> <out.txt>`: runs marie's engine headless from random labels
//! and from the title under a seeded stream of the Vita's inputs, and counts what goes wrong: panics (debug assertions
//! among them, the step's check of a drawn texture [`Engine::textures`] does not hold too), `Err`s, and a stall that
//! Cancel, Forward and Confirm presses do not end. Each find is cut down to its shortest input list. Labels, kinds, counts and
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
use scene::text::BacklogItem;

use crate::archives::Archives;
use crate::engine_sweep::{Log, Measure, start};

/// Frames of presses a run takes.
const FRAMES: u64 = 3_000;
/// The most frames between two presses.
const GAP: u64 = 8;
/// Frames of Cancel, Forward and Confirm after the presses in which a script event must come, or the run stalled.
const RECOVER: u64 = 1_800;
/// Runs of the engine one find's cutting down may take.
const SHRINK_TRIES: usize = 2_000;
/// Replays of a cut-down list, to tell a find that always comes back from one that does not.
const REPLAYS: usize = 4;
/// The height in SVG px each backlog line is laid out at.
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
    /// A tap at the centre of one of the open screen's places ([`Engine::tap_targets`]), picked by this number.
    Aim(u32),
    /// The presses after this one wait, at most [`AWAIT`] frames, until the story reaches the moment, Confirm and
    /// Forward driving it there, so they land on a choice's fade in, its pick and the auto save the pick leaves.
    Await(Moment),
    /// A press and its tap at the centre of the open screen's place of this id, the presses after it held back until the
    /// place shows, at most [`AWAIT`] frames: nothing when it never does.
    AimAt(&'static str),
    /// Only the press at the centre of the place of this id, its lift left to a later tap: a held slider.
    PressAt(&'static str),
}

/// A route's step: an act, after at most this many frames' wait.
type Step = (Act, u64);

/// Routes a run may open with, each to a place no random stream reaches often, a hide put among its steps.
const ROUTES: [(&str, &[Step]); 6] = [
    (
        "config closed under the preview's sound, reopened",
        &[
            (Act::Await(Moment::TitleReady), 0),
            (Act::AimAt("config_btn"), 4),
            (Act::AimAt("tab_sound_opt"), 40),
            (Act::AimAt("playmovie_chk"), 20),
            (Act::Input(Input::Cancel), 30),
            (Act::AimAt("config_btn"), 20),
            (Act::AimAt("tab_sound_opt"), 40),
            (Act::AimAt("playmovie_chk"), 20),
        ],
    ),
    (
        "a track set aside twice",
        &[
            (Act::Await(Moment::TitleReady), 0),
            (Act::AimAt("extra_btn"), 4),
            (Act::AimAt("tab_music_opt"), 40),
            (Act::AimAt("row0"), 30),
            (Act::AimAt("stop_btn"), 30),
            (Act::AimAt("row1"), 10),
            (Act::AimAt("stop_btn"), 30),
            (Act::AimAt("stop_btn"), 10),
            (Act::AimAt("row2"), 10),
            (Act::AimAt("close_btn"), 10),
        ],
    ),
    (
        "config over the title in its crossfade",
        &[
            (Act::AimAt("config_btn"), 90),
            (Act::Input(Input::Cancel), 30),
            (Act::AimAt("config_btn"), 10),
        ],
    ),
    (
        "a slider held through a tab's change",
        &[
            (Act::Await(Moment::TitleReady), 0),
            (Act::AimAt("config_btn"), 4),
            (Act::AimAt("tab_sound_opt"), 40),
            (Act::PressAt("bgm_vol"), 20),
            (Act::Input(Input::Hover { x: 700.0, y: 300.0 }), 4),
            (Act::AimAt("tab_voice_opt"), 4),
            (Act::Input(Input::Hover { x: 300.0, y: 300.0 }), 10),
            (Act::Input(Input::Tap { x: 300.0, y: 300.0 }), 10),
        ],
    ),
    (
        "a load right after a pick",
        &[
            (Act::Await(Moment::Picked), 0),
            (Act::Await(Moment::Menu), 3),
            (Act::AimAt("load_btn"), 20),
            (Act::Input(Input::Confirm), 30),
        ],
    ),
    (
        "the title right after a pick",
        &[
            (Act::Await(Moment::Picked), 0),
            (Act::Await(Moment::Menu), 3),
            (Act::AimAt("title_btn"), 20),
            (Act::Input(Input::Confirm), 20),
            (Act::Input(Input::Confirm), 20),
        ],
    ),
];

/// Whether a route starts where a choice comes, else at the title.
const fn route_at_choice(steps: &[Step]) -> bool {
    matches!(steps.first(), Some((Act::Await(Moment::Picked), _)))
}

/// A moment of the story the presses aim at.
#[derive(Clone, Copy, Debug)]
enum Moment {
    /// A choice is shown: its options load and fade in.
    Choice,
    /// A choice was shown and is gone: its pick was taken and its auto save may still be pending.
    Picked,
    /// The title takes input: its fade in has ended.
    TitleReady,
    /// The menu is open, Menu pressed to open it.
    Menu,
}

/// Frames an [`Act::Await`] holds the presses after it back at most.
const AWAIT: u64 = 1_500;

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
        match self.below(26) {
            24 | 25 => Act::Aim(u32::try_from(self.below(1 << 16)).unwrap_or(0)),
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

/// Per screen and place, how often an aimed tap hit it: every place an aim saw, so a place never hit counts 0.
type Pressed = std::collections::BTreeMap<(&'static str, String), u64>;

/// The text the Vita's keyboard gives back when a screen asks for it: none, or a short name.
const KEYBOARD: [Option<&str>; 2] = [None, Some("ab")];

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
                "stall: no script event in {RECOVER} frames of Cancel, Forward and Confirm"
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
    let text = |path| {
        archives
            .read(path)
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
    };
    engine.run.gallery = engine::extra::Gallery::new(
        &text(engine::extra::CG_LIST)?,
        &text(engine::extra::MOVIE_LIST)?,
    );
    engine.run.gallery.music = engine::extra_music::tracks(&text(engine::extra::MUSIC_LIST)?);
    engine.run.gallery.scenes = engine::extra::scenes(&text(engine::extra::SCENE_LIST)?);
    engine.run.gallery.stories = engine::extra::stories(&text(engine::extra::STORY_LIST)?);
    if label.is_some() {
        return Ok(engine);
    }
    // The title's runs open on a system file with everything seen, so Extra's every tab, tile and viewer is there.
    engine.run.jump = None;
    engine.load_global(&crate::global_save::bytes(true))?;
    let names: Vec<String> = engine
        .run
        .gallery
        .cgs
        .iter()
        .flatten()
        .chain(&engine.run.gallery.movies)
        .cloned()
        .collect();
    for name in &names {
        engine.mark_gallery_seen(name);
    }
    Ok(engine)
}

/// Taps the centre of the open screen's place `pick` picks, counting the screen's places in `pressed`.
fn aim(
    engine: &mut Engine,
    pick: u32,
    log: &mut Log,
    pressed: Option<&mut Pressed>,
) -> Result<(), String> {
    let (screen, targets) = engine.tap_targets();
    let picked = usize::try_from(pick).unwrap_or(0) % targets.len().max(1);
    if let Some(pressed) = pressed {
        for (at, (id, _)) in targets.iter().enumerate() {
            *pressed.entry((screen, id.clone())).or_default() += u64::from(at == picked);
        }
        if targets.is_empty() {
            *pressed.entry((screen, String::new())).or_default() += 1;
        }
    }
    let Some((_, [left, top, right, bottom])) = targets.get(picked) else {
        return Ok(());
    };
    let [x, y] = [f32::midpoint(*left, *right), f32::midpoint(*top, *bottom)];
    engine.input(Input::Press { x, y }, log)?;
    engine.input(Input::Tap { x, y }, log)
}

/// Presses, and with `tap` taps, the centre of the open screen's place `id`, counting whether it was there.
fn aim_at(
    engine: &mut Engine,
    id: &'static str,
    tap: bool,
    log: &mut Log,
    pressed: Option<&mut Pressed>,
) -> Result<(), String> {
    let (screen, targets) = engine.tap_targets();
    let place = targets
        .iter()
        .find(|(target, _)| target == id)
        .map(|&(_, rect)| rect);
    if let Some(pressed) = pressed {
        let outcome = if place.is_some() { "found" } else { "absent" };
        *pressed
            .entry(("route", format!("{screen} {id} {outcome}")))
            .or_default() += 1;
    }
    let Some([left, top, right, bottom]) = place else {
        return Ok(());
    };
    let [x, y] = [f32::midpoint(left, right), f32::midpoint(top, bottom)];
    engine.input(Input::Press { x, y }, log)?;
    if tap {
        engine.input(Input::Tap { x, y }, log)?;
    }
    Ok(())
}

/// Plays one act of the stream into `engine`.
fn do_act(
    engine: &mut Engine,
    act: Act,
    log: &mut Log,
    pictures: &mut Measure,
    pressed: Option<&mut Pressed>,
) -> Result<(), String> {
    match act {
        Act::Input(input) => engine.input(input, log)?,
        Act::Flick(from, to) => {
            engine.input(
                Input::Press {
                    x: from[0],
                    y: from[1],
                },
                log,
            )?;
            engine.input(Input::Hover { x: to[0], y: to[1] }, log)?;
            engine.input(Input::Tap { x: to[0], y: to[1] }, log)?;
        }
        Act::Hold(held) => engine.skip.held = held,
        Act::SaveLoad => {
            if let Ok(save) = engine.save() {
                engine.load(save, pictures)?;
            }
        }
        Act::Aim(pick) => aim(engine, pick, log, pressed)?,
        Act::AimAt(id) => aim_at(engine, id, true, log, pressed)?,
        Act::PressAt(id) => {
            aim_at(engine, id, false, log, pressed)?;
        }
        Act::Await(_) => {}
    }
    Ok(())
}

/// What `acts` find, and the frame the run ended at.
fn play(
    exec: &Exec,
    archives: &Archives,
    label: Option<&str>,
    acts: &[(u64, Act)],
    debug: bool,
    pressed: Option<&mut Pressed>,
) -> (Option<Find>, u64) {
    let mut frame = 0;
    let result = panic::catch_unwind(AssertUnwindSafe(|| {
        play_acts(exec, archives, label, acts, &mut frame, debug, pressed)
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
    mut pressed: Option<&mut Pressed>,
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
    // Frames the acts' own frames lag the engine's by, as awaits held them back.
    let mut held_back = 0;
    let mut awaiting = Awaiting::default();
    while engine.frame < end && engine.end.is_none() {
        *frame = engine.frame;
        while let Some(&&(frame, act)) = next.peek() {
            if frame + held_back > engine.frame {
                break;
            }
            if let Act::Await(moment) = act
                && !awaiting.ended(&mut engine, moment, &mut log, pressed.as_deref_mut())?
            {
                held_back += 1;
                break;
            }
            if let Act::AimAt(id) | Act::PressAt(id) = act
                && awaiting.frames < AWAIT
                && !engine
                    .tap_targets()
                    .1
                    .iter()
                    .any(|(target, _)| target == id)
            {
                awaiting.frames += 1;
                held_back += 1;
                break;
            }
            if let Act::AimAt(_) | Act::PressAt(_) = act {
                awaiting = Awaiting::default();
            }
            next.next();
            do_act(
                &mut engine,
                act,
                &mut log,
                &mut pictures,
                pressed.as_deref_mut(),
            )?;
        }
        if engine.frame >= FRAMES {
            let events = *events_at_end.get_or_insert(log.events);
            if log.events > events {
                return Ok(None);
            }
            engine.skip.held = false;
            // A shown choice with no focus takes no Confirm: Forward focuses its first option, as a player's Down.
            let input = if engine.frame - FRAMES < 300 {
                Input::Cancel
            } else if engine.frame % 20 == 0 {
                Input::Forward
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
        }
        engine.step(&mut log, &mut pictures)?;
        engine.file_io(&mut store, &mut pictures)?;
        show_backlog(&mut engine);
        if engine.text_wanted().is_some() {
            let text = KEYBOARD[usize::from(engine.frame % 2 == 1)];
            engine.give_text(text.map(str::to_owned));
        }
        engine.audio.clear();
        engine.pages.clear();
    }
    Ok(match events_at_end {
        Some(events) if log.events == events && engine.end.is_none() => Some(Find::Stall),
        _ => None,
    })
}

/// One [`Act::Await`]'s wait: its frames so far, and whether a choice showed during it.
#[derive(Default)]
struct Awaiting {
    frames: u64,
    choice_seen: bool,
}

impl Awaiting {
    /// Whether the wait ended, as `moment` holds or the wait ran out, counting which in `pressed`: then the next await
    /// starts afresh. Otherwise this frame's drive toward it: Confirm through pages, Forward and Confirm on a choice.
    fn ended(
        &mut self,
        engine: &mut Engine,
        moment: Moment,
        log: &mut Log,
        pressed: Option<&mut Pressed>,
    ) -> Result<bool, String> {
        let choice = engine.choice().is_some();
        self.choice_seen |= choice;
        let holds = match moment {
            Moment::Choice => choice,
            Moment::Picked => self.choice_seen && !choice,
            Moment::TitleReady => engine
                .title
                .as_ref()
                .is_some_and(|title| title.ready(engine::frame_time(engine.frame))),
            Moment::Menu => engine.menu.is_some(),
        };
        if holds || self.frames >= AWAIT {
            *self = Self::default();
            if let Some(pressed) = pressed {
                let outcome = if holds { "reached" } else { "timed out" };
                *pressed
                    .entry(("await", format!("{moment:?} {outcome}")))
                    .or_default() += 1;
            }
            return Ok(true);
        }
        self.frames += 1;
        match moment {
            Moment::TitleReady => return Ok(false),
            Moment::Menu => {
                if self.frames % 30 == 0 {
                    engine.input(Input::Menu, log)?;
                }
                return Ok(false);
            }
            Moment::Choice | Moment::Picked => {}
        }
        if self.frames % 10 == 0 {
            let input = if choice && self.frames % 20 == 0 {
                Input::Forward
            } else {
                Input::Confirm
            };
            engine.input(input, log)?;
        }
        Ok(false)
    }
}

/// The platform's part, as vita-app plays it without a font: a line a voice in each entry (one with none), so a tap
/// replays each voice.
fn show_backlog(engine: &mut Engine) {
    let Some(voices) = engine
        .backlog_wanted()
        .map(|entries| entries.map(|entry| entry.voices.len()).collect::<Vec<_>>())
    else {
        return;
    };
    let lines: Vec<Vec<[f32; 4]>> = voices.iter().map(|&count| entry_lines(count)).collect();
    let heights: Vec<f32> = lines
        .iter()
        .map(|lines| lines.last().map_or(ENTRY_HEIGHT, |line| line[3]))
        .collect();
    let items: Vec<Vec<BacklogItem>> = voices.iter().map(|&count| entry_items(count)).collect();
    engine.show_backlog(&heights, &lines, &items);
}

/// An entry's lines, one [`ENTRY_HEIGHT`] high for each of its `voices` (one when it has none).
fn entry_lines(voices: usize) -> Vec<[f32; 4]> {
    let mut top = 0.0;
    (0..voices.max(1))
        .map(|_| {
            let line = [0.0, top, 1_000.0, top + ENTRY_HEIGHT];
            top += ENTRY_HEIGHT;
            line
        })
        .collect()
}

/// An entry's items: a voice on each of its lines, or one item with no voice.
fn entry_items(voices: usize) -> Vec<BacklogItem> {
    if voices == 0 {
        return vec![BacklogItem {
            lines: [0, 0],
            voice: None,
        }];
    }
    (0..voices)
        .map(|voice| BacklogItem {
            lines: [voice, voice],
            voice: Some(voice),
        })
        .collect()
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
            let (found, _) = play(exec, archives, label, &cut, false, None);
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

/// Where runs start: every named label, and those that reach a choice ([`reaching_a_choice`]).
struct Starts<'a> {
    labels: Vec<&'a str>,
    choice: Vec<&'a str>,
}

/// Run `run` of `seed`: its find, cut down and replayed, if any.
fn one_run(
    exec: &Exec,
    archives: &Archives,
    starts: &Starts<'_>,
    seed: u64,
    run: u64,
    debug: bool,
    pressed: &mut Pressed,
) -> Option<Found> {
    let mut rng =
        Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15)
            ^ (run + 1).wrapping_mul(0xff51_afd7_ed55_8ccd));
    rng.next();
    // A third of the runs open with a route.
    let route = (rng.below(3) == 0)
        .then(|| ROUTES[usize::try_from(rng.below(ROUTES.len() as u64)).unwrap_or(0)]);
    if let Some((name, steps)) = route {
        let at_choice = route_at_choice(steps);
        if at_choice && starts.choice.is_empty() {
            return None;
        }
        let label = at_choice.then(|| {
            let index = usize::try_from(rng.below(starts.choice.len() as u64)).unwrap_or(0);
            starts.choice[index]
        });
        let mut acts = Vec::new();
        let mut frame = 0;
        let hide = rng.below(steps.len() as u64 + 1);
        for (at, &(act, wait)) in steps.iter().enumerate() {
            if hide == at as u64 {
                acts.push((frame, Act::Input(Input::Hide)));
            }
            frame += 1 + rng.below(wait.max(1));
            acts.push((frame, act));
        }
        while frame < FRAMES {
            frame += 1 + rng.below(GAP);
            acts.push((frame, rng.act()));
        }
        *pressed.entry(("route", name.to_owned())).or_default() += 1;
        return found_in(exec, archives, label, acts, run, debug, pressed);
    }
    // Half the runs start where a choice comes and hold their presses at one moment of it, in their first third.
    let moment = (rng.below(2) == 0 && !starts.choice.is_empty()).then(|| {
        if rng.below(2) == 0 {
            Moment::Choice
        } else {
            Moment::Picked
        }
    });
    let label = if moment.is_some() {
        let index = usize::try_from(rng.below(starts.choice.len() as u64)).unwrap_or(0);
        Some(starts.choice[index])
    } else {
        (rng.below(4) != 0).then(|| {
            let index = usize::try_from(rng.below(starts.labels.len() as u64)).unwrap_or(0);
            starts.labels[index]
        })
    };
    let mut acts = Vec::new();
    let mut frame = rng.below(GAP);
    while frame < FRAMES {
        acts.push((frame, rng.act()));
        frame += 1 + rng.below(GAP);
    }
    if let Some(moment) = moment
        && !acts.is_empty()
    {
        let at = usize::try_from(rng.below(acts.len() as u64 / 3 + 1)).unwrap_or(0);
        acts.insert(at, (acts[at].0, Act::Await(moment)));
    }
    found_in(exec, archives, label, acts, run, debug, pressed)
}

/// What `acts` find from `label`, cut down and replayed, if anything.
fn found_in(
    exec: &Exec,
    archives: &Archives,
    label: Option<&str>,
    mut acts: Vec<(u64, Act)>,
    run: u64,
    debug: bool,
    pressed: &mut Pressed,
) -> Option<Found> {
    let (Some(find), at) = play(exec, archives, label, &acts, false, Some(pressed)) else {
        return None;
    };
    // A find with no press at all is the label's own, which the plain sweep counts.
    if play(exec, archives, label, &[], false, None).0.is_some() {
        return None;
    }
    if !matches!(find, Find::Stall) {
        acts.retain(|&(frame, _)| frame <= at);
    }
    let acts = shrink(exec, archives, label, acts, &find);
    let replays: Vec<_> = (0..REPLAYS)
        .map(|replay| play(exec, archives, label, &acts, replay == 0 && debug, None))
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

/// The labels whose story, Confirm driving it, shows a choice within [`AWAIT`] frames.
fn reaching_a_choice<'a>(
    exec: &Exec,
    archives: &Archives,
    labels: &[&'a str],
    workers: usize,
) -> Vec<&'a str> {
    let next = AtomicUsize::new(0);
    let reached = Mutex::new(Vec::new());
    thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                while let Some(&label) = labels.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let mut pressed = Pressed::new();
                    let acts = [(0, Act::Await(Moment::Choice))];
                    play(
                        exec,
                        archives,
                        Some(label),
                        &acts,
                        false,
                        Some(&mut pressed),
                    );
                    if pressed.contains_key(&("await", "Choice reached".to_owned())) {
                        reached
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .push(label);
                    }
                }
            });
        }
    });
    let mut reached = reached
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    reached.sort_unstable();
    reached
}

fn merge(all: &Mutex<Pressed>, mine: Pressed) {
    let mut all = all
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    for (key, count) in mine {
        *all.entry(key).or_default() += count;
    }
}

/// The aimed taps' counts, a line a place.
fn write_pressed(report: &mut String, pressed: &Pressed) {
    let never = pressed.values().filter(|&&count| count == 0).count();
    let mut screens: Vec<_> = pressed.keys().map(|(screen, _)| *screen).collect();
    screens.dedup();
    let _ = writeln!(
        report,
        "aimed taps: {} places on {} screens, {never} never hit",
        pressed.len(),
        screens.len()
    );
    for ((screen, id), count) in pressed {
        let id = if id.is_empty() { "(no places)" } else { id };
        let _ = writeln!(report, "  aimed {screen} {id} {count}");
    }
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
    let exec = archives.script()?;
    let labels = crate::script_sweep::named_labels(&exec);
    panic::set_hook(Box::new(|_| {}));
    let workers = thread::available_parallelism().map_or(4, std::num::NonZero::get);
    let choice = reaching_a_choice(&exec, &archives, &labels, workers);
    let starts = Starts { labels, choice };
    let next = AtomicUsize::new(0);
    let found = Mutex::new(Vec::new());
    let pressed = Mutex::new(Pressed::new());
    // `PRESSES_DEBUG=<run>` prints that run's screens frame by frame on the first replay of its cut-down list.
    let debug: Option<u64> = std::env::var("PRESSES_DEBUG")
        .ok()
        .and_then(|run| run.parse().ok());
    thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                let mut mine = Pressed::new();
                loop {
                    let run = next.fetch_add(1, Ordering::Relaxed) as u64;
                    if run >= runs {
                        merge(&pressed, mine);
                        return;
                    }
                    let Some(one) = one_run(
                        &exec,
                        &archives,
                        &starts,
                        seed,
                        run,
                        debug == Some(run),
                        &mut mine,
                    ) else {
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
        "engine-sweep --presses seed {seed}: {runs} runs of {FRAMES} frames, {} finds, {} s; {} labels reach a choice\n",
        found.len(),
        started.elapsed().as_secs(),
        starts.choice.len()
    );
    let pressed = pressed
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    write_pressed(&mut report, &pressed);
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
