//! The story text laid out for the display itself.
//!
//! Literata at 24 px, unrounded advances with the font's own kerning,
//! ragged lines 35 px apart, and a page that does not fit its box split onto more screens.
//!
//! Positions are display pixels. A glyph stands at a quarter pixel across and a whole pixel down, so its bitmap
//! ([`glyph::story::bake`]) is drawn one texel to a pixel.

use std::ops::Range;
use std::sync::Arc;

use glyph::Spacing;
use glyph::story::{Baked, ITALIC, PLACES, UPRIGHT};

use crate::hash::Map;
use crate::text::{Align, FONT_SIZE, Item, Picture};

/// The text's size at the script's own [`FONT_SIZE`], and its line pitch.
const PPEM: u32 = 24;
pub const PITCH: u32 = 35;
/// The baseline below its line's top, over [`PPEM`].
const BASELINE: u32 = 27;
/// [`BASELINE`] in pixels at the script's own size.
pub(crate) const BASELINE_Y: i32 = BASELINE.cast_signed();
/// A reading's size, and its baseline above its base's, over [`PPEM`]: the largest whose letters stand clear of the base's
/// ascenders below and the last line's descenders above.
const READING: u32 = 11;
const READING_RISE: u32 = 21;
/// An inline picture's top above the baseline, over [`PPEM`]: the PC hangs it off its 25 px font's ascent, 22.
const PICTURE_RISE: u32 = 21;

/// Where the text stands on the display.
///
/// The width is the message box of the frame's SVG; the height is as many lines
/// as the panel's solid art holds clear of the name plate above and the close button (y 511) below.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Column {
    pub left: f32,
    pub top: i32,
    pub width: f32,
    pub height: i32,
}

/// The `normal` frame's box, 4 lines, and the `novel` frame's, 13.
pub const SHORT: Column = Column {
    left: 152.25,
    top: 366,
    width: 649.5,
    height: 140,
};
pub const TALL: Column = Column {
    left: 152.25,
    top: 42,
    width: 649.5,
    height: 455,
};

/// The speaker's name, one line centred across the `normal` frame's name box, the SVG's 203 and 288 wide.
///
/// Its capitals, rows 345 to 360, stand in the middle of the plate: under its line, rows 338 to 341, down to the end of the
/// panel's, row 363.
pub const NAME: Column = Column {
    left: 152.25,
    top: 334,
    width: 216.0,
    height: 35,
};
/// The backlog's text and name columns, from an entry's top. The text is as wide as a page's, so an entry breaks its lines
/// where its page did, on the glyphs its page baked.
pub const BACKLOG: Column = Column {
    left: 206.25,
    top: 0,
    width: SHORT.width,
    height: i32::MAX,
};
pub const BACKLOG_NAME: Column = Column {
    left: 88.5,
    top: 0,
    width: 117.75,
    height: PITCH.cast_signed(),
};
/// A name's size in the backlog: at 16 px every speaker's name stays on one line.
pub const BACKLOG_NAME_STYLE: Style = Style {
    ppem: 16,
    pitch: PITCH,
};

/// A choice option's size: the owner's pick. `tools text-fit` holds every option of the script to one line on its button.
pub const OPTION_STYLE: Style = Style {
    ppem: 22,
    pitch: PITCH,
};

/// How far below the middle of its button's hit box an option's line stands. The box's middle is 7 px above the drawn
/// button's, and the picture the owner picked has the baseline 12 px below that one.
const OPTION_DROP: i32 = 12;

/// A choice option's text, one line centred on its button.
#[derive(Clone, Debug, PartialEq)]
pub struct OptionText {
    pub text: String,
    /// The button in display pixels: left, top, right, bottom.
    pub button: [f32; 4],
    /// The letters' fill, red, green and blue 0 to 1.
    pub colour: [f32; 3],
    pub opacity: f32,
}

/// The text's size and line pitch in pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Style {
    pub ppem: u32,
    pub pitch: u32,
}

impl Style {
    /// The sizes for the script's `FontSize` `size` (message 105), [`FONT_SIZE`] when it sets none.
    #[must_use]
    pub const fn new(size: Option<u32>) -> Self {
        let size = match size {
            Some(size) => size,
            None => FONT_SIZE,
        };
        Self {
            ppem: scaled(PPEM, size),
            pitch: scaled(PITCH, size),
        }
    }

    const fn reading(self) -> u32 {
        self.at(READING).cast_unsigned()
    }

    const fn at(self, over_ppem: u32) -> i32 {
        ((over_ppem * self.ppem + PPEM / 2) / PPEM).cast_signed()
    }
}

const fn scaled(value: u32, size: u32) -> u32 {
    (value * size + FONT_SIZE / 2) / FONT_SIZE
}

/// A drawn character of a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Letter {
    code: u32,
    italic: bool,
    /// An inline picture: `code` is its number.
    picture: bool,
    /// The ruby group whose base it is in.
    group: Option<usize>,
    /// Its place among the page's letters and readings, in the script's order: what a reveal counts.
    record: usize,
}

impl Letter {
    const fn is(self, code: char) -> bool {
        !self.picture && self.code == code as u32
    }

    const fn is_space(self) -> bool {
        self.is(' ') || self.is('\u{3000}')
    }

    fn char(self) -> Option<char> {
        char::from_u32(self.code).filter(|_| !self.picture)
    }
}

/// A page's characters with their marks, positions counting letters.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Page {
    letters: Vec<Letter>,
    /// Each ruby group's reading.
    readings: Vec<Vec<Letter>>,
    /// The letters a click pause stands before.
    pauses: Vec<usize>,
    /// The letters a paragraph starts at.
    paragraphs: Vec<usize>,
}

/// Why a screen ends before its page does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Cut {
    /// At a click pause of the page.
    Pause,
    /// After a sentence or a paragraph.
    Sentence,
    /// Between two words.
    Word,
    /// No space fits: where the line itself breaks.
    Line,
}

/// One screen of a page: its letters, and why it ends there, `None` for the page's last.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Screen {
    pub letters: Range<usize>,
    pub cut: Option<Cut>,
}

const CLOSERS: &str = "\u{201d}\u{2019}\"')]\u{300d}\u{300f}\u{ff09}\u{3011}";
const OPENERS: &str = "\u{201c}\u{2018}\"'([\u{300c}\u{300e}\u{ff08}\u{3010}";
/// Characters no line starts with, besides [`CLOSERS`].
const NO_HEAD: &str = ".,:;!?%\u{2026}\u{3001}\u{3002}\u{ff01}\u{ff1f}\u{ff9f}";
const DASHES: &str = "-\u{2013}\u{2014}\u{2015}\u{2026}";
/// Words whose full stop ends no sentence. A lone capital's does not either.
const ABBREVIATIONS: [&str; 7] = ["Mr", "Mrs", "Ms", "Dr", "St", "Prof", "vs"];

impl Page {
    #[must_use]
    pub fn new(items: &[Item]) -> Self {
        let mut page = Self::default();
        let mut italic = false;
        let mut in_base = false;
        let mut records = 0..;
        for item in items {
            let mut letter = |code, picture, group| Letter {
                code,
                italic,
                picture,
                group,
                record: records.next().unwrap_or(0),
            };
            let group = in_base.then(|| page.readings.len() - 1);
            match *item {
                Item::Char(code) => page.letters.push(letter(code, false, group)),
                Item::Picture(n) => page.letters.push(letter(n, true, group)),
                Item::Newline => page.paragraphs.push(page.letters.len()),
                Item::Pause => page.pauses.push(page.letters.len()),
                Item::Italic(on) => italic = on,
                Item::Ruby => {
                    page.readings.push(Vec::new());
                    in_base = true;
                }
                Item::Reading(code) => {
                    in_base = false;
                    let reading = letter(code, false, None);
                    if let Some(last) = page.readings.last_mut() {
                        last.push(reading);
                    }
                }
                Item::Code => {}
            }
            // A reading ends at its group's end, which no item marks: what is not a reading after one is past it.
            if !matches!(item, Item::Char(_) | Item::Picture(_) | Item::Ruby) {
                in_base = false;
            }
        }
        page
    }

    /// A page of `text` alone.
    #[must_use]
    pub fn line(text: &str) -> Self {
        let items: Vec<Item> = text.chars().map(|c| Item::Char(c.into())).collect();
        Self::new(&items)
    }

    /// The page's letters and readings, as [`crate::text::Reveal`] counts them.
    #[must_use]
    pub fn records(&self) -> usize {
        self.letters.len() + self.readings.iter().map(Vec::len).sum::<usize>()
    }

    /// Each record's character, in the order [`crate::text::Reveal`] counts them.
    #[must_use]
    pub fn codes(&self) -> Vec<u32> {
        let mut letters: Vec<&Letter> = self
            .letters
            .iter()
            .chain(self.readings.iter().flatten())
            .collect();
        letters.sort_by_key(|letter| letter.record);
        letters.into_iter().map(|letter| letter.code).collect()
    }

    /// Letters in the page.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.letters.len()
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.letters.is_empty()
    }

    /// Whether `letters` hold anything but spaces.
    #[must_use]
    pub fn shows(&self, letters: Range<usize>) -> bool {
        self.letters[letters]
            .iter()
            .any(|letter| !letter.is_space())
    }

    fn in_ruby(&self, at: usize) -> bool {
        let group = |index: usize| self.letters.get(index).and_then(|letter| letter.group);
        at > 0 && group(at).is_some() && group(at) == group(at - 1)
    }

    /// Whether a line may break before letter `at` of its paragraph.
    fn may_break(&self, at: usize) -> bool {
        let (before, after) = (self.letters[at - 1], self.letters[at]);
        if after.is_space() {
            return false;
        }
        if before.is_space() {
            return true;
        }
        let one_of = |letter: Letter, set: &str| letter.char().is_some_and(|c| set.contains(c));
        if one_of(after, NO_HEAD) || one_of(after, CLOSERS) || one_of(before, OPENERS) {
            return false;
        }
        if one_of(before, DASHES) {
            // Before the walk back: a page of dashes would walk its whole run at each one.
            if one_of(after, DASHES) {
                return false;
            }
            // A dash after a word ends it; one that starts a word, or runs on, does not.
            let word = self.letters[..at]
                .iter()
                .rev()
                .find(|letter| !one_of(**letter, DASHES));
            return word.is_some_and(|letter| !letter.is_space() && !one_of(*letter, OPENERS));
        }
        let alone =
            |letter: Letter| letter.picture || letter.code >= 0x2E80 || letter.is('\u{2234}');
        alone(before) || alone(after)
    }

    /// Whether a sentence ends before letter `at`, the first of a word or a paragraph.
    fn ends_sentence(&self, at: usize) -> bool {
        if self.paragraphs.contains(&at) {
            return true;
        }
        if !self.letters[at - 1].is_space() || self.letters[at].is_space() {
            return false;
        }
        let goes_on = self.letters[at].char().is_some_and(char::is_lowercase);
        let text: String = self.letters[..at]
            .iter()
            .rev()
            .skip_while(|letter| letter.is_space())
            .map_while(|letter| letter.char().filter(|_| !letter.is_space()))
            .collect();
        let word = text.trim_start_matches(|c| CLOSERS.contains(c));
        let Some(mark) = word.chars().next() else {
            return false;
        };
        if goes_on || !".!?\u{2026}\u{3002}\u{ff01}\u{ff1f}".contains(mark) {
            return false;
        }
        let stem: String = word
            .chars()
            .skip(1)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        let stem = stem.trim_start_matches(|c| OPENERS.contains(c));
        let initial =
            stem.chars().count() == 1 && stem.chars().all(char::is_uppercase) && stem != "I";
        mark != '.' || !(initial || ABBREVIATIONS.contains(&stem))
    }

    /// Where a screen from letter `from` ends when letter `end` is the first that does not fit: at the last click pause,
    /// else the last sentence's end, else between two words, never inside a ruby.
    fn cut(&self, from: usize, end: usize) -> (usize, Cut) {
        let last = |good: &dyn Fn(usize) -> bool| {
            (from + 1..=end)
                .rev()
                .find(|&at| good(at) && !self.in_ruby(at) && self.shows(from..at))
        };
        if let Some(at) = last(&|at| self.pauses.contains(&at)) {
            return (at, Cut::Pause);
        }
        if let Some(at) = last(&|at| self.ends_sentence(at)) {
            return (at, Cut::Sentence);
        }
        if let Some(at) =
            last(&|at| self.letters[at - 1].is_space() && !self.letters[at].is_space())
        {
            return (at, Cut::Word);
        }
        (last(&|_| true).unwrap_or(end), Cut::Line)
    }
}

/// Which font a glyph is of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    Upright,
    Italic,
    /// The player's own message font, for the symbols Literata lacks.
    Symbols,
    /// Inline picture `index`, drawn at its own size.
    Picture,
}

/// A glyph as it is baked: its font, its index there, its size and its place in quarter pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    pub source: Source,
    pub index: u32,
    pub ppem: u32,
    pub quarter: i32,
}

/// One glyph on the display.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placed {
    pub code: u32,
    pub key: Key,
    /// The whole pixel its origin stands at, and its baseline.
    pub origin: [i32; 2],
    pub line: usize,
    pub reading: bool,
    /// Its place among the page's letters and readings, as [`crate::text::Reveal`] counts them.
    pub record: usize,
    /// The whole pixels its pen starts and ends at.
    pub pen: [i32; 2],
    /// Its font has no such character: `.notdef` stands for it.
    pub missing: bool,
}

const fn picture_rise(ppem: u32) -> i32 {
    Style { ppem, pitch: 0 }.at(PICTURE_RISE)
}

impl Placed {
    const fn baseline(&self) -> i32 {
        match self.key.source {
            Source::Picture => self.origin[1] + picture_rise(self.key.ppem),
            Source::Upright | Source::Italic | Source::Symbols => self.origin[1],
        }
    }

    fn is_space(&self) -> bool {
        self.key.source != Source::Picture && [0x20, 0x3000].contains(&self.code)
    }
}

/// Where the pen stands after the last letter of `placed` before record `to`, and its baseline: past that line's readings
/// too, as one may hang over its base's end. None when only spaces show.
pub fn pen_end<'a>(
    placed: impl Iterator<Item = &'a Placed> + Clone,
    to: usize,
) -> Option<[i32; 2]> {
    let shown = placed.filter(|one| one.record < to && !one.is_space());
    let last = shown.clone().filter(|one| !one.reading).last()?;
    let end = shown
        .filter(|one| one.line == last.line)
        .map(|one| one.pen[1])
        .max()?;
    Some([end, last.baseline()])
}

/// A glyph's font, index and advance at a size.
#[derive(Clone, Copy)]
struct Metrics {
    source: Source,
    index: u32,
    advance: f32,
    missing: bool,
}

struct Font {
    face: glyph::Face,
    spacing: Spacing,
    /// Font units in an em.
    em: f32,
}

impl Font {
    fn new(face: glyph::Face) -> Self {
        Self {
            spacing: face.spacing(),
            em: f32::from(face.ascender().1),
            face,
        }
    }

    fn index(&self, code: u32) -> Option<u32> {
        let index = self.face.index(code)?;
        Some(self.spacing.variant(index))
    }

    /// `units` font units in pixels at `ppem`.
    fn pixels(&self, units: f32, ppem: u32) -> f32 {
        #[expect(clippy::cast_precision_loss, reason = "a small whole number")]
        let ppem = ppem as f32;
        units * ppem / self.em
    }
}

/// The layout work done so far.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Work {
    /// Runs of letters measured: a page's, a name's or a reading's, once each time it is split or placed.
    pub layouts: usize,
    /// The letters in them.
    pub letters: usize,
}

/// The story's fonts, and what they were asked for so far.
pub struct Fonts {
    upright: Font,
    italic: Font,
    symbols: Font,
    metrics: Map<(u32, bool, u32), Metrics>,
    /// What a glyph's advance changes by before another, in font units: `GPOS` names a pair after a search of each of its
    /// tables, and a page's pairs come again and again.
    kerns: Map<(Source, u32, u32), f32>,
    baked: Map<Key, Baked>,
    pictures: Arc<[Option<Picture>]>,
    pub work: Work,
}

impl Fonts {
    /// # Errors
    /// When FreeType rejects a font.
    pub fn new(
        symbols: impl Into<glyph::Font>,
        pictures: Arc<[Option<Picture>]>,
    ) -> Result<Self, glyph::Error> {
        Ok(Self {
            upright: Font::new(glyph::Face::new(UPRIGHT)?),
            italic: Font::new(glyph::Face::new(ITALIC)?),
            symbols: Font::new(glyph::Face::new(symbols)?),
            metrics: Map::default(),
            kerns: Map::default(),
            baked: Map::default(),
            pictures,
            work: Work::default(),
        })
    }

    const fn font(&self, source: Source) -> &Font {
        match source {
            Source::Upright => &self.upright,
            Source::Italic => &self.italic,
            Source::Symbols | Source::Picture => &self.symbols,
        }
    }

    fn metrics(&mut self, letter: Letter, ppem: u32) -> Metrics {
        if letter.picture {
            let picture = self.picture(letter.code);
            #[expect(clippy::cast_precision_loss, reason = "a picture is a few pixels wide")]
            let advance = picture.map_or(0.0, |picture| picture.width as f32);
            return Metrics {
                source: Source::Picture,
                index: letter.code,
                advance,
                missing: picture.is_none(),
            };
        }
        let key = (letter.code, letter.italic, ppem);
        if let Some(&metrics) = self.metrics.get(&key) {
            return metrics;
        }
        let own = if letter.italic {
            Source::Italic
        } else {
            Source::Upright
        };
        let found = [own, Source::Symbols]
            .into_iter()
            .find_map(|source| Some((source, self.font(source).index(letter.code)?)));
        let (source, index) = found.unwrap_or((own, 0));
        let font = self.font(source);
        let metrics = Metrics {
            source,
            index,
            advance: font.pixels(font.spacing.advance(index), ppem),
            missing: found.is_none(),
        };
        self.metrics.insert(key, metrics);
        metrics
    }

    fn picture(&self, n: u32) -> Option<&Picture> {
        self.pictures.get(usize::try_from(n).ok()?)?.as_ref()
    }

    /// Pixels `left`'s advance changes by before `right`, at `ppem`.
    fn kern(&mut self, left: Metrics, right: Metrics, ppem: u32) -> f32 {
        if left.source != right.source || !matches!(left.source, Source::Upright | Source::Italic) {
            return 0.0;
        }
        let pair = (left.source, left.index, right.index);
        let known = self.kerns.get(&pair).copied();
        let font = self.font(left.source);
        let units = known.unwrap_or_else(|| font.spacing.pair(left.index, right.index));
        let pixels = font.pixels(units, ppem);
        if known.is_none() {
            self.kerns.insert(pair, units);
        }
        pixels
    }

    /// The bitmaps of glyph `key`, drawn once.
    ///
    /// # Errors
    /// When the glyph fails to load or rasterise.
    pub fn bake(&mut self, key: Key) -> Result<&Baked, glyph::Error> {
        if !self.baked.contains_key(&key) {
            let baked = self.draw(key)?;
            self.baked.insert(key, baked);
        }
        Ok(&self.baked[&key])
    }

    /// The bitmaps of glyph `key`, drawn anew: for a caller that keeps them itself.
    ///
    /// # Errors
    /// When the glyph fails to load or rasterise.
    pub fn draw(&mut self, key: Key) -> Result<Baked, glyph::Error> {
        let face = match key.source {
            Source::Upright => &mut self.upright.face,
            Source::Italic => &mut self.italic.face,
            Source::Symbols => &mut self.symbols.face,
            Source::Picture => {
                let picture = self.picture(key.index);
                return Ok(picture.map_or_else(Baked::default, glyph::story::bake_picture));
            }
        };
        face.set_pixel_size(key.ppem)?;
        glyph::story::bake(face, key.index, key.quarter)
    }

    /// The upright letters, figures and marks of plain English at the text's size, at each place across a pixel.
    pub(crate) fn stock(&mut self) -> Vec<Key> {
        let characters = "QZXJ#$%&*+/<=>@[]^_`{|}~\\0123456789()KVUqzjxNLRFDGPOCEYBMSHAWIT:;!?\"-\u{2014}\u{2018}\u{2026}\u{201d}\u{201c}\u{2019}'kvbpgywcfmuldhrsinoat,.e ";
        self.each_place(characters, PPEM, false)
    }

    /// The characters the script's options use at their size, at each place across a pixel. A character past them bakes on
    /// the frame that shows its choice: `tools frame-work` fails on one.
    pub(crate) fn option_stock(&mut self) -> Vec<Key> {
        let characters = " !&\u{2019}',.?ACDEGHIKLMNRSTWYZabcdefghijklmnoprstuvwxy";
        self.each_place(characters, OPTION_STYLE.ppem, false)
    }

    /// The small letters in italics and at the readings' size, which the pages past [`Self::stock`] take most of. No more:
    /// both whole alphabets fill the sheet, and a sheet started over bakes a page's 100 glyphs in one frame.
    pub(crate) fn spare(&mut self) -> Vec<Key> {
        let characters = "etaoinshrdlcumwfgypbvk,.'x ";
        let mut keys = self.each_place(characters, PPEM, true);
        keys.extend(self.each_place(characters, Style::new(None).reading(), false));
        keys
    }

    fn each_place(&mut self, characters: &str, ppem: u32, italic: bool) -> Vec<Key> {
        let mut letters = Page::line(characters).letters;
        for letter in &mut letters {
            letter.italic = italic;
        }
        let metrics = self.pens(&letters, ppem).0;
        metrics
            .iter()
            .flat_map(|one| {
                (0..PLACES).map(|quarter| Key {
                    source: one.source,
                    index: one.index,
                    ppem,
                    quarter,
                })
            })
            .collect()
    }

    /// Each letter's pen place from the first, and one past the last's end, `letters` set on one line.
    fn pens(&mut self, letters: &[Letter], ppem: u32) -> (Vec<Metrics>, Vec<f32>) {
        self.work.layouts += 1;
        self.work.letters += letters.len();
        let metrics: Vec<Metrics> = letters
            .iter()
            .map(|&letter| self.metrics(letter, ppem))
            .collect();
        let mut pen = 0.0;
        let mut pens = vec![pen];
        for (index, &one) in metrics.iter().enumerate() {
            pen += one.advance;
            if let Some(&next) = metrics.get(index + 1) {
                pen += self.kern(one, next, ppem);
            }
            pens.push(pen);
        }
        (metrics, pens)
    }

    /// The letters on each line of `letters`, broken at `width`: the first `most` lines at least.
    fn lines(
        page: &Page,
        letters: Range<usize>,
        pens: &[f32],
        width: f32,
        most: usize,
    ) -> Vec<Range<usize>> {
        let mut lines = Vec::new();
        let mut first = letters.start;
        let mut may = None;
        for at in letters.clone() {
            if lines.len() >= most {
                return lines;
            }
            let starts = page.paragraphs.contains(&at);
            if starts && at > first {
                // `at > first`: an empty paragraph leaves no blank line, as on the PC.
                lines.push(first..at);
                (first, may) = (at, None);
            }
            // The spaces a later screen starts with are not drawn.
            let resumed = first == letters.start && letters.start > 0 && !page.shows(first..at);
            if resumed && page.letters[at].is_space() {
                continue;
            }
            if at > first && !starts && page.may_break(at) {
                may = Some(at);
            }
            let left = pens[line_start(page, first, letters.start) - letters.start];
            if !page.letters[at].is_space()
                && pens[at + 1 - letters.start] - left > width
                && at > first
            {
                let end = may.take().unwrap_or(at);
                lines.push(first..end);
                first = end;
            }
        }
        if first < letters.end {
            lines.push(first..letters.end);
        }
        lines
    }

    /// Splits `page` into the screens it takes at `style` in `column`.
    pub fn split(&mut self, page: &Page, column: Column, style: Style) -> Vec<Screen> {
        let (_, pens) = self.pens(&page.letters, style.ppem);
        Self::screens(page, column, style, &pens)
    }

    /// Splits `page` as [`Self::split`] and places each screen as [`Self::place`], its letters measured once for all.
    pub fn lay(
        &mut self,
        page: &Page,
        column: Column,
        style: Style,
        align: Align,
    ) -> Vec<(Range<usize>, Vec<Placed>)> {
        let measured = self.pens(&page.letters, style.ppem);
        Self::screens(page, column, style, &measured.1)
            .into_iter()
            .map(|Screen { letters, .. }| {
                let placed =
                    self.place_measured(page, letters.clone(), column, style, align, &measured);
                (letters, placed)
            })
            .collect()
    }

    /// Places a choice option's `text` in the middle of its `button`.
    pub fn place_option(
        &mut self,
        text: &str,
        [left, top, right, bottom]: [f32; 4],
        style: Style,
    ) -> Vec<Placed> {
        #[expect(clippy::cast_possible_truncation, reason = "a place on the display")]
        let [top, bottom] = [top, bottom].map(|edge| edge.round() as i32);
        let column = Column {
            left,
            top: top + OPTION_DROP,
            width: right - left,
            height: bottom - top,
        };
        let page = Page::line(text);
        self.place(&page, 0..page.len(), column, style, Align::CENTRED)
    }

    fn screens(page: &Page, column: Column, style: Style, pens: &[f32]) -> Vec<Screen> {
        let fit = usize::try_from(column.height / style.pitch.cast_signed())
            .unwrap_or(0)
            .max(1);
        let mut screens = Vec::new();
        let mut from = 0;
        loop {
            let lines = Self::lines(page, from..page.len(), &pens[from..], column.width, fit + 1);
            let Some(over) = lines.get(fit) else {
                screens.push(Screen {
                    letters: from..page.len(),
                    cut: None,
                });
                return screens;
            };
            let (end, cut) = page.cut(from, over.start);
            screens.push(Screen {
                letters: from..end,
                cut: Some(cut),
            });
            from = end;
        }
    }

    /// Places `letters` of `page`, one screen of it, in `column`, the block of lines and each line by `align`.
    pub fn place(
        &mut self,
        page: &Page,
        letters: Range<usize>,
        column: Column,
        style: Style,
        align: Align,
    ) -> Vec<Placed> {
        let measured = self.pens(&page.letters, style.ppem);
        self.place_measured(page, letters, column, style, align, &measured)
    }

    /// [`Self::place`] with the whole page's letters measured.
    fn place_measured(
        &mut self,
        page: &Page,
        letters: Range<usize>,
        column: Column,
        style: Style,
        align: Align,
        (metrics, pens): &(Vec<Metrics>, Vec<f32>),
    ) -> Vec<Placed> {
        let lines = Self::lines(
            page,
            letters.clone(),
            &pens[letters.start..],
            column.width,
            usize::MAX,
        );
        let pitch = style.pitch.cast_signed();
        let count = i32::try_from(lines.len()).unwrap_or(i32::MAX);
        let mut baseline =
            align.block_top(column.top, column.height, count * pitch) + style.at(BASELINE);
        let mut out = Vec::with_capacity(letters.len());
        let mut spans = vec![Vec::new(); page.readings.len()];
        for (number, line) in lines.iter().enumerate() {
            let start = line_start(page, line.start, letters.start);
            let shown = page.letters[line.clone()]
                .iter()
                .rposition(|letter| !letter.is_space());
            let end = shown
                .map_or(line.start, |shown| line.start + shown + 1)
                .max(start);
            let slack = column.width - (pens[end] - pens[start]);
            let left = match align.flags() & 0xf {
                1 => column.left + slack / 2.0,
                2 => column.left + slack,
                _ => column.left,
            };
            for index in line.clone() {
                let x = left + (pens[index] - pens[start]).max(0.0);
                let ppem = style.ppem;
                out.push(place(
                    page.letters[index],
                    metrics[index],
                    ppem,
                    x,
                    baseline,
                    number,
                ));
            }
            let mut index = line.start;
            while index < end {
                let base = index;
                let group = page.letters[base].group;
                while index < end && page.letters[index].group == group {
                    index += 1;
                }
                let Some(group) = group else {
                    continue;
                };
                let shown = page.letters[base..index]
                    .iter()
                    .rposition(|letter| !letter.is_space());
                let Some(shown) = shown else {
                    continue;
                };
                spans[group].push(Span {
                    left: left + pens[base] - pens[start],
                    right: left + pens[base + shown + 1] - pens[start],
                    baseline,
                    line: number,
                });
            }
            baseline += pitch;
        }
        for (reading, spans) in page.readings.iter().zip(&spans) {
            self.place_reading(reading, spans, column, style, &mut out);
        }
        out
    }

    /// Places `reading` over its base's `spans`, as the PC does (`scene::text`'s `place_reading`): a word goes on a line
    /// while its share of the reading's width is no more than the base's so far, and the words of a line spread over the
    /// base. A part wider than its base is centred on it, inside the column; a reading with a part wider than the column is
    /// set smaller, until it fits.
    fn place_reading(
        &mut self,
        reading: &[Letter],
        spans: &[Span],
        column: Column,
        style: Style,
        out: &mut Vec<Placed>,
    ) {
        let mut ppem = style.reading();
        let (mut metrics, mut pens) = self.pens(reading, ppem);
        let mut parts = reading_parts(reading, spans, &pens);
        while ppem > 1 && parts.iter().any(|part| part.width > column.width) {
            ppem -= 1;
            (metrics, pens) = self.pens(reading, ppem);
            parts = reading_parts(reading, spans, &pens);
        }
        for Part { span, words, width } in parts {
            let from = words[0];
            let slack = span.right - span.left - width;
            #[expect(clippy::cast_precision_loss, reason = "a few words")]
            let gap = slack.max(0.0) / (words.len() - 1) as f32;
            let left = if slack < 0.0 {
                let right = column.left + column.width;
                (span.left + slack / 2.0)
                    .min(right - width)
                    .max(column.left)
            } else {
                span.left + gap / 2.0
            };
            let mut shift = left - pens[from];
            for word in words.windows(2) {
                for index in word[0]..word[1] {
                    let x = pens[index] + shift;
                    let baseline = span.baseline - style.at(READING_RISE);
                    let placed =
                        place(reading[index], metrics[index], ppem, x, baseline, span.line);
                    out.push(Placed {
                        reading: true,
                        ..placed
                    });
                }
                shift += gap;
            }
        }
    }
}

/// The words of a reading over one part of its base: each word's first letter and one past the last's end.
struct Part {
    span: Span,
    words: Vec<usize>,
    width: f32,
}

/// Shares `reading`'s words out over its base's `spans`.
fn reading_parts(reading: &[Letter], spans: &[Span], pens: &[f32]) -> Vec<Part> {
    let base_width: f32 = spans.iter().map(|span| span.right - span.left).sum();
    let ends = (1..=reading.len()).filter(|&at| {
        at == reading.len() || (reading[at - 1].is_space() && !reading[at].is_space())
    });
    let mut ends = ends.peekable();
    let mut parts = Vec::new();
    let mut from = 0;
    let mut base_done = 0.0;
    for (number, &span) in spans.iter().enumerate() {
        base_done += span.right - span.left;
        let last = number + 1 == spans.len();
        let fits = |end: usize| last || pens[end] * base_width <= base_done * pens[reading.len()];
        let mut words = vec![from];
        while let Some(end) = ends.next_if(|&end| fits(end)) {
            words.push(end);
        }
        let to = words[words.len() - 1];
        if to == from {
            continue;
        }
        let spaces = reading[from..to]
            .iter()
            .rev()
            .take_while(|letter| letter.is_space());
        let width = pens[to - spaces.count()] - pens[from];
        parts.push(Part { span, words, width });
        from = to;
    }
    parts
}

/// The part of a ruby's base on one line, in display pixels.
#[derive(Clone, Copy)]
struct Span {
    left: f32,
    right: f32,
    baseline: i32,
    line: usize,
}

/// The first letter a line shows from: a later screen's first line passes its leading spaces.
fn line_start(page: &Page, line: usize, screen: usize) -> usize {
    if line != screen || screen == 0 {
        return line;
    }
    let spaces = page.letters[line..]
        .iter()
        .take_while(|letter| letter.is_space());
    line + spaces.count()
}

fn place(
    letter: Letter,
    metrics: Metrics,
    ppem: u32,
    x: f32,
    baseline: i32,
    line: usize,
) -> Placed {
    let picture = metrics.source == Source::Picture;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        reason = "a place on the display"
    )]
    let quarters = (x * PLACES as f32).round() as i32;
    #[expect(clippy::cast_possible_truncation, reason = "a place on the display")]
    let pen = [x, x + metrics.advance].map(|x| x.round() as i32);
    let (whole, quarter) = (quarters.div_euclid(PLACES), quarters.rem_euclid(PLACES));
    let rise = picture_rise(ppem);
    Placed {
        code: letter.code,
        key: Key {
            source: metrics.source,
            index: metrics.index,
            ppem,
            quarter: if picture { 0 } else { quarter },
        },
        origin: [whole, if picture { baseline - rise } else { baseline }],
        line,
        reading: false,
        record: letter.record,
        pen,
        missing: metrics.missing,
    }
}

#[cfg(test)]
mod tests {
    use super::{Column, Cut, Fonts, PPEM, Page, Placed, SHORT, Source, Style, TALL};
    use crate::text::{Align, Item, Picture};
    use std::sync::Arc;

    /// `|` is a click pause; `{base/reading}` a ruby.
    fn page(text: &str) -> Page {
        let mut reading = false;
        let mut items = Vec::new();
        for c in text.chars() {
            match c {
                '|' => items.push(Item::Pause),
                '{' => items.push(Item::Ruby),
                '/' => reading = true,
                '}' => {
                    reading = false;
                    items.push(Item::Code);
                }
                c if reading => items.push(Item::Reading(c.into())),
                c => items.push(Item::Char(c.into())),
            }
        }
        Page::new(&items)
    }

    /// The widths `HarfBuzz` gives this line at 24 px, `kern` on and ligatures off.
    #[test]
    fn a_line_is_as_wide_as_harfbuzz_sets_it() {
        let mut fonts = Fonts::new(glyph::story::UPRIGHT, Arc::new([])).expect("the fonts open");
        for (italic, width) in [(false, 438.265_63), (true, 419.312_5)] {
            let mut items = vec![Item::Italic(italic)];
            let line = "Finally, a really lovely day, they say.";
            items.extend(line.chars().map(|c| Item::Char(c.into())));
            let (_, pens) = fonts.pens(&Page::new(&items).letters, PPEM);
            let ours = pens[line.len()];
            assert!((ours - width).abs() < 0.05, "italic {italic}: {ours}");
        }
    }

    fn fonts(pictures: Vec<Option<Picture>>) -> Fonts {
        Fonts::new(glyph::story::UPRIGHT, pictures.into()).expect("the fonts open")
    }

    /// Each base line's text, the readings aside, and where its ink starts and ends.
    fn lines(fonts: &mut Fonts, placed: &[Placed]) -> Vec<(String, [i32; 2])> {
        let mut lines: Vec<(String, [i32; 2])> = Vec::new();
        for one in placed.iter().filter(|one| !one.reading) {
            if lines.len() == one.line {
                lines.push((String::new(), [i32::MAX, i32::MIN]));
            }
            let (text, ink) = &mut lines[one.line];
            text.extend(char::from_u32(one.code));
            let letter = &fonts.bake(one.key).expect("the glyph draws").letter;
            if !letter.buffer.is_empty() {
                let left = one.origin[0] + letter.left;
                *ink = [
                    ink[0].min(left),
                    ink[1].max(left + letter.width.cast_signed()),
                ];
            }
        }
        lines
    }

    #[test]
    fn a_long_ruby_breaks_with_its_base_and_shares_its_reading_out() {
        let mut fonts = fonts(Vec::new());
        let page = page("{aaaa bbbb cccc dddd/one two three four} e");
        let column = Column {
            width: 140.0,
            ..SHORT
        };
        let style = Style::new(None);
        let placed = fonts.place(&page, 0..page.len(), column, style, Align::TOP);
        let texts: Vec<String> = lines(&mut fonts, &placed)
            .into_iter()
            .map(|line| line.0)
            .collect();
        assert_eq!(texts, ["aaaa bbbb ", "cccc dddd ", "e"]);
        let reading = |line: usize| -> String {
            placed
                .iter()
                .filter(|one| one.reading && one.line == line)
                .filter_map(|one| char::from_u32(one.code))
                .collect()
        };
        assert_eq!(
            [reading(0), reading(1), reading(2)],
            ["one two ", "three four", ""]
        );
        let first = placed.iter().find(|one| one.reading).expect("a reading");
        assert_eq!(first.origin[1], placed[0].origin[1] - 21);
        assert_eq!(first.key.ppem, 11);
    }

    #[test]
    fn a_reading_wider_than_the_column_is_set_smaller_until_it_fits() {
        let mut fonts = fonts(Vec::new());
        let page = page("{ab/a reading far wider than this}");
        let column = Column {
            width: 100.0,
            ..SHORT
        };
        let style = Style::new(None);
        let placed = fonts.place(&page, 0..page.len(), column, style, Align::TOP);
        let readings: Vec<_> = placed.iter().filter(|one| one.reading).collect();
        assert!(readings.iter().all(|one| one.key.ppem < 11));
        for one in readings {
            let x = one.origin[0];
            assert!((152..252).contains(&x), "{x}");
        }
    }

    #[test]
    fn an_inline_picture_takes_its_own_width_and_hangs_from_the_ascent() {
        let picture = Picture {
            width: 30,
            rows: 20,
            buffer: vec![255; 600],
            ..Picture::default()
        };
        let mut fonts = fonts(vec![None, Some(picture)]);
        let items = [Item::Picture(1), Item::Char('a'.into()), Item::Picture(0)];
        let page = Page::new(&items);
        let style = Style::new(None);
        let placed = fonts.place(&page, 0..page.len(), SHORT, style, Align::TOP);
        assert_eq!(placed[0].key.source, Source::Picture);
        assert_eq!(placed[1].origin, [placed[0].origin[0] + 30, 366 + 27]);
        assert_eq!(placed[0].origin[1], placed[1].origin[1] - 21);
        assert_eq!(
            placed.iter().map(|one| one.missing).collect::<Vec<_>>(),
            [false, false, true]
        );
        let baked = fonts.bake(placed[0].key).expect("the picture draws");
        assert_eq!((baked.letter.width, baked.letter.rows), (30, 20));
    }

    #[test]
    fn centred_and_right_aligned_lines_stand_in_their_box() {
        let mut fonts = fonts(Vec::new());
        let page = page("Hidden in the middle");
        let style = Style::new(None);
        let mut ink = |flags| {
            let align = Align::from_flags(flags);
            let placed = fonts.place(&page, 0..page.len(), SHORT, style, align);
            (placed[0].origin[1], lines(&mut fonts, &placed)[0].1)
        };
        let (left, right) = (152, 802);
        let (centre_y, centred) = ink(0x11);
        assert!(((centred[0] - left) - (right - centred[1])).abs() <= 3);
        assert_eq!(
            centre_y,
            366 + (140 - 35) / 2 + 27,
            "the block is centred too"
        );
        let (_, at_right) = ink(0x02);
        assert!((right - at_right[1]).abs() <= 3, "{at_right:?}");
    }

    #[test]
    fn the_scripts_own_font_size_scales_letters_and_pitch() {
        let style = Style::new(Some(15));
        assert_eq!((style.ppem, style.pitch), (18, 26));
        let mut fonts = fonts(Vec::new());
        let page = page("aaaa bbbb");
        let column = Column {
            width: 60.0,
            ..SHORT
        };
        let placed = fonts.place(&page, 0..page.len(), column, style, Align::TOP);
        assert!(placed.iter().all(|one| one.key.ppem == 18));
        assert_eq!(placed[8].origin[1] - placed[0].origin[1], 26);
    }

    /// The symbols the script holds that Literata lacks (`tools text-fit` lists them).
    #[test]
    fn the_message_font_has_every_symbol_literata_lacks() {
        let Some(font) = std::env::var_os("MARIE_GLYPH_FONT") else {
            eprintln!("skipped: MARIE_GLYPH_FONT names no font");
            return;
        };
        let font: Arc<[u8]> = std::fs::read(font).expect("the font reads").into();
        let mut fonts = Fonts::new(font, Arc::new([])).expect("the fonts open");
        let symbols = [
            0x2162, 0x2166, 0x2169, 0x2207, 0x2234, 0x3003, 0x3010, 0x3011, 0xff01, 0xff3c, 0xff40,
            0xff9f,
        ];
        let page = Page::new(&symbols.map(Item::Char));
        let style = Style::new(None);
        for one in fonts.place(&page, 0..page.len(), TALL, style, Align::TOP) {
            assert!(!one.missing, "U+{:04X}", one.code);
            assert_eq!(one.key.source, Source::Symbols, "U+{:04X}", one.code);
            let baked = fonts.bake(one.key).expect("the symbol draws");
            assert!(!baked.letter.buffer.is_empty(), "U+{:04X}", one.code);
        }
    }

    #[test]
    fn a_page_breaks_at_the_last_pause_that_fits_before_any_sentence_end() {
        assert_eq!(
            page("One. Two| three. Four five").cut(0, 21),
            (8, Cut::Pause)
        );
        assert_eq!(page("One| two| three four").cut(0, 15), (7, Cut::Pause));
        assert_eq!(page("One| two| three four").cut(3, 7), (7, Cut::Pause));
    }

    #[test]
    fn a_page_without_a_pause_breaks_after_its_last_whole_sentence() {
        assert_eq!(page("One. Two. Three four").cut(0, 16), (10, Cut::Sentence));
        assert_eq!(page("One. Mr. Three four").cut(0, 15), (5, Cut::Sentence));
        assert_eq!(page("\"One!\" she said and").cut(0, 15), (11, Cut::Word));
    }

    #[test]
    fn a_page_never_breaks_inside_a_word_or_a_ruby() {
        assert_eq!(page("one two three").cut(0, 10), (8, Cut::Word));
        assert_eq!(page("one {two three/x} four").cut(0, 8), (4, Cut::Word));
    }
}
