//! `tools all-ages-check <data-dir> [<label>...]`: plays every run of 18+ code [`format::splice::ALL_AGES`] passes, both ways, in
//! marie's engine, and compares what a save holds at each page after it. Then the save check inside the version played
//! instead, and the switch turned at a page inside each way. Labels, counts and command names only, never game text.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;

use engine::Engine;
use format::exec::Exec;
use format::splice::{ALL_AGES, Edition, Editions};

use crate::archives::Archives;
use crate::engine_sweep::{Log, Measure, NO_PAGE_WAIT, Playing, save_lists, start};

/// Pages compared after a cut.
const PAGES_AFTER: usize = 40;
/// Cases run at once; the machine is shared.
const WORKERS: usize = 6;
const CAP_FRAMES: u64 = 400_000;
/// The stop inside a cut the switch is turned at.
const TURN_AT: usize = 2;

/// One cut: the label a run starts at, the options it takes, and the label its 18+ way starts at when that is another.
struct Case {
    start: &'static str,
    picks: &'static [usize],
    adult_start: Option<&'static str>,
    /// Where the cut starts.
    at: u32,
    /// Where both ways meet again: any page the 18+ script itself shows from here on is compared.
    resume: u32,
    /// Where the pages compared end: the code after it is another scene's.
    until: u32,
}

const fn case(start: &'static str, at: u32, resume: u32, until: u32) -> Case {
    Case {
        start,
        picks: &[],
        adult_start: None,
        at,
        resume,
        until,
    }
}

const CASES: [Case; 19] = [
    Case {
        picks: &[1],
        ..case("r_3v2", 0x0004_2DBD, 0x0004_18BC, 0x0004_6906)
    },
    Case {
        picks: &[0],
        ..case("r_3v2", 0x0004_2DBD, 0x0004_5E90, 0x0004_C000)
    },
    case("ka_7_kk_7b", 0x0007_BDA9, 0x0007_C7EA, 0x0007_E000),
    case("ka_7_kk_7m", 0x0008_92AE, 0x0008_B86C, 0x0008_D000),
    case("ma_7_7_b", 0x0009_1492, 0x0009_2D6F, 0x0009_5967),
    case("ma_7_ma_7c", 0x0009_3070, 0x0009_5554, 0x0009_9000),
    case("ma_7_ma_7d", 0x0009_5967, 0x0009_5D3B, 0x0009_7000),
    case("ka_8_ka_08b", 0x000A_0192, 0x000A_01BB, 0x000A_1000),
    case("ka_8_h03", 0x000A_951A, 0x000A_9A6E, 0x000A_AD17),
    case("ke_8_ke_8a", 0x000A_AFB2, 0x000A_B021, 0x000A_C600),
    case("r_ru_h08", 0x000B_A2DC, 0x000B_D90A, 0x000B_F000),
    case("r_ru_h09", 0x000C_7A8E, 0x000C_9977, 0x000C_9AD1),
    case("ka_9_h04", 0x000E_ADCA, 0x000E_B790, 0x000E_D000),
    case("ke_10_ke_10e3", 0x0013_7419, 0x0013_7CA2, 0x0013_8E64),
    case("ke_10_h12", 0x0013_8E64, 0x0013_DD62, 0x0013_F000),
    case("ka_11", 0x0016_8981, 0x0016_F76E, 0x0016_F960),
    Case {
        adult_start: Some("ka_11_kah2007"),
        ..case("ka_11", 0x0016_8981, 0x0016_F76E, 0x0016_F960)
    },
    case("ma_11_11_j", 0x0018_4F44, 0x0018_8A41, 0x0018_A000),
    case("re_11_11_b", 0x0019_7F0E, 0x0019_991C, 0x0019_B000),
];

/// What a save holds at one page: each standing command, the script's variables, and what the mixer plays.
struct Page {
    scene: Vec<String>,
    memory: BTreeMap<String, Vec<u8>>,
    playing: Playing,
}

/// Which way a run goes through its cut.
#[derive(Clone, Copy, PartialEq)]
enum Way {
    Adult,
    AllAges,
    /// Starts one way and turns the switch at page [`TURN_AT`] of the cut.
    AdultTurned,
    AllAgesTurned,
}

/// Where each message's first page is in the code.
fn message_places(exec: &Exec, end: usize) -> BTreeMap<u32, u32> {
    let show = exec.function("_ms_message").map(|function| function.id);
    let mut places = BTreeMap::new();
    for at in 5..end.saturating_sub(5) {
        let call = exec.code[at] == 0x2D
            && Some(u32::from_le_bytes([
                exec.code[at + 1],
                exec.code[at + 2],
                exec.code[at + 3],
                exec.code[at + 4],
            ])) == show;
        if !call {
            continue;
        }
        let index = if exec.code[at - 5] == 0x0D {
            u32::from_le_bytes([
                exec.code[at - 4],
                exec.code[at - 3],
                exec.code[at - 2],
                exec.code[at - 1],
            ])
        } else if exec.code[at - 2] == 0x11 {
            u32::from(exec.code[at - 1])
        } else {
            continue;
        };
        places
            .entry(index)
            .or_insert_with(|| u32::try_from(at).unwrap_or(u32::MAX));
    }
    places
}

struct Run {
    pages: BTreeMap<u32, Page>,
    /// Pages only the all-ages version has, up to where the ways meet again.
    copied: usize,
    faults: Vec<String>,
}

fn run(
    exec: &Exec,
    archives: &Archives,
    places: &BTreeMap<u32, u32>,
    case: &Case,
    way: Way,
) -> Result<Run, String> {
    let adult = matches!(way, Way::Adult | Way::AdultTurned);
    let label = case.adult_start.filter(|_| adult).unwrap_or(case.start);
    let mut engine: Engine<'_> = start(exec, archives, label, false)?;
    let address = exec
        .variable(ALL_AGES)
        .ok_or_else(|| format!("no {ALL_AGES}"))?
        .address;
    let turn = |engine: &mut Engine<'_>, on: bool| {
        engine.load_global(&crate::global_save::flags_of(&[(ALL_AGES, u32::from(on))]))
    };
    turn(&mut engine, !adult)?;
    let mut pictures = Measure::new(archives);
    let mut log = Log::onward(label);
    let mut store = saves::slot::Memory::default();
    let mut playing = Playing::default();
    let mut picks = case.picks.iter();
    let mut out = Run {
        pages: BTreeMap::new(),
        copied: 0,
        faults: Vec::new(),
    };
    let own = places.keys().next_back().map_or(0, |last| last + 1);
    let mut inside = 0;
    let mut turned = false;
    while engine.end.is_none() && engine.frame < CAP_FRAMES {
        engine.step(&mut log, &mut pictures)?;
        engine.file_io(&mut store, &mut pictures);
        playing.fold(&engine.audio);
        engine.audio.clear();
        engine.pages.clear();
        if let Some(options) = engine.choice() {
            let picked = options[*picks.next().unwrap_or(&0)];
            engine.answer(picked, &mut log)?;
            continue;
        }
        let Ok(save) = engine.save().map_err(drop).and_then(|save| {
            if save.page.is_empty() {
                Err(())
            } else {
                Ok(save)
            }
        }) else {
            if engine.frame.is_multiple_of(4) {
                engine.input(engine::Input::Confirm, &mut log)?;
            }
            continue;
        };
        let index = save.page[0];
        let place = places.get(&index).copied();
        out.copied += usize::from(index >= own && out.pages.is_empty());
        let after = place.is_some_and(|at| (case.resume..case.until).contains(&at));
        if after {
            let memory = exec
                .variables
                .iter()
                .filter(|variable| variable.address != address && variable.convention == 1)
                .filter_map(|variable| {
                    let range =
                        variable.address as usize..(variable.address + variable.size) as usize;
                    Some((variable.name.clone(), save.vm.memory.get(range)?.to_vec()))
                })
                .collect();
            out.pages.entry(index).or_insert_with(|| Page {
                scene: save
                    .scene
                    .iter()
                    .map(|(command, _)| format!("{command:?}"))
                    .collect(),
                memory,
                playing: playing.clone(),
            });
            if out.pages.len() >= PAGES_AFTER {
                break;
            }
        } else if !out.pages.is_empty() {
            break;
        } else {
            inside += usize::from(place.is_some_and(|at| (case.at..case.resume).contains(&at)));
            let turns = matches!(way, Way::AdultTurned | Way::AllAgesTurned);
            if turns && !turned && inside.max(out.copied) >= TURN_AT {
                turn(&mut engine, adult)?;
                turned = true;
            }
        }
        engine.input(engine::Input::Confirm, &mut log)?;
    }
    out.faults = log.faults();
    Ok(out)
}

/// What differs between two pages: whole commands only one side has, variables, sound.
fn differences(adult: &Page, other: &Page) -> Vec<String> {
    let mut found = Vec::new();
    for (side, from, against) in [("18+", adult, other), ("all-ages", other, adult)] {
        for command in &from.scene {
            if !against.scene.contains(command) {
                found.push(format!("{side} only: {command}"));
            }
        }
    }
    for (name, value) in &adult.memory {
        if other.memory.get(name) != Some(value) {
            found.push(format!(
                "{name}: {value:?} against {:?}",
                other.memory.get(name)
            ));
        }
    }
    if adult.playing != other.playing {
        found.push(format!(
            "plays {:?} against {:?}",
            adult.playing, other.playing
        ));
    }
    found
}

/// The script with the switch's tests reversed, so that a run with no flag set plays the all-ages versions: the save
/// check starts its engines so.
pub fn reversed(exec: &Exec) -> Result<Exec, String> {
    let address = exec.variable(ALL_AGES).ok_or("no switch")?.address;
    let mut test = vec![0x0D];
    test.extend(address.to_le_bytes());
    test.extend([0x06, 0x01]);
    let mut exec = exec.clone();
    for at in 0..exec.code.len() - test.len() {
        if exec.code[at..].starts_with(&test) {
            exec.code[at + test.len() - 1] = 0x02;
        }
    }
    Ok(exec)
}

/// The kinds every run meets that the engine takes no part in (docs/scoreboard.md's sweep).
const KNOWN: [&str; 3] = ["message 109", "message 500", "native out_debug"];

/// The report on `case`, and whether it is free of faults: no unknown kind, a page both ways reach again, the same end
/// with the switch turned inside a cut, and a clean save check where the run has a page to save on.
fn check(
    exec: &Exec,
    archives: &Archives,
    reversed: &Exec,
    case: &Case,
) -> Result<(String, bool), String> {
    let own = message_places(exec, first_copied(exec)?);
    let run = |way| run(exec, archives, &own, case, way);
    let (adult, other) = (run(Way::Adult)?, run(Way::AllAges)?);
    let mut text = format!(
        "{} {:?} {:?}: {} pages of the all-ages version, {} and {} pages after; faults {:?} {:?}\n",
        case.start,
        case.picks,
        case.adult_start,
        other.copied,
        adult.pages.len(),
        other.pages.len(),
        adult.faults,
        other.faults
    );
    let new_fault = |run: &Run| {
        let known = |fault: &String| KNOWN.contains(&fault.as_str());
        !run.faults.iter().all(known)
    };
    let meet = adult
        .pages
        .keys()
        .any(|page| other.pages.contains_key(page));
    let mut sound = meet && !new_fault(&adult) && !new_fault(&other);
    let mut last = Vec::new();
    for (index, page) in &adult.pages {
        let Some(against) = other.pages.get(index) else {
            let _ = writeln!(text, "  message {index}: only the 18+ way shows it");
            continue;
        };
        let now = differences(page, against);
        if now != last {
            let _ = writeln!(text, "  message {index}: {now:#?}");
            last = now;
        }
    }
    for (name, way, plain) in [
        ("18+", Way::AdultTurned, &adult),
        ("all-ages", Way::AllAgesTurned, &other),
    ] {
        let turned = run(way)?;
        let same = turned.pages.len() == plain.pages.len()
            && turned.copied == plain.copied
            && turned.pages.iter().all(|(index, page)| {
                plain
                    .pages
                    .get(index)
                    .is_some_and(|other| differences(page, other).is_empty())
            });
        sound &= same;
        let _ = writeln!(
            text,
            "  switch turned inside the {name} way: same end {same}"
        );
    }
    let save = save_lists(reversed, archives, case.start, None)?;
    sound &= save.as_deref().is_none_or(|why| why == NO_PAGE_WAIT);
    let _ = writeln!(text, "  save check, all-ages way: {save:?}");
    Ok((text, sound))
}

/// Where the code the splice appended starts: the first label past the script's own last function.
fn first_copied(exec: &Exec) -> Result<usize, String> {
    exec.labels
        .iter()
        .find(|label| label.name == "r_we")
        .map(|label| label.offset as usize)
        .ok_or_else(|| "no r_we".to_owned())
}

/// Each label a cut's messages stand in, with its counts of 18+, all-ages and shared messages.
fn labels_of_cuts(exec: &Exec) -> Result<String, String> {
    let mut labels: BTreeMap<&str, [usize; 3]> = BTreeMap::new();
    let editions = Editions::of(exec);
    let mut offsets: Vec<_> = exec.labels.iter().collect();
    offsets.sort_by_key(|label| label.offset);
    for (index, at) in message_places(exec, exec.code.len()) {
        let before = offsets.partition_point(|label| label.offset <= at);
        let label = offsets[..before]
            .last()
            .ok_or("a message before any label")?;
        let counts = labels.entry(&label.name).or_default();
        counts[match editions.edition(index) {
            Edition::Adult => 0,
            Edition::AllAges => 1,
            Edition::Shared => 2,
        }] += 1;
    }
    let mut text = String::new();
    for (label, counts) in labels
        .iter()
        .filter(|(_, [adult, copied, _])| adult + copied > 0)
    {
        let _ = writeln!(
            text,
            "{label}: {counts:?} 18+, all-ages and shared messages"
        );
    }
    Ok(text)
}

pub fn run_all(data_dir: &Path, only: &[String]) -> Result<(), String> {
    let archives = Archives::open(data_dir)?;
    let exec = archives.script()?;
    let reversed = reversed(&exec)?;
    let cases: Vec<&Case> = CASES
        .iter()
        .filter(|case| only.is_empty() || only.iter().any(|name| name == case.start))
        .collect();
    print!("{}", labels_of_cuts(&exec)?);
    let next = AtomicUsize::new(0);
    let failed = AtomicBool::new(false);
    thread::scope(|scope| {
        for _ in 0..WORKERS {
            scope.spawn(|| {
                while let Some(case) = cases.get(next.fetch_add(1, Ordering::Relaxed)) {
                    match check(&exec, &archives, &reversed, case) {
                        Ok((text, sound)) => {
                            print!("{text}");
                            failed.fetch_or(!sound, Ordering::Relaxed);
                        }
                        Err(error) => {
                            println!("{} {:?}: {error}", case.start, case.picks);
                            failed.store(true, Ordering::Relaxed);
                        }
                    }
                }
            });
        }
    });
    if failed.into_inner() {
        return Err("a cut's check failed".to_owned());
    }
    Ok(())
}

/// `tools all-ages-files <data-dir> <dir without data4.dat> <name>...`: the files of each named picture, and how many of
/// them `data4.dat` replaces by other bytes. Paths and counts only.
pub fn files(data_dir: &Path, amantes_dir: &Path, names: &[String]) -> Result<(), String> {
    let [merged, amantes] = [Archives::open(data_dir)?, Archives::open(amantes_dir)?];
    for name in names {
        let (part, tiles) = (format!("/{name}."), format!("/{name}_files/"));
        let [mut own, mut same, mut other] = [0; 3];
        for path in merged
            .paths()
            .filter(|path| path.contains(&part) || path.contains(&tiles))
        {
            if !amantes.exists(path) {
                own += 1;
            } else if merged.read(path)? == amantes.read(path)? {
                same += 1;
            } else {
                other += 1;
            }
        }
        println!(
            "{name}: {own} files only data4 has, {same} the same, {other} that data4 replaces"
        );
    }
    Ok(())
}
