//! `tools read-marks-check [--all-ages] <data-dir> [<label>...]`: plays every label of the real script under the skip, each choice's
//! options in turn, to the label after it, and compares the read marks, the remembered picks and the labels of slots
//! saved on the way with the names the script itself gives its label (message 250). Labels, counts and message indices
//! only, never game text.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use engine::Engine;
use format::exec::Exec;
use saves::slot::{Memory, Slot, THUMB_HEIGHT, THUMB_WIDTH, Thumbnail};
use saves::system::Found;
use trace::{Arg, Event, Sink};

use crate::archives::Archives;
use crate::engine_sweep::{Measure, start};

pub const CAP_FRAMES: u64 = 60_000;
/// `MALIE_MOVIE`'s message.
const MOVIE: u32 = 240;
/// The labels before the story's first are the system scenario's, which play nothing alone.
const FIRST_STORY_LABEL: &str = "r_0_1_pro";
/// A label read whole and one left unread, before it in the script but for the first, which opens with a film the skip ends
/// only in read text.
const SKIPS: [(&str, &str); 3] = [
    ("r_0_1_pro", "r_1_1_c"),
    ("r_4_4_a", "r_1_1_c"),
    ("ma_11_11_d", "r_2_2_e"),
];
/// Frames a load gets to stand at its page.
const LOAD_FRAMES: u64 = 600;
const LABEL_RUNS: usize = 64;

/// The script's own word on where it is: each label it enters with the messages it shows there, in order.
#[derive(Default)]
pub struct Told {
    pub visits: Vec<(String, Vec<u32>)>,
    /// Each film: the visits entered before it and the last message shown before it.
    pub films: Vec<(usize, Option<u32>)>,
}

impl Told {
    /// The messages shown so far, in order.
    pub fn shown(&self) -> Vec<u32> {
        let visits = self.visits.iter().flat_map(|(_, messages)| messages);
        visits.copied().collect()
    }

    /// The messages around each film that plays between two pages of one label, with that label.
    fn films_between_pages(&self) -> Vec<(String, u32, u32)> {
        let between = |&(visits, before): &(usize, Option<u32>)| {
            let (label, messages) = self.visits.get(visits.checked_sub(1)?)?;
            let at = messages
                .iter()
                .position(|&message| Some(message) == before)?;
            Some((label.clone(), before?, *messages.get(at + 1)?))
        };
        self.films.iter().filter_map(between).collect()
    }

    /// Whether the script went from `label` on to another.
    pub fn crossed(&self, label: &str) -> bool {
        let entered = self.visits.iter().position(|(name, _)| name == label);
        entered.is_some_and(|at| at + 1 < self.visits.len())
    }

    pub fn entered(&self, label: &str) -> bool {
        self.visits.iter().any(|(name, _)| name == label)
    }
}

impl Sink for Told {
    fn event(&mut self, event: &Event<'_>) {
        match event {
            Event::Label { name } => self.visits.push(((*name).to_owned(), Vec::new())),
            Event::Native {
                name: "FrameLayer_SendMessage",
                args: [_, Arg::Int(MOVIE), ..],
            } => {
                let before = self.shown().last().copied();
                self.films.push((self.visits.len(), before));
            }
            Event::Msg { index, .. } => {
                if let Some((_, messages)) = self.visits.last_mut() {
                    messages.push(*index);
                }
            }
            _ => {}
        }
    }
}

#[derive(Default)]
pub struct Tally {
    runs: usize,
    messages: usize,
    marks: usize,
    picks: usize,
    slots: usize,
    loads: usize,
    /// Labels whose messages do not show in the order of their indices.
    unordered: BTreeSet<String>,
    pub faults: BTreeSet<String>,
    /// The films between two pages of a label, by the label and those pages' messages.
    films: BTreeSet<(String, u32, u32)>,
    /// Each choice, by its label and the message shown before it, with the places picks in it were filed at.
    places: BTreeMap<(String, Option<u32>), BTreeSet<u32>>,
}

impl Tally {
    fn add(&mut self, other: Self) {
        self.runs += other.runs;
        self.messages += other.messages;
        self.marks += other.marks;
        self.picks += other.picks;
        self.slots += other.slots;
        self.loads += other.loads;
        self.unordered.extend(other.unordered);
        self.faults.extend(other.faults);
        self.places.extend(other.places);
        self.films.extend(other.films);
    }
}

pub fn workers() -> usize {
    thread::available_parallelism().map_or(4, |count| count.get().min(6))
}

pub fn store() -> Memory {
    let blank = usize::from(THUMB_WIDTH) * usize::from(THUMB_HEIGHT) * 4;
    Memory {
        frame: Some(Thumbnail(vec![0; blank])),
        ..Memory::default()
    }
}

/// Loads the slot `walk` saved last and saves it again: both name one label.
fn check_load(
    exec: &Exec,
    engine: &mut Engine<'_>,
    store: &mut Memory,
    pictures: &mut Measure<'_>,
    label: &str,
    tally: &mut Tally,
) -> Result<(), String> {
    let (first, _) = saves::slot::load(store, Slot::save(1))?;
    engine.skip.held = false;
    engine.load_slot(store, Slot::save(1), pictures)?;
    let from = engine.frame;
    while engine.save().is_err() {
        if engine.frame > from + LOAD_FRAMES {
            return Err("a load never reached its page".into());
        }
        engine.step(&mut Told::default(), pictures)?;
    }
    engine.save_slot(store, Slot::save(2), String::new())?;
    let (again, _) = saves::slot::load(store, Slot::save(2))?;
    tally.loads += 1;
    if again.label != first.label {
        let name = |at: u32| exec.labels.get(at as usize).map(|label| &label.name);
        tally.faults.insert(format!(
            "{label}: a slot of {:?} names {:?} after its load",
            name(first.label),
            name(again.label)
        ));
    }
    Ok(())
}

/// The system file after a run of `label`: every mark on a page shown under its name, every pick under its choice's label.
fn check_system(
    engine: &mut Engine<'_>,
    store: &mut Memory,
    told: &Told,
    picked_at: Vec<(String, Option<u32>)>,
    label: &str,
    tally: &mut Tally,
) -> Result<(), String> {
    let mut shown: BTreeMap<&str, BTreeSet<u32>> = BTreeMap::new();
    for (name, messages) in &told.visits {
        tally.messages += messages.len();
        if messages.is_empty() {
            continue;
        }
        if !messages.is_sorted() {
            tally.unordered.insert(name.clone());
        }
        shown.entry(name).or_default().extend(messages);
    }
    engine.store_system(store)?;
    let Found::Read(system) = saves::system::load(store)? else {
        return Err("no system file".into());
    };
    for (name, mark) in &system.read {
        tally.marks += 1;
        // The version played instead of a cut's own `h` label ends in the pages both ways show, at the end of a label the
        // script did not enter that way. They count there both ways.
        if name.ends_with("#shared") && shown.values().any(|messages| messages.contains(mark)) {
            continue;
        }
        let plain = name.split('#').next().unwrap_or(name);
        if !shown
            .get(plain)
            .is_some_and(|messages| messages.contains(mark))
        {
            tally.faults.insert(format!(
                "{label}: {name} marked to {mark}, never shown there"
            ));
        }
    }
    let last = shown.get(label).and_then(BTreeSet::last);
    let own = |name: &str| name.split('#').next() == Some(label);
    let marked = system.read.iter().filter(|(name, _)| own(name));
    let marked = marked.map(|(_, mark)| mark).max();
    if told.crossed(label) && marked != last {
        tally
            .faults
            .insert(format!("{label}: shown to {last:?}, marked to {marked:?}"));
    }
    if system.picked.len() != picked_at.len() {
        tally.faults.insert(format!(
            "{label}: {} picks kept of {}",
            system.picked.len(),
            picked_at.len()
        ));
    }
    for ((name, offset, _), place) in system.picked.iter().zip(picked_at) {
        tally.picks += 1;
        if *name != place.0 {
            tally.faults.insert(format!(
                "{label}: a pick under {name}, chosen in {}",
                place.0
            ));
        }
        tally.places.entry(place).or_default().insert(*offset);
    }
    Ok(())
}

/// One run of `label`: what it told, and each choice it met past `picks` with its enabled options.
fn walk(
    exec: &Exec,
    archives: &Archives,
    label: &str,
    picks: &[u32],
    tally: &mut Tally,
) -> Result<Vec<Vec<u32>>, String> {
    let mut engine = start(exec, archives, label, true)?;
    let mut pictures = Measure::new(archives);
    let mut store = store();
    let mut told = Told::default();
    let mut choices = Vec::new();
    let mut picked_at = Vec::new();
    let mut saved = false;
    while engine.frame < CAP_FRAMES && engine.end.is_none() && !told.crossed(label) {
        let entered = told.entered(label);
        let here = told.visits.last().map(|(name, _)| name.clone());
        let choice = engine.choice().map(<[u32]>::to_vec);
        if entered
            && (!saved || choice.is_some())
            && let Ok(save) = engine.save()
            && !save.page.is_empty()
        {
            saved = true;
            tally.slots += 1;
            engine.save_slot(&mut store, Slot::save(1), String::new())?;
            let (head, _) = saves::slot::load(&store, Slot::save(1))?;
            let name = exec
                .labels
                .get(head.label as usize)
                .map(|label| label.name.clone());
            if name != here {
                tally.faults.insert(format!(
                    "{label}: a slot names {name:?}, the script {here:?}"
                ));
            }
        }
        if let Some(enabled) = choice {
            let first = enabled.first().copied().unwrap_or(0);
            let pick = picks.get(choices.len()).copied().unwrap_or(first);
            choices.push(enabled);
            let last = told.visits.iter().rev().find_map(|(_, shown)| shown.last());
            picked_at.push((here.unwrap_or_default(), last.copied()));
            engine.answer(pick, &mut told)?;
        }
        engine.skip.held = saved;
        if entered && !saved && engine.frame.is_multiple_of(4) {
            engine.input(engine::Input::Confirm, &mut told)?;
        }
        engine.step(&mut told, &mut pictures)?;
        engine.file_io(&mut store, &mut pictures);
        engine.audio.clear();
        engine.pages.clear();
    }
    tally.runs += 1;
    tally.films.extend(told.films_between_pages());
    check_system(&mut engine, &mut store, &told, picked_at, label, tally)?;
    if saved {
        check_load(exec, &mut engine, &mut store, &mut pictures, label, tally)?;
    }
    Ok(choices)
}

/// Frames a read-only skip gets, past any label's opening transitions.
const SKIP_FRAMES: u64 = 1_500;

/// Reads `read` whole, then starts it and `unread`, a label before it in the script, each with that system file and the
/// skip held in `SkipMode` `readonly`, at both speeds, and in `auto` with no key: the skip passes pages and `auto` asks in
/// `read` alone.
fn check_skip(
    exec: &Exec,
    archives: &Archives,
    read: &str,
    unread: &str,
    tally: &mut Tally,
) -> Result<(), String> {
    let mut store = store();
    let mut engine = start(exec, archives, read, true)?;
    let mut pictures = Measure::new(archives);
    let mut told = Told::default();
    while engine.frame < CAP_FRAMES && !told.crossed(read) {
        if let Some(first) = engine.choice().and_then(|enabled| enabled.first().copied()) {
            engine.answer(first, &mut told)?;
        }
        engine.skip.held = told.entered(read);
        engine.step(&mut told, &mut pictures)?;
        engine.audio.clear();
        engine.pages.clear();
    }
    engine.store_system(&mut store)?;
    let Found::Read(mut system) = saves::system::load(&mut store)? else {
        return Err("no system file".into());
    };
    // The run's globals would open the title; the marks alone are asked of here.
    system.globals.clear();
    saves::system::store(&mut store, &system)?;
    for (label, passes) in [(read, true), (unread, false)] {
        for (mode, high) in [
            ("readonly", "FALSE"),
            ("readonly", "TRUE"),
            ("auto", "FALSE"),
        ] {
            let mut engine = start(exec, archives, label, false)?;
            engine.load_system(&mut store)?;
            engine.set_config("SkipMode", mode.to_owned());
            engine.set_config("SkipSpeedHigh", high.to_owned());
            engine.set_config("EnableReadColor", "TRUE".to_owned());
            let mut told = Told::default();
            let mut passed = 0;
            let mut past_prologue = false;
            let mut coloured = false;
            while engine.frame < SKIP_FRAMES && engine.yes_no.is_none() && engine.choice().is_none()
            {
                engine.skip.held = mode == "readonly" && told.entered(label);
                engine.step(&mut told, &mut pictures)?;
                // `auto` asks only once the prologue has set `g_pro`, which at the boot would open the title.
                if !past_prologue && told.entered("main@title") {
                    engine.load_global(&crate::global_save::bytes(true))?;
                    past_prologue = true;
                }
                engine.audio.clear();
                passed += engine.pages.len();
                engine.pages.clear();
                coloured |=
                    !engine.page.is_empty() && engine.text_colour() == engine::config::READ_COLOUR;
            }
            let asked = engine.yes_no.is_some();
            let right = if mode == "auto" {
                asked == passes
            } else {
                (passed > 0) == passes && coloured == passes
            };
            println!(
                "skip {label} read {passes} {mode} high {high}: {passed} pages passed, asked {asked}, read colour {coloured}"
            );
            if !right {
                tally.faults.insert(format!("{label}: read {passes}, {mode} skip, high {high}: {passed} pages passed, asked {asked}, read colour {coloured}"));
            }
        }
    }
    Ok(())
}

fn check(exec: &Exec, archives: &Archives, label: &str) -> Tally {
    let mut tally = Tally::default();
    let mut queue = vec![Vec::new()];
    while let Some(picks) = queue.pop() {
        if tally.runs >= LABEL_RUNS {
            break;
        }
        match walk(exec, archives, label, &picks, &mut tally) {
            Ok(choices) => {
                let mut firsts = picks.clone();
                for enabled in choices.iter().skip(picks.len()) {
                    for &other in enabled.iter().skip(1) {
                        queue.push([firsts.as_slice(), &[other]].concat());
                    }
                    firsts.push(enabled.first().copied().unwrap_or(0));
                }
            }
            Err(error) => {
                tally.faults.insert(format!("{label}: {error}"));
                break;
            }
        }
    }
    match crate::story_guards::stops_in_read_text(exec, archives, label) {
        Ok(stop) => tally.faults.extend(stop),
        Err(error) => {
            tally.faults.insert(format!("{label}: {error}"));
        }
    }
    tally
}

/// # Errors
/// When the data cannot be read or a mark, a pick or a slot goes under another name than the script's label.
pub fn run(data_dir: &Path, only: &[String], all_ages: bool) -> Result<(), String> {
    let archives = Archives::open(data_dir)?;
    let mut exec = archives.script()?;
    if all_ages {
        exec = crate::all_ages::reversed(&exec)?;
    }
    let labels: Vec<&str> = install::walk::named_labels(&exec)
        .into_iter()
        .skip_while(|label| *label != FIRST_STORY_LABEL)
        .filter(|label| only.is_empty() || only.iter().any(|name| name == label))
        .collect();
    let next = AtomicUsize::new(0);
    let all = Mutex::new(Tally::default());
    thread::scope(|scope| {
        for _ in 0..workers() {
            scope.spawn(|| {
                while let Some(label) = labels.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let tally = check(&exec, &archives, label);
                    all.lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .add(tally);
                }
            });
        }
    });
    let mut all = all
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if only.is_empty() {
        for (read, unread) in SKIPS {
            check_skip(&exec, &archives, read, unread, &mut all)?;
        }
        let choices = all.places.keys().map(|(label, _)| label.clone()).collect();
        let found = crate::story_guards::check(&exec, &archives, &choices, &all.films, all_ages)?;
        all.faults.extend(found);
    }
    for ((label, message), places) in &all.places {
        if places.len() > 1 {
            all.faults.insert(format!(
                "{label}: the choice after message {message:?} files its picks at {} places",
                places.len()
            ));
        }
    }
    println!(
        "{} labels, {} runs, {} messages, {} marks, {} picks, {} slots, {} loads; {} labels show messages out of order, {} faults",
        labels.len(),
        all.runs,
        all.messages,
        all.marks,
        all.picks,
        all.slots,
        all.loads,
        all.unordered.len(),
        all.faults.len()
    );
    for name in &all.unordered {
        println!("out of order: {name}");
    }
    for fault in &all.faults {
        println!("fault: {fault}");
    }
    if all.faults.is_empty() {
        Ok(())
    } else {
        Err(format!("{} faults", all.faults.len()))
    }
}
