//! `tools story-check [--all-ages] <data-dir>`: plays each `story.csv` story from the title's Story screen to its end under skip, and
//! compares the title it comes back to: the draw list with a main-story ending's title, the music, what still sounds and
//! every script variable with a fresh start's. A save taken inside each story is then loaded from a title and read to the same end. Labels, names,
//! counts and hashes only.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::Path;
use std::thread;

use engine::{Audio, Engine, Input};
use format::exec::Exec;
use format::splice::ALL_AGES;
use gfx::DrawList;

use crate::archives::Archives;
use crate::engine_sweep::{Log, Measure, first_quad_difference, quads, start};

/// Frames after the title takes input at which its draw lists are compared, its fades over.
const SETTLED: u64 = 300;
/// Frames a screen's opening may take.
const OPENING: u64 = 120;
/// Frames a whole story may take under skip, or a boot to the title.
const LIMIT: u64 = 400_000;
/// The page the save inside the story is taken at.
const SAVE_PAGE: usize = 30;
/// A main-story label that runs to the title.
const MAIN_ENDING: &str = "ma_13_13_ed";

/// What plays, from the engine's requests alone.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Playing {
    music: Option<String>,
    looping_effect: Option<String>,
    voice: Option<String>,
}

struct Run<'a> {
    engine: Engine<'a>,
    log: Log,
    pictures: Measure<'a>,
    playing: Playing,
    /// Message indexes of each page read, in order.
    pages: Vec<Vec<u32>>,
    /// Which enabled option each choice takes, wrapping; a choice met again on the same page takes the next one.
    option: usize,
    visits: HashMap<Vec<u32>, usize>,
    /// The option taken at each choice, in order.
    picks: Vec<u32>,
}

struct Title {
    list: DrawList,
    playing: Playing,
    variables: Vec<(String, u32, Vec<u8>)>,
}

impl<'a> Run<'a> {
    fn new(exec: &'a Exec, archives: &'a Archives, flags: &[String]) -> Result<Self, String> {
        let mut engine = start(exec, archives, "", true)?;
        engine.run.jump = None;
        let (gallery, errors) =
            engine::extra::Gallery::read(|path| archives.exists(path), |path| archives.read(path));
        if let Some(error) = errors.into_iter().next() {
            return Err(error);
        }
        engine.run.gallery = gallery;
        engine.load_global(&crate::global_save::flags(flags))?;
        let mut log = Log::default();
        log.through = true;
        Ok(Self {
            engine,
            log,
            pictures: Measure::new(archives),
            playing: Playing::default(),
            pages: Vec::new(),
            option: 0,
            visits: HashMap::new(),
            picks: Vec::new(),
        })
    }

    fn step(&mut self) -> Result<DrawList, String> {
        if let Some(enabled) = self.engine.choice().map(<[u32]>::to_vec) {
            let page = self.pages.last().cloned().unwrap_or_default();
            let visits = self.visits.entry(page).or_default();
            let picked = enabled
                .get((self.option + *visits) % enabled.len().max(1))
                .copied()
                .unwrap_or(0);
            *visits += 1;
            self.engine.answer(picked, &mut self.log)?;
            self.picks.push(picked);
        }
        let list = self.engine.step(&mut self.log, &mut self.pictures)?;
        for audio in self.engine.audio.drain(..) {
            match audio {
                Audio::Music { src: Some(src), .. } => self.playing.music = Some(src),
                Audio::MusicStop { .. } => self.playing.music = None,
                Audio::Se { src, looping, .. } => {
                    self.playing.looping_effect = looping.then_some(src);
                }
                Audio::SeStop { .. } => self.playing.looping_effect = None,
                Audio::Voice { name, .. } => self.playing.voice = Some(name),
                Audio::VoiceStop { .. } => self.playing.voice = None,
                _ => {}
            }
        }
        self.pages
            .extend(self.engine.pages.drain(..).map(|(page, _, _)| page));
        Ok(list)
    }

    fn step_until(&mut self, what: &str, done: impl Fn(&Self) -> bool) -> Result<(), String> {
        let limit = self.engine.frame + LIMIT;
        while !done(self) {
            if self.engine.frame >= limit {
                return Err(format!(
                    "{what} never came: label {:?} message {:?}, {} pages, {} choices",
                    self.log.labels.last(),
                    self.pages.last(),
                    self.pages.len(),
                    self.picks.len(),
                ));
            }
            self.step()?;
        }
        Ok(())
    }

    fn at_title(&self) -> bool {
        let now = engine::frame_time(self.engine.frame);
        self.engine
            .title
            .as_ref()
            .is_some_and(|title| title.ready(now))
    }

    /// Runs on, the skip let go, to the title once it takes input and its fades are over.
    fn settled_title(&mut self) -> Result<Title, String> {
        self.step_until("the title", Self::at_title)?;
        self.engine.skip.held = false;
        for _ in 0..SETTLED {
            self.step()?;
        }
        Ok(Title {
            list: self.step()?,
            playing: self.playing.clone(),
            variables: self.engine.variables(),
        })
    }

    /// Opens the Story screen and starts story `row`, by taps or by the keys.
    fn pick(&mut self, row: usize, by_tap: bool) -> Result<(), String> {
        if by_tap {
            self.tap("story_btn")?;
        } else {
            for _ in 0..title::BUTTONS.len() {
                let focus = self
                    .engine
                    .title
                    .as_ref()
                    .map(engine::title_screen::TitleScreen::focus);
                if focus == Some(title::Button::Story) {
                    break;
                }
                self.engine.input(Input::Forward, &mut self.log)?;
                self.step()?;
            }
            self.engine.input(Input::Confirm, &mut self.log)?;
        }
        for _ in 0..OPENING {
            self.step()?;
        }
        if self.engine.story_screen.is_none() {
            return Err("the Story screen did not open".to_owned());
        }
        if by_tap {
            self.tap(&format!("story{row}"))?;
        } else {
            for _ in 0..row {
                self.engine.input(Input::Right, &mut self.log)?;
                self.step()?;
            }
            self.engine.input(Input::Confirm, &mut self.log)?;
        }
        if self.engine.title.is_some() {
            return Err(format!("story {row} did not start"));
        }
        self.pages.clear();
        Ok(())
    }

    fn tap(&mut self, id: &str) -> Result<(), String> {
        let (_, targets) = self.engine.tap_targets();
        let (_, [left, top, right, bottom]) = targets
            .iter()
            .find(|(place, _)| place == id)
            .ok_or_else(|| format!("{id} takes no tap"))?;
        let [x, y] = [f32::midpoint(*left, *right), f32::midpoint(*top, *bottom)];
        self.engine.input(Input::Tap { x, y }, &mut self.log)
    }
}

/// `list`'s quads under the title's opaque background, `fresh`'s first quad, and from it up: what shows.
fn split_at_background(fresh: &Title, list: &DrawList) -> (Vec<gfx::Quad>, Vec<gfx::Quad>) {
    let quads = |list: &DrawList| -> Vec<gfx::Quad> {
        list.passes
            .iter()
            .flat_map(|pass| pass.quads.clone())
            .collect()
    };
    let background = quads(&fresh.list).first().map(|quad| quad.source);
    let mut under = quads(list);
    let at = under
        .iter()
        .position(|quad| Some(quad.source) == background)
        .unwrap_or(under.len());
    let shown = under.split_off(at);
    (under, shown)
}

/// How the title after a story differs: what shows from a main-story ending's title, which keeps the logo dialog at its
/// hidden opacity too, the rest from a fresh start's.
fn differences(fresh: &Title, ended: &Title, back: &Title) -> Vec<String> {
    let mut found = Vec::new();
    let (_, expected) = split_at_background(fresh, &ended.list);
    let (_, shown) = split_at_background(fresh, &back.list);
    if expected.is_empty() || shown != expected {
        found.push(format!(
            "draw list: {}",
            first_quad_difference(&back.list, &ended.list)
        ));
    }
    if fresh.playing != back.playing {
        found.push(format!(
            "sound: {:?}, fresh {:?}",
            back.playing, fresh.playing
        ));
    }
    for ((name, class, before), (_, _, after)) in fresh.variables.iter().zip(&back.variables) {
        if before != after {
            let kind = if *class == engine::GLOBAL {
                "global"
            } else {
                "variable"
            };
            found.push(format!("{kind} {name}: {after:?}, fresh {before:?}"));
        }
    }
    found
}

pub fn run(data_dir: &Path, all_ages: bool) -> Result<(), String> {
    let archives = Archives::open(data_dir)?;
    let exec = archives.script()?;
    let stories = engine::extra::stories(&String::from_utf8_lossy(
        &archives.read(engine::extra::STORY_LIST)?,
    ));
    let mut flags: Vec<String> = stories.iter().map(|story| story.flag.clone()).collect();
    flags.push("g_pro".to_owned());
    flags.extend(all_ages.then(|| ALL_AGES.to_owned()));
    let fresh = Run::new(&exec, &archives, &flags)?.settled_title()?;
    println!(
        "fresh title: {} quads, {:?}, {} variables",
        quads(&fresh.list),
        fresh.playing,
        fresh.variables.len()
    );
    let mut ending = Run::new(&exec, &archives, &flags)?;
    // New Game plays the label instead of the first scenario.
    ending.engine.run.jump = Some(MAIN_ENDING.to_owned());
    start_game(&mut ending, "newgame")?;
    ending.step_until("the main ending", |run| run.engine.title.is_none())?;
    ending.pages.clear();
    ending.engine.skip.held = true;
    let ended = ending.settled_title()?;
    println!(
        "title after {MAIN_ENDING}: {} pages read, {} quads, {} of them hidden under the title",
        ending.pages.len(),
        quads(&ended.list),
        split_at_background(&fresh, &ended.list).0.len()
    );
    let reports: Vec<Result<(String, bool), String>> = thread::scope(|scope| {
        let mut checks = Vec::new();
        for (row, story) in stories.iter().enumerate() {
            let (exec, archives, flags, titles) = (&exec, &archives, &flags, [&fresh, &ended]);
            checks
                .push(scope.spawn(move || check(exec, archives, flags, titles, row, &story.label)));
        }
        checks
            .into_iter()
            .map(|check| check.join().unwrap_or_else(|_| Err("panic".to_owned())))
            .collect()
    });
    let mut failed = false;
    for (story, report) in stories.iter().zip(reports) {
        match report {
            Ok((text, same)) => {
                print!("{text}");
                failed |= !same;
            }
            Err(error) => {
                println!("{}: {error}", story.label);
                failed = true;
            }
        }
    }
    if failed {
        Err("a story leaves something behind".to_owned())
    } else {
        Ok(())
    }
}

/// Plays story `row`, unbroken and from a save inside it: the report, and whether both titles are a fresh start's.
fn check(
    exec: &Exec,
    archives: &Archives,
    flags: &[String],
    [fresh, ended]: [&Title; 2],
    row: usize,
    label: &str,
) -> Result<(String, bool), String> {
    let by_tap = row % 2 == 0;
    let mut run = Run::new(exec, archives, flags)?;
    run.settled_title()?;
    run.pick(row, by_tap)?;
    let started = run.engine.frame;
    run.engine.skip.held = true;
    run.step_until("the save's page", |run| run.pages.len() >= SAVE_PAGE)?;
    run.engine.skip.held = false;
    run.step_until("a place to save", |run| run.engine.save().is_ok())?;
    let save = run.engine.save()?;
    let (read, page) = (run.pages.len(), run.engine.page.clone());
    run.engine.skip.held = true;
    run.step_until("the story's end", |run| run.engine.title.is_some())?;
    let frames = run.engine.frame - started;
    let back = run.settled_title()?;
    let under = split_at_background(fresh, &back.list).0.len();
    let mut found = differences(fresh, ended, &back);

    let mut loaded = Run::new(exec, archives, flags)?;
    loaded.settled_title()?;
    loaded.engine.load(save, &mut loaded.pictures)?;
    if loaded.engine.title.is_some() || loaded.engine.page != page {
        found.push("the load does not stand on the saved page".to_owned());
    }
    loaded.pages.clear();
    loaded.engine.skip.held = true;
    loaded.step_until("the loaded story's end", |run| run.engine.title.is_some())?;
    // The load's own page may be listed again, as the page it stands on.
    let after = &run.pages[read..];
    if !loaded.pages.ends_with(after) || loaded.pages.len() > after.len() + 1 {
        found.push(format!(
            "after the load {} pages, unbroken {}",
            loaded.pages.len(),
            after.len()
        ));
    }
    found.extend(
        differences(fresh, ended, &loaded.settled_title()?)
            .into_iter()
            .map(|difference| format!("after the load, {difference}")),
    );
    let clean = found.is_empty();
    // Files the script names and no archive holds are the game's own gaps.
    let missing = run.engine.run.missing.iter();
    found.extend(missing.map(|(_, error)| format!("missing: {error}")));
    let mut report = format!(
        "{label} by {}: {} pages in {frames} frames, saved after page {read}, {} left after it, {under} quads hidden under the title: {}\n",
        if by_tap { "tap" } else { "keys" },
        run.pages.len(),
        after.len(),
        if clean { "same title" } else { "DIFFERS" }
    );
    for difference in &found {
        let _ = writeln!(report, "  {difference}");
    }
    Ok((report, clean))
}

/// Each route's button and the first label only its route enters.
const ROUTE_LABELS: [(title::Route, &str); 4] = [
    (title::Route::Marie, "ma_7_ma_7d"),
    (title::Route::Kasumi, "ka_7_kk_7k2"),
    (title::Route::Kei, "ka_7_kk_7m"),
    (title::Route::Rea, "ma_7_ma_7c"),
];

/// The ending label whose tail the splice extends with Amantes amentes pages, past every route test.
const SPLICED_ENDING: &str = "re_13_13_e2";

/// `tools route-check [--all-ages] <data-dir>`: starts each route from New Game's dialog with every lock off, skips to its first own
/// label, and loads a save made there. Then plays New Game with no route picked to its ending, on each of the first two
/// options at every choice, beside `data4`'s own script, which has no route test.
pub fn run_routes(data_dir: &Path, all_ages: bool) -> Result<(), String> {
    let archives = Archives::open(data_dir)?;
    let exec = archives.script()?;
    let unspliced =
        Exec::parse(&archives.read(install::EXEC)?).map_err(|error| error.to_string())?;
    let flags: Vec<String> = ["g_pro", "g_ex", "g_ma"]
        .into_iter()
        .chain(all_ages.then_some(ALL_AGES))
        .map(str::to_owned)
        .collect();
    let (exec, unspliced, archives, flags) = (&exec, &unspliced, &archives, &flags);
    let reports: Vec<(String, Result<String, String>)> = thread::scope(|scope| {
        let mut checks = Vec::new();
        for (route, label) in ROUTE_LABELS {
            for option in 0..2 {
                checks.push((
                    format!("{label} option {option}"),
                    scope.spawn(move || check_route(exec, archives, flags, (route, label), option)),
                ));
            }
        }
        // `data4`'s own script has no all-ages way to compare with.
        for option in (0..2).filter(|_| !all_ages) {
            checks.push((
                format!("no route option {option}"),
                scope.spawn(move || check_unpicked([exec, unspliced], archives, flags, option)),
            ));
        }
        checks
            .into_iter()
            .map(|(name, check)| {
                let report = check.join().unwrap_or_else(|_| Err("panic".to_owned()));
                (name, report)
            })
            .collect()
    });
    let mut failed = false;
    for (name, report) in reports {
        failed |= report.is_err();
        println!("{name}: {}", report.unwrap_or_else(|error| error));
    }
    if failed {
        return Err("a route check failed".to_owned());
    }
    Ok(())
}

/// Presses New Game, then `route`'s button when the script has the route dialog, and holds the skip.
fn start_game(run: &mut Run<'_>, route: &str) -> Result<(), String> {
    run.settled_title()?;
    run.tap("newgame_btn")?;
    run.log.entered = true;
    if run.engine.route_screen.is_some() {
        for _ in 0..OPENING {
            run.step()?;
        }
        run.tap(&format!("{route}_chk"))?;
    }
    run.engine.skip.held = true;
    run.pages.clear();
    Ok(())
}

fn check_unpicked(
    execs: [&Exec; 2],
    archives: &Archives,
    flags: &[String],
    option: usize,
) -> Result<String, String> {
    let mut walks = Vec::new();
    for exec in execs {
        let mut run = Run::new(exec, archives, flags)?;
        run.option = option;
        start_game(&mut run, "newgame")?;
        run.step_until("the title", |run| {
            run.engine.title.is_some() || run.log.labels.iter().any(|name| name == SPLICED_ENDING)
        })?;
        walks.push((run.log.labels, run.pages, run.picks));
    }
    if walks[0] != walks[1] {
        let [(labels, pages, picks), (own_labels, own_pages, own_picks)] = [&walks[0], &walks[1]];
        let same = labels
            .iter()
            .zip(own_labels)
            .take_while(|(label, own)| label == own)
            .count();
        return Err(format!(
            "the walk leaves data4's own after {same} labels: at {:?}, to {:?} against {:?}; {} and {} pages, picks {picks:?} and {own_picks:?}",
            same.checked_sub(1).map(|last| &labels[last]),
            labels.get(same),
            own_labels.get(same),
            pages.len(),
            own_pages.len(),
        ));
    }
    let (labels, pages, picks) = &walks[0];
    Ok(format!(
        "{} labels, {} pages and {} choices as in data4's own script, last label {:?}",
        labels.len(),
        pages.len(),
        picks.len(),
        labels.last(),
    ))
}

fn check_route(
    exec: &Exec,
    archives: &Archives,
    flags: &[String],
    (route, label): (title::Route, &str),
    option: usize,
) -> Result<String, String> {
    let mut run = Run::new(exec, archives, flags)?;
    run.option = option;
    start_game(&mut run, route.id())?;
    run.step_until(label, |run| run.log.labels.iter().any(|name| name == label))?;
    let pages = run.pages.len();
    run.engine.skip.held = false;
    run.step_until("a save", |run| run.engine.save().is_ok())?;
    let save = run.engine.save()?;
    let mut loaded = Run::new(exec, archives, flags)?;
    loaded.settled_title()?;
    loaded.engine.load(save, &mut loaded.pictures)?;
    let (before, after) = (run.engine.variables(), loaded.engine.variables());
    let changed: Vec<_> = before
        .iter()
        .zip(&after)
        // The system file holds the globals, no save does.
        .filter(|((_, class, _), _)| *class != engine::GLOBAL)
        .filter(|(before, after)| before != after)
        .map(|((name, _, before), (_, _, after))| format!("{name} {before:?} {after:?}"))
        .collect();
    if !changed.is_empty() || loaded.engine.page != run.engine.page {
        return Err(format!(
            "after {pages} pages the loaded save differs: {changed:?}, pages of {} and {}",
            run.engine.page.len(),
            loaded.engine.page.len(),
        ));
    }
    Ok(format!(
        "reached after {pages} pages, its save loads the same"
    ))
}
