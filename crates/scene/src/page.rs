//! The story text on the display: the shown page, its speaker's name and the backlog, drawn from one sheet of baked
//! glyphs ([`crate::story`]) one texel to a pixel, every shadow under every letter.
//!
//! The sheet is one texture. A baked glyph goes where the sheet was empty and stays there, so its upload touches no texel a
//! queued frame reads. Played end to end the script fills the sheet twice (`tools text-atlas`): then a second texture takes
//! over, the first only read by frames already queued.

use std::borrow::Borrow;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use format::exec::Exec;
use gfx::{Blend, Program, Quad, Source, TextureId};
use glyph::Shelves;
use glyph::raster::Bitmap;
use glyph::story::PLACES;

use crate::hash::{Map, Set};
use crate::story::{
    BACKLOG, BACKLOG_NAME, BACKLOG_NAME_STYLE, BASELINE_Y, Column, Fonts, Key, NAME, OPTION_STYLE,
    OptionText, PITCH, Page, Placed, Style, Work, pen_end,
};
use crate::text::{
    Align, BacklogItem, BacklogText, DISPLAY_SCALE, Item, Labels, Picture, Reveal, in_marks_order,
    items, label_groups, splice,
};

/// The sheet's side in texels, 4 MiB: it fills up twice over the whole script (`tools text-atlas`).
pub const SHEET_SIZE: u32 = 1024;
/// The option texts' sheet's side, 1 MiB: [`Fonts::option_stock`] takes little over half of it.
pub const OPTION_SHEET_SIZE: u32 = 512;
/// Glyphs baked a frame ahead of their page. One costs about a millisecond on the Vita (an estimate from counts), so a
/// frame's stay within a few.
pub const BAKES_AHEAD: usize = 2;
/// Glyphs a skip's frame bakes for the text it shows: one took 3 to 5 ms there, and ten 33 ms (session 4,
/// `09-long-skip`). The rest stand in for a frame or more ([`Story::hurries`]).
const LATE_BAKES_IN_A_HURRY: usize = 1;
/// An entry's height past its lines in display pixels, the PC's 27 SVG px, and the last entry's, which ends on the view's
/// bottom.
const PAST_LINES: i32 = 20;
const PAST_LAST: i32 = 2;
/// A line's bar in the backlog, from its line's top: from its ascenders, or its readings', to its descenders.
const BAR: [i32; 2] = [5, 34];
const BAR_TOP_READING: i32 = 0;
/// The backlog's `log` view on the display, top and bottom: the SVG's 98 and 671.
const VIEW: [f32; 2] = [75.5, 505.25];
/// How far past the view the laid entries reach before the backlog opens without the older ones, in display pixels: the
/// list may open a little above its end.
const LOG_MARGIN: f32 = 32.0;
/// The scroll past which the open backlog's knob stands at one place whatever the list's length: 2 px short of the end
/// is less than a pixel of the knob's 547.
const LOG_RANGE: f32 = 2.0 * 547.0 * DISPLAY_SCALE;
/// The entries laid out a frame while the backlog stands open. One takes 1 to 2 ms on the Vita, 7 us a letter
/// (session 4, `06-skip-high`).
const LOG_A_FRAME: usize = 2;

/// A page and what the window lays it out by.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub messages: Vec<u32>,
    pub column: Column,
    pub style: Style,
    pub align: Align,
    pub name: Option<String>,
}

impl Shown {
    fn items(&self, exec: &Exec) -> Result<Vec<Item>, String> {
        let mut page = Vec::new();
        for &index in &self.messages {
            let units = exec
                .message_utf16(index)
                .ok_or_else(|| format!("message {index} is not in the table"))?;
            page.extend(items(&units).0);
        }
        Ok(page)
    }
}

/// A backlog entry as the engine files it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Logged<'a> {
    pub messages: &'a [u32],
    pub name: Option<&'a str>,
    pub flags: u8,
}

/// A bitmap on the sheet: its texels, and its left and top from the glyph's origin.
#[derive(Clone, Copy, Debug)]
struct Cell {
    texels: [u32; 4],
    offset: [i32; 2],
}

/// A baked glyph's shadow and letter: neither for a space.
type Cells = Option<[Cell; 2]>;

/// What a glyph is drawn by.
#[derive(Clone, Copy)]
enum Ink {
    /// The sheet has not been asked for it yet.
    Unbaked,
    /// Not baked yet: the same letter's quads at another place across its pixel, half a pixel off at most.
    StandIn([Quad; 2]),
    /// A space.
    Blank,
    /// Its shadow's and its letter's quads.
    Quads([Quad; 2]),
}

impl Ink {
    const fn quads(&self) -> Option<&[Quad; 2]> {
        match self {
            Self::Quads(quads) | Self::StandIn(quads) => Some(quads),
            Self::Unbaked | Self::Blank => None,
        }
    }
}

/// A glyph of a laid-out text.
struct Glyph {
    placed: Placed,
    ink: Ink,
}

impl Glyph {
    const fn unbaked(&self) -> bool {
        matches!(self.ink, Ink::Unbaked | Ink::StandIn(_))
    }
}

fn glyphs(placed: Vec<Placed>) -> Vec<Glyph> {
    placed
        .into_iter()
        .map(|placed| Glyph {
            placed,
            ink: Ink::Unbaked,
        })
        .collect()
}

/// The baked glyphs: where each lies on the texture.
struct Sheet {
    side: u32,
    textures: [Option<TextureId>; 2],
    front: usize,
    shelves: Shelves,
    cells: Map<Key, Cells>,
}

impl Sheet {
    fn new<R: gfx::Renderer>(side: u32, renderer: &mut R) -> Result<Self, String>
    where
        R::Error: core::fmt::Debug,
    {
        Ok(Self {
            side,
            textures: [Some(empty_texture(side, renderer)?), None],
            front: 0,
            shelves: Shelves::new(side),
            cells: Map::default(),
        })
    }

    fn texture(&self) -> TextureId {
        self.textures[self.front].unwrap_or(TextureId(u32::MAX))
    }

    /// Bakes `key` onto the sheet. False when it does not fit.
    fn bake<R: gfx::Renderer>(
        &mut self,
        fonts: &mut Fonts,
        key: Key,
        renderer: &mut R,
    ) -> Result<bool, String>
    where
        R::Error: core::fmt::Debug,
    {
        let baked = fonts
            .draw(key)
            .map_err(|error| format!("glyph {key:?}: {error}"))?;
        if baked.letter.buffer.is_empty() {
            self.cells.insert(key, None);
            return Ok(true);
        }
        let mut cells = [None; 2];
        for (cell, bitmap) in cells.iter_mut().zip([&baked.shadow, &baked.letter]) {
            let size = [bitmap.width, bitmap.rows];
            let Some(at) = self.shelves.insert(size) else {
                return Ok(false);
            };
            renderer
                .write(self.texture(), at, size, &white(bitmap))
                .map_err(|error| format!("glyph sheet: {error:?}"))?;
            *cell = Some(Cell {
                texels: [at[0], at[1], at[0] + size[0], at[1] + size[1]],
                offset: [bitmap.left, -bitmap.top],
            });
        }
        let [shadow, letter] = cells;
        self.cells.insert(key, shadow.zip(letter).map(Into::into));
        Ok(true)
    }

    /// Bakes those of `needed` the sheet lacks, on the frame that draws them: how many, and whether the sheet was full and
    /// started over with `needed` alone.
    fn bake_late<R: gfx::Renderer>(
        &mut self,
        fonts: &mut Fonts,
        needed: &[Key],
        renderer: &mut R,
    ) -> Result<(usize, bool), String>
    where
        R::Error: core::fmt::Debug,
    {
        let mut late = 0;
        for &key in needed {
            if self.cells.contains_key(&key) {
                continue;
            }
            late += 1;
            if self.bake(fonts, key, renderer)? {
                continue;
            }
            self.turn(renderer)?;
            // The frame's own glyphs alone: they fit an empty sheet.
            for &key in needed {
                self.bake(fonts, key, renderer)?;
            }
            return Ok((late + needed.len(), true));
        }
        Ok((late, false))
    }

    /// Starts over on the other texture.
    fn turn<R: gfx::Renderer>(&mut self, renderer: &mut R) -> Result<(), String>
    where
        R::Error: core::fmt::Debug,
    {
        self.front = 1 - self.front;
        if self.textures[self.front].is_none() {
            self.textures[self.front] = Some(empty_texture(self.side, renderer)?);
        }
        self.shelves = Shelves::new(self.side);
        self.cells.clear();
        Ok(())
    }

    /// The cells of `key`'s letter at the place across a pixel nearest to its own that is baked.
    fn stand_in(&self, key: Key) -> Option<&[Cell; 2]> {
        (0..PLACES)
            .filter_map(|quarter| {
                let cells = self.cells.get(&Key { quarter, ..key })?.as_ref()?;
                Some(((quarter - key.quarter).abs(), cells))
            })
            .min_by_key(|&(off, _)| off)
            .map(|(_, cells)| cells)
    }

    fn ink(&self, placed: &Placed) -> Ink {
        match self.cells.get(&placed.key) {
            None => self.stand_in(placed.key).map_or(Ink::Unbaked, |cells| {
                Ink::StandIn(self.quads(placed, cells))
            }),
            Some(None) => Ink::Blank,
            Some(Some(cells)) => Ink::Quads(self.quads(placed, cells)),
        }
    }

    fn quads(&self, placed: &Placed, cells: &[Cell; 2]) -> [Quad; 2] {
        cells.map(|cell| {
            let [left, top] = [0, 1].map(|axis| placed.origin[axis] + cell.offset[axis]);
            let [from_x, from_y, to_x, to_y] = cell.texels;
            let [width, height] = [to_x - from_x, to_y - from_y].map(u32::cast_signed);
            let [left, top, right, bottom] = [left, top, left + width, top + height].map(pixels);
            Quad {
                source: Source::Texture(self.texture()),
                uv: cell
                    .texels
                    .map(|texel| pixels(texel.cast_signed()) / pixels(self.side.cast_signed())),
                corners: crate::rect(left, top, right, bottom),
                colour: [1.0; 4],
                program: Program::Texture,
                blend: Blend::Alpha,
                pc_texels: None,
            }
        })
    }
}

fn empty_texture<R: gfx::Renderer>(side: u32, renderer: &mut R) -> Result<TextureId, String>
where
    R::Error: core::fmt::Debug,
{
    let texels = vec![0; (side * side * 4) as usize];
    renderer
        .upload(side, side, &texels)
        .map_err(|error| format!("glyph sheet: {error:?}"))
}

/// `bitmap`'s coverage as the alpha of white texels.
fn white(bitmap: &Bitmap) -> Vec<u8> {
    bitmap
        .buffer
        .iter()
        .flat_map(|&alpha| [255, 255, 255, alpha])
        .collect()
}

/// A backlog entry laid out from its own top.
struct Entry {
    messages: Vec<u32>,
    name: Option<String>,
    flags: u8,
    glyphs: Vec<Glyph>,
    /// Its lines' bars in display pixels, left, top, right, bottom.
    bars: Vec<[i32; 4]>,
    items: Vec<BacklogItem>,
    /// Whether the sheet holds all its glyphs.
    baked: bool,
    /// Whether it is laid out: until then it has no glyph, and the fewest lines its text can take.
    laid: bool,
}

/// A choice's option texts laid out: their glyphs, option after option, each option's end among them.
#[derive(Default)]
struct Options {
    texts: Vec<(String, [f32; 4])>,
    glyphs: Vec<Vec<Glyph>>,
}

impl Options {
    fn hold(&self, options: &[OptionText]) -> bool {
        self.texts.len() == options.len()
            && self
                .texts
                .iter()
                .zip(options)
                .all(|((text, button), option)| {
                    *text == option.text
                        && button.map(f32::to_bits) == option.button.map(f32::to_bits)
                })
    }
}

/// A coming page laid out ahead.
struct Laid {
    shown: Shown,
    letters: usize,
    records: usize,
    /// Each screen's letters, and where they stand.
    screens: Vec<(core::ops::Range<usize>, Vec<Placed>)>,
    name: Vec<Placed>,
    /// The glyphs still to bake, the next one last.
    queue: Vec<Key>,
}

impl Laid {
    /// The screen that holds `letters`, clamped to the page's.
    fn screen(&self, letters: &core::ops::Range<usize>) -> Option<&[Placed]> {
        let wanted = letters.start.min(self.letters)..letters.end.min(self.letters);
        let (_, placed) = self.screens.iter().find(|(held, _)| *held == wanted)?;
        Some(placed)
    }
}

/// What the backlog's screen places its marks by, in SVG px: each entry's height, its lines and its items.
#[derive(Debug, Default)]
pub struct Entries {
    pub heights: Vec<f32>,
    pub lines: Vec<Vec<[f32; 4]>>,
    pub items: Vec<Vec<BacklogItem>>,
    /// The oldest entries not laid out yet, none of them in the view: their heights are the least they can be.
    pub missing: usize,
}

/// What baking cost so far.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Bakes {
    /// Baked ahead, a few a frame.
    pub ahead: usize,
    /// Baked on the frame that first draws them.
    pub late: usize,
    /// The most late bakes a frame took.
    pub worst: usize,
    /// Times the sheet filled up.
    pub turns: usize,
}

pub struct Story {
    fonts: Fonts,
    sheet: Sheet,
    shown: Option<Shown>,
    /// The letters of the screen laid out.
    letters: core::ops::Range<usize>,
    page: Vec<Glyph>,
    records: usize,
    /// Whether the last [`Self::show`] laid out a page no frame before had: a skip's, whose frame lays out nothing more.
    laid_late: bool,
    name: Vec<Glyph>,
    /// The coming pages laid out so far.
    laid: Vec<Laid>,
    options: Options,
    /// The options' glyphs, apart from the pages': [`Self::sheet`] starts over as it fills, and a skip comes to a choice
    /// faster than its letters bake again.
    option_sheet: Sheet,
    log: Vec<Entry>,
    /// The backlog's glyphs still to bake.
    queue: Vec<Key>,
    /// Glyphs no page asked for yet and many will, the next one last: baked on frames with nothing else to bake, so a
    /// skip, which turns pages faster than the frames ahead of them bake, finds them.
    spare: Vec<Key>,
    /// The letters' fill, red, green and blue 0 to 1.
    pub colour: [f32; 3],
    /// Whether the letters have their shadow: Config's `OpenFace`.
    pub open_face: bool,
    /// Whether a skip turns the pages: a frame then bakes [`LATE_BAKES_IN_A_HURRY`] of the glyphs it lacks. The others
    /// show at another place across their pixel, or not at all, until a later frame bakes them.
    pub hurries: bool,
    /// What stands after the last letter shown, its corners from the end of that letter's pen and its baseline.
    pub cursor: Option<[Quad; 2]>,
    pub bakes: Bakes,
}

impl Story {
    /// The drawer with the characters every page and every choice draws baked: about 600 glyphs, for the boot's own wait.
    ///
    /// # Errors
    /// When FreeType rejects a font, a glyph fails to draw, or `renderer` cannot hold the sheet.
    pub fn new<R: gfx::Renderer>(
        symbols: Arc<[u8]>,
        pictures: Arc<[Option<Picture>]>,
        renderer: &mut R,
    ) -> Result<Self, String>
    where
        R::Error: core::fmt::Debug,
    {
        let mut fonts = Fonts::new(symbols, pictures).map_err(|error| error.to_string())?;
        let mut sheet = Sheet::new(SHEET_SIZE, renderer)?;
        for key in fonts.stock() {
            sheet.bake(&mut fonts, key, renderer)?;
        }
        let mut option_sheet = Sheet::new(OPTION_SHEET_SIZE, renderer)?;
        for key in fonts.option_stock() {
            option_sheet.bake(&mut fonts, key, renderer)?;
        }
        let mut spare = fonts.spare();
        spare.reverse();
        Ok(Self {
            fonts,
            sheet,
            shown: None,
            letters: 0..0,
            page: Vec::new(),
            records: 0,
            laid_late: false,
            name: Vec::new(),
            laid: Vec::new(),
            options: Options::default(),
            option_sheet,
            queue: Vec::new(),
            spare,
            log: Vec::new(),
            colour: [1.0; 3],
            open_face: true,
            hurries: false,
            cursor: None,
            bakes: Bakes::default(),
        })
    }

    #[must_use]
    pub const fn work(&self) -> Work {
        self.fonts.work
    }

    /// Lays out the screen of `shown` that holds `letters`, unless it stands already.
    ///
    /// # Errors
    /// When a message is not in the table.
    pub fn show(
        &mut self,
        exec: &Exec,
        shown: &Shown,
        letters: core::ops::Range<usize>,
    ) -> Result<(), String> {
        let same_page = self.shown.as_ref().is_some_and(|now| {
            now.messages == shown.messages
                && (now.column, now.style, now.align) == (shown.column, shown.style, shown.align)
        });
        let ahead = self.laid.iter().find(|laid| laid.shown == *shown);
        self.laid_late = false;
        if !same_page || letters != self.letters {
            if let Some((records, placed)) =
                ahead.and_then(|laid| Some((laid.records, laid.screen(&letters)?.to_vec())))
            {
                self.records = records;
                self.page = glyphs(placed);
            } else {
                let page = Page::new(&shown.items(exec)?);
                self.laid_late = !page.is_empty();
                self.records = page.records();
                let letters = letters.start.min(page.len())..letters.end.min(page.len());
                self.page = glyphs(self.fonts.place(
                    &page,
                    letters,
                    shown.column,
                    shown.style,
                    shown.align,
                ));
            }
        }
        if self.shown.as_ref().map(|now| &now.name) != Some(&shown.name) {
            self.name = glyphs(match ahead {
                Some(laid) => laid.name.clone(),
                None => plate(&mut self.fonts, shown.name.as_deref()),
            });
        }
        if self.shown.as_ref() != Some(shown) {
            self.shown = Some(shown.clone());
        }
        self.letters = letters;
        Ok(())
    }

    /// Bakes what the frame draws and is not baked yet: the page's glyphs `reveal` shows, and the name's. After
    /// [`Self::prepare`] had its frames there is nothing left. When the story [hurries](Self::hurries) a few of them only,
    /// unless `whole`.
    ///
    /// # Errors
    /// When a glyph fails to draw, or `renderer` to write it.
    pub fn bake_shown<R: gfx::Renderer>(
        &mut self,
        reveal: Reveal,
        window_alpha: f32,
        whole: bool,
        renderer: &mut R,
    ) -> Result<(), String>
    where
        R::Error: core::fmt::Debug,
    {
        if window_alpha <= 0.0 {
            return Ok(());
        }
        let page = self
            .page
            .iter()
            .filter(|glyph| reveal.alpha(glyph.placed.record) > 0.0);
        let mut needed = missing(page.chain(&self.name));
        if self.hurries && !whole {
            needed.retain(|key| !self.sheet.cells.contains_key(key));
            // Those nothing stands in for first.
            needed.sort_by_key(|&key| self.sheet.stand_in(key).is_some());
            needed.truncate(LATE_BAKES_IN_A_HURRY);
        }
        self.bake_late(&needed, renderer)?;
        for glyph in self.page.iter_mut().chain(&mut self.name) {
            if glyph.unbaked() {
                glyph.ink = self.sheet.ink(&glyph.placed);
            }
        }
        Ok(())
    }

    /// Bakes `needed` now, on the frame that draws them.
    fn bake_late<R: gfx::Renderer>(
        &mut self,
        needed: &[Key],
        renderer: &mut R,
    ) -> Result<(), String>
    where
        R::Error: core::fmt::Debug,
    {
        let (late, turned) = self.sheet.bake_late(&mut self.fonts, needed, renderer)?;
        self.count_late(late);
        if turned {
            self.forget();
        }
        Ok(())
    }

    fn count_late(&mut self, late: usize) {
        self.bakes.late += late;
        self.bakes.worst = self.bakes.worst.max(late);
    }

    /// Notes that the sheet started over: every text's glyphs but the options' are to bake again.
    fn forget(&mut self) {
        self.bakes.turns += 1;
        self.laid.clear();
        self.queue.clear();
        self.log.iter_mut().for_each(|entry| entry.baked = false);
        let entries = self.log.iter_mut().flat_map(|entry| &mut entry.glyphs);
        for glyph in self.page.iter_mut().chain(&mut self.name).chain(entries) {
            glyph.ink = Ink::Unbaked;
        }
    }

    /// One frame's work ahead of the pages `coming`, the shown one first: lays out at most one, or one backlog entry of
    /// `log`, and bakes up to `budget` glyphs. The backlog's entries wait while a skip has a new page each frame.
    ///
    /// # Errors
    /// When a message is not in the table, a glyph fails to draw, or `renderer` to write it.
    pub fn prepare<'a, R: gfx::Renderer>(
        &mut self,
        exec: &Exec,
        coming: &[Shown],
        log: impl ExactSizeIterator<Item = Logged<'a>> + Clone,
        budget: usize,
        renderer: &mut R,
    ) -> Result<(), String>
    where
        R::Error: core::fmt::Debug,
    {
        self.laid.retain(|laid| coming.contains(&laid.shown));
        for shown in coming {
            match self.laid.iter().position(|laid| laid.shown == *shown) {
                Some(at) if self.laid[at].queue.is_empty() => {}
                Some(at) => {
                    let mut queue = core::mem::take(&mut self.laid[at].queue);
                    let fits = self.bake_ahead(&mut queue, budget, renderer)?;
                    if fits {
                        self.laid[at].queue = queue;
                    }
                    return Ok(());
                }
                None => {
                    let mut laid = self.lay(exec, shown)?;
                    self.bake_ahead(&mut laid.queue, budget, renderer)?;
                    self.laid.push(laid);
                    return Ok(());
                }
            }
        }
        if self.queue.is_empty() && !self.laid_late {
            self.file(log);
            self.lay_newest(exec)?;
            let mut laid = self.log.iter_mut().rev().filter(|entry| entry.laid);
            let entry = laid.find(|entry| !entry.baked);
            if let Some(entry) = entry {
                entry.baked = true;
                let keys = missing(entry.glyphs.iter());
                self.queue = self.unbaked(keys);
            }
        }
        if !self.queue.is_empty() {
            let mut queue = core::mem::take(&mut self.queue);
            self.bake_ahead(&mut queue, budget, renderer)?;
            self.queue = queue;
            return Ok(());
        }
        let mut spare = core::mem::take(&mut self.spare);
        self.bake_ahead(&mut spare, budget, renderer)?;
        self.spare = spare;
        Ok(())
    }

    /// Lays out `options`, unless they stand already.
    fn lay_options(&mut self, options: &[OptionText]) {
        if self.options.hold(options) {
            return;
        }
        let placed: Vec<Vec<Placed>> = options
            .iter()
            .map(|option| {
                self.fonts
                    .place_option(&option.text, option.button, OPTION_STYLE)
            })
            .collect();
        self.options = Options {
            texts: options
                .iter()
                .map(|option| (option.text.clone(), option.button))
                .collect(),
            glyphs: placed.into_iter().map(glyphs).collect(),
        };
    }

    fn bake_options<R: gfx::Renderer>(
        &mut self,
        options: &[OptionText],
        renderer: &mut R,
    ) -> Result<(), String>
    where
        R::Error: core::fmt::Debug,
    {
        self.lay_options(options);
        let needed = missing(self.options.glyphs.iter().flatten());
        let (late, _) = self
            .option_sheet
            .bake_late(&mut self.fonts, &needed, renderer)?;
        self.count_late(late);
        for glyph in self.options.glyphs.iter_mut().flatten() {
            if glyph.unbaked() {
                glyph.ink = self.option_sheet.ink(&glyph.placed);
            }
        }
        Ok(())
    }

    /// The quads of `options` as laid out last, with their shadow whatever `OpenFace` says: the PC reads that flag for the
    /// message window alone.
    fn view_options(&self, options: &[OptionText]) -> Vec<Quad> {
        let mut display = Vec::new();
        for (option, glyphs) in options.iter().zip(&self.options.glyphs) {
            let alpha = crate::pc_alpha(option.opacity);
            if alpha <= 0.0 {
                continue;
            }
            let quads: Vec<(&[Quad; 2], f32)> = glyphs
                .iter()
                .filter_map(|glyph| Some((glyph.ink.quads()?, alpha)))
                .collect();
            push(&mut display, &quads, option.colour, true);
        }
        display
    }

    /// Bakes up to `budget` glyphs off the end of `queue`. False when the sheet is full, `queue` then emptied: the next
    /// page that lacks a glyph starts the sheet over.
    fn bake_ahead<R: gfx::Renderer>(
        &mut self,
        queue: &mut Vec<Key>,
        budget: usize,
        renderer: &mut R,
    ) -> Result<bool, String>
    where
        R::Error: core::fmt::Debug,
    {
        for _ in 0..budget {
            let Some(key) = queue.pop() else {
                break;
            };
            if self.sheet.cells.contains_key(&key) {
                continue;
            }
            if !self.sheet.bake(&mut self.fonts, key, renderer)? {
                queue.clear();
                return Ok(false);
            }
            self.bakes.ahead += 1;
        }
        Ok(true)
    }

    /// Every screen of `shown` and its name, laid out, with the glyphs the sheet lacks in reading order.
    fn lay(&mut self, exec: &Exec, shown: &Shown) -> Result<Laid, String> {
        let page = Page::new(&shown.items(exec)?);
        let name = plate(&mut self.fonts, shown.name.as_deref());
        let screens = self
            .fonts
            .lay(&page, shown.column, shown.style, shown.align);
        let placed = screens.iter().flat_map(|(_, placed)| placed);
        let keys = name.iter().chain(placed).map(|one| one.key).collect();
        let mut queue = self.unbaked(keys);
        queue.reverse();
        Ok(Laid {
            shown: shown.clone(),
            letters: page.len(),
            records: page.records(),
            screens,
            name,
            queue,
        })
    }

    fn unbaked(&self, keys: Vec<Key>) -> Vec<Key> {
        let mut seen = Set::default();
        keys.into_iter()
            .filter(|&key| !self.sheet.cells.contains_key(&key) && seen.insert(key))
            .collect()
    }

    /// Holds an entry for each of `log`, laid out or not yet.
    fn file<'a>(&mut self, log: impl ExactSizeIterator<Item = Logged<'a>> + Clone) {
        let mut both = self.log.iter().zip(log.clone());
        if self.log.len() == log.len() && both.all(|(entry, logged)| entry.logged() == logged) {
            return;
        }
        let mut held = VecDeque::from(core::mem::take(&mut self.log));
        for logged in log {
            // The log keeps its order, so what comes before the entry found has left it.
            let at = held.iter().position(|entry| entry.logged() == logged);
            let entry = at.and_then(|at| held.drain(..=at).next_back());
            self.log
                .push(entry.unwrap_or_else(|| Entry::unlaid(logged)));
        }
    }

    /// Lays out the newest entry that is not yet; false when all are.
    fn lay_newest(&mut self, exec: &Exec) -> Result<bool, String> {
        let Some(at) = self.log.iter().rposition(|entry| !entry.laid) else {
            return Ok(false);
        };
        self.log[at] = lay_out(&mut self.fonts, exec, self.log[at].logged())?;
        Ok(true)
    }

    /// Whether the backlog can open at its end without its older entries: those laid out fill the view, and the list is
    /// long enough for the knob to stand where the whole list puts it.
    fn fills_view(&self) -> bool {
        let height =
            |entries: &[Entry]| -> i32 { entries.iter().map(|entry| entry.height(false)).sum() };
        let unlaid = self.log.iter().rposition(|entry| !entry.laid);
        let laid = &self.log[unlaid.map_or(0, |at| at + 1)..];
        let view = VIEW[1] - VIEW[0];
        pixels(height(laid)) > view + LOG_MARGIN && pixels(height(&self.log)) > view + LOG_RANGE
    }

    /// `log`'s entries for the backlog to open on, at its end: the newest laid out until they fill the view, and on each
    /// later call [`LOG_A_FRAME`] more; every one when `whole`.
    ///
    /// # Errors
    /// When a message is not in the table.
    pub fn open_log<'a>(
        &mut self,
        exec: &Exec,
        log: impl ExactSizeIterator<Item = Logged<'a>> + Clone,
        whole: bool,
    ) -> Result<Entries, String> {
        self.file(log);
        if self.fills_view() && !whole {
            for _ in 0..LOG_A_FRAME {
                self.lay_newest(exec)?;
            }
        }
        while (whole || !self.fills_view()) && self.lay_newest(exec)? {}
        let mut out = Entries {
            missing: self.log.iter().filter(|entry| !entry.laid).count(),
            ..Entries::default()
        };
        for (index, entry) in self.log.iter().enumerate() {
            out.heights
                .push(svg(entry.height(index + 1 == self.log.len())));
            out.lines
                .push(entry.bars.iter().map(|bar| bar.map(svg)).collect());
            out.items.push(entry.items.clone());
        }
        Ok(out)
    }

    /// Bakes what `entries` of the backlog still lack.
    ///
    /// # Errors
    /// When a glyph fails to draw, or `renderer` to write it.
    pub fn bake_log<R: gfx::Renderer>(
        &mut self,
        entries: core::ops::Range<usize>,
        renderer: &mut R,
    ) -> Result<(), String>
    where
        R::Error: core::fmt::Debug,
    {
        let shown = entries.start.min(self.log.len())..entries.end.min(self.log.len());
        let needed = missing(
            self.log[shown.clone()]
                .iter()
                .flat_map(|entry| &entry.glyphs),
        );
        self.bake_late(&needed, renderer)?;
        for glyph in self.log[shown]
            .iter_mut()
            .flat_map(|entry| &mut entry.glyphs)
        {
            if glyph.unbaked() {
                glyph.ink = self.sheet.ink(&glyph.placed);
            }
        }
        Ok(())
    }

    /// Adds the page's quads as far as `reveal` shows them and the name's, at the window's text alpha: every shadow, then
    /// every letter.
    pub fn extend(&self, display: &mut Vec<Quad>, reveal: Reveal, window_alpha: f32) {
        let page = self
            .page
            .iter()
            .map(|glyph| (glyph, reveal.alpha(glyph.placed.record) * window_alpha));
        let name = self.name.iter().map(|glyph| (glyph, window_alpha));
        let glyphs: Vec<(&[Quad; 2], f32)> = page
            .chain(name)
            .filter_map(|(glyph, alpha)| {
                let alpha = crate::pc_alpha(alpha);
                glyph
                    .ink
                    .quads()
                    .filter(|_| alpha > 0.0)
                    .map(|quads| (quads, alpha))
            })
            .collect();
        push(display, &glyphs, self.colour, self.open_face);
        let pen = pen_end(self.page.iter().map(|glyph| &glyph.placed), reveal.to);
        if let (Some(cursor), Some(pen)) = (self.cursor, pen.filter(|_| window_alpha > 0.0)) {
            let [x, y] = pen.map(pixels);
            display.extend(cursor.map(|quad| {
                let [red, green, blue, alpha] = quad.colour;
                Quad {
                    corners: quad.corners.map(|[left, top]| [left + x, top + y]),
                    colour: [red, green, blue, alpha * window_alpha],
                    ..quad
                }
            }));
        }
    }

    /// The glyphs of the backlog's `entries`, stacked from the first one's top at display y `shift`, white at opacity
    /// `alpha`. A glyph wholly outside the view is left out, one that reaches in is drawn whole, as on the PC.
    #[must_use]
    pub fn view_log(&self, entries: core::ops::Range<usize>, shift: f32, alpha: f32) -> Vec<Quad> {
        let mut display = Vec::new();
        let alpha = crate::pc_alpha(alpha);
        if alpha <= 0.0 {
            return display;
        }
        // A whole pixel, as the letters' texels need.
        let mut top = shift.round();
        let mut glyphs = Vec::new();
        for entry in self.log.iter().take(entries.end).skip(entries.start) {
            for quads in entry.glyphs.iter().filter_map(|glyph| glyph.ink.quads()) {
                let quads = quads.map(|quad| Quad {
                    corners: quad.corners.map(|[x, y]| [x, y + top]),
                    ..quad
                });
                let [[_, ink_top], .., [_, ink_bottom]] = quads[1].corners;
                if ink_bottom > VIEW[0] && ink_top < VIEW[1] {
                    glyphs.push((quads, alpha));
                }
            }
            top += pixels(entry.height(false));
        }
        push(&mut display, &glyphs, [1.0; 3], self.open_face);
        display
    }

    /// The shown page's letters and readings, all its screens', as [`Reveal`] counts them.
    #[must_use]
    pub const fn records(&self) -> usize {
        self.records
    }

    /// Draws the frame's text at its `marks` in `list`: the page and name as far as `reveal` shows them at the window's
    /// text alpha `window_alpha`, each screen's `labels` and the backlog's entries. Returns each mark's quads but the
    /// page's, in the marks' order.
    ///
    /// # Errors
    /// When a text fails to draw, or `renderer` to write it.
    pub fn draw<R: gfx::Renderer>(
        &mut self,
        list: &mut gfx::DrawList,
        marks: &[crate::Mark],
        (reveal, window_alpha): (Reveal, f32),
        labels: &mut Labels,
        renderer: &mut R,
    ) -> Result<Vec<Vec<Quad>>, String>
    where
        R::Error: core::fmt::Debug,
    {
        let labelled = labels.draw(&label_groups(marks), renderer)?;
        let turns = self.bakes.turns;
        self.bake_marks(marks, (reveal, window_alpha), false, renderer)?;
        if self.bakes.turns != turns {
            // A text baked before the sheet started over lost its place on it.
            self.bake_marks(marks, (reveal, window_alpha), true, renderer)?;
        }
        let drawn = self.texts(marks, labelled);
        let page = || {
            let mut quads = Vec::new();
            self.extend(&mut quads, reveal, window_alpha);
            quads
        };
        splice(list, marks, page, &drawn);
        Ok(drawn)
    }

    fn bake_marks<R: gfx::Renderer>(
        &mut self,
        marks: &[crate::Mark],
        (reveal, window_alpha): (Reveal, f32),
        whole: bool,
        renderer: &mut R,
    ) -> Result<(), String>
    where
        R::Error: core::fmt::Debug,
    {
        for mark in marks {
            match &mark.text {
                crate::Text::Page => self.bake_shown(reveal, window_alpha, whole, renderer)?,
                crate::Text::Backlog { entries, .. } => self.bake_log(entries.clone(), renderer)?,
                crate::Text::Options(options) => self.bake_options(options, renderer)?,
                crate::Text::Labels(_) => {}
            }
        }
        Ok(())
    }

    /// Each mark's quads but the page's, in the marks' order, from the last [`Self::draw`]'s layouts: a time inside its
    /// frame moves the texts without a new layout. None when a label differs from the layout's.
    #[must_use]
    pub fn quads_at(&self, marks: &[crate::Mark], labels: &Labels) -> Option<Vec<Vec<Quad>>> {
        let labelled = labels.quads(&label_groups(marks))?;
        let laid = marks.iter().all(|mark| match &mark.text {
            crate::Text::Options(options) => self.options.hold(options),
            _ => true,
        });
        laid.then(|| self.texts(marks, labelled))
    }

    /// Each mark's quads but the page's, the labels' from `labelled`.
    fn texts(&self, marks: &[crate::Mark], labelled: Vec<Vec<Quad>>) -> Vec<Vec<Quad>> {
        in_marks_order(
            marks,
            labelled,
            |options| self.view_options(options),
            |entries, shift, alpha| self.view_log(entries, shift, alpha),
        )
    }

    /// The texture the shown text samples, its side in texels, and each glyph's index in its font by its shadow's and its
    /// letter's texels' origins.
    #[must_use]
    pub fn letters(&self) -> (TextureId, u32, HashMap<[u32; 2], u32>) {
        let cells = self.sheet.cells.iter().flat_map(|(key, cells)| {
            cells.iter().flatten().map(|cell| {
                let [left, top, ..] = cell.texels;
                ([left, top], key.index)
            })
        });
        (self.sheet.texture(), SHEET_SIZE, cells.collect())
    }
}

/// Adds `glyphs`, each at its opacity: every shadow when `shadowed`, then every letter.
fn push(
    display: &mut Vec<Quad>,
    glyphs: &[(impl Borrow<[Quad; 2]>, f32)],
    [red, green, blue]: [f32; 3],
    shadowed: bool,
) {
    if shadowed {
        display.extend(glyphs.iter().map(|(quads, alpha)| Quad {
            colour: [0.0, 0.0, 0.0, *alpha],
            ..quads.borrow()[0]
        }));
    }
    display.extend(glyphs.iter().map(|(quads, alpha)| Quad {
        colour: [red, green, blue, *alpha],
        ..quads.borrow()[1]
    }));
}

/// The glyphs of `glyphs` with no quads yet.
fn missing<'a>(glyphs: impl Iterator<Item = &'a Glyph>) -> Vec<Key> {
    let mut seen = Set::default();
    glyphs
        .filter(|glyph| glyph.unbaked())
        .map(|glyph| glyph.placed.key)
        .filter(|&key| seen.insert(key))
        .collect()
}

/// `name` in its plate, at the text's own size whatever message 105 sets the page to.
fn plate(fonts: &mut Fonts, name: Option<&str>) -> Vec<Placed> {
    let name = Page::line(name.unwrap_or_default());
    fonts.place(&name, 0..name.len(), NAME, Style::new(None), Align::CENTRED)
}

impl Entry {
    /// `logged` before it is laid out: a line at least.
    fn unlaid(logged: Logged<'_>) -> Self {
        Self {
            messages: logged.messages.to_vec(),
            name: logged.name.map(str::to_owned),
            flags: logged.flags,
            glyphs: Vec::new(),
            bars: vec![[0; 4]],
            items: Vec::new(),
            baked: false,
            laid: false,
        }
    }

    fn logged(&self) -> Logged<'_> {
        Logged {
            messages: &self.messages,
            name: self.name.as_deref(),
            flags: self.flags,
        }
    }

    fn height(&self, last: bool) -> i32 {
        let lines = i32::try_from(self.bars.len().max(1)).unwrap_or(i32::MAX);
        lines * PITCH.cast_signed() + if last { PAST_LAST } else { PAST_LINES }
    }
}

fn lay_out(fonts: &mut Fonts, exec: &Exec, logged: Logged<'_>) -> Result<Entry, String> {
    let text = BacklogText::page(exec, logged.messages, logged.name, logged.flags)?;
    Ok(entry(fonts, &text, logged))
}

fn entry(fonts: &mut Fonts, text: &BacklogText, logged: Logged<'_>) -> Entry {
    let page = Page::new(&text.items);
    let placed = fonts.place(&page, 0..page.len(), BACKLOG, Style::new(None), text.align);
    let right = BACKLOG.left + BACKLOG.width;
    let mut bars: Vec<[i32; 4]> = Vec::new();
    let mut line_of = vec![0; page.records()];
    for one in &placed {
        line_of[one.record] = one.line;
        let top = i32::try_from(one.line).unwrap_or(0) * PITCH.cast_signed();
        if one.line == bars.len() {
            bars.push([i32::MAX, top + BAR[0], i32::MIN, top + BAR[1]]);
        }
        let bar = &mut bars[one.line];
        if one.reading {
            bar[1] = top + BAR_TOP_READING;
        } else {
            bar[0] = bar[0].min(one.pen[0]);
            bar[2] = bar[2].max(one.pen[1]).min(whole(right));
        }
    }
    let items = crate::text::backlog_items(&line_of, &text.ranges);
    let name = Page::line(text.name.as_deref().unwrap_or_default());
    let name = fonts.place(
        &name,
        0..name.len(),
        BACKLOG_NAME,
        BACKLOG_NAME_STYLE,
        Align::TOP,
    );
    // The small name on the first line's baseline.
    let down = BASELINE_Y - name.first().map_or(BASELINE_Y, |one| one.origin[1]);
    let name = name.into_iter().map(|mut one| {
        one.origin[1] += down;
        one
    });
    Entry {
        messages: logged.messages.to_vec(),
        name: logged.name.map(str::to_owned),
        flags: logged.flags,
        glyphs: glyphs(placed.into_iter().chain(name).collect()),
        bars,
        items,
        baked: false,
        laid: true,
    }
}

/// Display pixels in the backlog SVG's.
fn svg(value: i32) -> f32 {
    pixels(value) / DISPLAY_SCALE
}

#[expect(clippy::cast_possible_truncation, reason = "a place on the display")]
const fn whole(value: f32) -> i32 {
    value as i32
}

#[expect(clippy::cast_precision_loss, reason = "a place on the display")]
const fn pixels(value: i32) -> f32 {
    value as f32
}
