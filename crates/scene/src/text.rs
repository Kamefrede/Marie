//! What a message's text holds once its control codes are read, how it reveals, and the screens' labels in the player's
//! font. [`crate::story`] lays the story text out.
//!
//! Labels are placed in the PC's 1280x720 widget units, whatever the back buffer.

use std::collections::HashMap;
use std::sync::Arc;

use gfx::{Blend, Program, Quad, Source, TextureId};

/// The PC's configured `FontSize` (`0x65f840`'s default), which message 105 overrides.
pub const FONT_SIZE: u32 = 20;
/// The PC's layout font size, its pixel size before any back-buffer scale (architecture, Text).
const LAYOUT_PPEM: u32 = 25;
/// The message font.
pub const FONT: &str = "data/font/anticcezannepro.otf";
/// Display pixels per PC widget unit: the PC lays out at 1280 wide, the display is 960.
pub const DISPLAY_SCALE: f32 = 0.75;
/// The glyph atlas's side in texels. Its RGBA bytes, 256 KiB, are the text's texture budget.
const ATLAS_SIZE: u32 = 256;
/// The baseline below a line's top. The PC's ink boxes hang off it.
const BASELINE: i32 = 22;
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
    // A half of a small whole number is exact, so a plain sum rounds as a fused one, a libm call on the Vita, would.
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
            crate::Text::Labels(_) | crate::Text::Options(_) | crate::Text::Backlog { .. } => {
                drawn.next_back().cloned().unwrap_or_default()
            }
        };
        let index = mark.index.min(pass.quads.len());
        pass.quads.splice(index..index, quads);
    }
}

/// A choice option's font size in PC widget units: `select.svg`'s richtext `fontsize` 24 in its `scale(0.8)` art on
/// the 1024-wide page, 24 x 0.8 x 1280 / 1024.
const LABEL_PPEM: u32 = 24;
/// Its bitmaps at the display's scale, 24 x 0.75.
const LABEL_DRAW_PPEM: u32 = 18;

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
    /// How far the letters lean right for each pixel up from the box's bottom, 0 for upright ones.
    pub slant: f32,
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

/// A label's sizes: its font's and its glyph bitmaps' in pixels, and the baseline below a pen box's top.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Sizes {
    layout_ppem: u32,
    draw_ppem: u32,
    baseline: i32,
}

/// A label's character on its line: its atlas key and its ink box in widget units.
struct Letter {
    key: glyph::Key,
    ink: [i32; 4],
}

/// Sets labels a line each and draws them from a glyph atlas whose bitmaps are rasterised at the draw size.
struct Typesetter {
    face: glyph::Face,
    /// Pen width and ink box `[left, top, right, bottom]` from the pen origin on the baseline, per layout size and
    /// code point.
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

    /// The code point's pen width and ink box; the PC rounds each advance up.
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

    /// `text`'s inked letters on one line, half the text size below 0, and the line's width. The PC lays a label out a
    /// UTF-16 unit at a time: a character past the BMP is two `.notdef` boxes.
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

    /// One quad per letter, sampling `texture`, the atlas's texture, and placing the glyph over its ink box at the
    /// display's scale, moved by `offset` display pixels. A glyph missing from the atlas is rasterised into it.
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

    /// `key`'s place in the atlas, rasterised into it when it is not there yet.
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

/// The open screen's richtexts, typeset at their sizes into their own atlas.
pub struct Labels {
    typesetter: Typesetter,
    /// The one the glyphs sample, and the one the next layout writes: the GPU may still read the first when the texts
    /// change, and a write there would wait for it.
    texture: TextureId,
    spare: TextureId,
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

    /// The labels' atlas texture and the atlas packed into it.
    #[must_use]
    pub const fn atlas(&self) -> (TextureId, &glyph::Atlas) {
        (self.texture, &self.typesetter.atlas)
    }

    /// The quads of each group of `groups`, typesetting them onto the other texture when their texts or boxes changed.
    /// Called once a submitted frame, so no frame in flight reads that texture.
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
/// The PC centres a block half a size taller than the line, the room for ruby that [`Typesetter::line`] too leaves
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
