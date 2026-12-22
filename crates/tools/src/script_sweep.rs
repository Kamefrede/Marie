//! `tools script-sweep <data-dir> <out.txt>`: runs marie's natives over the whole 18+ script headless and counts every
//! tag, message code and native they do not take, with the labels that send it. Labels, codes, names and counts only,
//! never game text.
//!
//! Two walks. The label walk starts at every named label with every global at 0 and runs until the code crosses into
//! another named label, so each label's own code runs from its own start. The play walk starts where the title's
//! Prologue and New Game start (`f` 0 and 1) and follows the script across labels with its variables as they evolve,
//! up to [`PLAY_PASSES`] scenario ends; a label it already passed in the same pass ends that branch. Both walks take
//! every enabled option at each choice; waits end at once. Branches on anything but a choice follow the values the run
//! holds, so the play walk's set is what a player reaches by choices alone: a lower bound of what play reaches.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::hash::{Hash as _, Hasher as _};
use std::path::Path;

use format::exec::Exec;
use natives::{Natives, Wait};
use trace::{Event, Sink};
use vm::{Stop, Vm};

/// Instructions one branch may run before it is cut and counted as cut.
const BRANCH_STEPS: u64 = 20_000_000;
/// Branches one start may fork into before further forks are dropped and counted.
const START_BRANCHES: usize = 100_000;
/// Distinct variable states the play walk enters one label with; a label entered with more is cut there.
const LABEL_STATES: usize = 64;
/// Scenario ends the play walk goes back to the title from.
const PLAY_PASSES: u32 = 8;

/// `(kind, name)` of a gap.
type Gap = (String, String);

#[derive(Default)]
struct Tally {
    /// The label the branch is in now.
    label: String,
    /// Set by a label event; the walk reads and clears it after each instruction.
    entered: Option<String>,
    /// Gap -> label -> count.
    gaps: BTreeMap<Gap, BTreeMap<String, u64>>,
}

impl Sink for Tally {
    fn event(&mut self, event: &Event<'_>) {
        match event {
            Event::Label { name } => {
                (*name).clone_into(&mut self.label);
                self.entered = Some((*name).to_owned());
            }
            Event::Unknown { kind, name } => {
                *self
                    .gaps
                    .entry(((*kind).to_owned(), (*name).to_owned()))
                    .or_default()
                    .entry(self.label.clone())
                    .or_default() += 1;
            }
            _ => {}
        }
    }
}

#[derive(Default)]
struct Cuts {
    steps: u32,
    forks: u32,
    errors: BTreeMap<String, u32>,
    /// Why branches ended, by reason.
    ends: BTreeMap<String, u32>,
}

/// What one instruction left the branch with.
enum Next {
    Go,
    Fork(Vec<u32>),
    ScenarioEnd,
    Done(String),
}

fn step(vm: &mut Vm<'_>, natives: &mut Natives<'_>, tally: &mut Tally, cuts: &mut Cuts) -> Next {
    let stop = vm.run(natives, tally, 1);
    natives.commands.clear();
    match stop {
        Ok(
            Stop::Budget
            | Stop::Wait(
                Wait::Key
                | Wait::Time(_)
                | Wait::Transition
                | Wait::Layers
                | Wait::TitlePoint
                | Wait::Effect,
            ),
        ) => Next::Go,
        Ok(Stop::Wait(Wait::Movie)) => {
            natives.end_movie(tally);
            Next::Go
        }
        Ok(Stop::Wait(Wait::Unanswered)) => {
            Next::Fork(natives.unanswered.clone().unwrap_or_default())
        }
        Ok(Stop::Wait(Wait::ScenarioEnd)) => Next::ScenarioEnd,
        Ok(Stop::Wait(Wait::Dialog(id))) => Next::Done(format!("dialog {id}")),
        Ok(Stop::End) => Next::Done("end".to_owned()),
        Err(error) => {
            let kind = format!("{error:?}");
            let kind = kind
                .split_once(' ')
                .map_or(kind.as_str(), |(head, _)| head)
                .to_owned();
            *cuts.errors.entry(kind.clone()).or_default() += 1;
            Next::Done(kind)
        }
    }
}

struct Branch<'a> {
    vm: Vm<'a>,
    natives: Natives<'a>,
    label: String,
    pass: u32,
}

fn forks<'a>(branch: &Branch<'a>, picks: &[u32], tally: &mut Tally) -> Vec<Branch<'a>> {
    picks
        .iter()
        .filter_map(|&picked| {
            let mut natives = branch.natives.clone();
            let mut vm = branch.vm.clone();
            let value = natives.answer(picked, tally).ok()?;
            vm.set_result(value).ok()?;
            Some(Branch {
                vm,
                natives,
                label: branch.label.clone(),
                pass: branch.pass,
            })
        })
        .collect()
}

/// Runs `first` and its forks; `cross` says whether entering a label ends the branch.
fn walk<'a>(
    first: Branch<'a>,
    exec: &'a Exec,
    tally: &mut Tally,
    cuts: &mut Cuts,
    mut cross: impl FnMut(&Branch<'a>, &str) -> bool,
) {
    let mut queue = vec![first];
    let mut made = 1;
    while let Some(mut branch) = queue.pop() {
        tally.label.clone_from(&branch.label);
        let mut steps = 0;
        loop {
            if steps >= BRANCH_STEPS {
                cuts.steps += 1;
                break;
            }
            steps += 1;
            let next = step(&mut branch.vm, &mut branch.natives, tally, cuts);
            if let Some(label) = tally.entered.take() {
                if label != branch.label && cross(&branch, &label) {
                    *cuts.ends.entry("crossed".to_owned()).or_default() += 1;
                    break;
                }
                branch.label = label;
            }
            match next {
                Next::Go => {}
                Next::Fork(picks) => {
                    let mut new = forks(&branch, &picks, tally);
                    let room = START_BRANCHES.saturating_sub(made);
                    if new.len() > room {
                        cuts.forks += u32::try_from(new.len() - room).unwrap_or(u32::MAX);
                        new.truncate(room);
                    }
                    made += new.len();
                    queue.extend(new);
                    break;
                }
                Next::ScenarioEnd if replay(&mut branch, exec).is_some() => {
                    tally.label.clone_from(&branch.label);
                }
                Next::ScenarioEnd => {
                    *cuts
                        .ends
                        .entry(format!("scenario end pass {}", branch.pass))
                        .or_default() += 1;
                    break;
                }
                Next::Done(reason) => {
                    *cuts
                        .ends
                        .entry(format!("{reason} in {}", branch.label))
                        .or_default() += 1;
                    break;
                }
            }
        }
    }
}

/// After a scenario end in the play walk (pass 1 and up), starts New Game again on the variables the run left. The
/// label walk (pass 0) ends there.
fn replay(branch: &mut Branch<'_>, exec: &Exec) -> Option<()> {
    if branch.pass == 0 || branch.pass >= PLAY_PASSES {
        return None;
    }
    engine::play(&mut branch.vm, exec, title::SCENARIO, 1).ok()?;
    branch.pass += 1;
    title::SCENARIO.clone_into(&mut branch.label);
    Some(())
}

/// Variable memory as a key: a label entered again with the same variables runs the same way.
fn memory_hash(vm: &Vm<'_>) -> u64 {
    let mut hasher = std::hash::DefaultHasher::new();
    vm.state().memory.hash(&mut hasher);
    hasher.finish()
}

fn named_labels(exec: &Exec) -> Vec<&str> {
    exec.labels
        .iter()
        .map(|label| label.name.as_str())
        .filter(|name| !name.starts_with('$') && exec.function(name).is_none())
        .collect()
}

pub fn run(data_dir: &Path, out: &Path) -> Result<(), String> {
    let archives = crate::archives::Archives::open(data_dir)?;
    let exec =
        Exec::parse(&archives.read("data/system/exec.dat")?).map_err(|error| error.to_string())?;
    let labels = named_labels(&exec);

    let mut all = Tally::default();
    let mut label_cuts = Cuts::default();
    for &label in &labels {
        let mut vm = Vm::new(&exec);
        vm.start_label(label).map_err(|error| error.to_string())?;
        let first = Branch {
            vm,
            natives: Natives::new(&exec, Vec::new()),
            label: label.to_owned(),
            pass: 0,
        };
        walk(first, &exec, &mut all, &mut label_cuts, |_, _| true);
    }

    let mut play = Tally::default();
    let mut play_cuts = Cuts::default();
    let mut reached: BTreeMap<String, BTreeSet<u64>> = BTreeMap::new();
    let mut capped = 0u32;
    for f in [0, 1] {
        let mut vm = Vm::new(&exec);
        engine::play(&mut vm, &exec, title::SCENARIO, f)?;
        let first = Branch {
            vm,
            natives: Natives::new(&exec, Vec::new()),
            label: title::SCENARIO.to_owned(),
            pass: 1,
        };
        walk(first, &exec, &mut play, &mut play_cuts, |branch, label| {
            let states = reached.entry(label.to_owned()).or_default();
            let hash = memory_hash(&branch.vm);
            if states.contains(&hash) {
                return true;
            }
            if states.len() >= LABEL_STATES {
                capped += 1;
                return true;
            }
            states.insert(hash);
            false
        });
    }
    reached.entry(title::SCENARIO.to_owned()).or_default();
    play_cuts
        .ends
        .insert("capped at the state limit".to_owned(), capped);
    let reached_labels: BTreeSet<&str> = reached.keys().map(String::as_str).collect();

    let report = render(
        &labels,
        &all,
        &label_cuts,
        &play,
        &play_cuts,
        &reached_labels,
    );
    std::fs::write(out, report).map_err(|error| format!("{}: {error}", out.display()))?;
    println!(
        "{} named labels, {} reached in play; {} gaps; written to {}",
        labels.len(),
        reached_labels.len(),
        all.gaps.len(),
        out.display()
    );
    Ok(())
}

fn render(
    labels: &[&str],
    all: &Tally,
    label_cuts: &Cuts,
    play: &Tally,
    play_cuts: &Cuts,
    reached: &BTreeSet<&str>,
) -> String {
    let mut text = String::new();
    let _ = writeln!(
        text,
        "named labels {}; reached in play {}; label walk cuts: steps {} forks {} errors {:?}; play walk cuts: steps {} forks {} errors {:?}\nlabel walk ends {:?}\nplay walk ends {:?}",
        labels.len(),
        reached.len(),
        label_cuts.steps,
        label_cuts.forks,
        label_cuts.errors,
        play_cuts.steps,
        play_cuts.forks,
        play_cuts.errors,
        label_cuts.ends,
        play_cuts.ends
    );
    let unreached: Vec<&str> = labels
        .iter()
        .copied()
        .filter(|label| !reached.contains(label))
        .collect();
    let _ = writeln!(text, "labels not reached in play: {}", unreached.join(","));
    let _ = writeln!(
        text,
        "kind\tname\tcalls(all starts)\tlabels\tlabels reached in play\tcalls(play walk)\tfirst labels"
    );
    for (gap, by_label) in &all.gaps {
        let calls: u64 = by_label.values().sum();
        let in_play = by_label
            .keys()
            .filter(|label| reached.contains(label.as_str()))
            .count();
        let play_calls: u64 = play.gaps.get(gap).map_or(0, |labels| labels.values().sum());
        let first: Vec<&str> = by_label.keys().take(4).map(String::as_str).collect();
        let _ = writeln!(
            text,
            "{}\t{}\t{calls}\t{}\t{in_play}\t{play_calls}\t{}",
            gap.0,
            gap.1,
            by_label.len(),
            first.join(",")
        );
    }
    for (gap, by_label) in &play.gaps {
        if !all.gaps.contains_key(gap) {
            let calls: u64 = by_label.values().sum();
            let _ = writeln!(
                text,
                "{}\t{}\t0\t0\t{}\t{calls}\tplay walk only",
                gap.0,
                gap.1,
                by_label.len()
            );
        }
    }
    text
}
