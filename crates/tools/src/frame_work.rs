//! `tools frame-work <data-dir> <pages> <label>...`: the most work one frame does, over `pages` pages read from each label
//! and over as many skipped: letters laid out, glyphs baked, commands applied and those with pictures. Fails past
//! [`BUDGETS`]. Counts only, never game text.
//!
//! `--all-ages` before the labels turns the 18+ scenes off.
//!
//! Counts are the same on every machine, so a budget on them holds where a time would not. The frame a route starts on
//! is left out: it lays out the first page with nothing ahead, under the boot's black.

use std::path::Path;

use engine::{Engine, Input};
use format::exec::Exec;
use format::splice::ALL_AGES;
use gfx::{DrawList, TextureId};
use scene::page::{BAKES_AHEAD, Story};
use scene::text::Labels;
use trace::{Event, Sink};

use crate::archives::Archives;
use crate::engine_sweep::{Measure, font_files, start};

/// Frames a reader takes a page: half a second.
const READ_FRAMES: u64 = 15;
/// Frames a page may take on average before the walk counts as stuck.
const PAGE_FRAMES: u64 = 3_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pace {
    Read,
    Skip,
}

/// The most a frame may do: what 1,000 pages from each of `r_1`, `r_1_1_d`, `re_12_12_e` and `ma_13_13_r2`, and 160 from
/// `ka_13_13_m` and `r_1_1_b`, whose choice stands on page 144, took on 2026-12-24. A glyph baked costs about a millisecond on the Vita (an estimate from counts).
const BUDGETS: [(Pace, Work); 2] = [
    (
        Pace::Read,
        Work {
            letters: 1_364,
            glyphs: BAKES_AHEAD,
            late: 0,
            commands: 9,
            pictures: 5,
        },
    ),
    (
        Pace::Skip,
        Work {
            letters: 1_364,
            glyphs: 6,
            late: 4,
            commands: 21,
            pictures: 11,
        },
    ),
];

/// Work done, a frame's or the most any frame did of each kind.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Work {
    letters: usize,
    /// Baked ahead and late.
    glyphs: usize,
    /// Baked on the frame that draws them.
    late: usize,
    commands: u32,
    pictures: u32,
}

impl Work {
    fn most(self, other: Self) -> Self {
        Self {
            letters: self.letters.max(other.letters),
            glyphs: self.glyphs.max(other.glyphs),
            late: self.late.max(other.late),
            commands: self.commands.max(other.commands),
            pictures: self.pictures.max(other.pictures),
        }
    }
}

/// Counts pages.
#[derive(Default)]
struct Pages(u64);

impl Sink for Pages {
    fn event(&mut self, event: &Event<'_>) {
        self.0 += u64::from(matches!(event, Event::Msg { .. }));
    }
}

/// A renderer that holds nothing.
struct Nowhere;

impl gfx::Renderer for Nowhere {
    type Error = ();

    fn upload(&mut self, _: u32, _: u32, _: &[u8]) -> Result<TextureId, ()> {
        Ok(TextureId(0))
    }

    fn update(&mut self, _: TextureId, _: &[u8]) -> Result<(), ()> {
        Ok(())
    }

    fn write(&mut self, _: TextureId, _: [u32; 2], _: [u32; 2], _: &[u8]) -> Result<(), ()> {
        Ok(())
    }

    fn bake_ahead(&mut self, _: TextureId, _: gfx::Filter) -> Result<(), ()> {
        Ok(())
    }

    fn submit(&mut self, _: &DrawList) -> Result<(), ()> {
        Ok(())
    }

    fn read_frame(&mut self) -> Result<Vec<u8>, ()> {
        Ok(Vec::new())
    }
}

/// The letters and glyphs `story` and the engine's own page splits did so far.
fn text_work(story: &Story, engine: &Engine<'_>) -> [usize; 3] {
    let split = engine
        .run
        .fonts
        .as_ref()
        .map_or(0, |fonts| fonts.work.letters);
    let bakes = story.bakes;
    [
        story.work().letters + split,
        bakes.ahead + bakes.late,
        bakes.late,
    ]
}

/// The most of each kind a frame does over `pages` pages from `label`.
fn walk(
    exec: &Exec,
    archives: &Archives,
    label: &str,
    pages: u64,
    pace: Pace,
    all_ages: bool,
) -> Result<Work, String> {
    let mut engine = start(exec, archives, label, false)?;
    if all_ages {
        engine.load_global(&crate::global_save::flags_of(&[(ALL_AGES, 1)]))?;
    }
    engine.set_config("SkipMode", "all".to_owned());
    let (symbols, inline) = font_files(archives)?;
    let mut story = Story::new(symbols.clone(), inline, &mut Nowhere)?;
    let mut labels = Labels::new(symbols, &mut Nowhere).map_err(|error| format!("{error:?}"))?;
    let mut pictures = Measure::new(archives);
    let mut slots = saves::slot::Memory::default();
    let mut sink = Pages::default();
    let mut most = Work::default();
    while sink.0 < pages {
        if engine.end.is_some() || engine.frame > pages * PAGE_FRAMES {
            return Err(format!(
                "{label} {pace:?} stopped at page {} frame {}",
                sink.0, engine.frame
            ));
        }
        let before = text_work(&story, &engine);
        if let Some(enabled) = engine.choice().map(<[u32]>::to_vec) {
            engine.answer(enabled.first().copied().unwrap_or(0), &mut sink)?;
        } else if pace == Pace::Read && engine.frame.is_multiple_of(READ_FRAMES) {
            engine.input(Input::Confirm, &mut sink)?;
        }
        engine.skip.held = pace == Pace::Skip;
        let first = sink.0 == 0;
        let mut list = engine.step(&mut sink, &mut pictures)?;
        engine.file_io(&mut slots, &mut pictures);
        engine.audio.clear();
        engine.pages.clear();
        story.show(
            exec,
            &engine.shown(),
            engine.screen().unwrap_or(0..usize::MAX),
        )?;
        let log = engine.run.backlog.entries().map(engine::backlog::logged);
        story.prepare(exec, &engine.ahead, log, BAKES_AHEAD, &mut Nowhere)?;
        let shown = (engine.reveal(), engine.text_alpha());
        story.draw(&mut list, &engine.marks, shown, &mut labels, &mut Nowhere)?;
        if first {
            continue;
        }
        let after = text_work(&story, &engine);
        let [letters, glyphs, late] = std::array::from_fn(|kind| after[kind] - before[kind]);
        most = most.most(Work {
            letters,
            glyphs,
            late,
            commands: engine.times.commands,
            pictures: engine.times.pictures,
        });
    }
    Ok(most)
}

pub fn run(dir: &Path, pages: &str, labels: &[String]) -> Result<(), String> {
    let pages = pages
        .parse()
        .map_err(|_| format!("bad page count {pages}"))?;
    let archives = Archives::open(dir)?;
    let exec = archives.script()?;
    let (all_ages, labels) = match labels {
        [flag, labels @ ..] if flag == "--all-ages" => (true, labels),
        labels => (false, labels),
    };
    let mut over = Vec::new();
    for label in labels {
        for (pace, budget) in BUDGETS {
            let most = walk(&exec, &archives, label, pages, pace, all_ages)?;
            println!("{label} {pace:?} {most:?}");
            if most.most(budget) != budget {
                over.push(format!("{label} {pace:?}: {most:?} is over {budget:?}"));
            }
        }
    }
    if over.is_empty() {
        Ok(())
    } else {
        Err(over.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    #[test]
    #[ignore = "needs the r18 data4.dat in MARIE_DATA4"]
    fn no_frame_of_the_sample_labels_does_more_than_its_budget() {
        let data4 = PathBuf::from(std::env::var_os("MARIE_DATA4").expect("set MARIE_DATA4"));
        let dir = data4.parent().unwrap();
        std::thread::scope(|scope| {
            let choice = ("r_1_1_b", "160");
            let labels = ["r_1", "r_1_1_d", "re_12_12_e", "ma_13_13_r2", "ka_13_13_m"];
            for (label, pages) in labels
                .map(|label| (label, "100"))
                .into_iter()
                .chain([choice])
            {
                scope.spawn(move || super::run(dir, pages, &[label.to_owned()]).unwrap());
            }
        });
    }
}
