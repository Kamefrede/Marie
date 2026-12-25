//! The scene model: layers, tweens and transitions, turned into a [`DrawList`] for one frame time.
//!
//! In the comments, "the PC" is the original Windows game, whose picture Marie follows.

pub mod filter;
mod hash;
pub mod page;
pub mod probe;
pub mod screen;
pub mod story;
pub mod text;

use format::dzi::Level;
use format::tf::Aspect;
use gfx::{
    Blend, CaptureSlot, DrawList, Filter, HEIGHT, Pass, PcTexels, Program, Quad, Rgba, Source,
    Target, TextureId, WIDTH,
};

pub type Micros = u64;

/// The picture area in display pixels. It stands for the PC's 1280x720 back buffer.
pub const AREA_TOP: f32 = 2.0;
pub const AREA_HEIGHT: f32 = 540.0;
const AREA_UV: [f32; 4] = [
    0.0,
    AREA_TOP / to_f32(HEIGHT as u64),
    1.0,
    (AREA_TOP + AREA_HEIGHT) / to_f32(HEIGHT as u64),
];

const STANDARD: f32 = 0.75;

/// The 4:3 stage's level-of-detail bias, log2(0.75) to the nearest eighth. Its pictures have 4/3 the texels a pixel of
/// the PC's 4:3 view.
const STANDARD_BIAS_EIGHTHS: i8 = -3;

/// The first `staged` layers are placed for the 16:9 stage. The PC shows 800x450 of the page at 1.2 there and 800x600
/// at 0.9 in 4:3, about the same centre.
fn fit_stage(layers: &mut Vec<Layer>, staged: usize) {
    let staged = staged.min(layers.len());
    if staged == 0 {
        return;
    }
    for layer in &mut layers[..staged] {
        shrink(layer);
    }
    layers.splice(staged..staged, bars());
}

fn shrink(layer: &mut Layer) {
    if let Content::Crossfade(crossfade) = &mut layer.content {
        for picture in crossfade.old.iter_mut().chain(&mut crossfade.new) {
            shrink(picture);
        }
        if let Some(rule) = &mut crossfade.rule {
            rule.mask.aspect = Aspect::Standard;
        }
        return;
    }
    if let Some(reframe) = layer.standard.take() {
        reframe.apply(layer);
    }
    let centre = [to_f32(WIDTH.into()) / 2.0, AREA_TOP + AREA_HEIGHT / 2.0];
    layer.scale = layer.scale.map(|scale| scale * STANDARD);
    layer.offset =
        [0, 1].map(|axis| STANDARD.mul_add(layer.offset[axis] - centre[axis], centre[axis]));
}

const fn bar_width() -> f32 {
    to_f32(WIDTH as u64) * (1.0 - STANDARD) / 2.0
}

fn bars() -> impl Iterator<Item = Layer> {
    let [width, height] = [WIDTH, HEIGHT].map(|extent| to_f32(extent.into()));
    let bar = bar_width();
    let sides = [[0.0, bar], [width - bar, width]];
    sides.into_iter().map(move |[left, right]| Layer {
        content: Content::Fill {
            colour: [0, 0, 0, 255],
            rect: [left, 0.0, right, height],
        },
        scale: [1.0; 2],
        turn: 0.0,
        offset: [0.0; 2],
        opacity: Tween::constant(1.0),
        blend: Blend::Alpha,
        filter: None,
        standard: None,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ease {
    Linear,
    OutSine,
    /// Tweener's `easeOutExpo`, scaled by 1.001 until the end as the PC runs it.
    OutExpo,
    InSine,
    InOutSine,
    OutCubic,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tween {
    pub start: Micros,
    pub duration: Micros,
    pub from: f32,
    pub to: f32,
    pub ease: Ease,
}

impl Tween {
    #[must_use]
    pub const fn constant(value: f32) -> Self {
        Self {
            start: 0,
            duration: 0,
            from: value,
            to: value,
            ease: Ease::Linear,
        }
    }

    #[must_use]
    pub fn at(&self, time: Micros) -> f32 {
        if time >= self.start + self.duration {
            return self.to;
        }
        if time <= self.start {
            return self.from;
        }
        let linear = to_f32(time - self.start) / to_f32(self.duration);
        let progress = match self.ease {
            Ease::Linear => linear,
            Ease::OutSine => (linear * core::f32::consts::FRAC_PI_2).sin(),
            Ease::OutExpo => 1.001 * (1.0 - (-10.0 * linear).exp2()),
            Ease::InSine => 1.0 - (linear * core::f32::consts::FRAC_PI_2).cos(),
            Ease::InOutSine => (1.0 - (linear * core::f32::consts::PI).cos()) / 2.0,
            Ease::OutCubic => 1.0 - (1.0 - linear).powi(3),
        };
        (self.to - self.from).mul_add(progress, self.from)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tile {
    pub texture: TextureId,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    /// The size drawn from the texture's top-left, less than the whole where a padded tile crosses the picture's edge.
    pub shown: [u32; 2],
    /// Texels of the neighbouring tiles around the shown ones, on each side.
    pub border: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    /// `rect` is left, top, right, bottom in layer units.
    Fill {
        colour: Rgba,
        rect: [f32; 4],
    },
    Picture(Vec<Tile>),
    /// `hole` is left, top, right, bottom in picture pixels.
    Holed {
        tiles: Vec<Tile>,
        hole: [f32; 4],
    },
    /// `part` is left, top, right, bottom in picture pixels.
    Part {
        tiles: Vec<Tile>,
        part: [f32; 4],
    },
    Movie {
        tile: Tile,
        start: Micros,
        length: Micros,
        once: bool,
    },
    Capture(CaptureSlot),
    Crossfade(Crossfade),
    /// The message window's art and the page text. Without this layer they draw over every layer.
    Window,
    Labels(Vec<text::Label>),
    Options(Vec<story::OptionText>),
    /// `shift` is the display y of the first entry's top.
    Backlog {
        entries: core::ops::Range<usize>,
        shift: f32,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Text {
    Page,
    Labels(Vec<text::Label>),
    Options(Vec<story::OptionText>),
    Backlog {
        entries: core::ops::Range<usize>,
        shift: f32,
        alpha: f32,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub pass: usize,
    pub index: usize,
    pub text: Text,
}

/// `old` and `new` are summed premultiplied into `slot`, weighted `1 - progress` and `progress`.
#[derive(Clone, Debug, PartialEq)]
pub struct Crossfade {
    pub slot: CaptureSlot,
    pub progress: Tween,
    pub old: Vec<Layer>,
    pub new: Vec<Layer>,
    pub rule: Option<Rule>,
}

/// A change through a rule picture (`mask-src`).
///
/// The slot starts from the layers under the change, as on the PC, so a translucent new texel shows them. Its alpha
/// holds `255 - m` of mask byte `m`, because the draw weighs by `255 - alpha + sweep`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rule {
    pub mask: Mask,
    pub slot: CaptureSlot,
}

const HALF_MS: Micros = 500;

pub const MOVIE_FPS: u64 = 30;

/// The packet the PC shows `elapsed` after a movie starts, counted on across loops. Its decoder uploads packet k + 1
/// at packet k's time, one packet early.
#[must_use]
pub fn movie_packet(packets: &[Micros], length: Micros, elapsed: Micros, once: bool) -> u64 {
    if length == 0 {
        return 0;
    }
    let loops = elapsed / length;
    let since = elapsed % length;
    let shown = packets.partition_point(|&time| time <= since);
    let count = loops * packets.len() as u64 + shown as u64;
    if once {
        count.min(packets.len().saturating_sub(1) as u64)
    } else {
        count
    }
}

#[must_use]
pub fn movie_packet_index(
    packets: &[Micros],
    length: Micros,
    elapsed: Micros,
    once: bool,
) -> usize {
    let count = movie_packet(packets, length, elapsed, once);
    let index = count % (packets.len().max(1) as u64);
    usize::try_from(index).unwrap_or(0)
}

/// The shown count after a frame stamped `since` past the first packet. Only a fall of more than half the file is a
/// new loop, since a frame can come one packet early.
#[must_use]
pub fn movie_shown(packets: &[Micros], shown: u64, since: Micros) -> u64 {
    let count = packets.len() as u64;
    if count == 0 {
        return shown;
    }
    let half_frame = 1_000_000 / MOVIE_FPS / 2;
    let index = packets
        .partition_point(|&time| time < since + half_frame)
        .saturating_sub(1) as u64;
    let (loops, shown_index) = (shown / count, shown % count);
    let looped = shown_index > index + count / 2;
    (loops + u64::from(looped)) * count + index
}

/// Takes decoded frames until the shown count reaches `count`, and returns the takes. A second take waits for the GPU,
/// so `empty_gap` remembers when one found nothing.
///
/// `trail` packets behind are left alone. Without sound the Vita's player can hand out two packets every second frame,
/// and taking both would drop half the pictures.
pub fn take_movie_frames<E>(
    packets: &[Micros],
    count: u64,
    shown: &mut u64,
    empty_gap: &mut u64,
    trail: u64,
    mut take: impl FnMut(bool) -> Result<Option<Micros>, E>,
) -> Result<u32, E> {
    let mut takes = 0;
    while count > *shown && takes < 2 {
        let second = takes == 1;
        let gap = count - *shown;
        if second {
            if gap <= trail {
                break;
            }
            *empty_gap = (*empty_gap).min(gap);
            if *empty_gap > 0 && gap <= *empty_gap {
                break;
            }
        }
        let before = *shown;
        let Some(since) = take(second)? else {
            if second {
                *empty_gap = gap;
            }
            break;
        };
        takes += 1;
        *shown = movie_shown(packets, *shown, since);
        if *shown == before {
            if second {
                *empty_gap = gap;
            }
            break;
        }
    }
    if count <= *shown {
        *empty_gap = 0;
    }
    Ok(takes)
}

impl Layer {
    #[must_use]
    pub fn tiles(&self) -> &[Tile] {
        match &self.content {
            Content::Picture(tiles)
            | Content::Holed { tiles, .. }
            | Content::Part { tiles, .. } => tiles,
            Content::Movie { tile, .. } => core::slice::from_ref(tile),
            Content::Fill { .. }
            | Content::Capture(_)
            | Content::Crossfade(_)
            | Content::Window
            | Content::Labels(_)
            | Content::Options(_)
            | Content::Backlog { .. } => &[],
        }
    }

    pub const fn start_movie(&mut self, time: Micros) {
        if let Content::Movie { start, .. } = &mut self.content {
            *start = time;
        }
    }

    pub const fn play_once(&mut self) {
        if let Content::Movie { once, .. } = &mut self.content {
            *once = true;
        }
    }

    pub const fn end_movie(&mut self, time: Micros) {
        if let Content::Movie { start, length, .. } = &mut self.content {
            *length = time.saturating_sub(*start);
        }
    }

    #[must_use]
    pub const fn movie_end(&self) -> Option<Micros> {
        match self.content {
            Content::Movie {
                start,
                length,
                once: true,
                ..
            } => Some(start + length),
            _ => None,
        }
    }
}

impl Content {
    #[must_use]
    pub fn fill(colour: Rgba) -> Self {
        Self::Fill {
            colour,
            rect: [0.0, 0.0, to_f32(WIDTH.into()), to_f32(HEIGHT.into())],
        }
    }
}

/// `scale` is per axis, negative to mirror. `turn` is in radians clockwise about the content's origin. `offset` is in
/// display pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    pub content: Content,
    pub scale: [f32; 2],
    pub turn: f32,
    pub offset: [f32; 2],
    pub opacity: Tween,
    pub blend: Blend,
    pub filter: Option<Filter>,
    pub standard: Option<Reframe>,
}

/// How a picture's `4:3` line places it against its `16:9` one, in content units. Point `c` goes where the 16:9 place
/// puts `scale * c + offset`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reframe {
    scale: [f32; 2],
    offset: [f32; 2],
}

impl Reframe {
    #[must_use]
    pub fn between(wide: ([f32; 2], [f32; 2]), standard: ([f32; 2], [f32; 2])) -> Option<Self> {
        (wide != standard).then(|| Self {
            scale: [0, 1].map(|axis| standard.0[axis] / wide.0[axis]),
            offset: [0, 1].map(|axis| (standard.1[axis] - wide.1[axis]) / wide.0[axis]),
        })
    }

    fn apply(self, layer: &mut Layer) {
        let (sin, cos) = layer.turn.sin_cos();
        let [x, y] = [0, 1].map(|axis| layer.scale[axis] * self.offset[axis]);
        layer.offset[0] += cos.mul_add(x, -sin * y);
        layer.offset[1] += sin.mul_add(x, cos * y);
        layer.scale = [0, 1].map(|axis| layer.scale[axis] * self.scale[axis]);
    }
}

const PC_SIZE: [f32; 2] = [1280.0, 720.0];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mask {
    pub texture: TextureId,
    pub size: [u32; 2],
    pub aspect: Aspect,
}

impl Mask {
    /// Direct3D 9 samples pixel j at j instead of j + 0.5, and the PC's uv starts half a texel in. The last PC row and
    /// column read past the mask.
    fn uv(self) -> [f32; 4] {
        let [u, v] = [0, 1].map(|axis| {
            let size = to_f32(self.size[axis].into());
            let start = 0.5 - 0.5 * size / PC_SIZE[axis];
            let texture = size + 1.0;
            [start / texture, (start + size) / texture]
        });
        let past = match self.aspect {
            Aspect::Wide => 0.0,
            Aspect::Standard => (u[1] - u[0]) * (1.0 / STANDARD - 1.0) / 2.0,
        };
        [u[0] - past, v[0], u[1] + past, v[1]]
    }
}

/// Pads the mask with what the PC's texture holds past it: the last column again, and a transparent row below.
/// `texels` holds `size[1] + 1` rows, `pitch` bytes apart.
pub fn pad_mask(texels: &mut [u8], pitch: usize, size: [u32; 2]) {
    let [width, height] = size.map(|extent| extent as usize);
    for row in texels.chunks_exact_mut(pitch).take(height) {
        row.copy_within((width - 1) * 4..width * 4, width * 4);
    }
    texels[height * pitch..height * pitch + (width + 1) * 4].fill(0);
}

/// The old screen, captured at `captured` and faded out over the new one.
///
/// It covers the screen whole until the progress starts, as on the PC. The capture's alpha holds the mask's red, so the
/// fade samples one texture.
#[derive(Clone, Debug, PartialEq)]
pub struct Overlap {
    pub slot: CaptureSlot,
    pub captured: Micros,
    pub mask: Option<Mask>,
    pub progress: Tween,
    pub old: Vec<Layer>,
    pub blur: Option<CaptureSlot>,
    pub staged: usize,
    /// The old window of a screen's sweep. `None` for a story change, which sweeps the pictures under the page.
    pub window: Option<Vec<Layer>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Effect {
    pub slot: CaptureSlot,
    pub start: Micros,
    pub layers: Vec<Layer>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Scene {
    pub white: TextureId,
    /// Bottom first.
    pub layers: Vec<Layer>,
    pub window: Vec<Layer>,
    pub overlap: Option<Overlap>,
    pub effect: Option<Effect>,
    /// Layers are placed for 16:9 whatever this is.
    pub aspect: Aspect,
    pub staged: usize,
}

impl Scene {
    #[must_use]
    pub const fn new(white: TextureId) -> Self {
        Self {
            white,
            layers: Vec::new(),
            window: Vec::new(),
            overlap: None,
            effect: None,
            aspect: Aspect::Wide,
            staged: 0,
        }
    }

    pub fn begin_overlap(
        &mut self,
        captured: Micros,
        start: Micros,
        duration: Micros,
        slot: CaptureSlot,
        mask: Option<Mask>,
    ) {
        self.overlap = Some(Overlap {
            slot,
            captured,
            mask,
            progress: Tween {
                start,
                duration,
                from: 0.0,
                to: 1.0,
                ease: Ease::Linear,
            },
            old: core::mem::take(&mut self.layers),
            blur: None,
            staged: core::mem::take(&mut self.staged),
            window: None,
        });
    }

    pub fn begin_sweep(
        &mut self,
        captured: Micros,
        start: Micros,
        duration: Micros,
        slot: CaptureSlot,
        mask: Option<Mask>,
    ) {
        let window = self.window.clone();
        self.begin_overlap(captured, start, duration, slot, mask);
        if let Some(overlap) = &mut self.overlap {
            overlap.window = Some(window);
        }
    }

    pub fn begin_shade(
        &mut self,
        captured: Micros,
        start: Micros,
        duration: Micros,
        slot: CaptureSlot,
        blur: CaptureSlot,
    ) {
        self.begin_overlap(captured, start, duration, slot, None);
        if let Some(overlap) = &mut self.overlap {
            overlap.blur = Some(blur);
        }
    }

    /// A movie that plays once stops one period before its end. The clock runs half a millisecond ahead, since a
    /// packet's rounded time can fall just after its frame.
    #[must_use]
    pub fn movie_clocks(&self, time: Micros) -> Vec<(TextureId, Micros, bool)> {
        let old = self.overlap.iter().flat_map(|overlap| &overlap.old);
        self.layers
            .iter()
            .chain(old)
            .filter_map(|layer| match layer.content {
                Content::Movie {
                    tile,
                    start,
                    length,
                    once,
                } => {
                    let clock = time.saturating_sub(start) + HALF_MS;
                    let end = length.saturating_sub(1_000_000 / MOVIE_FPS + 1);
                    let clock = if once { clock.min(end) } else { clock };
                    Some((tile.texture, clock, once))
                }
                Content::Fill { .. }
                | Content::Picture(_)
                | Content::Holed { .. }
                | Content::Part { .. }
                | Content::Capture(_)
                | Content::Crossfade(_)
                | Content::Window
                | Content::Labels(_)
                | Content::Options(_)
                | Content::Backlog { .. } => None,
            })
            .collect()
    }

    /// Whether the frame at `time` fills a capture that later frames sample. Such a frame must be drawn even when the
    /// device falls behind.
    #[must_use]
    pub fn captures(&self, time: Micros) -> bool {
        self.overlap.as_ref().is_some_and(|overlap| {
            overlap.captured == time
                || (overlap.blur.is_some()
                    && time > overlap.captured
                    && time < overlap.progress.start + overlap.progress.duration)
        }) || self
            .effect
            .as_ref()
            .is_some_and(|effect| effect.start == time)
    }

    #[must_use]
    pub fn frame(&self, time: Micros) -> DrawList {
        self.marked_frame(time).0
    }

    #[must_use]
    pub fn marked_frame(&self, time: Micros) -> (DrawList, Vec<Mark>) {
        match self.aspect {
            Aspect::Wide => self.placed_frame(time),
            Aspect::Standard => self.on_standard().placed_frame(time),
        }
    }

    /// A running capture is taken again and an `<ef>` ends, since each holds the display in its old shape.
    pub fn switch(&mut self, aspect: Aspect, time: Micros) {
        if self.aspect == aspect {
            return;
        }
        self.aspect = aspect;
        self.effect = None;
        if let Some(overlap) = &mut self.overlap {
            overlap.captured = overlap.captured.max(time);
        }
    }

    fn on_standard(&self) -> Self {
        let mut scene = self.clone();
        fit_stage(&mut scene.layers, self.staged);
        if let Some(overlap) = &mut scene.overlap {
            fit_stage(&mut overlap.old, overlap.staged);
            if let Some(mask) = overlap.mask.as_mut().filter(|_| overlap.window.is_none()) {
                mask.aspect = Aspect::Standard;
            }
        }
        if let Some(effect) = &mut scene.effect {
            effect.layers.extend(bars());
        }
        scene
    }

    fn placed_frame(&self, time: Micros) -> (DrawList, Vec<Mark>) {
        let (mut list, mut marks) = self.layers_frame(time);
        let Some(effect) = self.effect.as_ref().filter(|effect| time >= effect.start) else {
            return (list, marks);
        };
        let Some(display) = list.passes.pop() else {
            return (list, marks);
        };
        if time == effect.start {
            let shown = list.passes.len();
            for mark in marks.iter_mut().filter(|mark| mark.pass == shown) {
                mark.pass += 1;
            }
            list.passes.push(Pass {
                target: Target::Capture(effect.slot),
                ..display.clone()
            });
        }
        let mut display = display;
        display
            .quads
            .extend(layer_quads(&effect.layers, self.white, time, effect_drawn));
        list.passes.push(display);
        (list, marks)
    }

    const fn shrunk(&self, staged: usize) -> usize {
        match self.aspect {
            Aspect::Wide => 0,
            Aspect::Standard => staged,
        }
    }

    fn shown(
        &self,
        (layers, shrunk): (&[Layer], usize),
        window: &[Layer],
        time: Micros,
        target: Target,
        pass: usize,
        marks: &mut Vec<Mark>,
    ) -> Pass {
        let mut quads = Vec::new();
        let mut mark = |quads: &Vec<Quad>, text| {
            marks.push(Mark {
                pass,
                index: quads.len(),
                text,
            });
        };
        let mut windowed = false;
        for (index, layer) in layers.iter().enumerate() {
            match &layer.content {
                Content::Window => {
                    windowed = true;
                    quads.extend(layer_quads(window, self.white, time, window_drawn));
                    mark(&quads, Text::Page);
                }
                Content::Labels(labels) => mark(&quads, Text::Labels(labels.clone())),
                Content::Options(options) => mark(&quads, Text::Options(options.clone())),
                Content::Backlog { entries, shift } => mark(
                    &quads,
                    Text::Backlog {
                        entries: entries.clone(),
                        shift: *shift,
                        alpha: layer.opacity.at(time),
                    },
                ),
                _ => {
                    let first = quads.len();
                    let layer = core::slice::from_ref(layer);
                    quads.extend(layer_quads(layer, self.white, time, window_drawn));
                    if index < shrunk {
                        sharpen(&mut quads[first..]);
                    }
                }
            }
        }
        if !windowed {
            quads.extend(layer_quads(window, self.white, time, window_drawn));
            mark(&quads, Text::Page);
        }
        Pass {
            target,
            clear: [0, 0, 0, 255],
            quads,
        }
    }

    /// The blur runs into the bars, so they are drawn again.
    fn shade_edges(&self, overlap: &Overlap, time: Micros) -> Vec<Quad> {
        if overlap.blur.is_none() || self.aspect == Aspect::Wide {
            return Vec::new();
        }
        let bars: Vec<Layer> = bars().collect();
        layer_quads(&bars, self.white, time, window_drawn)
    }

    fn capture_old(
        &self,
        overlap: &Overlap,
        old_layers: (&[Layer], usize),
        time: Micros,
        passes: &mut Vec<Pass>,
        marks: &mut Vec<Mark>,
    ) {
        passes.extend(crossfade_passes(old_layers, self.white, time));
        let target = Target::Capture(overlap.blur.unwrap_or(overlap.slot));
        let window = overlap.window.as_deref().unwrap_or(&self.window);
        let mut capture = self.shown(old_layers, window, time, target, passes.len(), marks);
        // A story change sweeps the pictures under the page, and a screen covers the page whole.
        if overlap.under_the_page() || screened(&overlap.old) {
            marks.retain(|mark| mark.pass != passes.len() || mark.text != Text::Page);
        }
        capture.quads.extend(overlap.mask.map(|mask| {
            picture_area(
                Source::Texture(mask.texture),
                mask.uv(),
                Program::RedAsAlpha,
                Blend::ReplaceAlpha,
                1.0,
            )
        }));
        passes.push(capture);
        passes.extend(
            overlap
                .blur
                .map(|from| shade_pass(from, overlap.slot, Program::Texture, self.aspect)),
        );
    }

    fn layers_frame(&self, time: Micros) -> (DrawList, Vec<Mark>) {
        let mut marks = Vec::new();
        let layers = (&self.layers[..], self.shrunk(self.staged));
        let Some(overlap) = self
            .overlap
            .as_ref()
            .filter(|overlap| time < overlap.progress.start + overlap.progress.duration)
        else {
            let mut passes = crossfade_passes(layers, self.white, time);
            passes.push(self.shown(
                layers,
                &self.window,
                time,
                Target::Display,
                passes.len(),
                &mut marks,
            ));
            return (DrawList { passes }, marks);
        };
        let old_layers = (&overlap.old[..], self.shrunk(overlap.staged));
        if time < overlap.captured {
            let mut passes = crossfade_passes(old_layers, self.white, time);
            passes.push(self.shown(
                old_layers,
                &self.window,
                time,
                Target::Display,
                passes.len(),
                &mut marks,
            ));
            return (DrawList { passes }, marks);
        }
        let mut passes = crossfade_passes(layers, self.white, time);
        if time == overlap.captured {
            self.capture_old(overlap, old_layers, time, &mut passes, &mut marks);
        }
        let mut display = self.shown(
            layers,
            &self.window,
            time,
            Target::Display,
            passes.len(),
            &mut marks,
        );
        let shown_slot = overlap.blur.map_or(overlap.slot, |blur| {
            let (blurs, last) =
                shade_passes(overlap.blur_from(), time, [overlap.slot, blur], self.aspect);
            passes.extend(blurs);
            last
        });
        let progress = overlap.progress.at(time);
        let old = |program, blend, alpha| {
            picture_area(Source::Capture(shown_slot), AREA_UV, program, blend, alpha)
        };
        match overlap.mask {
            Some(_) => {
                let sweep = sweep(progress);
                display.quads.extend([
                    old(Program::MaskWeight { sweep }, Blend::Fade, 1.0),
                    old(Program::Mask { sweep }, Blend::Sum, 1.0),
                ]);
            }
            None => display.quads.push(old(
                Program::Texture,
                Blend::Alpha,
                pc_alpha(1.0 - progress),
            )),
        }
        display.quads.extend(self.shade_edges(overlap, time));
        let shown = passes.len();
        if overlap.under_the_page() {
            for mark in marks
                .iter_mut()
                .filter(|mark| mark.pass == shown && mark.text == Text::Page)
            {
                mark.index = display.quads.len();
            }
        } else if screened(&self.layers) {
            marks.retain(|mark| mark.pass != shown || mark.text != Text::Page);
        }
        passes.push(display);
        (DrawList { passes }, marks)
    }
}

const SHADE_STEP: Micros = 1_000_000 / 60;

impl Overlap {
    const fn under_the_page(&self) -> bool {
        self.window.is_none() && self.blur.is_none()
    }

    /// No step runs while the window hides, as on the PC.
    fn blur_from(&self) -> Micros {
        self.progress
            .start
            .saturating_sub(SHADE_STEP)
            .max(self.captured)
    }
}

const fn shade_steps(from: Micros, time: Micros) -> u64 {
    (time.saturating_sub(from) + SHADE_STEP / 2) / SHADE_STEP
}

/// A tap past the top or the left repeats the edge, as on the PC. One past the bottom, or past the right in 4:3, reads
/// black.
fn shade_pass(from: CaptureSlot, to: CaptureSlot, program: Program, aspect: Aspect) -> Pass {
    let [width, height] = [WIDTH, HEIGHT].map(|extent| to_f32(extent.into()));
    let edge = |at: f32, extent: f32| [(at + 0.5) / extent; 2];
    let bar = bar_width();
    let (columns, left_bar) = match aspect {
        Aspect::Wide => ([0.0, width], None),
        Aspect::Standard => ([bar, width - bar], Some((edge(bar, width), [0.0, bar]))),
    };
    let columns = std::iter::once((columns.map(|x| x / width), columns)).chain(left_bar);
    let rows = [
        ([0.0, 1.0], [0.0, height]),
        (edge(AREA_TOP, height), [0.0, AREA_TOP]),
    ];
    let quads = rows.into_iter().flat_map(|([v0, v1], [top, bottom])| {
        columns.clone().map(move |([u0, u1], [left, right])| Quad {
            source: Source::Capture(from),
            uv: [u0, v0, u1, v1],
            corners: rect(left, top, right, bottom),
            colour: [1.0; 4],
            program,
            blend: Blend::Opaque,
            pc_texels: None,
        })
    });
    Pass {
        target: Target::Capture(to),
        clear: [0, 0, 0, 255],
        quads: quads.collect(),
    }
}

/// Step `n` reads `slots[(n - 1) % 2]` and writes the other.
fn shade_passes(
    from: Micros,
    time: Micros,
    slots: [CaptureSlot; 2],
    aspect: Aspect,
) -> (Vec<Pass>, CaptureSlot) {
    let frame = 1_000_000 / 30;
    let done = shade_steps(from, time.saturating_sub(frame).max(from));
    let due = shade_steps(from, time);
    let slot = |step: u64| slots[usize::from(step % 2 == 1)];
    let passes = (done + 1..=due)
        .map(|step| shade_pass(slot(step - 1), slot(step), Program::Shade, aspect))
        .collect();
    (passes, slot(due))
}

const fn picture_area(
    source: Source,
    uv: [f32; 4],
    program: Program,
    blend: Blend,
    alpha: f32,
) -> Quad {
    Quad {
        source,
        uv,
        corners: rect(0.0, AREA_TOP, to_f32(WIDTH as u64), AREA_TOP + AREA_HEIGHT),
        colour: [1.0, 1.0, 1.0, alpha],
        program,
        blend,
        pc_texels: None,
    }
}

fn screened(layers: &[Layer]) -> bool {
    layers
        .iter()
        .skip_while(|layer| layer.content != Content::Window)
        .skip(1)
        .any(|layer| {
            !matches!(
                layer.content,
                Content::Labels(_) | Content::Options(_) | Content::Backlog { .. }
            )
        })
}

#[must_use]
pub fn shown(at: [u32; 2], size: [u32; 2], picture: [u32; 2]) -> [u32; 2] {
    [0, 1].map(|axis| size[axis].min(picture[axis].saturating_sub(at[axis])))
}

pub fn picture<'a>(
    level: &Level<'a>,
    pitch: u32,
    mut texture: impl FnMut(&'a str) -> Option<(TextureId, u32, u32)>,
) -> Result<Vec<Tile>, &'a str> {
    let mut tiles = Vec::new();
    for (cell, name) in (0..).zip(&level.tiles) {
        let Some(name) = *name else {
            continue;
        };
        let (texture, width, height) = texture(name).ok_or(name)?;
        tiles.push(Tile {
            texture,
            x: cell % level.cols * pitch,
            y: cell / level.cols * pitch,
            width,
            height,
            shown: [width, height],
            border: 0,
        });
    }
    Ok(tiles)
}

/// The PC draws no window whose alpha is under one 8-bit step.
fn window_drawn(opacity: f32) -> bool {
    opacity >= 1.0 / 255.0
}

/// `EFFECT_ef` draws any pass whose alpha is not exactly 0, below 0 too.
fn effect_drawn(opacity: f32) -> bool {
    opacity.abs() > 0.0
}

fn layer_quads(
    layers: &[Layer],
    white: TextureId,
    time: Micros,
    drawn: fn(f32) -> bool,
) -> Vec<Quad> {
    let mut quads = Vec::new();
    for layer in layers {
        let opacity = layer.opacity.at(time);
        if !drawn(opacity) {
            continue;
        }
        let premultiply = layer.blend == Blend::Screen;
        let plain = if premultiply {
            Program::Premultiplied
        } else {
            Program::Texture
        };
        let quad = |source, uv, corners, colour: [f32; 4]| Quad {
            source,
            uv,
            corners,
            colour,
            program: plain,
            blend: layer.blend,
            pc_texels: None,
        };
        let [left, top] = layer.offset;
        let [scale_x, scale_y] = layer.scale;
        let (sin, cos) = layer.turn.sin_cos();
        // Tiles that share an edge must share its vertices bit for bit.
        let point = |x: f32, y: f32| {
            [
                (cos * scale_x).mul_add(x, (-sin * scale_y).mul_add(y, left)),
                (sin * scale_x).mul_add(x, (cos * scale_y).mul_add(y, top)),
            ]
        };
        let place = |[x0, y0, x1, y1]: [f32; 4]| {
            [point(x0, y0), point(x0, y1), point(x1, y0), point(x1, y1)]
        };
        let tile_part = |tile: &Tile, part| {
            let source = Source::Texture(tile.texture);
            let white = [1.0, 1.0, 1.0, pc_alpha(opacity)];
            let quad = quad(source, part_uv(tile, part), place(part), white);
            picture_quad(quad, tile, layer.filter)
        };
        match &layer.content {
            Content::Fill { colour, rect } => {
                let [r, g, b, a] = colour.map(|channel| f32::from(channel) / 255.0);
                quads.push(quad(
                    Source::Texture(white),
                    [0.0, 0.0, 1.0, 1.0],
                    place(*rect),
                    [r, g, b, pc_alpha(a * opacity)],
                ));
            }
            Content::Capture(slot) => quads.push(quad(
                Source::Capture(*slot),
                AREA_UV,
                place([0.0, 0.0, 1.0, 1.0]),
                [1.0, 1.0, 1.0, pc_alpha(opacity)],
            )),
            Content::Crossfade(crossfade) => {
                quads.extend(crossfade_quads(crossfade, white, time, [left, top]));
            }
            Content::Window
            | Content::Labels(_)
            | Content::Options(_)
            | Content::Backlog { .. } => {}
            Content::Holed { tiles, hole } => {
                for tile in tiles {
                    let parts = around(tile_bounds(tile), *hole);
                    quads.extend(parts.map(|part| tile_part(tile, part)));
                }
            }
            Content::Part { tiles, part } => {
                for tile in tiles {
                    let shared = overlap(tile_bounds(tile), *part);
                    quads.extend(shared.map(|part| tile_part(tile, part)));
                }
            }
            Content::Picture(_) | Content::Movie { .. } => {
                quads.extend(layer.tiles().iter().map(|tile| {
                    let [x, y] = [tile.x, tile.y].map(|value| to_f32(value.into()));
                    let [width, height] = tile.shown.map(|value| to_f32(value.into()));
                    let quad = quad(
                        Source::Texture(tile.texture),
                        shown_uv(tile),
                        place([x, y, x + width, y + height]),
                        [1.0, 1.0, 1.0, pc_alpha(opacity)],
                    );
                    match layer.content {
                        Content::Picture(_) => picture_quad(quad, tile, layer.filter),
                        _ => quad,
                    }
                }));
            }
        }
    }
    quads.retain(on_display);
    quads
}

fn tile_bounds(tile: &Tile) -> [f32; 4] {
    let [x, y] = [tile.x, tile.y].map(|value| to_f32(value.into()));
    let [width, height] = tile.shown.map(|value| to_f32(value.into()));
    [x, y, x + width, y + height]
}

fn part_uv(tile: &Tile, [left, top, right, bottom]: [f32; 4]) -> [f32; 4] {
    let [x0, y0, ..] = tile_bounds(tile);
    let [width, height] = tile.shown.map(|value| to_f32(value.into()));
    let [u0, v0, u1, v1] = shown_uv(tile);
    let u = |x: f32| (u1 - u0).mul_add((x - x0) / width, u0);
    let v = |y: f32| (v1 - v0).mul_add((y - y0) / height, v0);
    [u(left), v(top), u(right), v(bottom)]
}

fn overlap(a: [f32; 4], b: [f32; 4]) -> Option<[f32; 4]> {
    let shared = [
        a[0].max(b[0]),
        a[1].max(b[1]),
        a[2].min(b[2]),
        a[3].min(b[3]),
    ];
    (shared[0] < shared[2] && shared[1] < shared[3]).then_some(shared)
}

fn around(bounds: [f32; 4], hole: [f32; 4]) -> impl Iterator<Item = [f32; 4]> {
    let [left, top, right, bottom] = bounds;
    let x0 = hole[0].clamp(left, right);
    let x1 = hole[2].clamp(left, right);
    let beside = x0 >= x1;
    let y0 = if beside {
        bottom
    } else {
        hole[1].clamp(top, bottom)
    };
    let y1 = if beside {
        bottom
    } else {
        hole[3].clamp(top, bottom)
    };
    [
        [left, top, right, y0],
        [left, y1, right, bottom],
        [left, y0, x0, y1],
        [x1, y0, right, y1],
    ]
    .into_iter()
    .filter(|[left, top, right, bottom]| left < right && top < bottom)
}

fn crossfade_quads(
    crossfade: &Crossfade,
    white: TextureId,
    time: Micros,
    offset: [f32; 2],
) -> Vec<Quad> {
    let [left, top] = offset;
    let mut quads = Vec::new();
    let bounded = match crossfade.rule {
        Some(_) => {
            quads.extend(layer_quads(&crossfade.old, white, time, window_drawn));
            &crossfade.new[..]
        }
        None => &crossfade
            .old
            .iter()
            .chain(&crossfade.new)
            .cloned()
            .collect::<Vec<_>>()[..],
    };
    let drawn = layer_quads(bounded, white, time, |_| true);
    let corners = drawn.iter().flat_map(|quad| quad.corners);
    let [x0, y0, x1, y1] = corners.fold(
        [f32::MAX, f32::MAX, f32::MIN, f32::MIN],
        |[x0, y0, x1, y1], [x, y]| [x0.min(x), y0.min(y), x1.max(x), y1.max(y)],
    );
    // The PC's quad rounds the pictures' bounds out to its own pixels.
    let pc_pixel = AREA_HEIGHT / PC_SIZE[1];
    let [width, height] = [WIDTH, HEIGHT].map(|extent| to_f32(extent.into()));
    let round_out = |low: f32, high: f32, origin: f32, size: f32| {
        let [low, high] = [low, high].map(|edge| (edge - origin) / pc_pixel);
        [low.floor().max(0.0), high.ceil().min(size)].map(|edge| edge.mul_add(pc_pixel, origin))
    };
    let [x0, x1] = round_out(x0, x1, 0.0, PC_SIZE[0]);
    let [y0, y1] = round_out(y0, y1, AREA_TOP, PC_SIZE[1]);
    if x0 < x1 && y0 < y1 {
        let slot = |program, blend| Quad {
            source: Source::Capture(crossfade.slot),
            uv: [x0 / width, y0 / height, x1 / width, y1 / height],
            corners: rect(x0 + left, y0 + top, x1 + left, y1 + top),
            colour: [1.0; 4],
            program,
            blend,
            pc_texels: None,
        };
        match crossfade.rule {
            Some(_) => {
                let sweep = -sweep(crossfade.progress.at(time));
                quads.extend([
                    slot(Program::MaskWeight { sweep }, Blend::Fade),
                    slot(Program::Mask { sweep }, Blend::Sum),
                ]);
            }
            None => quads.push(slot(Program::Texture, Blend::Over)),
        }
    }
    quads
}

fn on_display(quad: &Quad) -> bool {
    let [width, height] = [WIDTH, HEIGHT].map(|extent| to_f32(extent.into()));
    let xs = quad.corners.map(|[x, _]| x);
    let ys = quad.corners.map(|[_, y]| y);
    let below = |values: [f32; 4], limit: f32| values.iter().all(|&value| value <= limit);
    let above = |values: [f32; 4], limit: f32| values.iter().all(|&value| value >= limit);
    !(below(xs, 0.0) || below(ys, 0.0) || above(xs, width) || above(ys, height))
}

fn shown_uv(tile: &Tile) -> [f32; 4] {
    let border = tile.border;
    [
        (border, tile.width),
        (border, tile.height),
        (border + tile.shown[0], tile.width),
        (border + tile.shown[1], tile.height),
    ]
    .map(|(texel, size)| to_f32(texel.into()) / to_f32(size.into()))
}

fn picture_quad(quad: Quad, tile: &Tile, filter: Option<Filter>) -> Quad {
    let program = filter.map_or(quad.program, |filter| Program::Filtered {
        filter,
        premultiply: quad.program == Program::Premultiplied,
    });
    Quad {
        program,
        pc_texels: Some(PcTexels {
            size: [tile.width, tile.height],
            bias_eighths: 0,
        }),
        ..quad
    }
}

fn sharpen(quads: &mut [Quad]) {
    for texels in quads.iter_mut().filter_map(|quad| quad.pc_texels.as_mut()) {
        texels.bias_eighths = STANDARD_BIAS_EIGHTHS;
    }
}

fn crossfade_passes(
    (layers, shrunk): (&[Layer], usize),
    white: TextureId,
    time: Micros,
) -> Vec<Pass> {
    let weighted = |pictures: &[Layer], weight: f32| -> Vec<Quad> {
        if weight <= 0.0 {
            return Vec::new();
        }
        layer_quads(pictures, white, time, window_drawn)
            .into_iter()
            .map(|mut quad| {
                quad.colour[3] *= weight;
                quad.program = match quad.program {
                    Program::Filtered { filter, .. } => Program::Filtered {
                        filter,
                        premultiply: true,
                    },
                    _ => Program::Premultiplied,
                };
                quad.blend = Blend::Accumulate;
                quad
            })
            .collect()
    };
    layers
        .iter()
        .enumerate()
        .filter_map(|(index, layer)| match &layer.content {
            Content::Crossfade(crossfade) => Some((index, layer.offset, crossfade)),
            _ => None,
        })
        .flat_map(|(index, [left, top], crossfade)| {
            let under = &layers[..index];
            if let Some(rule) = &crossfade.rule {
                let inverted = Pass {
                    target: Target::Capture(rule.slot),
                    clear: [255, 255, 255, 0],
                    quads: vec![picture_area(
                        Source::Texture(rule.mask.texture),
                        rule.mask.uv(),
                        Program::RedAsAlpha,
                        Blend::Alpha,
                        1.0,
                    )],
                };
                let mut quads: Vec<Quad> = layer_quads(under, white, time, window_drawn)
                    .into_iter()
                    .map(|mut quad| {
                        quad.corners = quad.corners.map(|[x, y]| [x - left, y - top]);
                        quad
                    })
                    .collect();
                quads.extend(layer_quads(&crossfade.new, white, time, window_drawn));
                quads.push(picture_area(
                    Source::Capture(rule.slot),
                    AREA_UV,
                    Program::RedAsAlpha,
                    Blend::ReplaceAlpha,
                    1.0,
                ));
                if index < shrunk {
                    sharpen(&mut quads);
                }
                let new = Pass {
                    target: Target::Capture(crossfade.slot),
                    clear: [0, 0, 0, 255],
                    quads,
                };
                return vec![inverted, new];
            }
            // One byte splits the two weights, so they always sum to 1.
            let progress = pc_alpha(crossfade.progress.at(time));
            let mut quads = weighted(&crossfade.old, 1.0 - progress);
            quads.extend(weighted(&crossfade.new, progress));
            if index < shrunk {
                sharpen(&mut quads);
            }
            vec![Pass {
                target: Target::Capture(crossfade.slot),
                clear: [0, 0, 0, 0],
                quads,
            }]
        })
        .collect()
}

/// The PC hands Direct3D alpha as a truncated byte, 0 for a float under 0.
pub(crate) fn pc_alpha(alpha: f32) -> f32 {
    (alpha * 255.0).floor().max(0.0) / 255.0
}

const fn rect(left: f32, top: f32, right: f32, bottom: f32) -> [[f32; 2]; 4] {
    [[left, top], [left, bottom], [right, top], [right, bottom]]
}

/// The sweep byte as the PC computes it: `2p - 1` in single precision, its magnitude times 255 in double precision,
/// cut toward zero.
#[allow(
    clippy::cast_possible_truncation,
    reason = "progress lies in 0..=1, so the byte lies in 0..=255; `as` cuts toward zero as cvttsd2si does"
)]
fn sweep(progress: f32) -> i16 {
    let centred = progress.mul_add(2.0, -1.0);
    let byte = (f64::from(centred.abs()) * 255.0) as i16;
    if centred < 0.0 { byte } else { -byte }
}

#[allow(clippy::cast_precision_loss, reason = "values stay below 2^24")]
const fn to_f32(value: u64) -> f32 {
    value as f32
}
