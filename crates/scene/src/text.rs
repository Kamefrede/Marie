//! Message text layout as the PC lays it out (recorder 16's `text_page` records): word tokens, greedy breaks at a
//! wrap width, and justified wrapped lines.
//!
//! Positions are in the PC's 1280x720 widget units on its 25 px layout font,
//! whatever the back buffer: the PC's breaks and positions are identical at 1280x720 and 960x540.

use std::collections::HashMap;
use std::sync::Arc;

use gfx::{Blend, Program, Quad, Source, TextureId};

/// The PC's configured `FontSize` (`0x65f840`'s default), which message 105 overrides.
pub const FONT_SIZE: u32 = 20;
/// The PC's layout font size, its pixel size before any back-buffer scale (architecture, Text).
pub const LAYOUT_PPEM: u32 = 25;
/// The message font.
pub const FONT: &str = "data/font/anticcezannepro.otf";
/// The glyph bitmaps' size: the layout font at the display's scale, 25 px x 0.75 rounded (architecture, Text).
pub const DRAW_PPEM: u32 = 19;
/// Display pixels per PC widget unit: the PC lays out at 1280 wide, the display is 960.
pub const DISPLAY_SCALE: f32 = 0.75;
/// The glyph atlas's side in texels. Its RGBA bytes, 256 KiB, are the text's texture budget.
pub const ATLAS_SIZE: u32 = 256;
/// Glyphs [`Window::prepare`] rasterises a frame ahead of their page: a page's new glyphs spread over a few frames of
/// the message wait instead of landing on the page change.
pub const GLYPHS_AHEAD: usize = 4;
/// The baseline below a line's top. The PC's ink boxes hang off it.
pub const BASELINE: i32 = 22;
/// The name plate's sizes, [`FONT_SIZE`]'s whatever message 105 sets the page to.
///
/// choice-4 run 1, PC seq 473640-473683: the page at 15, 18 px, the plate at 20, 25 px, its glyphs 25 px against the
/// page's 19.
pub const PLATE: Sizes = Sizes {
    layout_ppem: LAYOUT_PPEM,
    draw_ppem: DRAW_PPEM,
    baseline: BASELINE,
};
/// The glyphs [`Window::new`] typesets once at boot: hiragana, katakana, a kanji and a Latin letter, which every
/// Japanese font maps.
const WARM_CODES: [u32; 4] = [0x3042, 0x30A2, 0x6F22, 0x0041];

/// The PC's text speeds, ms per glyph by `MessageSpeed` index (`0x7bd39c`, read by `0x65f8a0`).
pub const MESSAGE_SPEEDS: [u32; 10] = [0, 110, 95, 80, 65, 50, 37, 24, 5, 0];
/// The `MessageSpeed` index a fresh install reads (`0x62ad91`, recorder-wine-6).
pub const DEFAULT_MESSAGE_SPEED: usize = 5;
/// The fade's softness, `0x6600e0`'s default (read from the PC's code): each glyph fades over `1 / softness` glyph
/// slots, so a glyph is half faded when the next one starts.
const REVEAL_SOFTNESS: f32 = 0.5;

/// How long the reveal of `records` records lasts at `speed` ms per glyph, in engine ms: the PC's
/// `trunc(speed x (1 + (1 - softness) x (records - 1)))` (`0x650150`).
#[must_use]
pub fn reveal_ms(records: usize, speed: u32) -> u64 {
    let slots = (1.0 - f64::from(REVEAL_SOFTNESS)).mul_add(to_f64_count(records) - 1.0, 1.0);
    let ms = f64::from(speed) * slots;
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the PC truncates; a segment's ms is positive and far below 2^53"
    )]
    let truncated = ms as u64;
    truncated
}

/// The alpha of record `index` of a segment of `records` records at reveal `progress` (0 to 1).
///
/// As the PC's draw computes it (`0x62e2cd`-`0x62e35e`): the glyph's fade spans `[index * w, index * w + 1] / ((records - 1) * w + 1)`
/// of the progress, `w` being one minus the softness.
#[must_use]
pub fn reveal_alpha(index: usize, records: usize, progress: f32) -> f32 {
    let w = 1.0 - REVEAL_SOFTNESS;
    let span = to_f32_count(records.saturating_sub(1)).mul_add(w, 1.0);
    let start = to_f32_count(index) * w / span;
    let end = start + 1.0 / span;
    if progress <= start {
        return 0.0;
    }
    if progress >= end {
        return 1.0;
    }
    (progress - start) / (end - start)
}

/// The window's reveal: records before `from` show whole, records from `to` on are not drawn yet, and the ones between
/// fade in by `progress`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reveal {
    pub from: usize,
    pub to: usize,
    pub progress: f32,
}

impl Reveal {
    /// The alpha of record `index`.
    #[must_use]
    pub fn alpha(&self, index: usize) -> f32 {
        if index < self.from {
            return 1.0;
        }
        if index >= self.to {
            return 0.0;
        }
        reveal_alpha(index - self.from, self.to - self.from, self.progress)
    }
}

/// One laid-out character: its code point and pen box `[left, top, right, bottom]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placed {
    pub code: u32,
    pub pen: [i32; 4],
    /// Inside a `07 0F`/`07 10` run: drawn slanted, laid out upright.
    pub italic: bool,
    /// A ruby reading's character: half size, above its base (research/ruby.md).
    pub ruby: bool,
}

/// The container the PC places a page's text block in (`0x670be0`'s first rect), and its wrap width and line height.
///
/// A line is `line_height + line_height / 2` high, `A + (A + D) / 2 + D` with ascent A and descent D, and a glyph's pen
/// top sits `line_height / 2` below its line's top (`0x6724d0`, message-text-10).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    pub left: i32,
    pub top: i32,
    pub height: i32,
    pub wrap: i32,
    pub line_height: i32,
}

impl Frame {
    const fn pitch(self) -> i32 {
        self.line_height + self.line_height / 2
    }
}

impl Frame {
    /// The container in a message frame's `ui:custom` box `[x, y, width, height]`, with 25 px lines: the PC's
    /// container is the box less 2 px on the right and bottom, **measured** on all three boxes recorder-wine-6 and
    /// -14 placed text in (`novel` `message`, `normal` `message` and `name`), not read from the exe.
    #[must_use]
    pub const fn from_box([x, y, width, height]: [i32; 4]) -> Self {
        Self {
            left: x,
            top: y,
            height: height - 2,
            wrap: width - 2,
            line_height: LAYOUT_PPEM.cast_signed(),
        }
    }
}

/// Where the window lays out text: the message frame's `message` box, and its `name` box when it has one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Boxes {
    pub message: Frame,
    pub name: Option<Frame>,
}

/// The `novel` frame's message box, 203, 58, 868x609: container `[203, 58, 1069, 665]` (recorder-wine-6
/// `text_place`), wrap 866, 25 px lines 37 apart. It holds text before a frame SVG is read.
pub const MESSAGE: Frame = Frame::from_box([203, 58, 868, 609]);

/// Where the text block sits in its container, message 173's flags byte as `0x650fb0` stores it.
///
/// The high nibble places the block in the container's height: the line placer `0x672430` passes it to `0x670be0`
/// with the low nibble forced to 0xf, so the block itself never moves sideways. The whole byte is the default line
/// mode `0x670ed0` takes (`0x892798`): its low nibble places each line across the wrap width (`0x6725a3`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Align(u8);

impl Align {
    pub const TOP: Self = Self(0x00);
    /// Each line in the middle of its box, the block at its top.
    pub const CENTRED: Self = Self(0x01);

    #[must_use]
    pub const fn from_flags(flags: u8) -> Self {
        Self(flags)
    }

    #[must_use]
    pub const fn flags(self) -> u8 {
        self.0
    }

    /// The top of a block `height` high in `room` px from `top`, as `0x670be0` places it: the centring halves with C's truncation.
    pub(crate) const fn block_top(self, top: i32, room: i32, height: i32) -> i32 {
        match self.0 >> 4 {
            1 => top + (room - height) / 2,
            2 => top + room - height,
            _ => top,
        }
    }

    /// A line's mode: a wrapped line that is not its paragraph's last is justified when the whole byte is 0 or 2
    /// (`0x671a8e`), so a right-aligned paragraph (2) justifies but a centred block's lines (0x11) do not.
    const fn line_mode(self, last: bool) -> u8 {
        if !last && (self.0 == 0 || self.0 == 2) {
            3
        } else {
            self.0 & 0xf
        }
    }

    /// A line's indent and its gap between tokens, given its `slack` in the wrap width and its `tokens`.
    fn line_spacing(self, last: bool, slack: i32, tokens: usize) -> (i32, i32) {
        match self.line_mode(last) {
            1 => (slack / 2, 0),
            2 => (slack, 0),
            3 if tokens > 1 => {
                let gaps = i32::try_from(tokens - 1).unwrap_or(i32::MAX);
                (0, (slack / gaps).max(0))
            }
            _ => (0, 0),
        }
    }
}

/// What a message holds once its control codes are read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    Char(u32),
    /// `\n` or `07 04`: the paragraph ends.
    Newline,
    /// `07 06`: a click pause, where a reveal segment ends.
    Pause,
    /// `07 0F` (true) or `07 10` (false): the characters after it are italic, or upright again.
    Italic(bool),
    /// `07 01`: a ruby group starts. Its base is the characters up to its first [`Item::Reading`].
    Ruby,
    /// A character of the reading drawn over the latest [`Item::Ruby`]'s base.
    Reading(u32),
    /// `06 n`: picture `n`, `screen/char/NN.png`, set in the line as a character (research/inline-images.md).
    Picture(u32),
    /// Any other control code: a voice's start or end, `07 02 n`, a code below `0x20`. It draws nothing, but like every
    /// control code it ends the token it follows (the PC's lexer `0x671d70`).
    Code,
}

/// Where the layout's codes for [`Item::Picture`] start: past Unicode, so a picture is no word character, no kinsoku
/// entry and a token of its own, as the PC's lexer makes `06 n` (`0x671dff`).
const PICTURE: u32 = 0x11_0000;

/// An inline picture as the PC's `@font` load leaves it (`0x50b2d0`): white, its green channel the coverage, so a glyph
/// like any other.
pub type Picture = glyph::raster::Bitmap;

/// The [`Picture`] of `width` x `height` RGBA texels, row by row.
#[must_use]
pub fn picture(width: u32, height: u32, rgba: &[u8]) -> Picture {
    Picture {
        width,
        rows: height,
        buffer: rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|texel| texel[1])
            .collect(),
        ..Picture::default()
    }
}

/// The pictures `06 n` draws, by `n`: the PC loads `char\NN.png` for n = 0 to 99 once at start (`0x62bbc0`). `load`
/// reads and decodes one screen path, `None` when it is missing.
pub fn pictures(mut load: impl FnMut(&str) -> Option<Picture>) -> Arc<[Option<Picture>]> {
    (0..100)
        .map(|n| load(&format!("screen/char/{n:02}.png")))
        .collect()
}

fn is_word(code: u32) -> bool {
    char::from_u32(code).is_some_and(|c| c.is_ascii_alphanumeric() || ".'_,\"!?:;".contains(c))
        || (0xC0..=0x2B8).contains(&code)
}

/// The PC tokenizer `0x671d70`: a word is a run of word characters, a `-` ends the word it follows, a run of spaces
/// is one token, and any other character is a token of its own. Every control code, drawn or not, is a record of its
/// own (`0x672378`, `0x6723a4`), so no token runs across one: `cuts` are the code positions a control code stood
/// before (pages-15: 25,578 PC records of `l-060`).
fn tokens(codes: &[u32], cuts: &[usize]) -> Vec<std::ops::Range<usize>> {
    let mut out = Vec::new();
    let mut start = 0;
    let goes_on = |end: usize| end < codes.len() && !cuts.contains(&end);
    while start < codes.len() {
        let first = codes[start];
        let mut end = start + 1;
        if first == u32::from(' ') {
            while goes_on(end) && codes[end] == first {
                end += 1;
            }
        } else if is_word(first) {
            while goes_on(end) && is_word(codes[end]) {
                end += 1;
            }
            if goes_on(end) && codes[end] == u32::from('-') {
                end += 1;
            }
        }
        out.push(start..end);
        start = end;
    }
    out
}

/// Characters no line may start with: the PC's kinsoku table (`0x7be5e8`, 486 hash slots of UCS-2 code and flags)
/// entries with flag 1, read by `0x69a520`.
const NO_HEAD: [u32; 85] = [
    0x21, 0x25, 0x29, 0x2c, 0x2e, 0x3a, 0x3b, 0x3f, 0x5d, 0x7d, 0xb0, 0x2019, 0x201d, 0x2026,
    0x2032, 0x2033, 0x2103, 0x266a, 0x3001, 0x3002, 0x3005, 0x3009, 0x300b, 0x300d, 0x300f, 0x3011,
    0x3015, 0x3041, 0x3043, 0x3045, 0x3047, 0x3049, 0x3063, 0x3083, 0x3085, 0x3087, 0x308e, 0x309b,
    0x309c, 0x309d, 0x309e, 0x30a1, 0x30a3, 0x30a5, 0x30a7, 0x30a9, 0x30c3, 0x30e3, 0x30e5, 0x30e7,
    0x30ee, 0x30f5, 0x30f6, 0x30fb, 0x30fc, 0x30fd, 0x30fe, 0xff01, 0xff05, 0xff09, 0xff0c, 0xff0e,
    0xff1a, 0xff1b, 0xff1f, 0xff3d, 0xff5d, 0xff5e, 0xff61, 0xff63, 0xff64, 0xff65, 0xff67, 0xff68,
    0xff69, 0xff6a, 0xff6b, 0xff6c, 0xff6d, 0xff6e, 0xff6f, 0xff70, 0xff9e, 0xff9f, 0xffe0,
];
/// Characters no line may end with: the same table's entries with flag 2, read by `0x69a4f0`.
const NO_END: [u32; 19] = [
    0x24, 0x5c, 0xff04, 0xffe5, 0x28, 0x5b, 0x7b, 0x2018, 0x201c, 0x3008, 0x300a, 0x300c, 0x300e,
    0x3010, 0x3014, 0xff08, 0xff3b, 0xff5b, 0xff62,
];
/// One-character tokens a line may end on even when the next token may not start one (`0x67176c`).
const BREAK_AFTER: [u32; 8] = [0x3001, 0x3002, 0x300b, 0x300d, 0x300f, 0x3011, 0x22, 0x20];

/// Where the PC's breaker `0x671290` ends a line that overflows at token `overflow` (`0x67170b`-`0x671848`), each token
/// judged by its first character. The walk starts past the line's leading spaces (`0x6716a7`). From `overflow` back, a
/// one-character token from [`BREAK_AFTER`] stays on the line, even the overflowing one, and the line ends after it; a
/// token that may not start a line is passed; else the line ends before the token when the token before it may end a
/// line or is the line's first. A walk that reaches the line's first token ends the line at `overflow` instead.
fn break_at(
    codes: &[u32],
    tokens: &[std::ops::Range<usize>],
    first: usize,
    overflow: usize,
) -> usize {
    let first_code = |token: usize| codes[tokens[token].start];
    let start = (first..overflow)
        .find(|&token| !matches!(first_code(token), 0x20 | 0x3000))
        .unwrap_or(overflow);
    let mut at = overflow;
    loop {
        if at > start {
            if tokens[at].len() == 1 && BREAK_AFTER.contains(&first_code(at)) {
                return at + 1;
            }
            if NO_HEAD.contains(&first_code(at)) {
                at -= 1;
                continue;
            }
        }
        if at <= start + 1 || !NO_END.contains(&first_code(at - 1)) {
            break;
        }
        at -= 1;
    }
    if at == start { overflow } else { at }
}

/// The token ranges of each line `tokens` break into at `wrap` px, as the PC's breaker `0x671290` ends a line at the
/// first token, space or not, that runs past the wrap (`0x671660`), then at [`break_at`].
fn break_lines(
    codes: &[u32],
    tokens: &[std::ops::Range<usize>],
    wrap: i32,
    token_width: impl Fn(&std::ops::Range<usize>) -> i32,
) -> Vec<std::ops::Range<usize>> {
    let mut lines = Vec::new();
    let mut first = 0;
    let mut run_width = 0;
    for (index, token) in tokens.iter().enumerate() {
        let token_px = token_width(token);
        if index > first && run_width + token_px > wrap {
            let at = break_at(codes, tokens, first, index);
            lines.push(first..at);
            first = at;
            run_width = tokens[at.min(index)..index].iter().map(&token_width).sum();
        }
        if index >= first {
            run_width += token_px;
        }
    }
    if first < tokens.len() {
        lines.push(first..tokens.len());
    }
    lines
}

/// Lays `items` into `frame`, the block of lines placed by `align`.
///
/// `width` is a character's pen width in layout pixels, given whether it is a ruby reading's: the PC rounds each
/// advance up. A ruby reading follows its base characters on each line, as the PC's records do (moving-6: `r_4_4_m`
/// 6909's `text_page` holds each reading after its base, and its click pause counts records in that order).
#[must_use]
pub fn layout(
    items: &[Item],
    frame: Frame,
    align: Align,
    width: impl Fn(u32, bool) -> i32,
) -> Vec<Placed> {
    let mut placed = Vec::new();
    let mut top = 0;
    let mut italic = false;
    for paragraph in items.split(|item| *item == Item::Newline) {
        let Paragraph {
            codes,
            italics,
            groups,
            readings,
            cuts,
        } = Paragraph::read(paragraph, &mut italic);
        // The PC advances no line for an empty paragraph: `\n\n` leaves no blank line (recorder 16, 20 pages).
        if codes.is_empty() {
            continue;
        }
        let tokens = tokens(&codes, &cuts);
        let token_width = |range: &std::ops::Range<usize>| -> i32 {
            codes[range.clone()]
                .iter()
                .map(|&code| width(code, false))
                .sum()
        };
        let is_space = |range: &std::ops::Range<usize>| codes[range.start] == u32::from(' ');
        let lines = break_lines(&codes, &tokens, frame.wrap, token_width);
        let last = lines.len() - 1;
        // Per line, its base characters' places and, per group on it, the base's left and right.
        let mut line_places: Vec<Vec<Placed>> = Vec::new();
        let mut spans: Vec<Vec<(usize, i32, i32)>> = vec![Vec::new(); readings.len()];
        // Per group, the line its base ends on and the place in that line's glyphs just past its last character.
        let mut ends: Vec<(usize, usize)> = vec![(0, 0); readings.len()];
        for (number, line) in lines.iter().enumerate() {
            let line_tokens = &tokens[line.clone()];
            let trailing_from = line_tokens.len()
                - line_tokens
                    .iter()
                    .rev()
                    .take_while(|token| is_space(token))
                    .count();
            // The PC's breaker sets a wrapped line's leading spaces 0 wide (`0x6716a7`-`0x6716f6`): they stay tokens.
            let leading_to = if number == 0 {
                0
            } else {
                line_tokens
                    .iter()
                    .take_while(|token| matches!(codes[token.start], 0x20 | 0x3000))
                    .count()
            };
            let natural: i32 = line_tokens[leading_to.min(trailing_from)..trailing_from]
                .iter()
                .map(token_width)
                .sum();
            let (indent, gap) =
                align.line_spacing(number == last, frame.wrap - natural, line_tokens.len());
            let mut line_glyphs = Vec::new();
            let mut x = frame.left + indent;
            for (token_number, token) in line_tokens.iter().enumerate() {
                let in_trailing = token_number >= trailing_from;
                let token_left = x;
                for index in token.clone() {
                    let code = codes[index];
                    let right = x + width(code, false);
                    line_glyphs.push(Placed {
                        code,
                        pen: [x, top, right, top + frame.line_height],
                        italic: italics[index],
                        ruby: false,
                    });
                    if let Some(group) = groups[index] {
                        match spans[group].last_mut() {
                            Some(span) if span.0 == number => {
                                if !in_trailing {
                                    span.2 = right;
                                }
                            }
                            _ => spans[group].push((number, x, right)),
                        }
                        ends[group] = (number, line_glyphs.len());
                    }
                    x = right;
                }
                if token_number < leading_to {
                    x = token_left;
                }
                x += gap;
            }
            line_places.push(line_glyphs);
            top += frame.pitch();
        }
        place_readings(&readings, &spans, &ends, frame, &width, &mut line_places);
        placed.extend(line_places.into_iter().flatten());
    }
    let shift = align.block_top(frame.top, frame.height, top) + frame.line_height / 2;
    for place in &mut placed {
        place.pen[1] += shift;
        place.pen[3] += shift;
    }
    placed
}

/// Places each ruby reading over its base's `spans` and puts its records just past the base's last character, `ends`:
/// a base that runs onto a second line has the first line's reading after the second's characters too, as the PC's
/// records do (leftovers-24 r2, `r_4_4_o` 6961).
fn place_readings(
    readings: &[Vec<(u32, bool)>],
    spans: &[Vec<(usize, i32, i32)>],
    ends: &[(usize, usize)],
    frame: Frame,
    width: impl Fn(u32, bool) -> i32,
    line_places: &mut [Vec<Placed>],
) {
    let mut inserts: Vec<((usize, usize), Vec<Placed>)> = Vec::new();
    for ((reading, spans), &end) in readings.iter().zip(spans).zip(ends) {
        let mut records = Vec::new();
        for (line, mut placed_reading) in place_reading(reading, spans, &width) {
            let line_top = line_places[line][0].pen[1] - frame.line_height / 2;
            for place in &mut placed_reading {
                place.pen[1] = line_top;
                place.pen[3] = line_top + frame.line_height / 2;
            }
            records.extend(placed_reading);
        }
        inserts.push((end, records));
    }
    // From the last place back, so each insert leaves the places before it where they were.
    inserts.sort_by_key(|&(end, _)| core::cmp::Reverse(end));
    for ((line, at), records) in inserts {
        line_places[line].splice(at..at, records);
    }
}

/// A paragraph's base characters with their italic flags and ruby groups, and each group's reading.
struct Paragraph {
    codes: Vec<u32>,
    italics: Vec<bool>,
    groups: Vec<Option<usize>>,
    readings: Vec<Vec<(u32, bool)>>,
    /// The code positions a control code stood before: no token runs across one.
    cuts: Vec<usize>,
}

impl Paragraph {
    /// Reads `items` with `italic` carried in from the paragraph before and out to the next.
    fn read(items: &[Item], italic: &mut bool) -> Self {
        let mut paragraph = Self {
            codes: Vec::new(),
            italics: Vec::new(),
            groups: Vec::new(),
            readings: Vec::new(),
            cuts: Vec::new(),
        };
        let mut in_base = false;
        let mut in_reading = false;
        for item in items {
            let reading = matches!(item, Item::Reading(_));
            // A reading ends at its NUL, a control code too.
            if !matches!(item, Item::Char(_) | Item::Picture(_)) || (in_reading && !reading) {
                paragraph.cuts.push(paragraph.codes.len());
            }
            in_reading = reading;
            match *item {
                Item::Char(code) => {
                    paragraph.codes.push(code);
                    paragraph.italics.push(*italic);
                    paragraph
                        .groups
                        .push(in_base.then(|| paragraph.readings.len() - 1));
                }
                Item::Italic(on) => *italic = on,
                Item::Ruby => {
                    paragraph.readings.push(Vec::new());
                    in_base = true;
                }
                Item::Reading(code) => {
                    in_base = false;
                    if let Some(reading) = paragraph.readings.last_mut() {
                        reading.push((code, *italic));
                    }
                }
                Item::Picture(n) => {
                    paragraph.codes.push(PICTURE + n);
                    paragraph.italics.push(*italic);
                    paragraph
                        .groups
                        .push(in_base.then(|| paragraph.readings.len() - 1));
                }
                Item::Newline | Item::Pause | Item::Code => {}
            }
        }
        paragraph
    }
}

/// A ruby reading over its base's `spans`, `(line, left, right)` in line order, as the PC's breaker and layout place
/// it (research/ruby.md): a reading token goes on a line while its share of the reading's width is no more than that
/// line's share of the base's; on each line the tokens spread over the base with a gap `max(0, (B - R) / n)` and half
/// a gap at each end. The pen is a whole pixel: each start is the last token's end plus the gap, truncated, so the
/// fractions drop at every token (`0x672b2c`-`0x672b6c`), not once from a running sum. Returns each line's characters, their pens' tops and
/// bottoms left for the line to set.
fn place_reading(
    reading: &[(u32, bool)],
    spans: &[(usize, i32, i32)],
    width: impl Fn(u32, bool) -> i32,
) -> Vec<(usize, Vec<Placed>)> {
    if reading.is_empty() || spans.is_empty() {
        return Vec::new();
    }
    let codes: Vec<u32> = reading.iter().map(|&(code, _)| code).collect();
    let tokens = tokens(&codes, &[]);
    let token_width = |token: &std::ops::Range<usize>| -> i32 {
        codes[token.clone()]
            .iter()
            .map(|&code| width(code, true))
            .sum()
    };
    let reading_width: i32 = tokens.iter().map(token_width).sum();
    let base_width: i32 = spans.iter().map(|&(_, left, right)| right - left).sum();
    let mut out = Vec::new();
    let mut next = 0;
    let mut reading_done = 0;
    let mut base_done = 0;
    for (number, &(line, left, right)) in spans.iter().enumerate() {
        base_done += right - left;
        let first = next;
        while next < tokens.len() {
            let share =
                i64::from(reading_done + token_width(&tokens[next])) * i64::from(base_width.max(1));
            let room = i64::from(base_done) * i64::from(reading_width.max(1));
            if number + 1 < spans.len() && share > room {
                break;
            }
            reading_done += token_width(&tokens[next]);
            next += 1;
        }
        let on_line = &tokens[first..next];
        if on_line.is_empty() {
            continue;
        }
        let line_width: i32 = on_line.iter().map(token_width).sum();
        let count = u32::try_from(on_line.len()).unwrap_or(u32::MAX);
        let gap = (f64::from(right - left - line_width) / f64::from(count)).max(0.0);
        #[allow(
            clippy::cast_possible_truncation,
            reason = "a line's pixels fit an i32"
        )]
        let truncated = |at: f64| at as i32;
        let mut x = truncated(f64::from(left) + gap / 2.0);
        let mut chars = Vec::new();
        for token in on_line {
            for index in token.clone() {
                let (code, italic) = reading[index];
                let right = x + width(code, true);
                chars.push(Placed {
                    code,
                    pen: [x, 0, right, 0],
                    italic,
                    ruby: true,
                });
                x = right;
            }
            x = truncated(f64::from(x) + gap);
        }
        out.push((line, chars));
    }
    out
}

/// A character as the PC's `text_page` record carries it: pen box and ink box, both in layout pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Record {
    pub code: u32,
    pub pen: [i32; 4],
    pub ink: [i32; 4],
    /// The pixel size its glyph is drawn at.
    pub draw_ppem: u32,
    pub italic: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Glyph(glyph::Error),
    /// The rasteriser rejected this code point's outline.
    Raster(u32),
    /// One page needs more glyphs than the atlas holds.
    AtlasFull,
}

/// A font's sizes: the layout font's and the glyph bitmaps' in pixels, and the baseline below a pen box's top.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sizes {
    pub layout_ppem: u32,
    pub draw_ppem: u32,
    pub baseline: i32,
}

/// Lays pages out on the layout font and draws them from a glyph atlas whose bitmaps are rasterised at the draw size.
pub struct Typesetter {
    face: glyph::Face,
    /// The page's sizes.
    sizes: Sizes,
    /// Pen width and ink box `[left, top, right, bottom]` from the pen origin on the baseline, per layout size and
    /// code point.
    metrics: HashMap<(u32, u32), (i32, [i32; 4])>,
    pub atlas: glyph::Atlas,
    pictures: Arc<[Option<Picture>]>,
}

impl Typesetter {
    /// # Errors
    /// When FreeType rejects the font.
    pub fn new(
        font: Arc<[u8]>,
        layout_ppem: u32,
        draw_ppem: u32,
        atlas_size: u32,
    ) -> Result<Self, Error> {
        Ok(Self {
            face: glyph::Face::new(font).map_err(Error::Glyph)?,
            sizes: Sizes {
                layout_ppem,
                draw_ppem,
                baseline: BASELINE,
            },
            metrics: HashMap::new(),
            atlas: glyph::Atlas::new(atlas_size),
            pictures: Arc::new([]),
        })
    }

    /// Sets the pictures [`Item::Picture`] draws, as [`pictures`] loads them.
    pub fn set_pictures(&mut self, pictures: Arc<[Option<Picture>]>) {
        self.pictures = pictures;
        self.metrics.retain(|&(_, code), _| code < PICTURE);
    }

    fn picture(&self, code: u32) -> Option<&Picture> {
        let n = usize::try_from(code.checked_sub(PICTURE)?).ok()?;
        self.pictures.get(n)?.as_ref()
    }

    /// Pen width and ink box of `code` at the layout size, as the PC's measure (`0x50cbf0`) and ink box (`0x50d3b0`)
    /// round FreeType's unhinted metrics. The PC's slot holds the font's `hmtx` side bearing, unscaled, as its
    /// `horiBearingX` (66 of 66 glyphs logged at `0x50d3b0`), so the box's left reads font units as 26.6 pixels.
    ///
    /// A picture's pen width is its own width whatever the size (`0x671d30`), its box its own size from the pen's top.
    fn metrics(&mut self, code: u32, layout_ppem: u32) -> Result<(i32, [i32; 4]), Error> {
        if let Some(&metrics) = self.metrics.get(&(layout_ppem, code)) {
            return Ok(metrics);
        }
        if code >= PICTURE {
            let [width, height] = self.picture(code).map_or([0, 0], |picture| {
                [picture.width, picture.rows].map(u32::cast_signed)
            });
            let metrics = (width, [0, 0, width, height]);
            self.metrics.insert((layout_ppem, code), metrics);
            return Ok(metrics);
        }
        self.face
            .set_pixel_size(layout_ppem)
            .map_err(Error::Glyph)?;
        let loaded = self.face.load(code).map_err(Error::Glyph)?;
        let bearing_x = i32::from(loaded.side_bearing);
        let ink = [
            bearing_x >> 6,
            (-63 - loaded.bearing_y) >> 6,
            (bearing_x + loaded.width + 63) >> 6,
            (loaded.height - loaded.bearing_y + 63) >> 6,
        ];
        let metrics = ((loaded.advance + 63) >> 6, ink);
        self.metrics.insert((layout_ppem, code), metrics);
        Ok(metrics)
    }

    /// A ruby reading's sizes under a page at `sizes`: the PC's text size halved, truncated (`0x6713a3`), then the
    /// layout and draw sizes and the baseline as [`Typesetter::set_font_size`] makes them. Every reading of a line has
    /// that one size, so the tallest reading's ascent is the font's ascender at it.
    fn ruby_sizes(&self, sizes: Sizes) -> Sizes {
        let size = (sizes.layout_ppem * 4).div_ceil(5) / 2;
        let layout_ppem = size * 5 / 4;
        let (ascender, units_per_em) = self.face.ascender();
        Sizes {
            layout_ppem,
            draw_ppem: (size * 15).div_ceil(16),
            baseline: i32::from(ascender) * layout_ppem.cast_signed()
                / i32::from(units_per_em.max(1)),
        }
    }

    /// Sets the sizes for the PC's `FontSize` `size`, the window's text size (`0x65f890`): the layout font at
    /// trunc(size x 1.25) px (`0x671030`), its glyphs drawn at ceil(size x 1.25 x [`DISPLAY_SCALE`]) px, a line as
    /// high as the layout font and the baseline the font's ascender below the pen box's top (`0x50cd40`). A change
    /// empties the atlas. Returns whether the size changed.
    pub fn set_font_size(&mut self, size: u32) -> bool {
        let layout_ppem = size * 5 / 4;
        if layout_ppem == self.sizes.layout_ppem {
            return false;
        }
        let (ascender, units_per_em) = self.face.ascender();
        self.sizes = Sizes {
            layout_ppem,
            draw_ppem: (size * 15).div_ceil(16),
            baseline: i32::from(ascender) * layout_ppem.cast_signed()
                / i32::from(units_per_em.max(1)),
        };
        self.atlas.clear();
        true
    }

    /// Lays `items` into `frame`, placed by `align`, as the PC's records.
    ///
    /// # Errors
    /// When a character has no glyph.
    pub fn page(
        &mut self,
        items: &[Item],
        frame: Frame,
        align: Align,
    ) -> Result<Vec<Record>, Error> {
        self.page_at(items, frame, align, self.sizes)
    }

    /// [`Typesetter::page`] at `sizes` in place of the page's.
    ///
    /// # Errors
    /// When a character has no glyph.
    pub fn page_at(
        &mut self,
        items: &[Item],
        frame: Frame,
        align: Align,
        sizes: Sizes,
    ) -> Result<Vec<Record>, Error> {
        let ruby = self.ruby_sizes(sizes);
        for item in items {
            match *item {
                Item::Char(code) => {
                    self.metrics(code, sizes.layout_ppem)?;
                }
                Item::Picture(n) => {
                    self.metrics(PICTURE + n, sizes.layout_ppem)?;
                }
                Item::Reading(code) => {
                    self.metrics(code, ruby.layout_ppem)?;
                }
                _ => {}
            }
        }
        let frame = Frame {
            line_height: sizes.layout_ppem.cast_signed(),
            ..frame
        };
        let placed = layout(items, frame, align, |code, reading| {
            let layout_ppem = if reading {
                ruby.layout_ppem
            } else {
                sizes.layout_ppem
            };
            self.metrics
                .get(&(layout_ppem, code))
                .map_or(0, |metrics| metrics.0)
        });
        Ok(placed
            .iter()
            .map(|place| {
                let sizes = if place.ruby { ruby } else { sizes };
                let [ink_left, ink_top, ink_right, ink_bottom] = self
                    .metrics
                    .get(&(sizes.layout_ppem, place.code))
                    .map_or([0, -1, 0, 0], |metrics| metrics.1);
                let [left, top, ..] = place.pen;
                // The PC's picture box is `SetRect(0, -A, w, h - A)` from the baseline A below the pen's top (`0x6726fc`).
                let origin = if place.code >= PICTURE {
                    top
                } else {
                    top + sizes.baseline
                };
                Record {
                    code: place.code,
                    pen: place.pen,
                    ink: [
                        left + ink_left,
                        origin + ink_top,
                        left + ink_right,
                        origin + ink_bottom,
                    ],
                    draw_ppem: sizes.draw_ppem,
                    italic: place.italic,
                }
            })
            .collect())
    }

    /// One quad per inked record, sampling `texture`, the atlas's texture, and placing the glyph over its ink box
    /// scaled by `scale` and moved by `offset` into display pixels. Glyphs missing from the atlas are rasterised
    /// into it at the draw size; when the page does not fit, the atlas is cleared and packed with this page alone.
    /// The caller uploads the atlas when [`glyph::Atlas::take_dirty`] says so.
    ///
    /// # Errors
    /// When a glyph fails to rasterise, or the page's glyphs alone overflow the atlas.
    pub fn quads(
        &mut self,
        records: &[Record],
        texture: TextureId,
        scale: f32,
        offset: [f32; 2],
    ) -> Result<Vec<Quad>, Error> {
        let inked: Vec<&Record> = records
            .iter()
            .filter(|record| record.ink[2] > record.ink[0] && record.ink[3] > record.ink[1])
            .collect();
        if !self.pack(&inked)? {
            self.atlas.clear();
            if !self.pack(&inked)? {
                return Err(Error::AtlasFull);
            }
        }
        let size = to_f32(self.atlas.size());
        let place = |value: i32, offset: f32| to_f32_signed(value).mul_add(scale, offset);
        Ok(inked
            .iter()
            .filter_map(|record| {
                let slot = self.atlas.get(key(record))?;
                let [left, top, right, bottom] = record.ink;
                let mut corners = crate::rect(
                    place(left, offset[0]),
                    place(top, offset[1]),
                    place(right, offset[0]),
                    place(bottom, offset[1]),
                );
                if record.italic {
                    slant(&mut corners);
                }
                Some(Quad {
                    source: Source::Texture(texture),
                    uv: [
                        to_f32(slot.x) / size,
                        to_f32(slot.y) / size,
                        to_f32(slot.x + slot.width) / size,
                        to_f32(slot.y + slot.height) / size,
                    ],
                    corners,
                    colour: [1.0; 4],
                    program: Program::Texture,
                    blend: Blend::Alpha,
                    pc_texels: None,
                })
            })
            .collect())
    }

    /// Rasterises and packs every record's glyph not yet in the atlas. False when the atlas filled up.
    fn pack(&mut self, records: &[&Record]) -> Result<bool, Error> {
        for record in records {
            if self.atlas.get(key(record)).is_none() && !self.rasterise(key(record))? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Rasterises up to `budget` inked glyphs of `codes`, each flagged when it is a ruby reading's, not yet in the atlas, stopping before the atlas would have
    /// to drop a glyph. Returns how many it rasterised.
    ///
    /// # Errors
    /// When a glyph fails to load or rasterise.
    pub fn prepare(
        &mut self,
        codes: impl IntoIterator<Item = (u32, bool)>,
        budget: usize,
    ) -> Result<usize, Error> {
        let ruby = self.ruby_sizes(self.sizes);
        let mut done = 0;
        for (code, reading) in codes {
            if done == budget {
                break;
            }
            let sizes = if reading { ruby } else { self.sizes };
            let key = key_of(code, sizes.draw_ppem);
            if self.atlas.get(key).is_some() {
                continue;
            }
            let [left, top, right, bottom] = self.metrics(code, sizes.layout_ppem)?.1;
            if right <= left || bottom <= top {
                continue;
            }
            if !self.rasterise(key)? {
                break;
            }
            done += 1;
        }
        Ok(done)
    }

    /// Rasterises `key`'s code at its size into the atlas, or copies its picture's texels in. False when it does not
    /// fit.
    fn rasterise(&mut self, key: glyph::Key) -> Result<bool, Error> {
        if key.ppem == PICTURE_PPEM {
            let pictures = Arc::clone(&self.pictures);
            let Some(picture) = usize::try_from(key.code)
                .ok()
                .and_then(|n| pictures.get(n))
                .and_then(Option::as_ref)
            else {
                return Ok(true);
            };
            return Ok(self.atlas.insert(key, picture).is_some());
        }
        self.face.set_pixel_size(key.ppem).map_err(Error::Glyph)?;
        let loaded = self.face.load(key.code).map_err(Error::Glyph)?;
        let bitmap =
            glyph::raster::render(&loaded.outline()).map_err(|_| Error::Raster(key.code))?;
        Ok(self.atlas.insert(key, &bitmap).is_some())
    }
}

/// Where `record`'s glyph lies in a [`Typesetter`]'s atlas.
#[must_use]
pub const fn key(record: &Record) -> glyph::Key {
    key_of(record.code, record.draw_ppem)
}

/// The atlas size a picture is keyed at: no glyph is drawn at 0 px, so a picture's key is its own `n`, not a code point.
const PICTURE_PPEM: u32 = 0;

const fn key_of(code: u32, draw_ppem: u32) -> glyph::Key {
    if code >= PICTURE {
        glyph::Key {
            code: code - PICTURE,
            ppem: PICTURE_PPEM,
        }
    } else {
        glyph::Key {
            code,
            ppem: draw_ppem,
        }
    }
}

/// Whether `record` draws a picture.
#[must_use]
pub const fn is_picture(record: &Record) -> bool {
    record.code >= PICTURE
}

/// The message window as the player sees it: the shown page's glyphs over the frame, faded in as the engine's
/// [`Reveal`] says.
pub struct Window {
    pub typesetter: Typesetter,
    /// Two textures for the atlas, uploaded in turn, so an upload writes the one the GPU's last frame did not sample
    /// and the renderer need not wait for it.
    atlases: [TextureId; 2],
    /// The index in [`Window::atlases`] the shown quads sample.
    front: usize,
    /// Set when [`Window::typeset`] laid out a new page that [`Window::upload`] has not uploaded for yet.
    unuploaded: bool,
    /// The messages whose glyphs [`Window::prepare`] finished rasterising.
    prepared: Vec<u32>,
    /// Where the PC's 1280x720 origin lies on the display.
    offset: [f32; 2],
    /// The messages and alignment the shown page was laid out from, its records and its quads.
    shown: Vec<u32>,
    shown_align: Align,
    shown_frame: Frame,
    pub records: Vec<Record>,
    quads: Vec<Quad>,
    /// The record each of [`Window::quads`] draws.
    quad_records: Vec<usize>,
    /// The speaker name the plate was laid out for, and its quads.
    shown_name: Option<String>,
    name_quads: Vec<Quad>,
    /// The glyphs' fill colour, red, green and blue 0 to 1: `<message color>`'s.
    pub colour: [f32; 3],
    /// Whether the glyphs have their black edge: Config's `OpenFace`.
    pub open_face: bool,
}

impl Window {
    /// # Errors
    /// When FreeType rejects the font, or `renderer` cannot hold the atlas texture.
    pub fn new<R: gfx::Renderer>(
        font: Arc<[u8]>,
        offset: [f32; 2],
        renderer: &mut R,
    ) -> Result<Self, String>
    where
        R::Error: core::fmt::Debug,
    {
        let mut typesetter = Typesetter::new(font, LAYOUT_PPEM, DRAW_PPEM, ATLAS_SIZE)
            .map_err(|error| format!("font: {error:?}"))?;
        // The first glyph through FreeType and the rasteriser cost 38 ms on Vita3K's frame 0, against under 1 ms for
        // the next (message-text-8), so a few glyphs go through at boot and the atlas starts empty again.
        typesetter
            .prepare(WARM_CODES.map(|code| (code, false)), WARM_CODES.len())
            .map_err(|error| format!("font warm-up: {error:?}"))?;
        typesetter.atlas.clear();
        let mut atlas = || {
            renderer
                .upload(ATLAS_SIZE, ATLAS_SIZE, typesetter.atlas.rgba())
                .map_err(|error| format!("glyph atlas: {error:?}"))
        };
        let atlases = [atlas()?, atlas()?];
        Ok(Self {
            typesetter,
            atlases,
            front: 0,
            unuploaded: false,
            prepared: Vec::new(),
            offset,
            shown: Vec::new(),
            shown_align: Align::TOP,
            shown_frame: MESSAGE,
            records: Vec::new(),
            quads: Vec::new(),
            quad_records: Vec::new(),
            shown_name: None,
            name_quads: Vec::new(),
            colour: [1.0; 3],
            open_face: true,
        })
    }

    /// Sets the pictures [`Item::Picture`] draws, as [`pictures`] loads them.
    pub fn set_pictures(&mut self, pictures: Arc<[Option<Picture>]>) {
        self.typesetter.set_pictures(pictures);
    }

    /// Lays the text out at the PC's `FontSize` `size` from the next [`Window::typeset`] on, as message 105 sets it
    /// ([`Typesetter::set_font_size`]): the shown page and name are laid out again and glyphs prepared ahead go.
    pub fn set_font_size(&mut self, size: u32) {
        if self.typesetter.set_font_size(size) {
            self.shown.clear();
            self.shown_name = None;
            self.prepared.clear();
        }
    }

    /// Lays out the page of `messages` in `frame`, placed by `align`.
    ///
    /// # Errors
    /// When a message is not in the table or a character has no glyph.
    pub fn records(
        &mut self,
        exec: &format::exec::Exec,
        messages: &[u32],
        align: Align,
        frame: Frame,
    ) -> Result<Vec<Record>, String> {
        let mut page = Vec::new();
        for &index in messages {
            let units = exec
                .message_utf16(index)
                .ok_or_else(|| format!("message {index} is not in the table"))?;
            page.extend(items(&units).0);
        }
        self.typesetter
            .page(&page, frame, align)
            .map_err(|error| format!("page of messages {messages:?}: {error:?}"))
    }

    /// Lays out the speaker `name` in the name box `frame`, the block centred in its width: the PC's block sat at the
    /// box's middle for the one name width recorder-wine-14 saw, so centring is **assumed**. The plate keeps
    /// [`PLATE`]'s sizes whatever message 105 sets the page to.
    ///
    /// # Errors
    /// When a character has no glyph.
    pub fn name_records(&mut self, name: &str, frame: Frame) -> Result<Vec<Record>, String> {
        let items: Vec<Item> = name.chars().map(|c| Item::Char(u32::from(c))).collect();
        let mut records = self
            .typesetter
            .page_at(&items, frame, Align::TOP, PLATE)
            .map_err(|error| format!("name plate: {error:?}"))?;
        let right = records.iter().map(|record| record.pen[2]).max();
        let width = right.map_or(0, |right| right - frame.left);
        let shift = (frame.wrap - width) / 2;
        for record in &mut records {
            for x in [0, 2] {
                record.pen[x] += shift;
                record.ink[x] += shift;
            }
        }
        Ok(records)
    }

    /// Lays out the page of `messages` in `boxes.message` and the plate's `name` in `boxes.name`, and rasterises
    /// their new glyphs into one atlas, when either changed since the last call. True when the page changed.
    ///
    /// # Errors
    /// As [`Window::records`], or when the atlas fails to rasterise.
    pub fn typeset(
        &mut self,
        exec: &format::exec::Exec,
        messages: &[u32],
        align: Align,
        boxes: Boxes,
        name: Option<&str>,
    ) -> Result<bool, String> {
        let page_changed = messages != self.shown
            || align != self.shown_align
            || boxes.message != self.shown_frame;
        if !page_changed && name == self.shown_name.as_deref() {
            return Ok(false);
        }
        if page_changed {
            self.records = self.records(exec, messages, align, boxes.message)?;
        }
        let name_records = match name.zip(boxes.name) {
            Some((name, frame)) => self.name_records(name, frame)?,
            None => Vec::new(),
        };
        // The page and the name are packed together, so a full atlas cleared for the page keeps the name's glyphs.
        let both: Vec<Record> = self.records.iter().chain(&name_records).copied().collect();
        let mut quads = self
            .typesetter
            .quads(&both, self.atlases[self.front], DISPLAY_SCALE, self.offset)
            .map_err(|error| format!("page of messages {messages:?}: {error:?}"))?;
        let inked =
            |record: &Record| record.ink[2] > record.ink[0] && record.ink[3] > record.ink[1];
        let page_quads = self.records.iter().filter(|record| inked(record)).count();
        self.name_quads = quads.split_off(page_quads);
        self.quads = quads;
        self.shown_name = name.map(str::to_owned);
        self.quad_records = self
            .records
            .iter()
            .enumerate()
            .filter(|(_, record)| record.ink[2] > record.ink[0] && record.ink[3] > record.ink[1])
            .map(|(index, _)| index)
            .collect();
        messages.clone_into(&mut self.shown);
        self.shown_align = align;
        self.shown_frame = boxes.message;
        self.unuploaded = true;
        Ok(page_changed)
    }

    /// Rasterises up to `budget` glyphs of `messages` ahead of their page, so its [`Window::typeset`] finds them in
    /// the atlas. They are uploaded with the next page.
    ///
    /// # Errors
    /// When a message is not in the table, or a glyph fails to rasterise.
    pub fn prepare(
        &mut self,
        exec: &format::exec::Exec,
        messages: &[u32],
        budget: usize,
    ) -> Result<(), String> {
        if messages == self.prepared {
            return Ok(());
        }
        let mut codes = Vec::new();
        for &index in messages {
            let units = exec
                .message_utf16(index)
                .ok_or_else(|| format!("message {index} is not in the table"))?;
            codes.extend(items(&units).0.into_iter().filter_map(|item| match item {
                Item::Char(code) => Some((code, false)),
                Item::Reading(code) => Some((code, true)),
                Item::Picture(n) => Some((PICTURE + n, false)),
                Item::Newline | Item::Pause | Item::Italic(_) | Item::Ruby | Item::Code => None,
            }));
        }
        let done = self
            .typesetter
            .prepare(codes, budget)
            .map_err(|error| format!("glyphs ahead of messages {messages:?}: {error:?}"))?;
        if done < budget {
            messages.clone_into(&mut self.prepared);
        }
        Ok(())
    }

    /// Uploads the atlas into the other atlas texture when a new page changed it, and moves the shown quads onto it.
    /// Glyphs [`Window::prepare`] rasterised wait for the next page.
    ///
    /// # Errors
    /// When `renderer` fails to replace the atlas texture.
    pub fn upload<R: gfx::Renderer>(&mut self, renderer: &mut R) -> Result<(), String>
    where
        R::Error: core::fmt::Debug,
    {
        if !std::mem::take(&mut self.unuploaded) || !self.typesetter.atlas.take_dirty() {
            return Ok(());
        }
        self.front = 1 - self.front;
        let texture = self.atlases[self.front];
        renderer
            .update(texture, self.typesetter.atlas.rgba())
            .map_err(|error| format!("glyph atlas: {error:?}"))?;
        for quad in self.quads.iter_mut().chain(&mut self.name_quads) {
            quad.source = Source::Texture(texture);
        }
        Ok(())
    }

    /// The atlas texture the shown quads sample, and the atlas packed into it.
    #[must_use]
    pub const fn atlas(&self) -> (TextureId, &glyph::Atlas) {
        (self.atlases[self.front], &self.typesetter.atlas)
    }

    /// Adds the shown page's quads, as far as `reveal` shows them, then the speaker's name, each at the window's text
    /// alpha `window_alpha`, to `out` (choice-4 run 1 frames 1572 and 3958: the PC draws the name's
    /// glyphs left to right after the page's), each glyph [`edged`] in [`colours`] of [`Window::colour`]
    /// (recorder-wine-15: the PC draws both with a white fill and a black edge, mode 0).
    pub fn extend(&self, display: &mut Vec<Quad>, reveal: Reveal, window_alpha: f32) {
        display.reserve((self.name_quads.len() + self.quads.len()) * (EDGE.len() + 1));
        // A picture takes the `<message color>` as a glyph does: the PC fills l-085's 83 inline images on message
        // 27516 0xffff0000 (moving-12, pages-last), and white under a white colour (text-forms-3 run1).
        for (quad, &record) in self.quads.iter().zip(&self.quad_records) {
            self.push_glyph(display, quad, reveal.alpha(record) * window_alpha);
        }
        for quad in &self.name_quads {
            self.push_glyph(display, quad, window_alpha);
        }
    }

    /// Pushes `glyph` at `alpha` in the window's colour, with its edge under [`Window::open_face`]. Without it the PC
    /// draws the edge's copies at alpha 0 and the fill at its place as before (config-3 `read`); ours leaves them out.
    fn push_glyph(&self, display: &mut Vec<Quad>, glyph: &Quad, alpha: f32) {
        let Some((fill, edge)) = colours(self.colour, alpha) else {
            return;
        };
        if self.open_face {
            push_edged(display, glyph, fill, edge, DISPLAY_SCALE);
        } else {
            display.push(shifted(glyph, FILL, fill, DISPLAY_SCALE));
        }
    }
}

/// The edge colour of message text, the name plate and choice labels: `[0x7e59bc]`, black on every page
/// recorder-wine-15 logged.
const EDGE_COLOUR: [f32; 3] = [0.0, 0.0, 0.0];

/// The fill and edge colours of text filled in `fill` at `alpha`: the PC's vertex colour carries one alpha for both
/// (recorder-wine-15: the fill and edge alpha move together), as the byte truncated from it (window-fade-12: a reveal
/// 19 ms into a 50 ms glyph fade draws 0x60, 96.9 truncated). None when that byte is 0: the PC draws no such glyph
/// (layer-camera-15: no quad at byte 0 in `r_6_6_i`'s or `re_9_9_f`'s trace, where the plate fades in from 0).
fn colours(fill: [f32; 3], alpha: f32) -> Option<([f32; 4], [f32; 4])> {
    let alpha = crate::pc_alpha(alpha);
    if alpha == 0.0 {
        return None;
    }
    let [red, green, blue] = fill;
    let [edge_red, edge_green, edge_blue] = EDGE_COLOUR;
    Some((
        [red, green, blue, alpha],
        [edge_red, edge_green, edge_blue, alpha],
    ))
}

#[allow(
    clippy::cast_precision_loss,
    reason = "a page holds far fewer than 2^24 records"
)]
const fn to_f32_count(value: usize) -> f32 {
    value as f32
}

#[allow(
    clippy::cast_precision_loss,
    reason = "a page holds far fewer than 2^52 records"
)]
const fn to_f64_count(value: usize) -> f64 {
    value as f64
}

/// Draws the frame's text at its `marks` in `list`.
///
/// The page and name come from `window`, as far as `reveal` shows them at the window's text alpha `window_alpha`, then
/// each screen's labels and the backlog's entries from `backlog` (none while it is not made). Returns each mark's quads but the page's, in the
/// marks' order.
///
/// # Errors
/// When the labels fail to typeset or their atlas fails to update.
pub fn place<R: gfx::Renderer>(
    list: &mut gfx::DrawList,
    marks: &[crate::Mark],
    page: (&Window, Reveal, f32),
    texts: (&mut Labels, Option<&Backlog>),
    renderer: &mut R,
) -> Result<Vec<Vec<Quad>>, String>
where
    R::Error: core::fmt::Debug,
{
    let (window, reveal, window_alpha) = page;
    let (labels, backlog) = texts;
    let labelled = labels.draw(&label_groups(marks), renderer)?;
    let drawn = in_marks_order(marks, labelled, view(backlog));
    splice(
        list,
        marks,
        || {
            let mut quads = Vec::new();
            window.extend(&mut quads, reveal, window_alpha);
            quads
        },
        &drawn,
    );
    Ok(drawn)
}

/// Each mark's quads but the page's, in the marks' order, from the last [`place`]'s layouts: a time inside its frame
/// moves the texts without a new layout. None when a label differs from the layout's.
#[must_use]
pub fn quads_at(
    marks: &[crate::Mark],
    labels: &Labels,
    backlog: Option<&Backlog>,
) -> Option<Vec<Vec<Quad>>> {
    let labelled = labels.quads(&label_groups(marks))?;
    Some(in_marks_order(marks, labelled, view(backlog)))
}

/// `backlog`'s entries as [`in_marks_order`] asks for them: none while it is not made.
fn view(backlog: Option<&Backlog>) -> impl Fn(std::ops::Range<usize>, f32, f32) -> Vec<Quad> + '_ {
    move |entries, shift, alpha| {
        backlog.map_or_else(Vec::new, |backlog| backlog.view(entries, shift, alpha))
    }
}

pub(crate) fn label_groups(marks: &[crate::Mark]) -> Vec<&[Label]> {
    marks
        .iter()
        .filter_map(|mark| match &mark.text {
            crate::Text::Labels(group) => Some(group.as_slice()),
            crate::Text::Page | crate::Text::Backlog { .. } => None,
        })
        .collect()
}

pub(crate) fn in_marks_order(
    marks: &[crate::Mark],
    labelled: Vec<Vec<Quad>>,
    view: impl Fn(std::ops::Range<usize>, f32, f32) -> Vec<Quad>,
) -> Vec<Vec<Quad>> {
    let mut labelled = labelled.into_iter();
    marks
        .iter()
        .filter_map(|mark| match &mark.text {
            crate::Text::Page => None,
            crate::Text::Labels(_) => Some(labelled.next().unwrap_or_default()),
            crate::Text::Backlog {
                entries,
                shift,
                alpha,
            } => Some(view(entries.clone(), *shift, *alpha)),
        })
        .collect()
}

/// Puts the page's quads, from `page`, and every other mark's quads of `texts`, in order, into `list` at their
/// `marks`.
pub fn splice(
    list: &mut gfx::DrawList,
    marks: &[crate::Mark],
    page: impl Fn() -> Vec<Quad>,
    texts: &[Vec<Quad>],
) {
    let mut drawn = texts.iter();
    // Back to front, so each insert leaves the places before it where they were.
    for mark in marks.iter().rev() {
        let Some(pass) = list.passes.get_mut(mark.pass) else {
            continue;
        };
        let quads = match mark.text {
            crate::Text::Page => page(),
            crate::Text::Labels(_) | crate::Text::Backlog { .. } => {
                drawn.next_back().cloned().unwrap_or_default()
            }
        };
        let index = mark.index.min(pass.quads.len());
        pass.quads.splice(index..index, quads);
    }
}

/// A choice option's font size in PC widget units: `select.svg`'s richtext `fontsize` 24 in its `scale(0.8)` art on
/// the 1024-wide page, 24 x 0.8 x 1280 / 1024.
pub const LABEL_PPEM: u32 = 24;
/// Its bitmaps at the display's scale, 24 x 0.75.
pub const LABEL_DRAW_PPEM: u32 = 18;

/// The copies of a glyph `FUN_00513c20` draws in the edge colour, in its order, then the fill's place, in the glyph
/// rect's units from its top-left (flags mode 0, every copy; research/system-screens.md, "Text edge").
const EDGE: [[f32; 2]; 8] = [
    [0.0, 1.0],
    [0.25, 0.25],
    [0.25, 1.75],
    [2.0, 1.0],
    [1.75, 0.25],
    [1.75, 1.75],
    [1.0, 0.0],
    [1.0, 2.0],
];
const FILL: [f32; 2] = [1.0, 1.0];

/// Each glyph of `glyphs` as the PC draws an edged glyph: its eight [`EDGE`] copies in `edge`, then itself in `fill`
/// moved to [`FILL`], one glyph after the other. `unit` is display pixels per glyph rect unit.
#[must_use]
pub fn edged(glyphs: &[Quad], fill: [f32; 4], edge: [f32; 4], unit: f32) -> Vec<Quad> {
    let mut out = Vec::with_capacity(glyphs.len() * (EDGE.len() + 1));
    for glyph in glyphs {
        push_edged(&mut out, glyph, fill, edge, unit);
    }
    out
}

/// Pushes `glyph` [`edged`] onto `out`.
fn push_edged(out: &mut Vec<Quad>, glyph: &Quad, fill: [f32; 4], edge: [f32; 4], unit: f32) {
    let copies = EDGE
        .iter()
        .map(|&offset| (offset, edge))
        .chain([(FILL, fill)]);
    // The Vita's VFPv3 has no fused multiply-add, so `mul_add` is a libm call per coordinate (text-gpu). The offsets
    // are quarter units and `unit` is 0.75, so the product is exact and a plain add rounds as the fused one did.
    for (offset, colour) in copies {
        out.push(shifted(glyph, offset, colour, unit));
    }
}

/// `glyph` in `colour`, moved by `offset` glyph rect units of `unit` display pixels.
fn shifted(glyph: &Quad, offset: [f32; 2], colour: [f32; 4], unit: f32) -> Quad {
    let shift = [offset[0] * unit, offset[1] * unit];
    Quad {
        corners: glyph.corners.map(|[x, y]| [x + shift[0], y + shift[1]]),
        colour,
        ..*glyph
    }
}

/// The PC's italic: `tan 15°`, the shear its glyph draw puts in the world matrix (`0x513c87`, research/italics.md).
const SLANT: f32 = 0.267_949_2;

/// Leans a glyph quad's corners 15 degrees forward about its bottom edge, as the PC's world matrix does: each corner
/// moves right by `tan 15°` times its height above the bottom. The bitmap is the upright one.
fn slant(corners: &mut [[f32; 2]; 4]) {
    let bottom = corners
        .iter()
        .map(|corner| corner[1])
        .fold(f32::MIN, f32::max);
    for corner in corners {
        corner[0] = SLANT.mul_add(bottom - corner[1], corner[0]);
    }
}

/// A line of text centred in a box with a black edge: a screen's richtext.
#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    pub text: String,
    /// The richtext's `fontsize`: the layout font's pixels in PC widget units, as [`LABEL_PPEM`] is.
    pub size: u32,
    /// Left, top, right, bottom of the box in display pixels.
    pub rect: [f32; 4],
    /// How far a moving screen has moved the box, in display pixels: the glyphs move without a new layout.
    pub shift: [f32; 2],
    /// The fill colour, each channel 0 to 1.
    pub colour: [f32; 4],
    pub opacity: f32,
    /// Whether the line is centred in its box, as a richtext's is; otherwise its pen stands at the box's top-left, as
    /// the file screen's slot texts do (files-9: the PC's glyph boxes 0 px from ours both ways).
    pub centred: bool,
    /// A text field's caret, drawn this frame: the caller blinks it.
    pub caret: Option<Caret>,
}

/// A white bar at a label's pen end, as the PC's `ui:textedit` draws its caret: `scrollbar.png` stretched to 2x41 at the
/// field's top, its left at the text's pen end (saves-4 `pc/caret.txt`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Caret {
    /// The bar's top in display pixels, before the label's shift.
    pub top: f32,
    /// Its width and height in display pixels.
    pub size: [f32; 2],
}

/// The open screen's richtexts, typeset at their sizes into their own atlas.
pub struct Labels {
    typesetter: Typesetter,
    texture: TextureId,
    /// The labels the glyphs were placed for: their text, size, box and centring.
    placed: Vec<(String, u32, [f32; 4], bool)>,
    /// Each placed label's glyph quads, before colour and edge.
    glyphs: Vec<Vec<Quad>>,
    /// Each placed label's pen end, where its caret stands, in display pixels.
    ends: Vec<f32>,
    /// The uv of [`WHITE`]'s centre texel, which a caret samples.
    white: [f32; 2],
}

/// The atlas key of the white cell [`Labels`] packs for carets: no glyph has this code.
const WHITE: glyph::Key = glyph::Key {
    code: u32::MAX,
    ppem: 0,
};

impl Labels {
    /// # Errors
    /// When FreeType rejects the font, or `renderer` cannot hold the atlas texture.
    pub fn new<R: gfx::Renderer>(font: Arc<[u8]>, renderer: &mut R) -> Result<Self, String>
    where
        R::Error: core::fmt::Debug,
    {
        let typesetter = Typesetter::new(font, LABEL_PPEM, LABEL_DRAW_PPEM, ATLAS_SIZE)
            .map_err(|error| format!("font: {error:?}"))?;
        let texture = renderer
            .upload(ATLAS_SIZE, ATLAS_SIZE, typesetter.atlas.rgba())
            .map_err(|error| format!("label atlas: {error:?}"))?;
        Ok(Self {
            typesetter,
            texture,
            placed: Vec::new(),
            glyphs: Vec::new(),
            ends: Vec::new(),
            white: [0.0; 2],
        })
    }

    /// The labels' atlas texture and the atlas packed into it.
    #[must_use]
    pub const fn atlas(&self) -> (TextureId, &glyph::Atlas) {
        (self.texture, &self.typesetter.atlas)
    }

    /// The quads of each group of `groups`, typesetting them when their texts or boxes changed. The atlas changes once
    /// per screen, so its one texture is updated in place.
    ///
    /// # Errors
    /// When a glyph fails to rasterise, the labels overflow the atlas, or `renderer` fails to update it.
    pub fn draw<R: gfx::Renderer>(
        &mut self,
        groups: &[&[Label]],
        renderer: &mut R,
    ) -> Result<Vec<Vec<Quad>>, String>
    where
        R::Error: core::fmt::Debug,
    {
        let labels: Vec<&Label> = groups.iter().flat_map(|group| group.iter()).collect();
        let placed: Vec<(String, u32, [f32; 4], bool)> = labels
            .iter()
            .map(|label| (label.text.clone(), label.size, label.rect, label.centred))
            .collect();
        if placed != self.placed {
            self.typeset(&placed)?;
            self.placed = placed;
        }
        let drawn = self
            .quads(groups)
            .ok_or_else(|| "labels: typeset for other labels".to_owned())?;
        if self.typesetter.atlas.take_dirty() {
            renderer
                .update(self.texture, self.typesetter.atlas.rgba())
                .map_err(|error| format!("label atlas: {error:?}"))?;
        }
        Ok(drawn)
    }

    /// The quads of each group of `groups` from the last [`Labels::draw`]'s layout, each label at its own shift and
    /// colour: a time inside the frame moves a sliding screen's texts without a new layout. None when a text or a box
    /// differs from the layout's.
    #[must_use]
    pub fn quads(&self, groups: &[&[Label]]) -> Option<Vec<Vec<Quad>>> {
        let same = groups
            .iter()
            .flat_map(|group| group.iter())
            .map(|label| (&label.text, label.size, label.rect, label.centred))
            .eq(self
                .placed
                .iter()
                .map(|(text, size, rect, centred)| (text, *size, *rect, *centred)));
        if !same {
            return None;
        }
        let mut glyph_runs = self.glyphs.iter().zip(&self.ends);
        let mut drawn = Vec::with_capacity(groups.len());
        for group in groups {
            let mut display = Vec::new();
            for (label, (glyphs, &end)) in group.iter().zip(glyph_runs.by_ref()) {
                let [red, green, blue, alpha] = label.colour;
                let Some((mut fill, edge)) = colours([red, green, blue], label.opacity) else {
                    continue;
                };
                fill[3] *= alpha;
                let moved: Vec<Quad> = glyphs
                    .iter()
                    .map(|glyph| Quad {
                        corners: glyph
                            .corners
                            .map(|[x, y]| [x + label.shift[0], y + label.shift[1]]),
                        ..*glyph
                    })
                    .collect();
                display.extend(edged(&moved, fill, edge, DISPLAY_SCALE));
                if let Some(caret) = label.caret {
                    display.push(self.caret(caret, end, label.shift));
                }
            }
            drawn.push(display);
        }
        Some(drawn)
    }

    /// `caret`'s bar at pen end `end`, moved by `shift`: white, inverting what lies under it, as the PC's `0x52cc80`
    /// fills it (`0xffffffff` with `0x62dac0`'s `INVDESTCOLOR`, `ZERO`).
    fn caret(&self, caret: Caret, end: f32, shift: [f32; 2]) -> Quad {
        let [width, height] = caret.size;
        let [left, top] = [end + shift[0], caret.top + shift[1]];
        let [u, v] = self.white;
        Quad {
            source: Source::Texture(self.texture),
            uv: [u, v, u, v],
            corners: crate::rect(left, top, left + width, top + height),
            colour: [1.0; 4],
            program: Program::Texture,
            blend: Blend::Invert,
            pc_texels: None,
        }
    }

    /// Lays each label out on one line, its pen boxes where [`label_pen`] puts them in its box when centred.
    fn typeset(&mut self, placed: &[(String, u32, [f32; 4], bool)]) -> Result<(), String> {
        // A screen's labels share the atlas, so a later label must not evict an earlier one's glyphs.
        self.typesetter.atlas.clear();
        self.glyphs.clear();
        self.ends.clear();
        for (text, size, [left, top, right, bottom], centred) in placed {
            let frame = Frame {
                left: 0,
                top: 0,
                wrap: i32::MAX / 2,
                line_height: size.cast_signed(),
                height: 0,
            };
            // The PC lays a label out a UTF-16 unit at a time: a character past the BMP is two `.notdef` boxes.
            let items: Vec<Item> = text
                .encode_utf16()
                .map(|unit| Item::Char(u32::from(unit)))
                .collect();
            let records = self
                .typesetter
                .page_at(&items, frame, Align::TOP, label_sizes(*size))
                .map_err(|error| format!("label {text:?}: {error:?}"))?;
            let width = records.iter().map(|record| record.pen[2]).max();
            let widget = [right - left, bottom - top].map(|side| side / DISPLAY_SCALE);
            let [x, y] = if *centred {
                label_pen(widget, to_f32_signed(width.unwrap_or(0)), to_f32(*size))
            } else {
                [0.0, 0.0]
            };
            let offset = [
                x.mul_add(DISPLAY_SCALE, *left),
                y.mul_add(DISPLAY_SCALE, *top),
            ];
            let glyphs = self
                .typesetter
                .quads(&records, self.texture, DISPLAY_SCALE, offset)
                .map_err(|error| format!("label {text:?}: {error:?}"))?;
            self.glyphs.push(glyphs);
            self.ends
                .push(to_f32_signed(width.unwrap_or(0)).mul_add(DISPLAY_SCALE, offset[0]));
        }
        // Packed last, so no label's overflow clears it. Three texels a side: the centre one's samples are all white.
        let cell = glyph::raster::Bitmap {
            left: 0,
            top: 0,
            width: 3,
            rows: 3,
            buffer: vec![255; 9],
        };
        let slot = self
            .typesetter
            .atlas
            .insert(WHITE, &cell)
            .ok_or_else(|| "labels: no room for the caret's cell".to_owned())?;
        let size = to_f32(self.typesetter.atlas.size());
        self.white = [slot.x, slot.y].map(|texel| (to_f32(texel) + 1.5) / size);
        Ok(())
    }
}

/// The top-left of a line `width` wide at font size `size`, centred in a richtext `widget`, in the widget's pixels.
///
/// The PC centres a block half a size taller than the line, the room for ruby that [`Typesetter::page_at`] too leaves
/// above it, in the widget less 2 px a side, truncated (`text_place` in screens-6 and choice-4 run 1).
fn label_pen(widget: [f32; 2], width: f32, size: f32) -> [f32; 2] {
    let block = [width, size + (size / 2.0).trunc()];
    [0, 1].map(|axis| ((widget[axis].round() - 2.0 - block[axis]) / 2.0).trunc())
}

/// A label's sizes at `size`: its bitmaps at the display's scale, and the page's [`BASELINE`] scaled from its
/// [`LAYOUT_PPEM`]: 21 at 24, the PC's (screens-6, choice-4 run 1); **assumed** for the other sizes.
const fn label_sizes(size: u32) -> Sizes {
    Sizes {
        layout_ppem: size,
        draw_ppem: (size * LABEL_DRAW_PPEM).div_ceil(LABEL_PPEM),
        baseline: BASELINE * size.cast_signed() / LAYOUT_PPEM.cast_signed(),
    }
}

#[allow(clippy::cast_precision_loss, reason = "atlas texels stay below 2^24")]
const fn to_f32(value: u32) -> f32 {
    value as f32
}

#[allow(clippy::cast_precision_loss, reason = "layout pixels stay below 2^24")]
const fn to_f32_signed(value: i32) -> f32 {
    value as f32
}

/// Reads a message's UTF-16 text into items: printable characters, paragraph breaks, italic runs and ruby readings.
///
/// Voice names and other codes are skipped; their count is returned so a caller can log what the layout does not draw.
#[must_use]
pub fn items(units: &[u16]) -> (Vec<Item>, usize) {
    let (out, skipped, _, _) = items_and_voices(units);
    (out, skipped)
}

/// [`items`]' items, and the item each voice starts at.
#[must_use]
pub fn voiced_items(units: &[u16]) -> (Vec<Item>, Vec<usize>) {
    let (items, _, voices, _) = items_and_voices(units);
    (items, voices)
}

/// [`items`], and where each voice code and each `0A` (not `07 04`) stands: the count of items before it.
fn items_and_voices(units: &[u16]) -> (Vec<Item>, usize, Vec<usize>, Vec<usize>) {
    let mut out = Vec::new();
    let mut skipped = 0;
    let mut voices = Vec::new();
    let mut breaks = Vec::new();
    let mut chars = char::decode_utf16(units.iter().copied()).map(|c| c.map_or(0xFFFD, u32::from));
    while let Some(code) = chars.next() {
        match code {
            0 => break,
            0x0A => {
                breaks.push(out.len());
                out.push(Item::Newline);
            }
            0x07 => match chars.next() {
                Some(0x04) => out.push(Item::Newline),
                Some(0x06) => out.push(Item::Pause),
                Some(0x0F) => out.push(Item::Italic(true)),
                Some(0x10) => out.push(Item::Italic(false)),
                // Voice: a name up to the next NUL.
                Some(0x08) => {
                    skipped += 1;
                    out.push(Item::Code);
                    voices.push(out.len());
                    for code in chars.by_ref() {
                        if code == 0 {
                            break;
                        }
                    }
                }
                // Ruby: base text up to `\n`, then the reading up to NUL.
                Some(0x01) => {
                    out.push(Item::Ruby);
                    let mut reading = false;
                    for code in chars.by_ref() {
                        match code {
                            0 => break,
                            0x0A => reading = true,
                            code if reading => out.push(Item::Reading(code)),
                            code => out.push(Item::Char(code)),
                        }
                    }
                }
                Some(0x02) => {
                    skipped += 1;
                    out.push(Item::Code);
                    chars.next();
                }
                _ => {
                    skipped += 1;
                    out.push(Item::Code);
                }
            },
            0x06 => {
                if let Some(n) = chars.next() {
                    out.push(Item::Picture(n));
                }
            }
            code if code < 0x20 => {
                skipped += 1;
                out.push(Item::Code);
            }
            code => out.push(Item::Char(code)),
        }
    }
    (out, skipped, voices, breaks)
}

/// The backlog's `log` view, `config/backlog.svg`: its `name` column at x 118 and its `message` column at x 275, 869
/// SVG px wide, in the PC's 1280x720 units. The message lays out in 867, 2 px less as in a message frame's box
/// ([`Frame::from_box`]): the PC's justify `0x672430` got a box width of 867 for the backlog's lines (reader-6's dump).
const BACKLOG_NAME: [i32; 2] = [118, 157];
const BACKLOG_COLUMN_WIDTH: i32 = 869;
const BACKLOG_MESSAGE: [i32; 2] = [275, BACKLOG_COLUMN_WIDTH - 2];
/// The name's layout size: the PC's glyphs advance 12, 11, 11, 11 and 16 where the message's 25 px ones advance 15, 14, 14,
/// 14 and 20 (backlog-10 `pc-open.jsonl`, f3112).
const BACKLOG_NAME_PPEM: u32 = 20;
/// An entry's height past its lines, in SVG px (backlog-1 run1's `BacklogLayer_UpdateLog`: 64, 101, 138 and 175 for one to
/// four lines).
const BACKLOG_PAST_LINES: i32 = 27;
/// The same for the last entry, whose text ends on the view's bottom: 76 for the two lines of f3112's.
const BACKLOG_PAST_LAST: i32 = 2;
/// The `log` view's top and bottom, `config/backlog.svg`: 98 and 573 further.
const BACKLOG_VIEW: [f32; 2] = [98.0, 671.0];
/// The backlog's own atlas, 1 MiB: the most distinct glyphs any 32 data4 messages in a row need, every data string's
/// characters added for the names, fill 59 of its 512 rows (backlog-5 `atlas.txt`, `tools backlog-atlas`).
const BACKLOG_ATLAS_SIZE: u32 = 512;

/// One backlog entry's text as the page laid it out: its items and its speaker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BacklogText {
    pub items: Vec<Item>,
    pub name: Option<String>,
    /// How each line sits across the column: the page's text flags' low nibble, as the PC's backlog lays an entry out
    /// (`0x652a0b`-`0x652a1c`: the entry's message 173 value through `0x65ffa0`, `& 0xf`, to `0x670ed0`), each line by
    /// itself (`0x671a8e`).
    pub align: Align,
    /// The backlog's items, each its letters (first, one past the last) and the voice sounding at its start, as the PC's
    /// ranges (`0x69ab50` counts them, `0x69aa80` gives each): a range ends at a `0A` and at a voice code (`07 08`),
    /// neither `07 04` nor a click pause, and one holding no letter but U+3000 is none (walker `0x69a720` in mode 5).
    pub ranges: Vec<BacklogRange>,
}

/// One item of a backlog entry: its letters, first and one past the last, and the entry's voice sounding at its start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BacklogRange {
    pub letters: [usize; 2],
    pub voice: Option<usize>,
}

/// One item of a laid-out backlog entry: the first and last of its lines, and its voice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BacklogItem {
    pub lines: [usize; 2],
    pub voice: Option<usize>,
}

impl BacklogText {
    /// The page of `messages`, said by `name`, its text flags `flags`.
    ///
    /// # Errors
    /// When a message is not in the table.
    pub fn page(
        exec: &format::exec::Exec,
        messages: &[u32],
        name: Option<&str>,
        flags: u8,
    ) -> Result<Self, String> {
        let mut page = Vec::new();
        let mut voices = Vec::new();
        let mut breaks = Vec::new();
        for &index in messages {
            let units = exec
                .message_utf16(index)
                .ok_or_else(|| format!("message {index} is not in the table"))?;
            let (message, _, message_voices, message_breaks) = items_and_voices(&units);
            voices.extend(message_voices.into_iter().map(|at| page.len() + at));
            breaks.extend(message_breaks.into_iter().map(|at| page.len() + at));
            page.extend(message);
        }
        Ok(Self {
            align: Align(flags & 0xf),
            ..Self::of_page(page, &voices, &breaks, name)
        })
    }

    /// The page of `page` items with voice codes before the items `voices` and `0A`s at the items `breaks`.
    #[must_use]
    pub fn of_page(
        page: Vec<Item>,
        voices: &[usize],
        breaks: &[usize],
        name: Option<&str>,
    ) -> Self {
        let mut ranges = Vec::new();
        let mut letters = 0;
        let mut start = 0;
        let mut shown = false;
        let mut sounding = None;
        let mut started = 0;
        let mut voice_at_start = None;
        let close = |ranges: &mut Vec<BacklogRange>, letters: [usize; 2], shown: bool, voice| {
            if shown {
                ranges.push(BacklogRange { letters, voice });
            }
        };
        for (at, &item) in page.iter().enumerate() {
            let voice = voices.contains(&at);
            if voice || breaks.contains(&at) {
                close(&mut ranges, [start, letters], shown, voice_at_start);
                start = letters;
                shown = false;
                if voice {
                    sounding = Some(started);
                    started += 1;
                }
                voice_at_start = sounding;
            }
            match item {
                Item::Char(code) | Item::Reading(code) => {
                    shown |= code != 0x3000;
                    letters += 1;
                }
                Item::Picture(_) => {
                    shown = true;
                    letters += 1;
                }
                Item::Newline | Item::Pause | Item::Ruby | Item::Italic(_) | Item::Code => {}
            }
        }
        close(&mut ranges, [start, letters], shown, voice_at_start);
        Self {
            items: page,
            name: name.map(str::to_owned),
            align: Align::TOP,
            ranges,
        }
    }
}

/// A backlog entry's lines as the PC marks them, `[left, top, right, bottom]`, and each record's line.
fn line_marks(message: &[Record]) -> (Vec<[i32; 4]>, Vec<usize>) {
    let mut lines: Vec<[i32; 4]> = Vec::new();
    let mut line_of = Vec::with_capacity(message.len());
    for record in message {
        let last = lines.len().saturating_sub(1);
        let on = match lines.last_mut() {
            Some(line) if line[3] == record.pen[3] => {
                line[0] = line[0].min(record.pen[0]);
                line[2] = line[2].max(record.pen[2]);
                last
            }
            // A reading, after its base: the PC's mark is one box, the reading's room included (reader-1 a: 431 to
            // 468). A base on two lines has both readings after it, each over its own line.
            Some(line) if record.pen[3] < line[3] => {
                let own = lines
                    .iter()
                    .position(|line| record.pen[3] < line[3])
                    .unwrap_or(last);
                lines[own][1] = lines[own][1].min(record.pen[1]);
                own
            }
            _ => {
                lines.push(record.pen);
                lines.len() - 1
            }
        };
        line_of.push(on);
    }
    (lines, line_of)
}

/// Each range's first and last line, the letters on the lines `line_of`.
pub(crate) fn backlog_items(line_of: &[usize], ranges: &[BacklogRange]) -> Vec<BacklogItem> {
    let last_line = line_of.iter().copied().max().unwrap_or(0);
    // A reading may follow letters of the line under its own, so an item's lines are the least and the greatest.
    let lines = |[from, to]: [usize; 2]| {
        let on = line_of.get(from..to.max(from + 1)).unwrap_or_default();
        let least = on.iter().copied().min().unwrap_or(last_line);
        [least, on.iter().copied().max().unwrap_or(last_line)]
    };
    ranges
        .iter()
        .map(|range| BacklogItem {
            lines: lines(range.letters),
            voice: range.voice,
        })
        .collect()
}

/// The backlog's entries, laid out once when the screen opens: each entry's height and its glyphs from the entry's
/// top-left, so a scrolled frame only moves quads.
pub struct Backlog {
    typesetter: Typesetter,
    texture: TextureId,
    laid_out: Vec<BacklogText>,
    heights: Vec<f32>,
    /// Each entry's lines, `[left, top, right, bottom]` in SVG px from the entry's top: the backlog's marks and hit test.
    lines: Vec<Vec<[f32; 4]>>,
    /// Each entry's items: the first and last of its lines, and its voice.
    items: Vec<Vec<BacklogItem>>,
    /// Each entry's glyph quads in display pixels, its top at y 0.
    glyphs: Vec<Vec<Quad>>,
}

impl Backlog {
    /// # Errors
    /// When FreeType rejects the font, or `renderer` cannot hold the atlas texture.
    pub fn new<R: gfx::Renderer>(font: Arc<[u8]>, renderer: &mut R) -> Result<Self, String>
    where
        R::Error: core::fmt::Debug,
    {
        let typesetter = Typesetter::new(font, LAYOUT_PPEM, DRAW_PPEM, BACKLOG_ATLAS_SIZE)
            .map_err(|error| format!("font: {error:?}"))?;
        let texture = renderer
            .upload(
                BACKLOG_ATLAS_SIZE,
                BACKLOG_ATLAS_SIZE,
                typesetter.atlas.rgba(),
            )
            .map_err(|error| format!("backlog atlas: {error:?}"))?;
        Ok(Self {
            typesetter,
            texture,
            laid_out: Vec::new(),
            heights: Vec::new(),
            lines: Vec::new(),
            items: Vec::new(),
            glyphs: Vec::new(),
        })
    }

    /// Sets the pictures [`Item::Picture`] draws, as [`pictures`] loads them.
    pub fn set_pictures(&mut self, pictures: Arc<[Option<Picture>]>) {
        self.typesetter.set_pictures(pictures);
    }

    /// Each entry's height in SVG px, laying `entries` out and rasterising their glyphs when they changed.
    ///
    /// # Errors
    /// When a glyph fails to rasterise, the entries overflow the atlas, or `renderer` fails to update it.
    pub fn lay_out<R: gfx::Renderer>(
        &mut self,
        entries: &[BacklogText],
        renderer: &mut R,
    ) -> Result<&[f32], String>
    where
        R::Error: core::fmt::Debug,
    {
        if entries == self.laid_out {
            return Ok(&self.heights);
        }
        self.typesetter.atlas.clear();
        self.heights.clear();
        self.lines.clear();
        self.items.clear();
        self.glyphs.clear();
        let mut records = Vec::new();
        let mut lengths = Vec::with_capacity(entries.len());
        for (index, entry) in entries.iter().enumerate() {
            let column = |[left, wrap]: [i32; 2]| Frame {
                left,
                top: 0,
                height: 0,
                wrap,
                line_height: LAYOUT_PPEM.cast_signed(),
            };
            let message = self
                .typesetter
                .page(&entry.items, column(BACKLOG_MESSAGE), entry.align)
                .map_err(|error| format!("backlog entry {index}: {error:?}"))?;
            let (lines, line_of) = line_marks(&message);
            self.items.push(backlog_items(&line_of, &entry.ranges));
            // reader-6: a line whose glyphs run past the column (a hanging mark, a reading) is marked to the column's
            // right edge, 275 + 869, on the PC (fills ending at 1144 where ours ended at 1145 and 1148).
            let column_right = BACKLOG_MESSAGE[0] + BACKLOG_COLUMN_WIDTH;
            self.lines.push(
                lines
                    .iter()
                    .map(|&[left, top, right, bottom]| {
                        [left, top, right.min(column_right), bottom].map(to_f32_signed)
                    })
                    .collect(),
            );
            let past_lines = if index + 1 == entries.len() {
                BACKLOG_PAST_LAST
            } else {
                BACKLOG_PAST_LINES
            };
            let pitch = to_f32_signed(column(BACKLOG_MESSAGE).pitch());
            let height = pitch.mul_add(to_f32_count(lines.len().max(1)), to_f32_signed(past_lines));
            self.heights.push(height);
            let name: Vec<Item> = entry
                .name
                .iter()
                .flat_map(|name| name.chars().map(|c| Item::Char(u32::from(c))))
                .collect();
            let name = self
                .typesetter
                .page_at(
                    &name,
                    column(BACKLOG_NAME),
                    Align::TOP,
                    label_sizes(BACKLOG_NAME_PPEM),
                )
                .map_err(|error| format!("backlog entry {index} name: {error:?}"))?;
            lengths.push(message.len() + name.len());
            records.extend(message);
            records.extend(name);
        }
        let inked =
            |record: &Record| record.ink[2] > record.ink[0] && record.ink[3] > record.ink[1];
        let mut quads = self
            .typesetter
            .quads(&records, self.texture, DISPLAY_SCALE, [0.0; 2])
            .map_err(|error| format!("backlog: {error:?}"))?
            .into_iter();
        let mut start = 0;
        for length in lengths {
            let count = records[start..start + length]
                .iter()
                .filter(|record| inked(record))
                .count();
            self.glyphs.push(quads.by_ref().take(count).collect());
            start += length;
        }
        if self.typesetter.atlas.take_dirty() {
            renderer
                .update(self.texture, self.typesetter.atlas.rgba())
                .map_err(|error| format!("backlog atlas: {error:?}"))?;
        }
        entries.clone_into(&mut self.laid_out);
        Ok(&self.heights)
    }

    /// Each entry's lines as the last [`Self::lay_out`] placed them, `[left, top, right, bottom]` in SVG px from the
    /// entry's top: a line's pen top, 25 px high, from its first letter's pen to its last's end.
    #[must_use]
    pub fn lines(&self) -> &[Vec<[f32; 4]>] {
        &self.lines
    }

    /// Each entry's items as the last [`Self::lay_out`] placed them: the first and last of the entry's
    /// [`Self::lines`] their letters stand on, and their voices.
    #[must_use]
    pub fn items(&self) -> &[Vec<BacklogItem>] {
        &self.items
    }

    /// The glyphs of `entries`, stacked from the first one's top at display y `shift`, each [`edged`] white over black at
    /// opacity `alpha` (backlog-13: the PC's backlog glyphs are edge mode 0, fill 0xffffffff, edge 0xff000000, as its
    /// message text): no layout and no raster. A glyph wholly outside the view is left out, one that reaches in is drawn
    /// whole: of the line below the view's bottom, the PC's f3130 draws the one glyph that starts above it.
    #[must_use]
    pub fn view(&self, entries: core::ops::Range<usize>, shift: f32, alpha: f32) -> Vec<Quad> {
        let Some((fill, edge)) = colours([1.0; 3], alpha) else {
            return Vec::new();
        };
        let [view_top, view_bottom] =
            BACKLOG_VIEW.map(|y| y.mul_add(DISPLAY_SCALE, crate::AREA_TOP));
        let mut top = shift;
        let mut quads = Vec::new();
        for index in entries {
            let (Some(glyphs), Some(height)) = (self.glyphs.get(index), self.heights.get(index))
            else {
                break;
            };
            for glyph in glyphs {
                let placed = Quad {
                    corners: glyph.corners.map(|[x, y]| [x, y + top]),
                    ..*glyph
                };
                let [[_, ink_top], .., [_, ink_bottom]] = placed.corners;
                if ink_bottom <= view_top || ink_top >= view_bottom {
                    continue;
                }
                push_edged(&mut quads, &placed, fill, edge, DISPLAY_SCALE);
            }
            top = height.mul_add(DISPLAY_SCALE, top);
        }
        quads
    }

    /// The backlog's atlas texture and the atlas packed into it.
    #[must_use]
    pub const fn atlas(&self) -> (TextureId, &glyph::Atlas) {
        (self.texture, &self.typesetter.atlas)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chars(text: &str) -> Vec<Item> {
        text.chars().map(|c| Item::Char(u32::from(c))).collect()
    }

    #[test]
    fn a_label_stands_where_the_pc_placed_its_richtexts() {
        // `text_place`'s `placed`: two options of choice-4 run 1, then screens-6's title and prompt.
        for (widget, width, pen) in [
            ([931.0, 69.0], 43.0, [443.0, 15.0]),
            ([931.0, 69.0], 115.0, [407.0, 15.0]),
            ([632.0, 176.0], 96.0, [267.0, 69.0]),
            ([632.0, 176.0], 374.0, [128.0, 69.0]),
        ] {
            assert_eq!(label_pen(widget, width, 24.0), pen);
        }
        assert_eq!(label_sizes(24).baseline, 21);
    }

    /// Needs the game's font, game data kept out of git: `MARIE_GLYPH_FONT` names its `.otf`; skips when unset.
    #[test]
    fn font_size_15_lays_out_18_px_lines_27_apart_on_a_baseline_15_down() {
        let Some(font) = std::env::var_os("MARIE_GLYPH_FONT") else {
            eprintln!("skipped: set MARIE_GLYPH_FONT to lay text out at message 105's size");
            return;
        };
        let font = std::fs::read(font).expect("the font reads");
        let mut typesetter = Typesetter::new(font.into(), LAYOUT_PPEM, DRAW_PPEM, ATLAS_SIZE)
            .expect("the font opens");
        let mut two_lines = chars("a");
        two_lines.push(Item::Newline);
        two_lines.extend(chars("a"));
        let lines = |typesetter: &mut Typesetter| {
            let records = typesetter
                .page(&two_lines, MESSAGE, Align::TOP)
                .expect("a page");
            let (first, last) = (records[0].pen, records[records.len() - 1].pen);
            (
                last[1] - first[1],
                first[3] - first[1],
                typesetter.sizes.baseline,
                typesetter.sizes.draw_ppem,
            )
        };
        assert_eq!(lines(&mut typesetter), (37, 25, BASELINE, DRAW_PPEM));
        assert!(typesetter.set_font_size(15));
        assert_eq!(lines(&mut typesetter), (27, 18, 15, 15));
        assert!(typesetter.set_font_size(FONT_SIZE));
        assert_eq!(lines(&mut typesetter), (37, 25, BASELINE, DRAW_PPEM));
    }

    /// Holds nothing: [`Window`]'s layout never draws.
    struct NoRenderer;

    impl gfx::Renderer for NoRenderer {
        type Error = ();

        fn upload(&mut self, _: u32, _: u32, _: &[u8]) -> Result<TextureId, ()> {
            Ok(TextureId(0))
        }

        fn update(&mut self, _: TextureId, _: &[u8]) -> Result<(), ()> {
            Ok(())
        }

        fn write(
            &mut self,
            _: gfx::TextureId,
            _: [u32; 2],
            _: [u32; 2],
            _: &[u8],
        ) -> Result<(), ()> {
            Ok(())
        }

        fn bake_ahead(&mut self, _: gfx::TextureId, _: gfx::Filter) -> Result<(), ()> {
            Ok(())
        }

        fn submit(&mut self, _: &gfx::DrawList) -> Result<(), ()> {
            Ok(())
        }

        fn read_frame(&mut self) -> Result<Vec<u8>, ()> {
            Ok(Vec::new())
        }
    }

    /// The PC at message 105(15) (choice-4 run 1, seq 473625-473682): the page's lines 18 px on 19 px bitmaps at
    /// 1280x720, the plate's 25 px on 25 px bitmaps, as at size 20. Needs `MARIE_GLYPH_FONT`, as above.
    #[test]
    fn the_name_plate_stays_at_font_size_20_when_message_105_shrinks_the_page() {
        let Some(font) = std::env::var_os("MARIE_GLYPH_FONT") else {
            eprintln!("skipped: set MARIE_GLYPH_FONT to lay the plate out beside a size-15 page");
            return;
        };
        let font = std::fs::read(font).expect("the font reads");
        let mut window =
            Window::new(font.into(), [0.0; 2], &mut NoRenderer).expect("the window opens");
        window.set_font_size(15);
        let heights = |records: &[Record]| {
            records
                .iter()
                .map(|record| (record.pen[3] - record.pen[1], record.draw_ppem))
                .collect::<Vec<_>>()
        };
        let page = window
            .typesetter
            .page(&chars("ab"), MESSAGE, Align::TOP)
            .expect("a page");
        let plate = window
            .name_records("ab", Frame::from_box([203, 444, 290, 27]))
            .expect("a plate");
        assert_eq!(heights(&page), [(18, 15); 2]);
        assert_eq!(heights(&plate), [(LAYOUT_PPEM.cast_signed(), DRAW_PPEM); 2]);
    }

    #[test]
    fn text_under_one_alpha_byte_is_not_drawn() {
        let white = [1.0; 3];
        assert_eq!(colours(white, 0.0039), None);
        assert_eq!(
            colours(white, 1.0 / 255.0).map(|(fill, edge)| (fill[3], edge[3])),
            Some((1.0 / 255.0, 1.0 / 255.0))
        );
    }

    #[test]
    fn edge_copies_land_where_the_fused_offset_put_them() {
        let corners = (0..20_000u16).map(|step| {
            let x = f32::from(step) / 21.0;
            [x, 543.9 - x / 40.0]
        });
        for corner in corners {
            let glyph = Quad {
                source: Source::Texture(TextureId(0)),
                uv: [0.0, 0.0, 1.0, 1.0],
                corners: [corner; 4],
                colour: [1.0; 4],
                program: Program::Texture,
                blend: Blend::Alpha,
                pc_texels: None,
            };
            let quads = edged(&[glyph], [1.0; 4], [0.0; 4], DISPLAY_SCALE);
            let offsets = EDGE.iter().chain([&FILL]);
            for (quad, offset) in quads.iter().zip(offsets) {
                let fused = [
                    offset[0].mul_add(DISPLAY_SCALE, corner[0]),
                    offset[1].mul_add(DISPLAY_SCALE, corner[1]),
                ];
                assert_eq!(quad.corners[0].map(f32::to_bits), fused.map(f32::to_bits));
            }
        }
    }

    #[test]
    fn an_edged_glyph_is_eight_edge_copies_around_its_fill_one_unit_in() {
        let glyph = Quad {
            source: Source::Texture(TextureId(0)),
            uv: [0.0, 0.0, 1.0, 1.0],
            corners: crate::rect(10.0, 20.0, 14.0, 26.0),
            colour: [1.0; 4],
            program: Program::Texture,
            blend: Blend::Alpha,
            pc_texels: None,
        };
        let red = [1.0, 0.0, 0.0, 0.5];
        let black = [0.0, 0.0, 0.0, 0.5];
        let quads = edged(&[glyph], red, black, 0.75);
        let tops: Vec<[f32; 2]> = quads.iter().map(|quad| quad.corners[0]).collect();
        assert_eq!(
            tops,
            [
                [10.0, 20.75],
                [10.1875, 20.1875],
                [10.1875, 21.3125],
                [11.5, 20.75],
                [11.3125, 20.1875],
                [11.3125, 21.3125],
                [10.75, 20.0],
                [10.75, 21.5],
                [10.75, 20.75]
            ]
        );
        let colours: Vec<[f32; 4]> = quads.iter().map(|quad| quad.colour).collect();
        assert_eq!(
            colours,
            [black, black, black, black, black, black, black, black, red]
        );
    }

    #[test]
    fn message_text_fades_its_fill_and_black_edge_together() {
        let red = [1.0, 0.0, 0.0];
        assert_eq!(
            colours(red, 0.4),
            Some(([1.0, 0.0, 0.0, 0.4], [0.0, 0.0, 0.0, 0.4]))
        );
    }

    /// The page at 47.32 s (window-fade-11 run 1, frame 1578): glyph 0 of an 11-record segment 19 ms in, 96.9 / 255,
    /// draws 0x60 on the PC, fill and edge.
    #[test]
    fn message_text_alpha_is_the_byte_the_pc_truncates() {
        let progress = 19.0 / 300.0;
        let colours = colours([1.0; 3], reveal_alpha(0, 11, progress));
        assert_eq!(
            colours.map(|(fill, edge)| (fill[3], edge[3])),
            Some((96.0 / 255.0, 96.0 / 255.0))
        );
    }

    /// `07 01 base \n reading \0` around made-up text.
    fn ruby(base: &str, reading: &str) -> Vec<Item> {
        let mut items = vec![Item::Ruby];
        items.extend(chars(base));
        items.extend(reading.chars().map(|c| Item::Reading(u32::from(c))));
        items
    }

    /// Base characters 10 px, reading characters 4 px.
    fn ruby_width(_: u32, reading: bool) -> i32 {
        if reading { 4 } else { 10 }
    }

    const RUBY_FRAME: Frame = Frame {
        left: 0,
        top: 0,
        height: 200,
        wrap: 1000,
        line_height: 20,
    };

    fn readings(placed: &[Placed]) -> Vec<(char, [i32; 4])> {
        placed
            .iter()
            .filter(|place| place.ruby)
            .map(|place| (char::from_u32(place.code).unwrap_or('?'), place.pen))
            .collect()
    }

    #[test]
    fn a_message_reads_its_ruby_base_then_its_reading() {
        let units: Vec<u16> = "q\u{7}\u{1}ab\nr\0z\0".encode_utf16().collect();
        let mut expected = chars("q");
        expected.extend(ruby("ab", "r"));
        expected.extend(chars("z"));
        assert_eq!(items(&units), (expected, 0));
    }

    /// One reading token is centred over its base, at the line's top, right after its base as the PC's records hold it
    /// (moving-6, `r_4_4_m` 6909); no line moves.
    #[test]
    fn a_reading_sits_centred_in_the_room_above_its_base_and_moves_no_line() {
        let mut with_ruby = chars("x ");
        with_ruby.extend(ruby("ab", "r"));
        with_ruby.extend(chars(" y"));
        with_ruby.push(Item::Newline);
        with_ruby.extend(chars("z"));
        let placed = layout(&with_ruby, RUBY_FRAME, Align::TOP, ruby_width);
        let mut plain = chars("x ab y");
        plain.push(Item::Newline);
        plain.extend(chars("z"));
        let plain = layout(&plain, RUBY_FRAME, Align::TOP, ruby_width);
        let bases: Vec<Placed> = placed.iter().copied().filter(|place| !place.ruby).collect();
        assert_eq!(bases, plain);
        // Base "ab" spans 20..40: a gap of 16, half of it before the reading. The line's top is 10 above the pen top.
        assert_eq!(readings(&placed), [('r', [28, 0, 32, 10])]);
        let order: String = placed
            .iter()
            .map(|place| char::from_u32(place.code).unwrap_or('?'))
            .collect();
        assert_eq!(order, "x abr yz");
    }

    /// Reading tokens spread over the base with a gap between them and half a gap at each end, each start truncated;
    /// a reading wider than its base starts at the base's left.
    #[test]
    fn reading_tokens_spread_over_their_base_or_run_past_it() {
        let mut spread = chars("x ");
        spread.extend(ruby("ab", "r s"));
        let lefts: Vec<i32> = readings(&layout(&spread, RUBY_FRAME, Align::TOP, ruby_width))
            .iter()
            .map(|(_, pen)| pen[0])
            .collect();
        // B 20, R 12 over 3 tokens: g 8/3, starts trunc(20 + 4/3) = 21, trunc(25 + 8/3) = 27, trunc(31 + 8/3) = 33.
        assert_eq!(lefts, [21, 27, 33]);
        let mut wide = chars("x ");
        wide.extend(ruby("a", "rstu"));
        let pens: Vec<[i32; 4]> = readings(&layout(&wide, RUBY_FRAME, Align::TOP, ruby_width))
            .iter()
            .map(|(_, pen)| pen[0..2].try_into().unwrap_or([0; 2]))
            .map(|[left, top]| [left, top, 0, 0])
            .collect();
        assert_eq!(
            pens.iter().map(|pen| pen[0]).collect::<Vec<_>>(),
            [20, 24, 28, 32]
        );
    }

    /// A base broken over two lines takes its reading's tokens to each line by width share, and each line's part sits
    /// at that line's top.
    #[test]
    fn a_reading_splits_over_its_base_lines_by_width_share() {
        let frame = Frame {
            wrap: 25,
            ..RUBY_FRAME
        };
        let placed = layout(&ruby("aa bb", "rr ss"), frame, Align::TOP, ruby_width);
        // Line 1 "aa " spans 0..20 (its trailing space adds nothing), line 2 "bb" 0..20: shares 20/40 each. "rr" (8 of
        // 20) stays on line 1, spread by 12; " " and "ss" go to line 2, spread by 4 (" " at trunc(0 + 2)).
        assert_eq!(
            readings(&placed),
            [
                ('r', [6, 0, 10, 10]),
                ('r', [10, 0, 14, 10]),
                (' ', [2, 30, 6, 40]),
                ('s', [10, 30, 14, 40]),
                ('s', [14, 30, 18, 40]),
            ]
        );
    }

    /// A base whose last character is the space a line breaks at spreads its reading over the base without that space,
    /// as the PC drew `ma_12_13_f` 29374 (leftovers-24 r1: its 23 reading glyphs equal ours only so).
    #[test]
    fn a_line_ends_trailing_space_adds_no_room_to_a_reading() {
        let frame = Frame {
            wrap: 25,
            ..RUBY_FRAME
        };
        let mut items = ruby("aa ", "r");
        items.extend(chars("bb"));
        let placed = layout(&items, frame, Align::TOP, ruby_width);
        // Base "aa" 0..20: a gap of 16, half of it before the reading.
        assert_eq!(readings(&placed), [('r', [8, 0, 12, 10])]);
    }

    /// A base that runs onto a second line has both its readings' records after its last character, as the PC's hold
    /// them (leftovers-24 r2, `r_4_4_o` 6961): the click pause counts records in that order.
    #[test]
    fn a_base_on_two_lines_has_its_readings_after_its_last_character() {
        let frame = Frame {
            wrap: 40,
            ..RUBY_FRAME
        };
        let mut items = ruby("aa bb", "rr ss");
        items.extend(chars("c"));
        let order: String = layout(&items, frame, Align::TOP, ruby_width)
            .iter()
            .map(|place| char::from_u32(place.code).unwrap_or('?'))
            .collect();
        assert_eq!(order, "aa bbrr ssc");
    }

    /// A reading is measured and drawn at half the page's text size; the base keeps the page's.
    #[test]
    fn a_reading_is_drawn_at_half_the_text_size() {
        let Some(font) = std::env::var_os("MARIE_GLYPH_FONT") else {
            eprintln!("skipped: set MARIE_GLYPH_FONT to lay a reading out");
            return;
        };
        let font = std::fs::read(font).expect("the font reads");
        let mut typesetter = Typesetter::new(font.into(), LAYOUT_PPEM, DRAW_PPEM, ATLAS_SIZE)
            .expect("the font opens");
        let records = typesetter
            .page(&ruby("ab", "r"), MESSAGE, Align::TOP)
            .expect("a page");
        let ruby = typesetter.ruby_sizes(typesetter.sizes);
        assert_eq!(ruby.layout_ppem, FONT_SIZE / 2 * 5 / 4);
        let sizes: Vec<u32> = records.iter().map(|record| record.draw_ppem).collect();
        assert_eq!(sizes, [DRAW_PPEM, DRAW_PPEM, ruby.draw_ppem]);
        assert_eq!(
            typesetter
                .prepare([(u32::from('s'), true)], 1)
                .expect("a raster"),
            1
        );
        assert!(
            typesetter
                .atlas
                .get(glyph::Key {
                    code: u32::from('s'),
                    ppem: ruby.draw_ppem
                })
                .is_some()
        );
    }

    /// Each line's characters, for a 4 px advance and a wrap of `wrap`.
    fn lines_of(text: &str, wrap: i32) -> Vec<String> {
        lines_of_items(&chars(text), wrap)
    }

    fn lines_of_items(items: &[Item], wrap: i32) -> Vec<String> {
        let frame = Frame {
            left: 0,
            top: -1,
            height: 1000,
            wrap,
            line_height: 2,
        };
        let mut lines: Vec<String> = Vec::new();
        let mut top = None;
        for placed in layout(items, frame, Align::TOP, |_, _| 4) {
            if top != Some(placed.pen[1]) {
                lines.push(String::new());
                top = Some(placed.pen[1]);
            }
            let line = lines.last_mut().expect("a line was pushed");
            line.push(char::from_u32(placed.code).expect("a char"));
        }
        lines
    }

    #[test]
    fn a_control_code_ends_the_token_so_a_lone_quote_hangs_on_its_line() {
        let units = |text: &str| -> Vec<u16> { text.encode_utf16().collect() };
        let (cut, _) = items(&units("aa bb.\u{7}\u{9}\""));
        // The PC's lexer makes `bb.` and `"` two records across the voice's end (pages-15, `r_3_3n` 3759): the quote
        // may end a line, so it stays though the line is 28 px in a 24 px wrap.
        assert_eq!(lines_of_items(&cut, 24), ["aa bb.\""]);
        let (whole, _) = items(&units("aa bb.\""));
        assert_eq!(lines_of_items(&whole, 24), ["aa ", "bb.\""]);
    }

    #[test]
    fn a_closing_mark_that_overflows_hangs_on_its_line() {
        assert_eq!(lines_of("aa bb\u{3002}cc", 20), ["aa bb\u{3002}", "cc"]);
    }

    #[test]
    fn a_walk_back_to_the_lines_first_token_breaks_at_the_overflow() {
        assert_eq!(
            lines_of("aaaa\u{3001}\u{3005}", 20),
            ["aaaa\u{3001}", "\u{3005}"]
        );
        assert_eq!(lines_of("aaaaa(\u{3005}", 20), ["aaaaa", "(\u{3005}"]);
        assert_eq!(
            lines_of("aaaa\u{3005}\u{3005}", 20),
            ["aaaa\u{3005}", "\u{3005}"]
        );
    }

    #[test]
    fn a_wrapped_line_spreads_its_slack_between_tokens_and_the_last_line_does_not() {
        let frame = Frame {
            left: 0,
            top: -1,
            height: 100,
            wrap: 25,
            line_height: 2,
        };
        let placed = layout(&chars("aa bb cc"), frame, Align::TOP, |_, _| 4);
        let lefts: Vec<[i32; 2]> = placed.iter().map(|p| [p.pen[0], p.pen[1]]).collect();
        // Line 1 "aa bb " natural 20 (trailing space aside): slack 5 over 3 gaps = 1 each.
        assert_eq!(
            lefts,
            [
                [0, 0],
                [4, 0],
                [9, 0],
                [14, 0],
                [18, 0],
                [23, 0],
                [0, 3],
                [4, 3]
            ]
        );
    }

    /// The PC's breaker lets a space token overflow and sets a wrapped line's leading spaces 0 wide (`0x671660`,
    /// `0x6716a7`-`0x6716f6`): a two-space token at the wrap starts the next line, and the line's first word sits one
    /// gap in (main-30: one message of the game, its second line 1 px right of ours).
    #[test]
    fn two_spaces_at_the_wrap_start_the_next_line_0_wide() {
        let frame = Frame {
            left: 0,
            top: -1,
            height: 100,
            wrap: 30,
            line_height: 2,
        };
        let placed = layout(&chars("aaaaaa  bb c dd"), frame, Align::TOP, |_, _| 4);
        let lines: Vec<Vec<i32>> = [0, 3, 6]
            .map(|top| {
                placed
                    .iter()
                    .filter(|p| p.pen[1] == top)
                    .map(|p| p.pen[0])
                    .collect()
            })
            .into();
        // Line 2 "  bb c " natural 16 (leading and trailing spaces aside): slack 14 over 4 gaps = 3 each.
        assert_eq!(
            lines,
            [
                vec![0, 4, 8, 12, 16, 20],
                vec![0, 4, 3, 7, 14, 21, 28],
                vec![0, 4]
            ]
        );
    }

    /// reader-6: the PC's justify `0x672430` got a box 867 wide for the backlog's lines (the 869 px column less 2): line
    /// 1, three 281 px words and two 8 px spaces (natural 859), takes gaps of 8 / 5 = 1, not 10 / 5 = 2.
    #[test]
    fn a_backlog_line_is_justified_in_867_px() {
        let frame = Frame {
            left: BACKLOG_MESSAGE[0],
            top: 0,
            height: 0,
            wrap: BACKLOG_MESSAGE[1],
            line_height: 25,
        };
        let placed = layout(&chars("a a a a"), frame, Align::TOP, |code, _| {
            if code == u32::from(' ') { 8 } else { 281 }
        });
        let lefts: Vec<i32> = placed.iter().map(|p| p.pen[0]).collect();
        assert_eq!(lefts, [275, 557, 566, 848, 857, 1139, 275]);
    }

    #[test]
    fn an_italic_run_keeps_its_advances_and_wrap_and_only_its_glyphs_lean() {
        let frame = Frame {
            left: 0,
            top: -1,
            height: 100,
            wrap: 25,
            line_height: 2,
        };
        let units: Vec<u16> = "aa \u{7}\u{f}bb cc\u{7}\u{10} dd".encode_utf16().collect();
        let (with_codes, _) = items(&units);
        let italic = layout(&with_codes, frame, Align::TOP, |_, _| 4);
        let upright = layout(&chars("aa bb cc dd"), frame, Align::TOP, |_, _| 4);
        let pens = |placed: &[Placed]| placed.iter().map(|p| p.pen).collect::<Vec<_>>();
        assert_eq!(pens(&italic), pens(&upright));
        let leaning: String = italic
            .iter()
            .map(|p| if p.italic { 'i' } else { '-' })
            .collect();
        assert_eq!(leaning, "---iiiii---");
    }

    #[test]
    fn a_slanted_glyph_leans_15_degrees_about_its_own_bottom_and_its_edge_copies_alike() {
        let mut corners = crate::rect(10.0, 20.0, 14.0, 30.0);
        slant(&mut corners);
        let lean = 10.0 * 0.267_949_2;
        let expected = [
            [10.0 + lean, 20.0],
            [10.0, 30.0],
            [14.0 + lean, 20.0],
            [14.0, 30.0],
        ];
        for (corner, expected) in corners.iter().zip(expected) {
            assert!(
                (corner[0] - expected[0]).abs() < 1e-4
                    && corner[1].to_bits() == expected[1].to_bits()
            );
        }
        let glyph = Quad {
            source: Source::Texture(TextureId(0)),
            uv: [0.0, 0.0, 1.0, 1.0],
            corners,
            colour: [1.0; 4],
            program: Program::Texture,
            blend: Blend::Alpha,
            pc_texels: None,
        };
        for copy in edged(&[glyph], [1.0; 4], [0.0; 4], DISPLAY_SCALE) {
            let [top_left, bottom_left, ..] = copy.corners;
            assert!((top_left[0] - bottom_left[0] - lean).abs() < 1e-4);
        }
    }

    #[test]
    fn an_empty_paragraph_leaves_no_blank_line() {
        let frame = Frame {
            left: 0,
            top: -1,
            height: 100,
            wrap: 100,
            line_height: 2,
        };
        let mut items = chars("a");
        items.extend([Item::Newline, Item::Newline]);
        items.extend(chars("b"));
        items.push(Item::Newline);
        let tops: Vec<i32> = layout(&items, frame, Align::TOP, |_, _| 4)
            .iter()
            .map(|p| p.pen[1])
            .collect();
        assert_eq!(tops, [0, 3]);
    }

    #[test]
    fn a_closing_bracket_takes_the_word_before_it_to_the_next_line() {
        let frame = Frame {
            left: 0,
            top: 0,
            height: 100,
            wrap: 40,
            line_height: 2,
        };
        let starts = |text: &str| -> Vec<usize> {
            let placed = layout(&chars(text), frame, Align::TOP, |_, _| 4);
            (0..placed.len())
                .filter(|&i| i == 0 || placed[i].pen[1] != placed[i - 1].pen[1])
                .collect()
        };
        // Ten 4 px characters fill the 40 px line: `)` overflows and may not start a line, so `cd` goes with it.
        assert_eq!(starts("abc efg cd) x"), [0, 8]);
        // An opening bracket may not end a line, so it goes down with the word after it.
        assert_eq!(starts("ab efgh (cd"), [0, 8]);
        // A word after a space starts the next line as before.
        assert_eq!(starts("ab efghi cd"), [0, 9]);
    }

    #[test]
    fn hyphens_end_their_word_and_other_symbols_stand_alone() {
        let codes: Vec<u32> = "ab-cd\u{2014}e".chars().map(u32::from).collect();
        assert_eq!(tokens(&codes, &[]), [0..3, 3..5, 5..6, 6..7]);
    }

    #[test]
    fn a_segments_glyphs_start_a_slot_apart_and_each_fades_over_two_slots() {
        let records = 29;
        let slot = 1.0 / to_f32_count(records + 1);
        let near = |value: f32, expected: f32| (value - expected).abs() < 1e-5;
        assert!(near(reveal_alpha(0, records, 0.0), 0.0));
        assert!(near(reveal_alpha(0, records, slot), 0.5));
        assert!(near(reveal_alpha(0, records, 2.0 * slot), 1.0));
        assert!(near(reveal_alpha(3, records, 3.0 * slot), 0.0));
        assert!(near(reveal_alpha(records - 1, records, 1.0), 1.0));
        assert!(reveal_alpha(records - 1, records, 1.0 - slot) < 1.0);
    }

    #[test]
    fn a_segment_lasts_the_pcs_truncated_slots_at_each_speed() {
        let default = MESSAGE_SPEEDS[DEFAULT_MESSAGE_SPEED];
        assert_eq!(default, 50);
        // recorder-wine-6: 32 of 32 segments last 25 x (n + 1) ms at the default speed, n from 8 to 209.
        for (records, ms) in [(1, 50), (8, 225), (29, 750), (209, 5250)] {
            assert_eq!(reveal_ms(records, default), ms);
        }
        // 37 ms x (1 + 0.5 x 9) = 203.5, truncated.
        assert_eq!(reveal_ms(10, 37), 203);
        assert_eq!(reveal_ms(10, 110), 605);
        assert_eq!(reveal_ms(10, 0), 0);
    }

    #[test]
    fn message_173s_centring_puts_a_two_line_block_where_the_pc_does() {
        let items = chars("a");
        let two_lines = [items.clone(), vec![Item::Newline], items].concat();
        let tops = |align| -> Vec<i32> {
            layout(&two_lines, MESSAGE, align, |_, _| 10)
                .iter()
                .map(|p| p.pen[1])
                .collect()
        };
        // recorder-wine-6 page 2: block 74 high placed at 58 + (607 - 74) / 2 = 324, its first glyph 12 lower.
        assert_eq!(tops(Align::from_flags(0x11)), [336, 373]);
        assert_eq!(tops(Align::TOP), [70, 107]);
        assert_eq!(
            tops(Align::from_flags(0x22)),
            [58 + 607 - 74 + 12, 58 + 607 - 37 + 12]
        );
    }

    /// pages-6: `MALIE_FONTPOSITION(4)` sends message 173 with 4, flags 0x11; the PC's `text_place` then got a single
    /// line's block at x 71 of an 866 px wrap, 724 wide (`r_1_1b_c` 479.1). Each line of a wrapped paragraph is centred
    /// on its own, none justified (`0x671a8e`, `0x6725b2`).
    #[test]
    fn message_173s_centre_places_each_line_across_and_justifies_none() {
        let frame = Frame {
            left: 0,
            top: 0,
            height: 100,
            wrap: 25,
            line_height: 2,
        };
        let lefts = |align| -> Vec<i32> {
            layout(&chars("aa bb cc"), frame, align, |_, _| 4)
                .iter()
                .map(|p| p.pen[0])
                .collect()
        };
        // Line 1 "aa bb " natural 20, slack 5: centred at 2 with its spaces as they are; line 2 "cc", slack 17, at 8.
        assert_eq!(
            lefts(Align::from_flags(0x11)),
            [2, 6, 10, 14, 18, 22, 8, 12]
        );
        assert_eq!(lefts(Align::TOP), [0, 4, 9, 14, 18, 23, 0, 4]);
        assert_eq!(
            lefts(Align::from_flags(0x10)),
            [0, 4, 8, 12, 16, 20, 0, 4],
            "the block centred down only: its lines start at the left and are not justified"
        );
        let single = layout(&chars("x"), MESSAGE, Align::from_flags(0x11), |_, _| 724);
        assert_eq!(single[0].pen[0], MESSAGE.left + 71);
    }

    /// A made-up 3x2 picture: each texel's green ten times its index, red 7, blue 9, alpha 255.
    fn made_up_picture() -> Picture {
        let rgba: Vec<u8> = (0..6).flat_map(|index| [7, index * 10, 9, 255]).collect();
        super::picture(3, 2, &rgba)
    }

    #[test]
    fn a_picture_code_reads_as_its_own_item() {
        let units = [u16::from(b'a'), 0x06, 12, u16::from(b'b')];
        assert_eq!(
            items(&units),
            (
                vec![Item::Char(0x61), Item::Picture(12), Item::Char(0x62)],
                0
            )
        );
    }

    #[test]
    fn a_picture_is_a_token_of_its_own_that_breaks_a_word() {
        let mut items = chars("ab");
        items.push(Item::Picture(3));
        items.extend(chars("cd"));
        let width = |code: u32, _| if code >= PICTURE { 18 } else { 10 };
        let wrap = |wrap| Frame { wrap, ..MESSAGE };
        let placed = layout(&items, wrap(1000), Align::TOP, width);
        let lefts: Vec<i32> = placed
            .iter()
            .map(|place| place.pen[0] - MESSAGE.left)
            .collect();
        assert_eq!(lefts, [0, 10, 20, 38, 48]);
        // "ab" and the picture fill 38; "cd" no longer fits and moves alone, though it follows the picture unbroken.
        let placed = layout(&items, wrap(40), Align::TOP, width);
        let tops: Vec<i32> = placed.iter().map(|place| place.pen[1]).collect();
        assert_eq!(tops[..3], [tops[0]; 3]);
        assert!(tops[3] > tops[0] && tops[3] == tops[4]);
    }

    /// Needs `MARIE_GLYPH_FONT`, as above. Row 124: the PC fills message 27516's 83 inline images red (moving-12).
    #[test]
    fn a_picture_takes_the_message_colour() {
        let Some(font) = std::env::var_os("MARIE_GLYPH_FONT") else {
            eprintln!("skipped: set MARIE_GLYPH_FONT to draw a picture in a red page");
            return;
        };
        let font = std::fs::read(font).expect("the font reads");
        let mut window =
            Window::new(font.into(), [0.0; 2], &mut NoRenderer).expect("the window opens");
        let mut pictures: Vec<Option<Picture>> = (0..100).map(|_| None).collect();
        pictures[5] = Some(made_up_picture());
        window.set_pictures(pictures.into());
        let records = window
            .typesetter
            .page(&[Item::Picture(5)], MESSAGE, Align::TOP)
            .expect("a page");
        let quads = window
            .typesetter
            .quads(&records, TextureId(0), 1.0, [0.0; 2])
            .expect("quads");
        window.quad_records = vec![0; quads.len()];
        window.quads = quads;
        window.records = records;
        window.colour = [1.0, 0.0, 0.0];
        let mut display = Vec::new();
        let shown = Reveal {
            from: 1,
            to: 1,
            progress: 1.0,
        };
        window.extend(&mut display, shown, 1.0);
        let edged = *display.last().expect("the picture's fill");
        assert_eq!(edged.colour, [1.0, 0.0, 0.0, 1.0]);
        window.open_face = false;
        let mut display = Vec::new();
        window.extend(&mut display, shown, 1.0);
        assert_eq!(
            display,
            [edged],
            "OpenFace off: the fill alone, in its place"
        );
    }

    /// Needs `MARIE_GLYPH_FONT`, as above.
    #[test]
    fn a_picture_is_measured_placed_and_packed_as_the_pc_does() {
        let Some(font) = std::env::var_os("MARIE_GLYPH_FONT") else {
            eprintln!("skipped: set MARIE_GLYPH_FONT to set a picture in a line");
            return;
        };
        let font = std::fs::read(font).expect("the font reads");
        let mut typesetter = Typesetter::new(font.into(), LAYOUT_PPEM, DRAW_PPEM, ATLAS_SIZE)
            .expect("the font opens");
        let mut pictures: Vec<Option<Picture>> = (0..100).map(|_| None).collect();
        pictures[5] = Some(made_up_picture());
        typesetter.set_pictures(pictures.into());
        let mut line = chars("a");
        line.push(Item::Picture(5));
        line.extend(chars("a"));
        let records = typesetter.page(&line, MESSAGE, Align::TOP).expect("a page");
        let picture = records[1];
        assert!(is_picture(&picture));
        // Its advance is its width, its box its own size from the pen box's top.
        assert_eq!(picture.pen[2] - picture.pen[0], 3);
        assert_eq!(records[2].pen[0], picture.pen[2]);
        assert_eq!(
            picture.ink,
            [
                picture.pen[0],
                picture.pen[1],
                picture.pen[0] + 3,
                picture.pen[1] + 2
            ]
        );
        let quads = typesetter
            .quads(&records, TextureId(0), 1.0, [0.0; 2])
            .expect("quads");
        assert_eq!(quads.len(), 3);
        let slot = typesetter
            .atlas
            .get(key(&picture))
            .expect("the picture is packed");
        assert_eq!((slot.width, slot.height), (3, 2));
        let size = typesetter.atlas.size() as usize;
        let texel = |atlas: &glyph::Atlas, x: u32, y: u32| {
            let at = ((slot.y + y) as usize * size + (slot.x + x) as usize) * 4;
            atlas.rgba()[at..at + 4].to_vec()
        };
        assert_eq!(texel(&typesetter.atlas, 0, 0), [255, 255, 255, 0]);
        assert_eq!(texel(&typesetter.atlas, 2, 1), [255, 255, 255, 50]);
        // Cleared for a full page, the atlas takes the picture back from the pictures, not a glyph.
        typesetter.atlas.clear();
        typesetter
            .quads(&records, TextureId(0), 1.0, [0.0; 2])
            .expect("quads");
        assert_eq!(texel(&typesetter.atlas, 2, 1), [255, 255, 255, 50]);
    }
}
