//! Walks over the whole script, headless: the pages a player can meet, and whatever else a caller watches them for.
//!
//! The label walk starts at every named label with every global at 0, then again with the 18+ scenes off, and runs until
//! the code crosses into another named label. The play walk starts where the title's Prologue and New Game start (`f` 0 and 1) and follows the script across
//! labels with its variables as they evolve, up to [`PLAY_PASSES`] scenario ends. Both take every enabled option at each
//! choice; waits end at once.

use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash as _, Hasher as _};

use format::exec::Exec;
use natives::{Command, Natives, Wait};
use trace::{Event, Sink};
use vm::{Stop, Vm};

/// Instructions one branch may run before it is cut and counted as cut.
const BRANCH_STEPS: u64 = 20_000_000;
/// Branches one start may fork into before further forks are dropped and counted.
const START_BRANCHES: usize = 100_000;
/// Distinct variable states the play walk enters one label with; a label entered with more is cut there.
const LABEL_STATES: usize = 64;
/// Scenario ends the play walk goes back to the title from.
pub const PLAY_PASSES: u32 = 8;

/// A page of the message window as the script shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Shown {
    pub messages: Vec<u32>,
    /// The window's frame, `None` in the label walk until the label sets one.
    pub frame: Option<String>,
    /// Message 105's font size and message 173's flags, as the script last set them.
    pub font_size: Option<u32>,
    pub flags: u8,
    pub speaker: Option<String>,
    /// The voices the script plays on it.
    pub voices: Vec<String>,
}

impl Shown {
    /// Takes `command` in, and returns the page that a `_ms_clear` ends.
    fn take(&mut self, command: &Command) -> Option<Self> {
        match command {
            Command::Message(index) => self.messages.push(*index),
            Command::Voice { name } => self.voices.push(name.clone()),
            Command::Speaker { name } => self.speaker = Some(name.clone()),
            Command::FontSize { size } => self.font_size = *size,
            Command::MessageAlign { flags } => self.flags = *flags,
            Command::MessageFrame { src: Some(src), .. } => {
                self.frame = Some(src.clone());
            }
            Command::MessageClear => {
                let page = self.clone();
                self.messages.clear();
                self.speaker = None;
                self.voices.clear();
                return (!page.messages.is_empty()).then_some(page);
            }
            _ => {}
        }
        None
    }
}

/// What a caller watches the walks for, beside the pages.
pub trait Watch: Sink + Default {
    /// What it keeps of each branch; a fork copies it.
    type Branch: Clone + Default;

    /// A branch runs on from `label`: its start, a fork's, or a play's after a scenario end.
    fn starts(&mut self, label: &str);

    /// The script sends `command`, which `natives.standing` does not hold yet.
    fn command(&mut self, branch: &mut Self::Branch, natives: &Natives<'_>, command: &Command);

    fn wait(&mut self, branch: &mut Self::Branch, wait: &Wait);
}

/// Watches for nothing: the pages and the choices alone.
#[derive(Default)]
pub struct Pages;

impl Sink for Pages {
    fn event(&mut self, _: &Event<'_>) {}
}

impl Watch for Pages {
    type Branch = ();

    fn starts(&mut self, _: &str) {}

    fn command(&mut self, (): &mut (), _: &Natives<'_>, _: &Command) {}

    fn wait(&mut self, (): &mut (), _: &Wait) {}
}

/// Passes events on to `watch` and keeps the label one of them entered.
struct Listener<'a, W> {
    watch: &'a mut W,
    entered: Option<String>,
}

impl<W: Sink> Sink for Listener<'_, W> {
    fn event(&mut self, event: &Event<'_>) {
        if let Event::Label { name } = event {
            self.entered = Some((*name).to_owned());
        }
        self.watch.event(event);
    }
}

/// What one of the two walks saw.
#[derive(Default)]
pub struct Walk<W> {
    pub watch: W,
    pub pages: BTreeSet<Shown>,
    /// The enabled options' texts of each choice met.
    pub choices: BTreeSet<Vec<String>>,
    pub cuts: Cuts,
}

/// The branches a walk ended, and why.
#[derive(Default)]
pub struct Cuts {
    pub steps: u32,
    pub forks: u32,
    pub errors: BTreeMap<String, u32>,
    /// Why branches ended, by reason.
    pub ends: BTreeMap<String, u32>,
}

/// What one instruction left the branch with.
enum Next {
    Go,
    Fork(Vec<u32>),
    ScenarioEnd,
    Done(String),
}

/// Runs one instruction of `branch`; also returns the label it entered.
fn step<W: Watch>(branch: &mut Branch<'_, W>, seen: &mut Walk<W>) -> (Next, Option<String>) {
    let Branch {
        vm,
        natives,
        watched,
        page,
        ..
    } = branch;
    let mut listener = Listener {
        watch: &mut seen.watch,
        entered: None,
    };
    let stop = vm.run(natives, &mut listener, 1);
    let entered = listener.entered;
    for command in std::mem::take(&mut natives.commands) {
        seen.pages.extend(page.take(&command));
        seen.watch.command(watched, natives, &command);
        natives.standing.take(&command);
    }
    if let Ok(Stop::Wait(wait)) = &stop {
        seen.watch.wait(watched, wait);
    }
    let next = match stop {
        Ok(
            Stop::Budget
            | Stop::Wait(
                Wait::Key
                | Wait::Time(_)
                | Wait::Transition
                | Wait::Layers
                | Wait::Layer { .. }
                | Wait::TitlePoint
                | Wait::Effect,
            ),
        ) => Next::Go,
        Ok(Stop::Wait(Wait::Movie)) => {
            natives.end_movie(&mut seen.watch);
            Next::Go
        }
        Ok(Stop::Wait(Wait::Unanswered)) => {
            let texts = natives.unanswered_texts();
            let texts = texts.into_iter().map(str::to_owned).collect();
            seen.choices.insert(texts);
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
            *seen.cuts.errors.entry(kind.clone()).or_default() += 1;
            Next::Done(kind)
        }
    };
    (next, entered)
}

struct Branch<'a, W: Watch> {
    vm: Vm<'a>,
    natives: Natives<'a>,
    label: String,
    pass: u32,
    watched: W::Branch,
    page: Shown,
}

fn forks<'a, W: Watch>(branch: &Branch<'a, W>, picks: &[u32], watch: &mut W) -> Vec<Branch<'a, W>> {
    picks
        .iter()
        .filter_map(|&picked| {
            let mut natives = branch.natives.clone();
            let mut vm = branch.vm.clone();
            let value = natives.answer(picked, watch).ok()?;
            vm.set_result(value).ok()?;
            Some(Branch {
                vm,
                natives,
                label: branch.label.clone(),
                pass: branch.pass,
                watched: branch.watched.clone(),
                page: branch.page.clone(),
            })
        })
        .collect()
}

/// Runs `first` and its forks; `cross` says whether entering a label ends the branch.
fn walk<'a, W: Watch>(
    first: Branch<'a, W>,
    exec: &'a Exec,
    seen: &mut Walk<W>,
    mut cross: impl FnMut(&Branch<'a, W>, &str) -> bool,
) {
    let mut queue = vec![first];
    let mut made = 1;
    while let Some(mut branch) = queue.pop() {
        seen.watch.starts(&branch.label);
        let mut steps = 0;
        loop {
            if steps >= BRANCH_STEPS {
                seen.cuts.steps += 1;
                break;
            }
            steps += 1;
            let (next, entered) = step(&mut branch, seen);
            if let Some(label) = entered {
                if label != branch.label && cross(&branch, &label) {
                    *seen.cuts.ends.entry("crossed".to_owned()).or_default() += 1;
                    break;
                }
                branch.label = label;
            }
            match next {
                Next::Go => {}
                Next::Fork(picks) => {
                    let mut new = forks(&branch, &picks, &mut seen.watch);
                    let room = START_BRANCHES.saturating_sub(made);
                    if new.len() > room {
                        seen.cuts.forks += u32::try_from(new.len() - room).unwrap_or(u32::MAX);
                        new.truncate(room);
                    }
                    made += new.len();
                    queue.extend(new);
                    break;
                }
                Next::ScenarioEnd if replay(&mut branch, exec).is_some() => {
                    seen.watch.starts(&branch.label);
                }
                Next::ScenarioEnd => {
                    *seen
                        .cuts
                        .ends
                        .entry(format!("scenario end pass {}", branch.pass))
                        .or_default() += 1;
                    break;
                }
                Next::Done(reason) => {
                    *seen
                        .cuts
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
fn replay<W: Watch>(branch: &mut Branch<'_, W>, exec: &Exec) -> Option<()> {
    if branch.pass == 0 || branch.pass >= PLAY_PASSES {
        return None;
    }
    engine::play(&mut branch.vm, exec, title::SCENARIO, 1).ok()?;
    branch.pass += 1;
    title::SCENARIO.clone_into(&mut branch.label);
    branch.page = played();
    Some(())
}

/// The window as the title leaves it: the engine's `clear` ends on the default frame.
fn played() -> Shown {
    Shown {
        frame: Some(engine::message_window::DEFAULT_FRAME.to_owned()),
        ..Shown::default()
    }
}

/// Variable memory as a key: a label entered again with the same variables runs the same way.
fn memory_hash(vm: &Vm<'_>) -> u64 {
    let mut hasher = std::hash::DefaultHasher::new();
    vm.state().memory.hash(&mut hasher);
    hasher.finish()
}

/// The labels a story part starts at: neither the compiler's own nor a function's.
#[must_use]
pub fn named_labels(exec: &Exec) -> Vec<&str> {
    exec.labels
        .iter()
        .map(|label| label.name.as_str())
        .filter(|name| !name.starts_with('$') && exec.function(name).is_none())
        .collect()
}

/// What the label walk and the play walk saw.
pub struct Walks<W> {
    pub labels: Walk<W>,
    pub play: Walk<W>,
    /// Label -> the variable states the play walk entered it with.
    pub reached: BTreeMap<String, BTreeSet<u64>>,
}

/// Runs both walks, each watched by a `W` of its own.
///
/// # Errors
/// When a label or the scenario cannot start.
pub fn walks<W: Watch>(exec: &Exec) -> Result<Walks<W>, String> {
    let mut labels = Walk::<W>::default();
    let all_ages = exec
        .variable(format::splice::ALL_AGES)
        .map(|variable| variable.address);
    let ways = std::iter::once(None).chain(all_ages.map(Some));
    let starts = ways.flat_map(|way| {
        named_labels(exec)
            .into_iter()
            .map(move |label| (label, way))
    });
    for (label, way) in starts {
        let mut vm = Vm::new(exec);
        vm.start_label(label).map_err(|error| error.to_string())?;
        if let Some(address) = way {
            vm.set_variable(address, 1)
                .map_err(|error| error.to_string())?;
        }
        let first = Branch {
            vm,
            natives: Natives::new(exec, Vec::new()),
            label: label.to_owned(),
            pass: 0,
            watched: W::Branch::default(),
            page: Shown::default(),
        };
        walk(first, exec, &mut labels, |_, _| true);
    }

    let mut play = Walk::<W>::default();
    let mut reached: BTreeMap<String, BTreeSet<u64>> = BTreeMap::new();
    let mut capped = 0u32;
    for f in [0, 1] {
        let mut vm = Vm::new(exec);
        engine::play(&mut vm, exec, title::SCENARIO, f)?;
        let first = Branch {
            vm,
            natives: Natives::new(exec, Vec::new()),
            label: title::SCENARIO.to_owned(),
            pass: 1,
            watched: W::Branch::default(),
            page: played(),
        };
        walk(first, exec, &mut play, |branch, label| {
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
    play.cuts
        .ends
        .insert("capped at the state limit".to_owned(), capped);
    Ok(Walks {
        labels,
        play,
        reached,
    })
}

/// Every page the walks saw, the label walk's first, then the play walk's.
///
/// # Errors
/// As [`walks`].
pub fn pages(exec: &Exec) -> Result<[BTreeSet<Shown>; 2], String> {
    let walks = walks::<Pages>(exec)?;
    Ok([walks.labels.pages, walks.play.pages])
}
