//! `tools vm-run`: runs the script headless with stub natives that log their calls, and writes Marie's behaviour
//! trace.

use std::fs::File;
use std::io::BufWriter;
use std::path::Path;

use format::exec::{Exec, Function};
use trace::{Arg, Event, Sink, WaitKind, Writer};
use vm::{DATA_BASE, Natives, Outcome, Stop, Vm};

const STEP_BUDGET: u32 = 200_000;
const MESSAGE_PAGE: u32 = 220;
const MESSAGE_PAUSE: u32 = 221;
const MESSAGE_WAIT: u32 = 106;
/// Open a choice, add one option, show it. An option's third argument is its index, with `OPTION_ENABLED` set when the
/// reader may pick it.
const MESSAGE_CHOICE_OPEN: u32 = 115;
const MESSAGE_CHOICE_OPTION: u32 = 116;
const MESSAGE_CHOICE_SHOW: u32 = 117;
const OPTION_ENABLED: u32 = 0x1_0000;
const MESSAGE_SCENARIO_END: u32 = 1000;

enum Wait {
    Key,
    Time(u32),
    Dialog(u32),
    ScenarioEnd,
}

enum Unanswered {
    LogEnded,
    NotEnabled(u32),
}

struct Stubs<'a> {
    exec: &'a Exec,
    arguments: Vec<Arg>,
    options: Option<Vec<u32>>,
    shown: Option<Vec<u32>>,
    picks: std::vec::IntoIter<u32>,
    unanswered: Option<Unanswered>,
    result: u32,
}

impl<'a> Stubs<'a> {
    fn new(exec: &'a Exec, picks: Vec<u32>) -> Self {
        Self {
            exec,
            arguments: Vec::new(),
            options: None,
            shown: None,
            picks: picks.into_iter(),
            unanswered: None,
            result: 0,
        }
    }

    fn data(&self, value: u32) -> Option<String> {
        let offset = value.checked_sub(DATA_BASE)?;
        let units = self.exec.data_utf16(offset)?;
        Some(String::from_utf16_lossy(&units))
    }
}

impl<S: Sink> Natives<S> for Stubs<'_> {
    type Wait = Wait;

    fn call(&mut self, function: &Function, args: &[u32], sink: &mut S) -> Outcome<Wait> {
        let data_len = u32::try_from(self.exec.data.len()).unwrap_or(u32::MAX);
        self.arguments.clear();
        self.arguments.extend(
            args.iter()
                .map(|&value| match value.checked_sub(DATA_BASE) {
                    Some(offset) if offset < data_len => Arg::Data(offset),
                    _ => Arg::Int(value),
                }),
        );
        sink.event(&Event::Native {
            name: &function.name,
            args: &self.arguments,
        });
        let first = args.first().copied().unwrap_or(0);
        let mut outcome = Outcome {
            value: 0,
            wait: None,
        };
        match (function.name.as_str(), args) {
            ("tag", [text, ..]) => {
                if let Some(text) = self.data(*text) {
                    let (name, attrs) = crate::tag_text::parse(&text);
                    sink.event(&Event::Tag {
                        name,
                        attrs: &attrs,
                    });
                }
            }
            ("qj_flag", _) => outcome.value = first,
            ("System_GetScreen", _) => outcome.value = 0x5000_0000 | first,
            ("MalieSystem_OpenDialog", _) => outcome.wait = Some(Wait::Dialog(first)),
            ("FrameLayer_SendMessage", [_, MESSAGE_PAGE | MESSAGE_PAUSE, ..]) => {
                outcome.wait = Some(Wait::Key);
            }
            ("FrameLayer_SendMessage", [_, MESSAGE_SCENARIO_END, ..]) => {
                outcome.wait = Some(Wait::ScenarioEnd);
            }
            ("FrameLayer_SendMessage", [_, MESSAGE_WAIT, ms, ..]) => {
                outcome.wait = Some(Wait::Time(*ms));
            }
            ("FrameLayer_SendMessage", [_, MESSAGE_CHOICE_OPEN, ..]) => {
                self.options = Some(Vec::new());
            }
            ("FrameLayer_SendMessage", [_, MESSAGE_CHOICE_OPTION, id, ..]) => {
                if let Some(options) = &mut self.options {
                    options.push(*id);
                }
            }
            ("FrameLayer_SendMessage", [_, MESSAGE_CHOICE_SHOW, ..]) => {
                self.shown = self.options.take();
            }
            ("System_GetResult", _) => {
                outcome.value = std::mem::take(&mut self.result);
                if let Some(options) = self.shown.take() {
                    let pick = self.picks.next();
                    let enabled = pick
                        .and_then(|picked| options.get(picked as usize))
                        .is_some_and(|word| word & OPTION_ENABLED != 0);
                    let (Some(picked), true) = (pick, enabled) else {
                        self.unanswered =
                            Some(pick.map_or(Unanswered::LogEnded, Unanswered::NotEnabled));
                        outcome.wait = Some(Wait::Key);
                        return outcome;
                    };
                    let count = u32::try_from(options.len()).unwrap_or(u32::MAX);
                    sink.event(&Event::Choice { count, picked });
                    outcome.value = picked;
                }
            }
            _ => {}
        }
        outcome
    }
}

fn read_picks(inputs: &Path) -> Result<Vec<u32>, String> {
    let text = std::fs::read_to_string(inputs)
        .map_err(|error| format!("{}: {error}", inputs.display()))?;
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .enumerate()
        .map(|(number, line)| {
            let value: serde_json::Value = serde_json::from_str(line)
                .map_err(|error| format!("{} line {}: {error}", inputs.display(), number + 1))?;
            match (
                value.get("k").and_then(serde_json::Value::as_str),
                value.get("picked").and_then(serde_json::Value::as_u64),
            ) {
                (Some("choice"), Some(picked)) => u32::try_from(picked).map_err(|_| {
                    format!("{} line {}: pick too large", inputs.display(), number + 1)
                }),
                _ => Err(format!(
                    "{} line {}: expected {{\"k\":\"choice\",\"picked\":<index>}}",
                    inputs.display(),
                    number + 1
                )),
            }
        })
        .collect()
}

/// Starts with every global at 0, as the PC does without a `global.dat`.
fn start(exec: &Exec) -> Result<Vm<'_>, String> {
    let mut vm = Vm::new(exec);
    vm.start_label("main").map_err(|error| error.to_string())?;
    Ok(vm)
}

fn open_title(vm: &mut Vm<'_>, exec: &Exec) -> Result<Option<String>, String> {
    let address = |name: &str| {
        exec.variable(name)
            .map(|variable| variable.address)
            .ok_or_else(|| format!("exec.dat has no variable {name}"))
    };
    let seen = vm
        .variable(address("g_pro")?)
        .is_some_and(|value| value != 0);
    match title::open(seen).unwrap_or(title::press(title::FOCUSED)) {
        title::Action::PlayLabel { label, f } => {
            engine::play(vm, exec, label, f)?;
            Ok(None)
        }
        title::Action::End => Ok(Some("title button end ends the game".to_owned())),
        title::Action::Load => Ok(Some(
            "title button load opens the Load screen, which a VM run has no store for".to_owned(),
        )),
        title::Action::Config => Ok(Some(
            "title button config opens the Config screen, which a VM run has no screen for"
                .to_owned(),
        )),
        title::Action::Extra | title::Action::Story => Ok(Some(
            "title button extra opens the Extra screen, which a VM run has no screen for"
                .to_owned(),
        )),
    }
}

pub fn run(data_dir: &Path, out: &Path, max_frames: u64, inputs: &Path) -> Result<(), String> {
    let picks = read_picks(inputs)?;
    let archives = crate::archives::Archives::open(data_dir)?;
    let exec = archives.script()?;
    let file = File::create(out).map_err(|error| format!("{}: {error}", out.display()))?;
    let mounted = archives.mounted.join(",");
    let data_len = exec.data.len().to_string();
    let mut writer = Writer::new(
        BufWriter::new(file),
        &[
            ("producer", "marie"),
            ("mode", "compare"),
            ("title", "dies-irae"),
            ("edition", "data4"),
            ("archives", &mounted),
            ("vm_data_len", &data_len),
            ("start", "label:main"),
            ("inputs", &inputs.display().to_string()),
        ],
    );
    let mut stubs = Stubs::new(&exec, picks);
    let mut vm = start(&exec)?;
    let mut frame = 0;
    let mut wait_frames = 0u64;
    let end = loop {
        if frame >= max_frames {
            break "frame limit".to_owned();
        }
        writer.set_time(engine::frame_time(frame) / 1000, frame);
        if wait_frames > 0 {
            wait_frames -= 1;
            if wait_frames == 0 {
                writer.event(&Event::Wait {
                    begin: false,
                    kind: WaitKind::Time,
                    ms: None,
                });
            }
            frame += 1;
            continue;
        }
        let stop = vm.run(&mut stubs, &mut writer, STEP_BUDGET);
        match stubs.unanswered {
            Some(Unanswered::LogEnded) => {
                break "a choice the input log does not answer".to_owned();
            }
            Some(Unanswered::NotEnabled(picked)) => {
                break format!("the input log picks option {picked}, not an enabled option");
            }
            None => {}
        }
        match stop {
            Ok(Stop::Wait(Wait::Key)) => {
                writer.event(&Event::Wait {
                    begin: true,
                    kind: WaitKind::Key,
                    ms: None,
                });
                writer.event(&Event::Wait {
                    begin: false,
                    kind: WaitKind::Key,
                    ms: None,
                });
            }
            Ok(Stop::Wait(Wait::Time(ms))) => {
                writer.event(&Event::Wait {
                    begin: true,
                    kind: WaitKind::Time,
                    ms: Some(ms),
                });
                wait_frames = engine::timed_wait_end(frame, ms) - frame;
            }
            Ok(Stop::Wait(Wait::ScenarioEnd)) => {
                stubs.result = engine::return_to_title(&mut vm, &exec)?;
            }
            Ok(Stop::Wait(Wait::Dialog(title::DIALOG))) => {
                if let Some(end) = open_title(&mut vm, &exec)? {
                    break end;
                }
            }
            Ok(Stop::Budget | Stop::Wait(Wait::Dialog(_))) => {}
            Ok(Stop::End) => break "script ended".to_owned(),
            Err(error) => {
                writer.finish().map_err(|error| error.to_string())?;
                return Err(format!("frame {frame}: VM error {error}"));
            }
        }
        frame += 1;
    };
    writer.finish().map_err(|error| error.to_string())?;
    println!("archives {mounted}; stopped at frame {frame}: {end}");
    Ok(())
}
