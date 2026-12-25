//! A message's text once its control codes are read, its reveal, and the screens' labels. Labels are placed in the
//! PC's 1280x720 widget units.

use std::collections::HashMap;
use std::sync::Arc;

use gfx::{Blend, Program, Quad, Source, TextureId};

pub const FONT_SIZE: u32 = 20;
const LAYOUT_PPEM: u32 = 25;
pub const FONT: &str = "data/font/anticcezannepro.otf";
/// Display pixels per PC widget unit.
pub const DISPLAY_SCALE: f32 = 0.75;
const ATLAS_SIZE: u32 = 256;
const BASELINE: i32 = 22;
/// The PC's milliseconds per glyph by `MessageSpeed` index.
pub const MESSAGE_SPEEDS: [u32; 10] = [0, 110, 95, 80, 65, 50, 37, 24, 5, 0];
pub const DEFAULT_MESSAGE_SPEED: usize = 5;
/// Each glyph fades over `1 / softness` glyph slots, as on the PC.
const REVEAL_SOFTNESS: f32 = 0.5;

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

#[must_use]
pub fn reveal_alpha(index: usize, records: usize, progress: f32) -> f32 {
    let w = 1.0 - REVEAL_SOFTNESS;
    // Half of a small whole number is exact, so a plain sum rounds as a fused one. A fused one is a libm call on the
    // Vita.
    let past_first = to_f32_count(records.saturating_sub(1)) * w;
    let span = past_first + 1.0;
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

/// Records before `from` show whole, those from `to` on are not drawn, and those between fade in by `progress`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reveal {
    pub from: usize,
    pub to: usize,
    pub progress: f32,
}

impl Reveal {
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

/// The PC's container of a text block, with its wrap width and line height. A line is `line_height + line_height / 2`
/// high.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    pub left: i32,
    pub top: i32,
    pub height: i32,
    pub wrap: i32,
    pub line_height: i32,
}

impl Frame {
    /// The PC's container is the box less 2 px on the right and the bottom.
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Boxes {
    pub message: Frame,
    pub name: Option<Frame>,
}

pub const MESSAGE: Frame = Frame::from_box([203, 58, 868, 609]);

/// Message 173's flags byte. The high nibble places the block in its container's height, the low one each line across
/// the wrap width.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Align(u8);

impl Align {
    pub const TOP: Self = Self(0x00);
    pub const CENTRED: Self = Self(0x01);

    #[must_use]
    pub const fn from_flags(flags: u8) -> Self {
        Self(flags)
    }

    #[must_use]
    pub const fn flags(self) -> u8 {
        self.0
    }

    /// Centring halves with C's truncation, as on the PC.
    pub(crate) const fn block_top(self, top: i32, room: i32, height: i32) -> i32 {
        match self.0 >> 4 {
            1 => top + (room - height) / 2,
            2 => top + room - height,
            _ => top,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    Char(u32),
    /// A line feed or `07 04`: the paragraph ends.
    Newline,
    /// `07 06`: a click pause, where a reveal segment ends.
    Pause,
    /// `07 0F` (true) or `07 10` (false).
    Italic(bool),
    /// `07 01`. The base is the characters up to the first [`Item::Reading`].
    Ruby,
    Reading(u32),
    /// `06 n`: picture `n`, `screen/char/NN.png`, set in the line as a character.
    Picture(u32),
    /// Any other control code. It draws nothing but ends the token it follows, as on the PC.
    Code,
}

/// White, with the picture's green channel as its coverage, as the PC loads it.
pub type Picture = glyph::raster::Bitmap;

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

pub fn pictures(mut load: impl FnMut(&str) -> Option<Picture>) -> Arc<[Option<Picture>]> {
    (0..100)
        .map(|n| load(&format!("screen/char/{n:02}.png")))
        .collect()
}

const EDGE_COLOUR: [f32; 3] = [0.0, 0.0, 0.0];

/// Fill and edge share one alpha, truncated to a byte as on the PC. `None` when that byte is 0, since the PC draws no
/// such glyph.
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

pub(crate) fn label_groups(marks: &[crate::Mark]) -> Vec<&[Label]> {
    marks
        .iter()
        .filter_map(|mark| match &mark.text {
            crate::Text::Labels(group) => Some(group.as_slice()),
            crate::Text::Page | crate::Text::Options(_) | crate::Text::Backlog { .. } => None,
        })
        .collect()
}

pub(crate) fn in_marks_order(
    marks: &[crate::Mark],
    labelled: Vec<Vec<Quad>>,
    options: impl Fn(&[crate::story::OptionText]) -> Vec<Quad>,
    view: impl Fn(std::ops::Range<usize>, f32, f32) -> Vec<Quad>,
) -> Vec<Vec<Quad>> {
    let mut labelled = labelled.into_iter();
    marks
        .iter()
        .filter_map(|mark| match &mark.text {
            crate::Text::Page => None,
            crate::Text::Labels(_) => Some(labelled.next().unwrap_or_default()),
            crate::Text::Options(texts) => Some(options(texts)),
            crate::Text::Backlog {
                entries,
                shift,
                alpha,
            } => Some(view(entries.clone(), *shift, *alpha)),
        })
        .collect()
}

pub fn splice(
    list: &mut gfx::DrawList,
    marks: &[crate::Mark],
    page: impl Fn() -> Vec<Quad>,
    texts: &[Vec<Quad>],
) {
    let mut drawn = texts.iter();
    for mark in marks.iter().rev() {
        let Some(pass) = list.passes.get_mut(mark.pass) else {
            continue;
        };
        let quads = match mark.text {
            crate::Text::Page => page(),
            crate::Text::Labels(_) | crate::Text::Options(_) | crate::Text::Backlog { .. } => {
                drawn.next_back().cloned().unwrap_or_default()
            }
        };
        let index = mark.index.min(pass.quads.len());
        pass.quads.splice(index..index, quads);
    }
}

/// In PC widget units: `select.svg`'s `fontsize` 24 in `scale(0.8)` art on a 1024-wide page.
const LABEL_PPEM: u32 = 24;
const LABEL_DRAW_PPEM: u32 = 18;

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

/// Each glyph as the PC draws it: its eight [`EDGE`] copies, then itself moved to [`FILL`]. `unit` is display pixels
/// per glyph rect unit.
#[must_use]
pub fn edged(glyphs: &[Quad], fill: [f32; 4], edge: [f32; 4], unit: f32) -> Vec<Quad> {
    let mut out = Vec::with_capacity(glyphs.len() * (EDGE.len() + 1));
    for glyph in glyphs {
        push_edged(&mut out, glyph, fill, edge, unit);
    }
    out
}

fn push_edged(out: &mut Vec<Quad>, glyph: &Quad, fill: [f32; 4], edge: [f32; 4], unit: f32) {
    let copies = EDGE
        .iter()
        .map(|&offset| (offset, edge))
        .chain([(FILL, fill)]);
    // `mul_add` is a libm call on the Vita. The offsets are quarter units and `unit` is 0.75, so a plain add rounds
    // the same.
    for (offset, colour) in copies {
        out.push(shifted(glyph, offset, colour, unit));
    }
}

fn shifted(glyph: &Quad, offset: [f32; 2], colour: [f32; 4], unit: f32) -> Quad {
    let shift = [offset[0] * unit, offset[1] * unit];
    Quad {
        corners: glyph.corners.map(|[x, y]| [x + shift[0], y + shift[1]]),
        colour,
        ..*glyph
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    pub text: String,
    pub size: u32,
    /// Left, top, right, bottom in display pixels.
    pub rect: [f32; 4],
    pub shift: [f32; 2],
    pub slant: f32,
    pub colour: [f32; 4],
    pub opacity: f32,
    pub centred: bool,
    pub caret: Option<Caret>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Caret {
    pub top: f32,
    pub size: [f32; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Sizes {
    layout_ppem: u32,
    draw_ppem: u32,
    baseline: i32,
}

struct Letter {
    key: glyph::Key,
    ink: [i32; 4],
}

struct Typesetter {
    face: glyph::Face,
    /// Pen width and ink box `[left, top, right, bottom]` from the baseline's pen origin, by layout size and code
    /// point.
    metrics: HashMap<(u32, u32), (i32, [i32; 4])>,
    atlas: glyph::Atlas,
}

impl Typesetter {
    fn new(font: Arc<[u8]>) -> Result<Self, String> {
        Ok(Self {
            face: glyph::Face::new(font).map_err(|error| format!("font: {error:?}"))?,
            metrics: HashMap::new(),
            atlas: glyph::Atlas::new(ATLAS_SIZE),
        })
    }

    /// The PC rounds each advance up.
    fn metrics(&mut self, code: u32, layout_ppem: u32) -> Result<(i32, [i32; 4]), glyph::Error> {
        if let Some(&metrics) = self.metrics.get(&(layout_ppem, code)) {
            return Ok(metrics);
        }
        self.face.set_pixel_size(layout_ppem)?;
        let loaded = self.face.load(code)?;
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

    /// The inked letters, half the text size below 0, and the line's width. The PC lays a label out by UTF-16 unit, so
    /// a character past the BMP is two `.notdef` boxes.
    fn line(&mut self, text: &str, sizes: Sizes) -> Result<(Vec<Letter>, i32), glyph::Error> {
        let origin = sizes.layout_ppem.cast_signed() / 2 + sizes.baseline;
        let mut letters = Vec::new();
        let mut pen = 0;
        for unit in text.encode_utf16() {
            let code = u32::from(unit);
            let (width, [left, top, right, bottom]) = self.metrics(code, sizes.layout_ppem)?;
            if right > left && bottom > top {
                letters.push(Letter {
                    key: glyph::Key {
                        code,
                        ppem: sizes.draw_ppem,
                    },
                    ink: [pen + left, origin + top, pen + right, origin + bottom],
                });
            }
            pen += width;
        }
        Ok((letters, pen))
    }

    fn quads(
        &mut self,
        letters: &[Letter],
        texture: TextureId,
        offset: [f32; 2],
    ) -> Result<Vec<Quad>, String> {
        let size = to_f32(self.atlas.size());
        let place = |value: i32, offset: f32| to_f32_signed(value).mul_add(DISPLAY_SCALE, offset);
        letters
            .iter()
            .map(|letter| {
                let slot = self.slot(letter.key)?;
                let [left, top, right, bottom] = letter.ink;
                Ok(Quad {
                    source: Source::Texture(texture),
                    uv: [
                        to_f32(slot.x) / size,
                        to_f32(slot.y) / size,
                        to_f32(slot.x + slot.width) / size,
                        to_f32(slot.y + slot.height) / size,
                    ],
                    corners: crate::rect(
                        place(left, offset[0]),
                        place(top, offset[1]),
                        place(right, offset[0]),
                        place(bottom, offset[1]),
                    ),
                    colour: [1.0; 4],
                    program: Program::Texture,
                    blend: Blend::Alpha,
                    pc_texels: None,
                })
            })
            .collect()
    }

    fn slot(&mut self, key: glyph::Key) -> Result<glyph::Slot, String> {
        if let Some(slot) = self.atlas.get(key) {
            return Ok(slot);
        }
        let failed = |error: glyph::Error| format!("{error:?}");
        self.face.set_pixel_size(key.ppem).map_err(failed)?;
        let loaded = self.face.load(key.code).map_err(failed)?;
        let bitmap = glyph::raster::render(&loaded.outline())
            .map_err(|_| format!("code point {} does not draw", key.code))?;
        self.atlas
            .insert(key, &bitmap)
            .ok_or_else(|| "the labels overflow the atlas".to_owned())
    }
}

pub struct Labels {
    typesetter: Typesetter,
    /// The glyphs sample `texture` and the next layout writes `spare`: writing one the GPU still reads would wait for
    /// it.
    texture: TextureId,
    spare: TextureId,
    placed: Vec<(String, u32, [f32; 4], bool)>,
    glyphs: Vec<Vec<Quad>>,
    ends: Vec<f32>,
    white: [f32; 2],
}

const WHITE: glyph::Key = glyph::Key {
    code: u32::MAX,
    ppem: 0,
};

impl Labels {
    pub fn new<R: gfx::Renderer>(font: Arc<[u8]>, renderer: &mut R) -> Result<Self, String>
    where
        R::Error: core::fmt::Debug,
    {
        let typesetter = Typesetter::new(font)?;
        let mut upload = || {
            renderer
                .upload(ATLAS_SIZE, ATLAS_SIZE, typesetter.atlas.rgba())
                .map_err(|error| format!("label atlas: {error:?}"))
        };
        let (texture, spare) = (upload()?, upload()?);
        Ok(Self {
            typesetter,
            texture,
            spare,
            placed: Vec::new(),
            glyphs: Vec::new(),
            ends: Vec::new(),
            white: [0.0; 2],
        })
    }

    #[must_use]
    pub const fn atlas(&self) -> (TextureId, &glyph::Atlas) {
        (self.texture, &self.typesetter.atlas)
    }

    /// Typesets onto the other texture when a text or a box changed. Call it once a submitted frame, so no frame in
    /// flight reads that texture.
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
            core::mem::swap(&mut self.texture, &mut self.spare);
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
                        corners: glyph.corners.map(|[x, y]| {
                            let lean = (label.rect[3] - y) * label.slant;
                            [x + lean + label.shift[0], y + label.shift[1]]
                        }),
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

    fn typeset(&mut self, placed: &[(String, u32, [f32; 4], bool)]) -> Result<(), String> {
        // A screen's labels share the atlas, so a later one must not evict an earlier one's glyphs.
        self.typesetter.atlas.clear();
        self.glyphs.clear();
        self.ends.clear();
        for (text, size, [left, top, right, bottom], centred) in placed {
            let (letters, width) = self
                .typesetter
                .line(text, label_sizes(*size))
                .map_err(|error| format!("label {text:?}: {error:?}"))?;
            let widget = [right - left, bottom - top].map(|side| side / DISPLAY_SCALE);
            let [x, y] = if *centred {
                label_pen(widget, to_f32_signed(width), to_f32(*size))
            } else {
                [0.0, 0.0]
            };
            let offset = [
                x.mul_add(DISPLAY_SCALE, *left),
                y.mul_add(DISPLAY_SCALE, *top),
            ];
            let glyphs = self
                .typesetter
                .quads(&letters, self.texture, offset)
                .map_err(|error| format!("label {text:?}: {error}"))?;
            self.glyphs.push(glyphs);
            self.ends
                .push(to_f32_signed(width).mul_add(DISPLAY_SCALE, offset[0]));
        }
        // Packed last, so no label's overflow clears it. At three texels a side the centre one's samples are all
        // white.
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

/// The top-left of a centred line in the widget's pixels. The PC centres a block half a size taller, the room for
/// ruby, in the widget less 2 px a side, truncated.
fn label_pen(widget: [f32; 2], width: f32, size: f32) -> [f32; 2] {
    let block = [width, size + (size / 2.0).trunc()];
    [0, 1].map(|axis| ((widget[axis].round() - 2.0 - block[axis]) / 2.0).trunc())
}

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

#[must_use]
pub fn items(units: &[u16]) -> (Vec<Item>, usize) {
    let (out, skipped, _, _) = items_and_voices(units);
    (out, skipped)
}

#[must_use]
pub fn voiced_items(units: &[u16]) -> (Vec<Item>, Vec<usize>) {
    let (items, _, voices, _) = items_and_voices(units);
    (items, voices)
}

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
                // Ruby: base text up to a line feed, then the reading up to NUL.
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BacklogText {
    pub items: Vec<Item>,
    pub name: Option<String>,
    /// The low nibble of the page's text flags. The PC aligns each line by itself.
    pub align: Align,
    /// As the PC splits them: a range ends at a `0A` and at a voice code, not at `07 04` or a click pause. One with no
    /// letter but U+3000 is dropped.
    pub ranges: Vec<BacklogRange>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BacklogRange {
    pub letters: [usize; 2],
    pub voice: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BacklogItem {
    pub lines: [usize; 2],
    pub voice: Option<usize>,
}

impl BacklogText {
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

pub(crate) fn backlog_items(line_of: &[usize], ranges: &[BacklogRange]) -> Vec<BacklogItem> {
    let last_line = line_of.iter().copied().max().unwrap_or(0);
    // A reading may follow letters of the line under its own, so take the least and the greatest.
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

#[cfg(test)]
mod tests {
    use super::*;

    fn chars(text: &str) -> Vec<Item> {
        text.chars().map(|c| Item::Char(u32::from(c))).collect()
    }

    #[test]
    fn a_label_stands_where_the_pc_placed_its_richtexts() {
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

    #[test]
    fn message_text_alpha_is_the_byte_the_pc_truncates() {
        let progress = 19.0 / 300.0;
        let colours = colours([1.0; 3], reveal_alpha(0, 11, progress));
        assert_eq!(
            colours.map(|(fill, edge)| (fill[3], edge[3])),
            Some((96.0 / 255.0, 96.0 / 255.0))
        );
    }

    fn ruby(base: &str, reading: &str) -> Vec<Item> {
        let mut items = vec![Item::Ruby];
        items.extend(chars(base));
        items.extend(reading.chars().map(|c| Item::Reading(u32::from(c))));
        items
    }

    #[test]
    fn a_message_reads_its_ruby_base_then_its_reading() {
        let units: Vec<u16> = "q\u{7}\u{1}ab\nr\0z\0".encode_utf16().collect();
        let mut expected = chars("q");
        expected.extend(ruby("ab", "r"));
        expected.extend(chars("z"));
        assert_eq!(items(&units), (expected, 0));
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
        for (records, ms) in [(1, 50), (8, 225), (29, 750), (209, 5250)] {
            assert_eq!(reveal_ms(records, default), ms);
        }
        assert_eq!(reveal_ms(10, 37), 203);
        assert_eq!(reveal_ms(10, 110), 605);
        assert_eq!(reveal_ms(10, 0), 0);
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
}
