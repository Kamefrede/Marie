//! `tools route-walk <data-dir> <global.dat|fresh> <picks|-> <label>...`: plays each label headless as
//! `marie --play --label` does, skip held, across labels until the scenario ends and the script is back at the title,
//! then prints the labels it entered, each choice's enabled options and pick, and every script global the run would
//! write to the system file, as `name=hex`. Labels, option numbers and bytes only, never game text.
//!
//! The run starts from `global.dat`'s globals (the PC's file format), or from none with `fresh`. `picks` is a
//! comma-separated list of option numbers answered in order; a choice past the list takes its first enabled option.
//!
//! `tools global-dump <global.dat>` prints a PC global save's records the same way, to compare with a walk's.

use std::fmt::Write as _;
use std::path::Path;

use engine::Engine;
use format::exec::Exec;
use gfx::TextureId;
use trace::{Event, Sink};

use crate::archives::Archives;
use crate::engine_sweep::Measure;

/// Frames one walk may take: a whole ending's labels under the skip.
const CAP_FRAMES: u64 = 400_000;

#[derive(Default)]
struct Walk {
    labels: Vec<String>,
    /// Each answered choice's option count, shown and hidden alike.
    counts: Vec<u32>,
    /// Each label entered with the message ids shown in it, in order.
    messages: Vec<(String, Vec<u32>)>,
}

impl Sink for Walk {
    fn event(&mut self, event: &Event<'_>) {
        match event {
            Event::Label { name } if self.labels.last().is_none_or(|last| last != name) => {
                self.labels.push((*name).to_owned());
                self.messages.push(((*name).to_owned(), Vec::new()));
            }
            Event::Msg { index, .. } => {
                if let Some((_, ids)) = self.messages.last_mut() {
                    ids.push(*index);
                }
            }
            Event::Choice { count, .. } => self.counts.push(*count),
            _ => {}
        }
    }
}

/// Where a walk stops.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Until {
    /// The scenario's end, back at the title.
    Title,
    /// The first label after the start label.
    Crossed,
}

/// What one walk saw.
pub struct Walked {
    pub labels: Vec<String>,
    /// Each label entered with the message ids shown in it.
    pub messages: Vec<(String, Vec<u32>)>,
    /// Each choice met: the label it sat in, its option count, its enabled options and the pick.
    pub choices: Vec<(String, u32, Vec<u32>, u32)>,
    /// Whether the scenario ended and the title came back before the cap.
    pub ended: bool,
    pub globals: Vec<(String, Vec<u8>)>,
}

/// Walks `label` from `global` (a PC global save's bytes) with `picks`.
///
/// # Errors
/// When the engine cannot start or a step fails.
pub fn walk(
    exec: &Exec,
    archives: &Archives,
    global: &[u8],
    label: &str,
    picks: &[u32],
    until: Until,
) -> Result<Walked, String> {
    let mut engine = Engine::new(exec, Vec::new(), TextureId(0))?;
    if let Ok(table) = archives.read(engine::translation::PATH) {
        engine.run.translation = table;
    }
    engine.run.mode = engine::Mode::Play;
    engine.load_global(global)?;
    let mut store = saves::slot::Memory::default();
    engine.load_system(&mut store)?;
    engine.set_config("SkipMode", "all".to_owned());
    engine.set_config("SkipSpeedHigh", "TRUE".to_owned());
    engine.run.jump = Some(label.to_owned());
    let mut pictures = Measure::new(archives);
    let mut sink = Walk::default();
    let mut choices = Vec::new();
    let mut ended = false;
    while engine.frame < CAP_FRAMES && engine.end.is_none() {
        let at = sink.labels.iter().position(|name| name == label);
        let entered = at.is_some();
        if entered && (engine.title.is_some() || engine.logo.is_some()) {
            ended = true;
            break;
        }
        if until == Until::Crossed && at.is_some_and(|at| at + 1 < sink.labels.len()) {
            break;
        }
        if let Some(enabled) = engine.choice().map(<[u32]>::to_vec) {
            let picked = picks
                .get(choices.len())
                .copied()
                .or_else(|| enabled.first().copied())
                .unwrap_or(0);
            let at = sink.labels.last().cloned().unwrap_or_default();
            engine.answer(picked, &mut sink)?;
            choices.push((at, 0, enabled, picked));
        }
        engine.skip.held = entered;
        engine.step(&mut sink, &mut pictures)?;
        engine.file_io(&mut store, &mut pictures)?;
        engine.audio.clear();
        engine.pages.clear();
    }
    for (choice, &count) in choices.iter_mut().zip(&sink.counts) {
        choice.1 = count;
    }
    engine.store_system(&mut store)?;
    let globals = match saves::system::load(&mut store)? {
        saves::system::Found::Read(system) => system.globals,
        _ => Vec::new(),
    };
    Ok(Walked {
        labels: sink.labels,
        messages: sink.messages,
        choices,
        ended,
        globals,
    })
}

/// Whether `label` is an `h` label (`_h` and a digit), which no walk starts at.
fn h_label(label: &str) -> bool {
    label
        .match_indices("_h")
        .any(|(at, _)| label[at + 2..].starts_with(|c: char| c.is_ascii_digit()))
}

/// The global save a walk starts from: `fresh` for none, else a PC `global.dat`'s bytes.
fn start_global(start: &str) -> Result<Vec<u8>, String> {
    if start == "fresh" {
        return Ok(0u32.to_le_bytes().to_vec());
    }
    std::fs::read(start).map_err(|error| format!("{start}: {error}"))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    })
}

/// The globals worth a line: those not all zero.
fn set_globals(globals: &[(String, Vec<u8>)]) -> String {
    globals
        .iter()
        .filter(|(_, bytes)| bytes.iter().any(|&byte| byte != 0))
        .map(|(name, bytes)| format!("{name}={}", hex(bytes)))
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn run(dir: &Path, start: &str, picks: &str, labels: &[String]) -> Result<(), String> {
    let archives = Archives::open(dir)?;
    let exec =
        Exec::parse(&archives.read("data/system/exec.dat")?).map_err(|error| error.to_string())?;
    let global = start_global(start)?;
    let picks = if picks == "-" {
        Vec::new()
    } else {
        picks
            .split(',')
            .map(|pick| pick.parse().map_err(|_| format!("bad pick {pick}")))
            .collect::<Result<Vec<u32>, String>>()?
    };
    for label in labels {
        if h_label(label) {
            return Err(format!("{label} is an h label: not run"));
        }
        let walked = walk(&exec, &archives, &global, label, &picks, Until::Title)?;
        println!("walk {label} ended {}", walked.ended);
        println!("  labels {}", walked.labels.join(","));
        for (name, ids) in &walked.messages {
            if let (Some(low), Some(high)) = (ids.iter().min(), ids.iter().max()) {
                println!("  messages {name} {low}-{high} count {}", ids.len());
            }
        }
        for (at, count, enabled, picked) in &walked.choices {
            println!("  choice in {at} options {count} enabled {enabled:?} picked {picked}");
        }
        println!("  globals {}", set_globals(&walked.globals));
    }
    Ok(())
}

pub fn dump(path: &Path) -> Result<(), String> {
    let bytes = std::fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let records: Vec<(String, Vec<u8>)> = format::global::records(&bytes)?
        .into_iter()
        .map(|record| (record.name, record.value.to_vec()))
        .collect();
    println!("globals {}", set_globals(&records));
    Ok(())
}

/// Choices one label may fork into.
const LABEL_FORKS: usize = 32;

/// Every choice site of every named label but the `h` ones, from `start`: each run goes until it crosses into another
/// label, and each choice's enabled options are each taken once, the choices before it taking their first.
pub fn choices(dir: &Path, start: &str) -> Result<(), String> {
    let archives = Archives::open(dir)?;
    let exec =
        Exec::parse(&archives.read("data/system/exec.dat")?).map_err(|error| error.to_string())?;
    let global = start_global(start)?;
    for label in crate::script_sweep::named_labels(&exec) {
        if h_label(label) {
            continue;
        }
        let first = match walk(&exec, &archives, &global, label, &[], Until::Crossed) {
            Ok(first) => first,
            Err(error) => {
                println!("label {label} err {error}");
                continue;
            }
        };
        for (site, (at, count, enabled, _)) in first.choices.iter().enumerate() {
            let earlier: Vec<u32> = first.choices[..site]
                .iter()
                .map(|choice| choice.3)
                .collect();
            let mut leads = Vec::new();
            for &option in enabled.iter().take(LABEL_FORKS) {
                let picks: Vec<u32> = earlier.iter().copied().chain([option]).collect();
                let next = match walk(&exec, &archives, &global, label, &picks, Until::Crossed) {
                    Ok(forked) => forked
                        .labels
                        .iter()
                        .skip_while(|name| name.as_str() != label)
                        .nth(1)
                        .cloned()
                        .unwrap_or_else(|| "-".to_owned()),
                    Err(error) => format!("err {error}"),
                };
                leads.push(format!("{option}:{next}"));
            }
            println!(
                "site {label} #{site} in {at} options {count} enabled {enabled:?} leads {}",
                leads.join(" ")
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::h_label;

    #[test]
    fn h_labels_are_an_h_and_a_digit() {
        assert!(h_label("r_3v2_h01"));
        assert!(h_label("ka_11_h05"));
        assert!(!h_label("re_9_9_h"));
        assert!(!h_label("ma_7_ma_7i"));
    }
}
