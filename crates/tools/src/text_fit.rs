//! `tools text-fit <data-dir> [--short-box | --ppem <n>]`: lays out every page, speaker and choice the script shows
//! and fails when one does not fit. It never prints game text.
//!
//! The options show that the check fails: `--short-box` takes boxes one line shorter than the layout fills, `--ppem`
//! draws the text at `n` px on the same lines.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use engine::choice_screen::{ChoiceOption, ChoiceScreen};
use engine::marks::Running;
use format::exec::Exec;
use format::splice::{Edition, Editions};
use format::tf::Aspect;
use glyph::raster::Bitmap;
use scene::story::{
    Column, Cut, Fonts, Key, OPTION_STYLE, OptionText, Page, Placed, SHORT, Screen, Source, Style,
    TALL, pen_end,
};
use scene::text::{Align, Item, voiced_items};

use install::walk::Shown;

type Rect = [f32; 4];

/// The solid part of the message window's art, for the short and the tall window.
const SHORT_PANEL: Rect = [129.0, 354.0, 834.0, 519.0];
const TALL_PANEL: Rect = [129.0, 24.0, 834.0, 519.0];
const NAME: Column = Column {
    left: 152.25,
    top: 333,
    width: 216.0,
    height: 35,
};
const BACKLOG: Column = Column {
    left: 206.25,
    top: 0,
    width: 650.25,
    height: i32::MAX,
};
const BACKLOG_NAME: Column = Column {
    left: 88.5,
    top: 0,
    width: 117.75,
    height: 28,
};
/// The largest size at which every speaker's name stays on one line.
const BACKLOG_NAME_STYLE: Style = Style {
    ppem: 16,
    pitch: 28,
};
const OVERHANG: f32 = 3.0;
const RUN_OVER: f32 = 6.0;
/// Two letters may share an edge fainter than this, of 255.
const INKED: u8 = 64;
const UNKNOWN: &str = " ?";
/// How far the plain art of `select.svg`'s picture lies inside its edges: at the sides, then at top and bottom.
const BUTTON_PLAIN: [f32; 2] = [0.0, 0.0];
const LINE: f32 = 2000.0;
const LISTED: usize = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Fault {
    LeavesPanel,
    LeavesSides,
    PastBottom,
    LinesOverlap,
    MeetsMark,
    MeetsCursor,
    MissingGlyph,
    EmptyScreen,
    TextDiffers,
    UnknownFrame,
    NameTooWide,
    BacklogNameTooWide,
    /// Reported by the choice's place among those met, as an option's text has no message id.
    OptionLeavesButton,
    OptionLacksGlyph,
}

#[derive(Default)]
struct Choices {
    counts: BTreeMap<usize, usize>,
    options: usize,
    over: usize,
    lacks: f32,
    widest: f32,
    room: f32,
}

struct Screens<'a>(&'a crate::archives::Archives);

impl engine::Pictures for Screens<'_> {
    fn picture(&mut self, name: &str) -> Result<Option<scene::Layer>, String> {
        Err(format!("no picture {name}"))
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, engine::MaskError> {
        Err(engine::MaskError::Failed(format!("no mask {name}")))
    }

    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        let file = self.0.read(&format!("data/{path}"))?;
        String::from_utf8(file)
            .map(Some)
            .map_err(|error| format!("{path}: {error}"))
    }
}

#[derive(Clone, Copy)]
struct Margins {
    panel: Rect,
    sides: [f32; 3],
}

impl Default for Margins {
    fn default() -> Self {
        Self {
            panel: [f32::MAX; 4],
            sides: [f32::MAX; 3],
        }
    }
}

#[derive(Clone, Copy)]
struct Room {
    panel: Option<Rect>,
    column: Column,
}

fn rect(origin: [i32; 2], bitmap: &Bitmap) -> Option<Rect> {
    if bitmap.buffer.is_empty() {
        return None;
    }
    let (left, top) = (origin[0] + bitmap.left, origin[1] - bitmap.top);
    let edges = [
        left,
        top,
        left + bitmap.width.cast_signed(),
        top + bitmap.rows.cast_signed(),
    ];
    Some(edges.map(float))
}

#[expect(clippy::cast_precision_loss, reason = "a place on the display")]
const fn float(value: i32) -> f32 {
    value as f32
}

fn meet(a: Rect, b: Rect) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

struct Ink {
    line: usize,
    reading: bool,
    key: Key,
    origin: [i32; 2],
    edges: Rect,
}

impl Ink {
    fn boxes_meet(&self, other: &Self) -> bool {
        meet(self.edges, other.edges)
    }

    fn pixels(&self, fonts: &mut Fonts) -> Result<BTreeSet<[i32; 2]>, String> {
        let baked = fonts.bake(self.key).map_err(|error| error.to_string())?;
        Ok(inked(self.origin, &baked.letter).collect())
    }
}

fn inked(origin: [i32; 2], bitmap: &Bitmap) -> impl Iterator<Item = [i32; 2]> {
    let (left, top) = (origin[0] + bitmap.left, origin[1] - bitmap.top);
    let rows = bitmap.buffer.chunks_exact((bitmap.width as usize).max(1));
    (top..)
        .zip(rows)
        .flat_map(move |(y, row)| (left..).zip(row).map(move |(x, &texel)| ([x, y], texel)))
        .filter_map(|(pixel, texel)| (texel >= INKED).then_some(pixel))
}

fn word_areas() -> impl Iterator<Item = Rect> {
    [Aspect::Wide, Aspect::Standard]
        .into_iter()
        .flat_map(|aspect| [Running::Auto, Running::Skip].map(|mode| mode.area(aspect)))
}

#[derive(Clone, Copy, Default)]
struct Cursors {
    beside: usize,
    margin: usize,
}

fn waits(items: &[Item]) -> Vec<usize> {
    let mut records = 0;
    let mut waits = Vec::new();
    for item in items {
        match item {
            Item::Char(_) | Item::Picture(_) | Item::Reading(_) => records += 1,
            Item::Pause => waits.push(records),
            Item::Newline | Item::Italic(_) | Item::Ruby | Item::Code => {}
        }
    }
    waits.push(records);
    waits
}

fn check_cursor(
    fonts: &mut Fonts,
    (placed, name): (&[Placed], &[Placed]),
    waits: &[usize],
    (panel, column): (Rect, Column),
    cursors: &mut Cursors,
) -> Result<bool, String> {
    let letters = || placed.iter().filter(|one| !one.reading);
    let first = letters().map(|one| one.record).min().unwrap_or(0);
    let end = placed.iter().map(|one| one.record + 1).max().unwrap_or(0);
    let inner = waits.iter().filter(|&&to| to > first && to < end);
    let mut clear = true;
    for &to in inner.chain([&end]) {
        let Some(pen) = pen_end(placed.iter(), to) else {
            continue;
        };
        let [x, y] = pen.map(float);
        let [left, top, right, bottom] = engine::marks::wait_area();
        let area = [x + left, y + top, x + right, y + bottom];
        if area[2] > column.left + column.width {
            cursors.margin += 1;
        } else {
            cursors.beside += 1;
        }
        clear &= area[0] >= panel[0]
            && area[1] >= panel[1]
            && area[2] <= panel[2]
            && area[3] <= panel[3]
            && !word_areas().any(|word| meet(word, area));
        let shown = placed.iter().filter(|glyph| glyph.record < to);
        for glyph in shown.chain(name) {
            let baked = fonts.bake(glyph.key).map_err(|error| error.to_string())?;
            clear &= !inked(glyph.origin, &baked.letter)
                .any(|[x, y]| meet([x, y, x + 1, y + 1].map(float), area));
        }
    }
    Ok(clear)
}

fn check_screen(
    fonts: &mut Fonts,
    placed: &[Placed],
    room: Room,
    margins: &mut Margins,
    faults: &mut BTreeSet<Fault>,
) -> Result<(), String> {
    let mut inks: Vec<Ink> = Vec::new();
    for glyph in placed {
        if glyph.missing {
            faults.insert(Fault::MissingGlyph);
        }
        let baked = fonts.bake(glyph.key).map_err(|error| error.to_string())?;
        let ink = rect(glyph.origin, &baked.letter);
        let shadow = rect(glyph.origin, &baked.shadow);
        if let Some(panel) = room.panel {
            for edges in ink.iter().chain(&shadow) {
                if word_areas().any(|area| meet(*edges, area)) {
                    faults.insert(Fault::MeetsMark);
                }
                let left_over = [
                    edges[0] - panel[0],
                    edges[1] - panel[1],
                    panel[2] - edges[2],
                    panel[3] - edges[3],
                ];
                for (margin, room) in margins.panel.iter_mut().zip(left_over) {
                    *margin = margin.min(room);
                    if room < 0.0 {
                        faults.insert(Fault::LeavesPanel);
                    }
                }
            }
        }
        inks.extend(ink.map(|edges| Ink {
            line: glyph.line,
            reading: glyph.reading,
            key: glyph.key,
            origin: glyph.origin,
            edges,
        }));
    }
    if inks.is_empty() {
        faults.insert(Fault::EmptyScreen);
    }
    let column = room.column;
    let bottom = float(column.top.saturating_add(column.height));
    for Ink { edges: ink, .. } in &inks {
        let left_over = [
            ink[0] - column.left,
            column.left + column.width - ink[2],
            bottom - ink[3],
        ];
        for (margin, room) in margins.sides.iter_mut().zip(left_over) {
            *margin = margin.min(room);
        }
        if left_over[0] < -OVERHANG || left_over[1] < -OVERHANG {
            faults.insert(Fault::LeavesSides);
        }
        if left_over[2] < 0.0 {
            faults.insert(Fault::PastBottom);
        }
    }
    let mut overlap = inks.windows(2).any(|pair| {
        let [one, next] = [&pair[0], &pair[1]];
        (one.line, one.reading) == (next.line, next.reading)
            && next.edges[0] < one.edges[2] - RUN_OVER
    });
    for (index, one) in inks.iter().enumerate() {
        for other in &inks[index + 1..] {
            if (one.line, one.reading) != (other.line, other.reading) && one.boxes_meet(other) {
                overlap |= !one.pixels(fonts)?.is_disjoint(&other.pixels(fonts)?);
            }
        }
    }
    if overlap {
        faults.insert(Fault::LinesOverlap);
    }
    Ok(())
}

fn codes(items: &[Item]) -> [Vec<u32>; 2] {
    let mut out = [Vec::new(), Vec::new()];
    for item in items {
        match *item {
            Item::Char(code) | Item::Picture(code) => out[0].push(code),
            Item::Reading(code) => out[1].push(code),
            Item::Newline | Item::Pause | Item::Italic(_) | Item::Ruby | Item::Code => {}
        }
    }
    out
}

fn check_page(
    fonts: &mut Fonts,
    items: &[Item],
    column: Column,
    room: Room,
    style: Style,
    align: Align,
    margins: &mut Margins,
) -> Result<(Vec<Screen>, BTreeSet<Fault>), String> {
    let page = Page::new(items);
    let screens = fonts.split(&page, column, style);
    let mut faults = BTreeSet::new();
    let mut shown = [Vec::new(), Vec::new()];
    for screen in &screens {
        let placed = fonts.place(&page, screen.letters.clone(), column, style, align);
        for glyph in &placed {
            shown[usize::from(glyph.reading)].push(glyph.code);
        }
        check_screen(fonts, &placed, room, margins, &mut faults)?;
    }
    if shown != codes(items) {
        faults.insert(Fault::TextDiffers);
    }
    Ok((screens, faults))
}

#[derive(Default)]
struct Count {
    pages: usize,
    over: usize,
    extra: usize,
    cuts: BTreeMap<Cut, usize>,
    voice_cut: usize,
    margins: Margins,
    cursors: Cursors,
}

struct Check {
    fonts: Fonts,
    shorter: i32,
    ppem: Option<u32>,
    faults: BTreeMap<Fault, BTreeSet<u32>>,
    counts: BTreeMap<String, Count>,
    backlog: Margins,
    fallbacks: BTreeMap<u32, usize>,
    costs: Costs,
    choices: Choices,
}

#[derive(Default)]
struct Costs {
    pages: usize,
    total: Duration,
    worst: (Duration, usize, usize),
    longest: Option<(usize, Page, Column, Style)>,
    joined: BTreeSet<u32>,
    moved: BTreeSet<u32>,
}

impl Costs {
    fn split(&mut self, fonts: &mut Fonts, page: &Page, column: Column, style: Style) {
        let screens = fonts.split(page, column, style);
        // The fastest of a few runs, so another program's load does not count.
        let took = (0..5)
            .map(|_| {
                let started = Instant::now();
                fonts.split(page, column, style);
                started.elapsed()
            })
            .min()
            .unwrap_or_default();
        let walked: usize = screens
            .iter()
            .map(|screen| page.len() - screen.letters.start)
            .sum();
        self.pages += 1;
        self.total += took;
        self.worst = self.worst.max((took, page.len(), walked));
        if self
            .longest
            .as_ref()
            .is_none_or(|(most, ..)| walked > *most)
        {
            self.longest = Some((walked, page.clone(), column, style));
        }
    }

    fn grows(&mut self, fonts: &mut Fonts, exec: &Exec, shown: &Shown) -> Result<bool, String> {
        if shown.messages.len() == 1 {
            return Ok(false);
        }
        self.joined.extend(shown.messages.first());
        let style = Style::new(shown.font_size);
        let mut moved = false;
        for column in [SHORT, TALL] {
            let mut before: Vec<usize> = Vec::new();
            for count in 1..=shown.messages.len() {
                let part = Shown {
                    messages: shown.messages[..count].to_vec(),
                    ..shown.clone()
                };
                let page = Page::new(&page_items(exec, &part)?.0);
                let starts: Vec<usize> = fonts
                    .split(&page, column, style)
                    .iter()
                    .map(|screen| screen.letters.start)
                    .collect();
                moved |= !starts.starts_with(&before);
                before = starts;
            }
        }
        Ok(moved)
    }
}

impl Check {
    fn new(fonts: Fonts, options: &[String]) -> Result<Self, String> {
        let (shorter, ppem) = match options {
            [] => (0, None),
            [flag] if flag == "--short-box" => (35, None),
            [flag, size] if flag == "--ppem" => (
                0,
                Some(size.parse().map_err(|error| format!("{size}: {error}"))?),
            ),
            _ => {
                return Err(
                    "usage: tools text-fit <data-dir> [--short-box | --ppem <n>]".to_owned(),
                );
            }
        };
        Ok(Self {
            fonts,
            shorter,
            ppem,
            faults: BTreeMap::new(),
            counts: BTreeMap::new(),
            backlog: Margins::default(),
            fallbacks: BTreeMap::new(),
            costs: Costs::default(),
            choices: Choices {
                room: f32::MAX,
                ..Choices::default()
            },
        })
    }

    fn style(&self, font_size: Option<u32>) -> Style {
        let style = Style::new(font_size);
        Style {
            ppem: self.ppem.unwrap_or(style.ppem),
            ..style
        }
    }

    fn fail(&mut self, faults: impl IntoIterator<Item = Fault>, id: u32) {
        for fault in faults {
            self.faults.entry(fault).or_default().insert(id);
        }
    }

    fn window(
        &mut self,
        id: u32,
        (items, voices): (&[Item], &[usize]),
        shown: &Shown,
        frame: &str,
    ) -> Result<(), String> {
        let (column, panel) = match frame.trim_end_matches(UNKNOWN) {
            "normal" => (SHORT, SHORT_PANEL),
            "novel" => (TALL, TALL_PANEL),
            _ => {
                self.fail([Fault::UnknownFrame], id);
                return Ok(());
            }
        };
        let room = Room {
            panel: Some(panel),
            column: Column {
                height: column.height - self.shorter,
                ..column
            },
        };
        let style = self.style(shown.font_size);
        let align = Align::from_flags(shown.flags);
        let count = self.counts.entry(frame.to_owned()).or_default();
        let margins = &mut count.margins;
        let (screens, mut faults) =
            check_page(&mut self.fonts, items, column, room, style, align, margins)?;
        let speaker = shown.speaker.as_deref().filter(|_| column == SHORT);
        let speaker = Page::line(speaker.unwrap_or_default());
        let plate = scene::story::NAME;
        let name = self.fonts.place(
            &speaker,
            0..speaker.len(),
            plate,
            Style::new(None),
            Align::CENTRED,
        );
        let (page, waits) = (Page::new(items), waits(items));
        for screen in &screens {
            let letters = screen.letters.clone();
            let placed = self.fonts.place(&page, letters, column, style, align);
            let texts = (&placed[..], &name[..]);
            let room = (panel, column);
            if !check_cursor(&mut self.fonts, texts, &waits, room, &mut count.cursors)? {
                faults.insert(Fault::MeetsCursor);
            }
        }
        self.costs
            .split(&mut self.fonts, &Page::new(items), column, style);
        count.pages += 1;
        count.over += usize::from(screens.len() > 1);
        count.extra += screens.len() - 1;
        for cut in screens.iter().filter_map(|screen| screen.cut) {
            *count.cuts.entry(cut).or_default() += 1;
        }
        count.voice_cut += usize::from(voice_over_pause(items, voices, &screens));
        self.fail(faults, id);
        Ok(())
    }

    /// The low nibble of the page's `flags` is the horizontal alignment, which its backlog entry keeps.
    fn entry(&mut self, id: u32, items: &[Item], flags: u8) -> Result<(), String> {
        let align = Align::from_flags(flags & 0xf);
        let style = self.style(None);
        let room = Room {
            panel: None,
            column: BACKLOG,
        };
        let margins = &mut self.backlog;
        let (_, faults) = check_page(&mut self.fonts, items, BACKLOG, room, style, align, margins)?;
        self.fail(faults, id);
        let page = Page::new(items);
        for glyph in self
            .fonts
            .place(&page, 0..page.len(), BACKLOG, style, align)
        {
            if glyph.key.source == Source::Symbols {
                *self.fallbacks.entry(glyph.code).or_default() += 1;
            }
        }
        Ok(())
    }

    fn name(&mut self, id: u32, name: &str) {
        let letters: Vec<Item> = name.chars().map(|c| Item::Char(c.into())).collect();
        let name = Page::new(&letters);
        for (column, style, fault) in [
            (NAME, self.style(None), Fault::NameTooWide),
            (BACKLOG_NAME, BACKLOG_NAME_STYLE, Fault::BacklogNameTooWide),
        ] {
            if self.fonts.split(&name, column, style).len() > 1 {
                self.fail([fault], id);
            }
        }
    }

    fn choice(&mut self, id: u32, options: &[OptionText]) -> Result<(), String> {
        *self.choices.counts.entry(options.len()).or_default() += 1;
        let style = Style {
            ppem: self.ppem.unwrap_or(OPTION_STYLE.ppem),
            ..OPTION_STYLE
        };
        for option in options {
            let [left, top, right, bottom] = option.button;
            let line = [left - LINE, top, right + LINE, bottom];
            let mut ink = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
            for one in self.fonts.place_option(&option.text, line, style) {
                if one.missing {
                    self.fail([Fault::OptionLacksGlyph], id);
                }
                let baked = self
                    .fonts
                    .bake(one.key)
                    .map_err(|error| error.to_string())?;
                if let Some(edges) = rect(one.origin, &baked.letter) {
                    ink = [
                        ink[0].min(edges[0]),
                        ink[1].min(edges[1]),
                        ink[2].max(edges[2]),
                        ink[3].max(edges[3]),
                    ];
                }
            }
            let [aside, above] = BUTTON_PLAIN;
            let across = (ink[0] - left - aside).min(right - aside - ink[2]);
            let down = (ink[1] - top - above).min(bottom - above - ink[3]);
            let choices = &mut self.choices;
            choices.options += 1;
            choices.widest = choices.widest.max(ink[2] - ink[0]);
            choices.room = choices.room.min(across);
            let room = across.min(down);
            if room < 0.0 {
                choices.over += 1;
                choices.lacks = choices.lacks.max(-room);
                self.fail([Fault::OptionLeavesButton], id);
            }
        }
        Ok(())
    }

    fn report(&self) -> Result<(), String> {
        for (frame, count) in &self.counts {
            println!(
                "{frame}: pages {}, over {}, extra screens {}, cuts {:?}, a voice over a click pause's cut {}\n  room to the panel (left, top, right, bottom) {:?}, ink to the box (left, right, bottom) {:?}",
                count.pages,
                count.over,
                count.extra,
                count.cuts,
                count.voice_cut,
                count.margins.panel,
                count.margins.sides
            );
            println!(
                "  the page wait's cursor: {} beside the last letter, {} in the panel's margin",
                count.cursors.beside, count.cursors.margin
            );
        }
        println!(
            "backlog: ink to the column (left, right) {:?}",
            &self.backlog.sides[..2]
        );
        let choices = &self.choices;
        println!(
            "choices by their number of options {:?}: {} options, the widest {} px, {} px left beside it; {} do not fit, by up to {} px",
            choices.counts,
            choices.options,
            choices.widest,
            choices.room,
            choices.over,
            choices.lacks
        );
        let symbols: Vec<String> = self
            .fallbacks
            .iter()
            .map(|(code, count)| format!("U+{code:04X} {count}"))
            .collect();
        println!("drawn from the message font: {}", symbols.join(", "));
        let costs = &self.costs;
        let (worst, letters, walked) = costs.worst;
        println!(
            "splits {}: {:?} in all, the slowest {worst:?} ({letters} letters, {walked} walked)",
            costs.pages, costs.total
        );
        println!(
            "pages of several messages {}, of them {} where a later message moves an earlier cut",
            costs.joined.len(),
            costs.moved.len()
        );
        for (fault, ids) in &self.faults {
            let listed: Vec<String> = ids.iter().take(LISTED).map(ToString::to_string).collect();
            println!("{fault:?}: {} ids: {}", ids.len(), listed.join(" "));
        }
        if self.faults.is_empty() {
            return Ok(());
        }
        Err(format!("{} kinds of failure", self.faults.len()))
    }
}

fn print_all_ages(exec: &Exec, frames: &BTreeMap<&[u32], BTreeSet<&str>>) {
    let editions = Editions::of(exec);
    let all_ages = |id: &u32| editions.edition(*id) == Edition::AllAges;
    let pages = frames.keys().flat_map(|page| page.iter().copied());
    let walked: BTreeSet<u32> = pages.filter(all_ages).collect();
    let total = (0..)
        .take(exec.message_index.len())
        .filter(all_ages)
        .count();
    println!("all-ages messages {} of {total}", walked.len());
}

pub fn run(data_dir: &Path, options: &[String]) -> Result<(), String> {
    let archives = crate::archives::Archives::open(data_dir)?;
    let exec = archives.script()?;
    let symbols: Arc<[u8]> = archives.read(scene::text::FONT)?.into();
    let pictures = scene::text::pictures(|path| {
        let file = archives.read(&format!("data/{path}")).ok()?;
        let mut rgba = Vec::new();
        let image = codec::decode_png(&file, &mut rgba).ok()?;
        Some(scene::text::picture(image.width, image.height, &rgba))
    });
    let fresh = || {
        Fonts::new(Arc::clone(&symbols), Arc::clone(&pictures)).map_err(|error| error.to_string())
    };
    let fonts = fresh()?;
    let mut check = Check::new(fonts, options)?;

    let walks = install::walk::walks::<install::walk::Pages>(&exec)?;
    let (all, play) = (&walks.labels.pages, &walks.play.pages);
    let mut frames: BTreeMap<&[u32], BTreeSet<&str>> = BTreeMap::new();
    for page in all.iter().chain(play) {
        let known = frames.entry(&page.messages).or_default();
        known.extend(page.frame.as_deref());
    }
    let mut names: BTreeMap<&str, u32> = BTreeMap::new();
    let mut done = BTreeSet::new();
    for shown in all.iter().chain(play) {
        let id = *shown.messages.first().ok_or("a page without a message")?;
        let (page, voices) = page_items(&exec, shown)?;
        let cuts_move = check.costs.grows(&mut check.fonts, &exec, shown)?;
        if cuts_move {
            check.costs.moved.insert(id);
        }
        if let Some(name) = &shown.speaker {
            names.entry(name).or_insert(id);
        }
        let known = &frames[shown.messages.as_slice()];
        let tried: Vec<String> = match &shown.frame {
            Some(frame) => vec![frame.clone()],
            None if known.is_empty() => ["normal", "novel"]
                .map(|frame| format!("{frame}{UNKNOWN}"))
                .into(),
            None => known.iter().map(ToString::to_string).collect(),
        };
        for frame in tried {
            let key = (&shown.messages, frame.clone(), shown.font_size, shown.flags);
            if done.insert(key) {
                check.window(id, (&page, &voices), shown, &frame)?;
            }
        }
        let entry = (
            &shown.messages,
            "backlog".to_owned(),
            None,
            shown.flags & 0xf,
        );
        if done.insert(entry) {
            check.entry(id, &page, shown.flags)?;
        }
    }
    print_all_ages(&exec, &frames);
    let unknown = frames.values().filter(|known| known.is_empty()).count();
    for (name, &id) in &names {
        check.name(id, name);
    }
    let choices: BTreeSet<_> = walks.labels.choices.union(&walks.play.choices).collect();
    let mut screen = ChoiceScreen::default();
    for (id, texts) in (0..).zip(choices) {
        let options = texts.iter().map(|text| ChoiceOption {
            text: text.clone(),
            marked: false,
        });
        let options: Vec<ChoiceOption> = options.collect();
        let mut missing = Vec::new();
        screen.draw(0, &options, None, &mut Screens(&archives), &mut missing);
        if screen.texts.len() != options.len() {
            return Err(format!("the choice screen did not draw: {missing:?}"));
        }
        check.choice(id, &screen.texts)?;
    }
    println!(
        "pages {} (label walk {}, play walk {}), frame unknown {unknown}, speakers {}",
        frames.len(),
        all.len(),
        play.len(),
        names.len()
    );
    if let Some((walked, page, column, style)) = &check.costs.longest {
        let started = Instant::now();
        let mut fonts = fresh()?;
        let opened = started.elapsed();
        let started = Instant::now();
        let screens = fonts.split(page, *column, *style).len();
        let took = started.elapsed();
        println!(
            "the longest split, {walked} letters walked over {screens} screens of {} letters, on fonts just opened: {took:?} after {opened:?} to open them",
            page.len()
        );
    }
    check.report()
}

fn voice_over_pause(items: &[Item], voices: &[usize], screens: &[Screen]) -> bool {
    let letters_before = |item: usize| {
        items[..item]
            .iter()
            .filter(|item| matches!(item, Item::Char(_) | Item::Picture(_)))
            .count()
    };
    let starts: Vec<usize> = voices.iter().map(|&voice| letters_before(voice)).collect();
    screens
        .iter()
        .filter(|screen| screen.cut == Some(Cut::Pause))
        .any(|screen| {
            let cut = screen.letters.end;
            starts.iter().any(|&start| start < cut) && !starts.contains(&cut)
        })
}

fn page_items(exec: &Exec, shown: &Shown) -> Result<(Vec<Item>, Vec<usize>), String> {
    let mut page = Vec::new();
    let mut voices = Vec::new();
    for &index in &shown.messages {
        let units = exec
            .message_utf16(index)
            .ok_or_else(|| format!("message {index} is not in the table"))?;
        let (message, starts) = voiced_items(&units);
        voices.extend(starts.into_iter().map(|start| page.len() + start));
        page.extend(message);
    }
    Ok((page, voices))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::sync::Arc;

    use super::{
        Aspect, Cursors, Fault, Margins, NAME, Room, Running, SHORT_PANEL, check_cursor,
        check_page, waits,
    };
    use scene::story::{Column, Fonts, Page, SHORT, Style};
    use scene::text::{Align, Item};

    fn faults(text: &str, room: Room, style: Style) -> Vec<Fault> {
        let mut fonts = fonts();
        let items: Vec<Item> = text.chars().map(|c| Item::Char(c.into())).collect();
        let mut margins = Margins::default();
        let (_, found): (_, BTreeSet<Fault>) = check_page(
            &mut fonts,
            &items,
            SHORT,
            room,
            style,
            Align::TOP,
            &mut margins,
        )
        .expect("the page draws");
        found.into_iter().collect()
    }

    fn fonts() -> Fonts {
        Fonts::new(glyph::story::UPRIGHT, Arc::new([])).expect("the fonts open")
    }

    #[test]
    fn a_page_fails_by_what_does_not_fit() {
        let room = Room {
            panel: Some(SHORT_PANEL),
            column: SHORT,
        };
        let style = Style::new(None);
        let page = "The jolly fjord keeps going by. ".repeat(12);
        assert_eq!(faults(&page, room, style), []);

        let shorter = Column {
            height: SHORT.height - 35,
            ..SHORT
        };
        let short_box = Room {
            column: shorter,
            ..room
        };
        assert_eq!(faults(&page, short_box, style), [Fault::PastBottom]);
        let big = Style { ppem: 30, ..style };
        assert_eq!(faults(&page, room, big), [Fault::PastBottom]);
        let narrower = Column {
            width: 500.0,
            ..SHORT
        };
        let narrow_box = Room {
            column: narrower,
            ..room
        };
        assert_eq!(faults(&page, narrow_box, style), [Fault::LeavesSides]);
        let [left, top, _, bottom] = SHORT_PANEL;
        let small_panel = Room {
            panel: Some([left, top, 700.0, bottom]),
            ..room
        };
        assert_eq!(faults(&page, small_panel, style), [Fault::LeavesPanel]);
        let close = Style { pitch: 12, ..style };
        assert_eq!(faults(&page, room, close), [Fault::LinesOverlap]);
        assert_eq!(faults("a \u{e000}", room, style), [Fault::MissingGlyph]);
        assert_eq!(faults("  ", room, style), [Fault::EmptyScreen]);
    }

    #[test]
    fn a_page_under_a_corners_word_fails() {
        let [left, top, ..] = Running::Skip.area(Aspect::Wide);
        let found = |drop: i32| {
            #[expect(clippy::cast_possible_truncation, reason = "a place on the display")]
            let column = Column {
                left,
                top: top as i32 + drop,
                width: 200.0,
                height: 100,
            };
            let room = Room {
                panel: Some([0.0, 0.0, 1200.0, 544.0]),
                column,
            };
            let items = ['H', 'i'].map(|c| Item::Char(c.into()));
            let style = Style::new(None);
            let mut margins = Margins::default();
            check_page(
                &mut fonts(),
                &items,
                column,
                room,
                style,
                Align::TOP,
                &mut margins,
            )
            .expect("the page draws")
            .1
        };
        assert_eq!(found(-10), BTreeSet::from([Fault::MeetsMark]));
        assert_eq!(found(40), BTreeSet::new());
    }

    #[test]
    fn a_cursor_stands_beside_the_last_letter_or_in_the_margin() {
        let mut fonts = fonts();
        let mut items: Vec<Item> = "Hi there".chars().map(|c| Item::Char(c.into())).collect();
        items.insert(2, Item::Pause);
        let waits = waits(&items);
        assert_eq!(waits, [2, 8]);
        let page = Page::new(&items);
        let line = fonts.place(&page, 0..page.len(), SHORT, Style::new(None), Align::TOP);
        let [end, _] = super::pen_end(line.iter(), page.len()).unwrap();
        let full = super::float(end + 1) - SHORT.left;
        let mut stands = |width: f32, panel: [f32; 4]| {
            let column = Column { width, ..SHORT };
            let style = Style::new(None);
            let placed = fonts.place(&page, 0..page.len(), column, style, Align::TOP);
            let mut cursors = Cursors::default();
            let room = (panel, column);
            let texts = (&placed[..], &[][..]);
            let clear = check_cursor(&mut fonts, texts, &waits, room, &mut cursors).unwrap();
            (clear, cursors.beside, cursors.margin)
        };
        assert_eq!(stands(SHORT.width, SHORT_PANEL), (true, 2, 0));
        assert_eq!(stands(full, SHORT_PANEL), (true, 1, 1));
        let [left, top, _, bottom] = SHORT_PANEL;
        let narrow = [left, top, SHORT.left + full + 2.0, bottom];
        assert_eq!(stands(full, narrow), (false, 1, 1));
    }

    #[test]
    fn a_name_wider_than_its_box_takes_a_second_line() {
        let mut fonts = fonts();
        let mut lines = |name: &str| {
            let letters: Vec<Item> = name.chars().map(|c| Item::Char(c.into())).collect();
            fonts
                .split(&Page::new(&letters), NAME, Style::new(None))
                .len()
        };
        assert_eq!(lines("Aldous Finch"), 1);
        assert!(lines("Aldous Bartholomew Finchley") > 1);
    }
}
