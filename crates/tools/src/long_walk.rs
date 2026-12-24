//! `tools long-walk <data-dir> <pages> [<start-label>]`: hours of play, headless and unpaced. Plays from
//! `start-label` (`r_1` by default) as `marie --play --label` does, skip held, to the scenario's end, then again with
//! the system file the run wrote, each route taking another enabled option at every choice (route `k` takes the
//! `k`-th enabled option, wrapping, and a choice met again in the same route the next one, so a hub's loop moves on), until `pages` pages have shown. Every 1,000 pages it prints the process's
//! resident and peak memory, its open files and the engine's own lists. Counts and sizes only, never game text.
//!
//! Pictures are measured, never decoded ([`Measure`]), so the GPU side is not in these numbers.

use std::collections::HashMap;
use std::path::Path;

use engine::Engine;
use format::exec::Exec;
use gfx::TextureId;
use trace::{Event, Sink};

use crate::archives::Archives;
use crate::engine_sweep::Measure;

/// Pages between two reports.
const EVERY: u64 = 1_000;
/// Frames one route may take before the walk calls it stuck.
const ROUTE_FRAMES: u64 = 2_000_000;

struct Count {
    pages: u64,
    start: String,
    /// Whether this route has entered the start label.
    entered: bool,
    label: String,
    last_msg: u32,
}

impl Sink for Count {
    fn event(&mut self, event: &Event<'_>) {
        match event {
            Event::Msg { index, .. } => {
                self.pages += 1;
                self.last_msg = *index;
            }
            Event::Label { name } => {
                self.entered |= *name == self.start;
                (*name).clone_into(&mut self.label);
            }
            _ => {}
        }
    }
}

/// The `/proc/self/status` field `name`, in KiB.
fn status_kib(status: &str, name: &str) -> u64 {
    status
        .lines()
        .find_map(|line| line.strip_prefix(name))
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|kib| kib.parse().ok())
        .unwrap_or(0)
}

fn report(route: usize, sink: &Count, engine: &Engine<'_>) {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let fds = std::fs::read_dir("/proc/self/fd").map_or(0, Iterator::count);
    let run = &engine.run;
    println!(
        "pages {} route {route} label {} msg {} frame {} rss_kib {} peak_kib {} fds {fds} changes {} held_changes {} missing {} late_starts {} \
         late_layers {} backlog {} lists {}",
        sink.pages,
        sink.label,
        sink.last_msg,
        engine.frame,
        status_kib(&status, "VmRSS:"),
        status_kib(&status, "VmHWM:"),
        run.changes.count(),
        run.changes.held(),
        run.missing.len(),
        run.late_starts.len(),
        run.late_layers.len(),
        run.backlog.entries().len(),
        engine.list_lengths(),
    );
}

pub fn run(dir: &Path, pages: &str, start: Option<&str>) -> Result<(), String> {
    let pages: u64 = pages
        .parse()
        .map_err(|_| format!("bad page count {pages}"))?;
    let start = start.unwrap_or("r_1");
    let archives = Archives::open(dir)?;
    let exec =
        Exec::parse(&archives.read("data/system/exec.dat")?).map_err(|error| error.to_string())?;
    let translation = archives.read(engine::translation::PATH).unwrap_or_default();
    let mut store = saves::slot::Memory::default();
    let mut pictures = Measure::new(&archives);
    let mut sink = Count {
        pages: 0,
        start: start.to_owned(),
        entered: false,
        label: String::new(),
        last_msg: 0,
    };
    let mut next_report = EVERY;
    let mut route = 0;
    while sink.pages < pages {
        let mut engine = Engine::new(&exec, Vec::new(), TextureId(0))?;
        engine.run.translation.clone_from(&translation);
        engine.run.mode = engine::Mode::Play;
        engine.load_global(&0u32.to_le_bytes())?;
        engine.load_system(&mut store)?;
        engine.set_config("SkipMode", "all".to_owned());
        engine.set_config("SkipSpeedHigh", "TRUE".to_owned());
        engine.run.jump = Some(start.to_owned());
        sink.entered = false;
        let mut visits = HashMap::new();
        loop {
            if engine.frame >= ROUTE_FRAMES || engine.end.is_some() {
                return Err(format!(
                    "route {route} stopped at frame {} page {}",
                    engine.frame, sink.pages
                ));
            }
            let started = sink.entered;
            if started && (engine.title.is_some() || engine.logo.is_some()) {
                break;
            }
            if let Some(enabled) = engine.choice().map(<[u32]>::to_vec) {
                let visits = visits
                    .entry((sink.label.clone(), sink.last_msg))
                    .or_insert(0usize);
                let picked = enabled
                    .get((route + *visits) % enabled.len().max(1))
                    .copied()
                    .unwrap_or(0);
                *visits += 1;
                engine.answer(picked, &mut sink)?;
            }
            engine.skip.held = started;
            engine.step(&mut sink, &mut pictures)?;
            engine.file_io(&mut store, &mut pictures)?;
            engine.audio.clear();
            engine.pages.clear();
            if sink.pages >= next_report {
                report(route, &sink, &engine);
                next_report += EVERY;
            }
            if sink.pages >= pages {
                return Ok(());
            }
        }
        println!(
            "route {route} ended at page {} frame {}",
            sink.pages, engine.frame
        );
        engine.store_system(&mut store)?;
        route += 1;
    }
    Ok(())
}
