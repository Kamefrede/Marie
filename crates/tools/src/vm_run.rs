//! `tools vm-run`: runs the 18+ script headless from the reference's start point, with stub natives that log their
//! calls, and writes Marie's behaviour trace.

use std::fs::File;
use std::io::BufWriter;
use std::path::Path;

use format::exec::{Exec, Function};
use trace::{Arg, Event, Sink, WaitKind, Writer};
use vm::{DATA_BASE, Natives, Outcome, Stop, Vm};

/// Instructions per frame before the VM yields to the frame step.
const STEP_BUDGET: u32 = 200_000;
const FRAME_MS: u64 = 1000 / 30;
/// Message codes the script's helpers send through `FrameLayer_SendMessage` (`_ms_page`, `_ms_pause`, `MALIE_WAIT`).
const MESSAGE_PAGE: u32 = 220;
const MESSAGE_PAUSE: u32 = 221;
const MESSAGE_WAIT: u32 = 106;
/// The dialog `main` opens for the title screen.
const TITLE_DIALOG: u32 = 441;

enum Wait {
    /// A key wait; headless runs advance it on the next frame.
    Key,
    Time(u32),
    Dialog(u32),
}

struct Stubs<'a> {
    exec: &'a Exec,
    arguments: Vec<Arg>,
}

impl Stubs<'_> {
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
            ("FrameLayer_SendMessage", [_, MESSAGE_WAIT, ms, ..]) => {
                outcome.wait = Some(Wait::Time(*ms));
            }
            _ => {}
        }
        outcome
    }
}

pub fn run(data_dir: &Path, out: &Path, max_frames: u64) -> Result<(), String> {
    let archives = crate::archives::Archives::open(data_dir)?;
    let exec =
        Exec::parse(&archives.read("data/system/exec.dat")?).map_err(|error| error.to_string())?;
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
        ],
    );
    let mut stubs = Stubs {
        exec: &exec,
        arguments: Vec::new(),
    };
    let mut vm = Vm::new(&exec);
    vm.start_label("main").map_err(|error| error.to_string())?;
    let mut title_done = false;
    let mut frame = 0;
    let mut wait_frames = 0u64;
    let end = loop {
        if frame >= max_frames {
            break "frame limit";
        }
        writer.set_time(frame * FRAME_MS, frame);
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
        match vm.run(&mut stubs, &mut writer, STEP_BUDGET) {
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
                wait_frames = u64::from(ms).div_ceil(FRAME_MS).max(1);
            }
            // The reference's title (dialog 441) starts the game by running label `maliescenario` afresh: its trace
            // shows none of `main@adv`'s natives after the dialog, and `maliescenario`'s prologue comes next.
            Ok(Stop::Wait(Wait::Dialog(TITLE_DIALOG))) if !title_done => {
                title_done = true;
                vm.start_label("maliescenario")
                    .map_err(|error| error.to_string())?;
            }
            Ok(Stop::Budget | Stop::Wait(Wait::Dialog(_))) => {}
            Ok(Stop::End) => break "script ended",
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
