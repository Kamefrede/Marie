//! Guards on the real script for rules the engine's own tests prove on made-up ones: the mark on a picked option, the
//! auto save at a choice, `SkipMode` `auto`'s Yes and F8 over text read in part, a film passed by the page after it, and
//! Extra's scene tiles. `read_marks` runs them. Labels, counts and message indices only.

use std::collections::BTreeSet;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use engine::{Engine, Input, Mode, Pad, extra, menu};
use format::exec::Exec;
use saves::slot::{Kind, Memory, Slot};
use saves::system::{Found, System};

use crate::archives::Archives;
use crate::engine_sweep::{Measure, start};
use crate::read_marks::{CAP_FRAMES, Told, store, workers};

/// A label late in the script, read whole before every guard: a mark filed under a name other labels share would count
/// their unread pages as read.
const READ_ELSEWHERE: &str = "ma_11_11_d";
/// A film's length here, and the frames a passed one stays far under.
const FILM: scene::Micros = 3_000_000;
const FILM_FRAMES: u64 = 90;
const PASSED_FRAMES: u64 = 45;
/// Frames a stopped skip gets to go on wrongly.
const STILL_FRAMES: u64 = 60;
/// The fewest pages before a choice for a skip to stop halfway.
const HALVED: usize = 4;
/// The PC's F8.
const F8: Input = Input::Shortcut(menu::Command::Skip);

/// A play from a label's start: the engine, what the script told and the store it saves to.
struct Play<'a> {
    engine: Engine<'a>,
    told: Told,
    store: Memory,
    pictures: Measure<'a>,
    label: &'a str,
    asks: bool,
}

impl<'a> Play<'a> {
    /// `label` from its start under `mode`, with `read`'s marks and picks.
    fn new(
        exec: &'a Exec,
        archives: &'a Archives,
        label: &'a str,
        mode: &str,
        read: &System,
    ) -> Result<Self, String> {
        let mut store = store();
        let mut system = read.clone();
        // The run's globals would open the title.
        system.globals.clear();
        saves::system::store(&mut store, &system)?;
        let mut engine = start(exec, archives, label, false)?;
        engine.load_system(&mut store)?;
        engine.run.mode = Mode::Play;
        engine.pad = Pad::Pc;
        engine.set_config("SkipMode", mode.to_owned());
        engine.set_config("SkipSpeedHigh", "TRUE".to_owned());
        engine.set_config("EnableReadColor", "TRUE".to_owned());
        engine.set_config("AutoSave", "TRUE".to_owned());
        let mut pictures = Measure::new(archives);
        pictures.film = FILM;
        Ok(Self {
            engine,
            told: Told::default(),
            store,
            pictures,
            label,
            asks: mode == "auto",
        })
    }

    fn step(&mut self) -> Result<(), String> {
        self.engine.step(&mut self.told, &mut self.pictures)?;
        self.engine.file_io(&mut self.store, &mut self.pictures);
        self.engine.wants_thumbnail = false;
        self.engine.audio.clear();
        self.engine.pages.clear();
        // `auto` asks only once the prologue has set `g_pro`, which at the boot would open the title.
        if self.asks && self.told.entered("main@title") {
            self.engine.load_global(&crate::global_save::bytes(true))?;
            self.asks = false;
        }
        Ok(())
    }

    /// Steps until `done`; false when the label or the frames ran out first.
    fn until(&mut self, done: impl Fn(&Self) -> bool) -> Result<bool, String> {
        let end = self.engine.frame + CAP_FRAMES;
        while !done(self) {
            if self.engine.frame > end || self.engine.end.is_some() || self.told.crossed(self.label)
            {
                return Ok(false);
            }
            self.step()?;
        }
        Ok(true)
    }

    /// Whether a skip stopped at a page's wait.
    fn stands(&self) -> bool {
        !self.engine.skip.on && self.told.entered(self.label) && self.engine.save().is_ok()
    }

    /// Whether message `message` stands at its page's wait.
    fn stands_on(&self, message: u32) -> bool {
        self.engine.page.last() == Some(&message) && self.engine.save().is_ok()
    }

    /// Skips until `done`, the key held once the label runs.
    fn skip_until(&mut self, done: impl Fn(&Self) -> bool) -> Result<bool, String> {
        self.until(|play| play.told.entered(play.label))?;
        self.engine.skip.held = true;
        let reached = self.until(done)?;
        self.engine.skip.held = false;
        self.engine.skip.on = false;
        Ok(reached)
    }

    fn system(&mut self) -> Result<System, String> {
        self.engine.store_system(&mut self.store)?;
        match saves::system::load(&mut self.store)? {
            Found::Read(system) => Ok(system),
            _ => Err("no system file".into()),
        }
    }

    fn at_choice(&self) -> bool {
        self.engine.choice().is_some()
    }

    fn marked_options(&self) -> Vec<usize> {
        let options = self.engine.choice_options().into_iter().enumerate();
        options
            .filter(|(_, option)| option.marked)
            .map(|(at, _)| at)
            .collect()
    }
}

/// What one worker takes at a time.
#[derive(Debug)]
enum Job<'a> {
    Choice(&'a str),
    Film(&'a (String, u32, u32)),
    Tile(&'a str),
}

/// The story the guards run on, and what they found wrong.
struct Guards<'a> {
    exec: &'a Exec,
    archives: &'a Archives,
    /// The marks of a player who read [`READ_ELSEWHERE`] alone.
    elsewhere: System,
    faults: BTreeSet<String>,
}

impl<'a> Guards<'a> {
    fn play(&self, label: &'a str, mode: &str, read: &System) -> Result<Play<'a>, String> {
        Play::new(self.exec, self.archives, label, mode, read)
    }

    fn check(&mut self, right: bool, fault: impl FnOnce() -> String) {
        if !right {
            self.faults.insert(fault());
        }
    }

    /// The first choice of `label`: false when none opens inside it.
    fn choice(&mut self, label: &'a str) -> Result<bool, String> {
        let mut first = self.play(label, "all", &self.elsewhere)?;
        if !first.skip_until(Play::at_choice)? {
            return Ok(false);
        }
        let before = first.told.shown();
        let Some(pick) = first.engine.choice().and_then(<[u32]>::last).copied() else {
            return Ok(false);
        };
        let at = first.marked_options();
        self.check(at.is_empty(), || {
            format!("{label}: options {at:?} marked before any pick")
        });
        self.auto_save(&mut first, pick)?;

        let read = first.system()?;
        let mut again = self.play(label, "auto", &read)?;
        self.yes(&mut again)?;
        let reached = again.until(|play| play.at_choice() || !play.engine.skip.on)?;
        self.check(
            reached && again.at_choice() && again.told.shown() == before,
            || format!("{label}: read whole, Yes does not end at the choice"),
        );
        let last = again.engine.choice_options().len().saturating_sub(1);
        let at = again.marked_options();
        self.check(at == [last], || {
            format!("{label}: option {last} picked, {at:?} marked")
        });

        if before.len() >= HALVED {
            self.halfway(label, &before)?;
        }
        Ok(true)
    }

    /// Saves by the auto save at `first`'s open choice and loads it into a fresh engine: the same choice, under the
    /// label the script gave, and the same pages down the same pick, which `first` answers here.
    fn auto_save(&mut self, first: &mut Play<'a>, pick: u32) -> Result<(), String> {
        let label = first.label;
        let slot = Slot {
            kind: Kind::Auto,
            number: 1,
        };
        for _ in 0..STILL_FRAMES {
            first.step()?;
        }
        let Ok((head, _)) = saves::slot::load(&first.store, slot) else {
            self.check(false, || format!("{label}: no auto save at the choice"));
            return Ok(());
        };
        let named = self.exec.labels.get(head.label as usize);
        let named = named.map(|label| label.name.clone());
        let here = first.told.visits.last().map(|(name, _)| name.clone());
        self.check(named == here, || {
            format!("{label}: the auto save names {named:?}, the script {here:?}")
        });

        let mut loaded = self.play(label, "all", &System::default())?;
        loaded
            .engine
            .load_slot(&first.store, slot, &mut loaded.pictures)?;
        loaded.engine.run.jump = None;
        let same = loaded.engine.choice() == first.engine.choice();
        self.check(same, || {
            format!("{label}: the auto save opens another choice")
        });
        if !same {
            return Ok(());
        }
        let shown = first.told.shown().len();
        let mut after = [Vec::new(), Vec::new()];
        for (play, (from, after)) in [&mut *first, &mut loaded]
            .into_iter()
            .zip([shown, 0].into_iter().zip(&mut after))
        {
            play.until(|play| play.engine.save().is_ok())?;
            play.engine.answer(pick, &mut play.told)?;
            play.engine.skip.held = true;
            let end = play.engine.frame + CAP_FRAMES;
            while play.told.shown().len() < from + HALVED
                && play.engine.frame < end
                && play.engine.end.is_none()
                && !play.at_choice()
            {
                play.step()?;
            }
            play.engine.skip.held = false;
            after.extend(play.told.shown().into_iter().skip(from).take(HALVED));
        }
        let [unbroken, loaded] = after;
        self.check(!unbroken.is_empty() && unbroken == loaded, || {
            format!("{label}: {unbroken:?} after the choice, {loaded:?} after its auto save")
        });
        Ok(())
    }

    /// Answers `auto`'s question with Yes.
    fn yes(&mut self, play: &mut Play<'a>) -> Result<(), String> {
        let label = play.label;
        let asked = play.until(|play| play.engine.yes_no.is_some())?;
        self.check(asked, || format!("{label}: auto asks nothing in read text"));
        for _ in 0..30 {
            play.step()?;
        }
        play.engine.input(Input::Confirm, &mut play.told)?;
        play.until(|play| play.engine.yes_no.is_none())?;
        Ok(())
    }

    /// `label` read to the middle of `pages`: Yes and F8 stop on the first page not read, and F8 there starts nothing.
    fn halfway(&mut self, label: &'a str, pages: &[u32]) -> Result<(), String> {
        let unread = pages[pages.len() / 2];
        let mut first = self.play(label, "all", &self.elsewhere)?;
        // At high speed a skip passes eight pages a frame.
        first.engine.set_config("SkipSpeedHigh", "FALSE".to_owned());
        first.skip_until(|play| play.engine.page.last() == Some(&unread))?;
        let read = first.system()?;
        for mode in ["auto", "readonly"] {
            let mut play = self.play(label, mode, &read)?;
            if mode == "auto" {
                self.yes(&mut play)?;
            } else {
                play.until(|play| play.stands_on(pages[0]))?;
                play.engine.input(F8, &mut play.told)?;
                play.step()?;
            }
            play.until(|play| !play.engine.skip.on)?;
            let stopped = play.until(|play| play.engine.save().is_ok())?;
            let at = play.engine.page.last().copied();
            self.check(stopped && at == Some(unread), || {
                format!("{label}: read to before {unread}, the {mode} skip stops on {at:?}")
            });
            play.engine.input(F8, &mut play.told)?;
            for _ in 0..STILL_FRAMES {
                play.step()?;
            }
            let on = play.engine.page.last().copied();
            self.check(on == at, || {
                format!("{label}: F8 on the unread {at:?} goes on to {on:?}")
            });
        }
        Ok(())
    }

    /// The film of `label` after message `before`: a skip lets it play out with `after` unread, and passes it once
    /// `after` is read. One that plays with `before`'s page still up goes by that page, which the skip has passed.
    fn film(&mut self, label: &'a str, before: u32, after: u32) -> Result<(), String> {
        for read_after in [false, true] {
            let mut first = self.play(label, "all", &self.elsewhere)?;
            first.engine.set_config("SkipSpeedHigh", "FALSE".to_owned());
            first.skip_until(|play| {
                let shown = play.engine.page.last() == Some(&after);
                let messages = play.told.shown();
                let past = messages.contains(&after) && messages.last() != Some(&after);
                if read_after { past } else { shown || past }
            })?;
            let read = first.system()?;
            let mut play = self.play(label, "readonly", &read)?;
            let at_film =
                |play: &Play<'_>| play.told.films.iter().any(|film| film.1 == Some(before));
            play.until(|play| play.told.entered(label))?;
            play.engine.skip.held = true;
            play.until(at_film)?;
            let from = play.engine.frame;
            let page_up = play.engine.page.last() == Some(&before);
            play.until(|play| play.told.shown().contains(&after))?;
            let frames = play.engine.frame - from;
            let right = if read_after || page_up {
                frames < PASSED_FRAMES
            } else {
                frames >= FILM_FRAMES
            };
            self.check(right, || {
                format!("{label}: film before {after}, read {read_after}: over in {frames} frames")
            });
        }
        Ok(())
    }

    /// `scene.csv`'s tile of `label`: shut on its first page, open once it is read, with no tile of a scene not entered.
    fn tile(&mut self, label: &'a str, tiles: &[String], adult: bool) -> Result<(), String> {
        let mut play = self.play(label, "all", &self.elsewhere)?;
        play.until(|play| play.told.shown().len() == 1)?;
        let system = play.system()?;
        let open = |system: &System| -> Vec<String> {
            let open = tiles.iter().filter(|tile| extra::scene_open(system, tile));
            open.cloned().collect()
        };
        let early = open(&system);
        self.check(early.is_empty(), || {
            format!("{label}: tiles {early:?} open on its first page")
        });
        play.skip_until(Play::at_choice)?;
        let open = open(&play.system()?);
        let entered = open.iter().all(|tile| play.told.entered(tile));
        self.check(entered, || format!("{label}: tiles {open:?} open"));
        // With the 18+ scenes off a cut's own pages are never shown.
        self.check(!adult || open.iter().any(|tile| tile == label), || {
            format!("{label}: read, its tile stays shut")
        });
        Ok(())
    }
}

/// Reads `label` to its first choice or its end, then again under a skip of read text alone, which must get as far.
/// Returns where it stopped short.
///
/// # Errors
/// When the label does not start or a file of the store does not read.
pub fn stops_in_read_text(
    exec: &Exec,
    archives: &Archives,
    label: &str,
) -> Result<Option<String>, String> {
    let mut first = Play::new(exec, archives, label, "all", &System::default())?;
    first.skip_until(Play::at_choice)?;
    let read = first.system()?;
    let mut again = Play::new(exec, archives, label, "readonly", &read)?;
    again.until(|play| play.told.entered(label))?;
    again.engine.skip.held = true;
    again.step()?;
    again.until(|play| play.at_choice() || play.stands())?;
    let stopped = again.stands() && again.told.shown() != first.told.shown();
    Ok(stopped.then(|| {
        let last = again.told.shown().last().copied();
        format!("{label}: read whole, its skip stops after {last:?}")
    }))
}

/// Runs every guard: over the labels in `choices` that hold a choice, the films between two pages of a label, and the
/// rows of `scene.csv`. Returns the faults.
///
/// # Errors
/// When a label does not start or a file of the store does not read.
pub fn check(
    exec: &Exec,
    archives: &Archives,
    choices: &BTreeSet<String>,
    films: &BTreeSet<(String, u32, u32)>,
    all_ages: bool,
) -> Result<BTreeSet<String>, String> {
    let mut guards = Guards {
        exec,
        archives,
        elsewhere: System::default(),
        faults: BTreeSet::new(),
    };
    let mut elsewhere = guards.play(READ_ELSEWHERE, "all", &System::default())?;
    elsewhere.skip_until(Play::at_choice)?;
    guards.elsewhere = elsewhere.system()?;

    let (gallery, errors) =
        extra::Gallery::read(|path| archives.exists(path), |path| archives.read(path));
    if let Some(error) = errors.first() {
        return Err(error.clone());
    }
    let scenes = gallery.scenes.into_iter();
    let tiles: Vec<String> = scenes.map(|scene| scene.label).collect();
    let jobs: Vec<Job<'_>> = choices
        .iter()
        .map(|label| Job::Choice(label))
        .chain(films.iter().map(Job::Film))
        .chain(tiles.iter().map(|label| Job::Tile(label)))
        .collect();
    let next = AtomicUsize::new(0);
    let checked = AtomicUsize::new(0);
    let faults = Mutex::new(BTreeSet::new());
    let elsewhere = &guards.elsewhere;
    thread::scope(|scope| {
        for _ in 0..workers() {
            scope.spawn(|| {
                let mut guards = Guards {
                    exec,
                    archives,
                    elsewhere: elsewhere.clone(),
                    faults: BTreeSet::new(),
                };
                while let Some(job) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let done = match job {
                        Job::Choice(label) => guards.choice(label).map(|met| {
                            checked.fetch_add(usize::from(met), Ordering::Relaxed);
                        }),
                        Job::Film((label, before, after)) => guards.film(label, *before, *after),
                        Job::Tile(label) => guards.tile(label, &tiles, !all_ages),
                    };
                    if let Err(error) = done {
                        guards.faults.insert(format!("{job:?}: {error}"));
                    }
                }
                faults
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .extend(guards.faults);
            });
        }
    });
    let checked = checked.into_inner();
    println!(
        "guards: {checked} labels to their choice, {} films, {} scene tiles",
        films.len(),
        tiles.len()
    );
    Ok(faults
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner))
}
