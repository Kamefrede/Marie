//! The scene model, v0: layers of solid fills and tiled pictures, tweens over frame time, and the overlap transition.
//! [`Scene::frame`] builds the [`DrawList`] for one frame time; the same scene and time give the same list on every
//! platform.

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

/// Frame time in microseconds.
pub type Micros = u64;

/// The display's picture area: 540 px tall, 2 px below the top (architecture §2.5, an assumption). It is the PC's
/// 1280x720 back buffer, so a full-screen PC quad covers this area, not the whole display.
pub const AREA_TOP: f32 = 2.0;
pub const AREA_HEIGHT: f32 = 540.0;
/// The picture area within a display-sized capture, as a quad's uv rectangle.
const AREA_UV: [f32; 4] = [
    0.0,
    AREA_TOP / to_f32(HEIGHT as u64),
    1.0,
    (AREA_TOP + AREA_HEIGHT) / to_f32(HEIGHT as u64),
];

/// The part of the picture area's width the 4:3 stage takes: 720 of 960 px, all 540 px of the height.
const STANDARD: f32 = 0.75;

/// The 4:3 stage's bias to the level of detail, in eighths of a level: log2 of 0.75, to the nearest eighth. The PC's 4:3
/// view is 960x720, ours 720x540, so a picture has 4/3 the texels a pixel here and would read its half-size level alone
/// where the PC blends in a quarter of the full one. The blend is also the sharper and steadier on our grid
/// (evidence/both-switches/shim.txt).
const STANDARD_BIAS_EIGHTHS: i8 = -3;

/// Fits the first `staged` of `layers`, the stage's own, placed for the 16:9 stage, to the 4:3 one. The rest, the page's
/// window and the screens, stay.
///
/// The 4:3 stage shows the whole 800x600 page at 0.9 where the 16:9 one cuts 800x450 from it at 1.2, both about the
/// picture area's centre, so every place scales by [`STANDARD`] about it. Bars drawn last cover what the camera or a
/// wide picture puts beside the stage, as the edge of the PC's 4:3 view does.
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

/// The width of each bar beside the 4:3 stage.
const fn bar_width() -> f32 {
    to_f32(WIDTH as u64) * (1.0 - STANDARD) / 2.0
}

/// The black bars beside the 4:3 stage.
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

/// How a tween's progress runs from 0 to 1 over its duration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ease {
    Linear,
    /// A `<layer>`'s `accel='-1'`: `sin(progress * pi/2)`, fast then slowing. Measured on the PC's `250_a` pan
    /// (tall-pc-2): within 2.4 page units of easeOutSine over 2 s, where linear misses by 68 and easeOutQuad by 19.
    OutSine,
    /// Tweener's default transition, `easeOutExpo`, in the caurina form the PC runs: `1 - 2^(-10 progress)`, scaled by
    /// 1.001 (each logged logo alpha solves to a whole-ms time only with it) until the end, which lands on `to`.
    OutExpo,
    /// Tweener's `easeInSine`: `1 - cos(progress * pi/2)`, slow then fast.
    InSine,
    /// Tweener's `easeInOutSine`: `(1 - cos(progress * pi)) / 2`.
    InOutSine,
    /// Tweener's `easeOutCubic`: `1 - (1 - progress)^3`, the yes/no box's opening (screens-6).
    OutCubic,
}

/// A tween: `from` until `start`, then `ease` to `to` over `duration`, then `to`.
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

/// One tile of a picture: its texture, where it lies in the picture's pixels, and the part of it drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tile {
    pub texture: TextureId,
    pub x: u32,
    pub y: u32,
    /// The texture's size.
    pub width: u32,
    pub height: u32,
    /// The width and height drawn from the texture's top-left: less than its size where a tile padded to the DZI
    /// grid crosses the picture's edge, so the quad covers the image alone, as the PC's does.
    pub shown: [u32; 2],
    /// Texels of the picture's neighbours around the shown texels on each side: the shown texels start this far in
    /// (design B: `codec::tiles::BORDER`), 0 for a tile cut on the DZI grid.
    pub border: u32,
}

/// What a layer draws.
#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    /// One colour over `rect` (left, top, right, bottom in layer units).
    Fill { colour: Rgba, rect: [f32; 4] },
    /// Tiles of one DZI level, in picture pixels.
    Picture(Vec<Tile>),
    /// A picture's tiles with nothing drawn inside `hole` (left, top, right, bottom in picture pixels): what lies below
    /// shows there.
    Holed { tiles: Vec<Tile>, hole: [f32; 4] },
    /// The part of a picture's tiles inside `part` (left, top, right, bottom in picture pixels), at its own place.
    Part { tiles: Vec<Tile>, part: [f32; 4] },
    /// A movie in one texture the platform rewrites each frame with the packet its clock ([`Scene::movie_clocks`])
    /// names ([`movie_packet`]), counted from `start`. A movie `length` long loops, or plays `once` and holds its last
    /// frame.
    Movie {
        tile: Tile,
        start: Micros,
        length: Micros,
        once: bool,
    },
    /// The picture area of a capture slot's display, over the unit square.
    Capture(CaptureSlot),
    /// A character's picture change: see [`Crossfade`]. Drawn over the display, moved by the layer's offset.
    Crossfade(Crossfade),
    /// Where the message window's frame art and then the page text draw: over the layers below and under the screens
    /// above. Without one they draw over every layer.
    Window,
    /// A screen's richtexts, which the platform draws at this place ([`Mark`]): over the screen's own layers, under the
    /// next screen's, and inside a sweep's capture with the screen they belong to.
    Labels(Vec<text::Label>),
    /// A choice's option texts, drawn as the story text is.
    Options(Vec<story::OptionText>),
    /// The backlog's entries `entries`, laid out by the platform ([`text::Backlog`]), the first one's top at display y
    /// `shift`.
    Backlog {
        entries: core::ops::Range<usize>,
        shift: f32,
    },
}

/// Text the platform typesets and draws at a [`Mark`].
#[derive(Clone, Debug, PartialEq)]
pub enum Text {
    /// The page and the speaker's name.
    Page,
    Labels(Vec<text::Label>),
    Options(Vec<story::OptionText>),
    /// [`Content::Backlog`] at its layer's opacity `alpha`.
    Backlog {
        entries: core::ops::Range<usize>,
        shift: f32,
        alpha: f32,
    },
}

/// Where a frame's [`Text`] goes: before quad `index` of pass `pass` of the frame's draw list.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub pass: usize,
    pub index: usize,
    pub text: Text,
}

/// The PC's `OL3D` change of one character's pictures (research/layers-and-characters.md).
///
/// The screen shows (1 - p) x (under + `old`) + p x (under + `new`) for p at `progress`. That equals `under` with, over it, the sum of
/// the premultiplied `old` weighted 1 - p and `new` weighted p, so both are summed into `slot`, cleared to transparent,
/// before the display's pass, and the slot is drawn over the display as one premultiplied quad.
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
/// The screen shows (1 - w') x (under + old) + w' x (under + new), w' `clamp(m - sweep)` of mask byte m, 0 at the
/// start and 1 at the end (research/layers-and-characters.md). For an opaque new picture that is the old drawn as it stands, then the new over the new's bounds through w' with
/// the overlap's two draws. Those weigh by `255 - a + sweep` of the sampled alpha a, so the crossfade's slot holds
/// the new pictures with `255 - m` in its alpha, and the sweep is negated. `slot` builds that alpha without a second
/// sampler: cleared to opaque white, the mask's red drawn as alpha over it leaves `255 - m` in its red.
/// The slot starts from the layers under the change, drawn again into it, as the PC starts its capture from a copy of
/// the back buffer: a translucent texel of the new picture shows what lies under both.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rule {
    pub mask: Mask,
    pub slot: CaptureSlot,
}

/// The most a packet's time is rounded by.
const HALF_MS: Micros = 500;

/// Every game movie runs at 30 frames a second (research/movie-backend.md, movie inventory).
pub const MOVIE_FPS: u64 = 30;

/// The movie packet the PC shows `elapsed` after a movie starts, counted without restarting across loops.
///
/// The count names packet `count % packets.len()` of the file's `packets` (each packet's time, ascending), which loop
/// every `length`. A movie that plays `once` holds its last packet once its end comes.
/// The PC's decoder uploads packet k + 1 as soon as its clock reaches packet k's time, one packet early, and loops on
/// the packets' own times, adding the file's duration per loop (research/drawlist.md, "Movie upload"; `mv_11` has a
/// 67 ms step, so no 30 a second grid fits it). So it shows as many packets as have times at or before `elapsed`.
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

/// The packet of `packets` a movie shows `elapsed` after it starts: [`movie_packet`]'s count within the file.
///
/// A short movie's frames (`format::frames`) are one per packet, so a looping one starts over at frame 0 with no seam.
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

/// The shown count after a frame stamped `since` past the first packet.
///
/// That is the packet nearest `since`, in the loop of count `shown` ([`movie_packet`]'s count), or in the next loop when
/// it falls back by more than half the file. A frame that comes one packet early is no new loop: counting one would
/// stall the picture for a whole round.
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

/// Takes a movie's decoded frames in one engine frame until the shown count reaches `count`, and returns the takes.
///
/// `take(second)` takes the player's next frame and gives its time past the first packet, or `None` when the player
/// has none; a second take hands back the frame the last draw list samples, so `take` waits for the GPU first. A
/// second take follows only a first that moved the picture. Once a second take came back with no new packet,
/// `empty_gap` holds how many packets the picture trailed by then, and a second take is tried again only one packet
/// further behind: a player level with the clock has no packet one ahead, and one whose own clock lags has none
/// either, and either would make every frame wait for the GPU for nothing. `empty_gap` follows the gap down as the
/// player catches up, and clears when the picture does.
///
/// `trail` packets behind are left as they are. With no sound to set its clock, the Vita's player can fall into handing
/// out two packets every second frame. Taking both showed only half of a film's pictures; one a frame shows them all.
///
/// # Errors
/// What `take` returns.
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
    /// The textures this layer draws from, none for a fill.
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

    /// Starts a movie layer's clock at `time`; any other layer is unchanged.
    pub const fn start_movie(&mut self, time: Micros) {
        if let Content::Movie { start, .. } = &mut self.content {
            *start = time;
        }
    }

    /// Makes a movie layer play once from its start and hold its last frame; any other layer is unchanged.
    pub const fn play_once(&mut self) {
        if let Content::Movie { once, .. } = &mut self.content {
            *once = true;
        }
    }

    /// Ends a movie layer that plays once at `time`, holding the frame it shows then; any other layer is unchanged.
    pub const fn end_movie(&mut self, time: Micros) {
        if let Content::Movie { start, length, .. } = &mut self.content {
            *length = time.saturating_sub(*start);
        }
    }

    /// When a movie layer that plays once ends; `None` for any other layer.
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
    /// The whole display in one colour.
    #[must_use]
    pub fn fill(colour: Rgba) -> Self {
        Self::Fill {
            colour,
            rect: [0.0, 0.0, to_f32(WIDTH.into()), to_f32(HEIGHT.into())],
        }
    }
}

/// A layer: its content scaled, turned, then moved, drawn at `opacity` and combined by `blend`.
///
/// `scale` is per axis, negative to mirror; `turn` is radians clockwise on the display about the content's origin;
/// `offset` is in display pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    pub content: Content,
    pub scale: [f32; 2],
    pub turn: f32,
    pub offset: [f32; 2],
    pub opacity: Tween,
    /// [`Blend::Alpha`], or [`Blend::Screen`] for a screen's `Add` pictures.
    pub blend: Blend,
    /// The filter a [`Content::Picture`] is drawn through: `MALIE_CGFILTER`'s or `MALIE_CHARFILTER`'s.
    pub filter: Option<Filter>,
    /// What its picture's `4:3` line changes on the 4:3 stage; `scale` and `offset` place it by the `16:9` one.
    pub standard: Option<Reframe>,
}

/// How a picture's `4:3` line places it against its `16:9` one, in the content's own units.
///
/// Content point `c` goes where the 16:9 place puts `scale * c + offset`. So it holds under every slide, zoom and turn applied over that place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reframe {
    scale: [f32; 2],
    offset: [f32; 2],
}

impl Reframe {
    /// From the 16:9 place to the 4:3 one, each `(scale, offset)`; `None` when they are the same.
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

/// The PC's back buffer, in its own pixels: the picture area.
const PC_SIZE: [f32; 2] = [1280.0, 720.0];

/// A transition mask: `texture` holds the `size` mask picture as [`pad_mask`] pads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mask {
    pub texture: TextureId,
    pub size: [u32; 2],
    /// The stage it covers: the platform gives 16:9, and [`Scene::marked_frame`] fits a story's mask to the 4:3 one.
    pub aspect: Aspect,
}

impl Mask {
    /// The uv rectangle of the picture area, sampled as the PC samples its mask texture over its back buffer. D3D9
    /// samples PC pixel j at j, not j + 0.5, and the PC's uv starts half a texel in, so the mask is read half a texel
    /// minus half a PC pixel further on than a centre mapping, and the last PC row and column read past the mask
    /// (mask-fix-13 run 1, frame 681: uv 0.5/1024..640.5/1024 x 0.5/512..480.5/512 for a 640x480 mask).
    fn uv(self) -> [f32; 4] {
        let [u, v] = [0, 1].map(|axis| {
            let size = to_f32(self.size[axis].into());
            let start = 0.5 - 0.5 * size / PC_SIZE[axis];
            let texture = size + 1.0;
            [start / texture, (start + size) / texture]
        });
        // The quad spans the display's width, so on the 4:3 stage the mask runs on past its sides, under the bars.
        let past = match self.aspect {
            Aspect::Wide => 0.0,
            Aspect::Standard => (u[1] - u[0]) * (1.0 / STANDARD - 1.0) / 2.0,
        };
        [u[0] - past, v[0], u[1] + past, v[1]]
    }
}

/// Pads `size` mask texels with what the PC's mask texture holds past them: its last column again, and a
/// transparent row below.
///
/// `texels` holds `size[1] + 1` rows `pitch` bytes apart of at least `size[0] + 1` texels. Measured, not traced: PC frames 677-681 match to a channel step of 4 with both, and miss by 32 or more on the
/// last row or column with an edge or a transparent pad in their place (evidence/mask-fix-18).
pub fn pad_mask(texels: &mut [u8], pitch: usize, size: [u32; 2]) {
    let [width, height] = size.map(|extent| extent as usize);
    for row in texels.chunks_exact_mut(pitch).take(height) {
        row.copy_within((width - 1) * 4..width * 4, width * 4);
    }
    texels[height * pitch..height * pitch + (width + 1) * 4].fill(0);
}

/// The overlap transition: the old screen, captured into `slot` at `captured`, faded out over the new one.
///
/// The capture holds the old layers and the window as it stands then. From `captured` it is drawn over the new layers
/// and the window, faded by `progress` through `mask`, or evenly without one. Before the progress starts it covers
/// the screen whole: the PC captures at the `<cg>`'s apply and fades the hiding window under it (mask-fix-13 run 1,
/// frames 659-675).
///
/// The capture keeps the mask's red channel in its alpha, so the fade samples one texture.
#[derive(Clone, Debug, PartialEq)]
pub struct Overlap {
    pub slot: CaptureSlot,
    pub captured: Micros,
    pub mask: Option<Mask>,
    pub progress: Tween,
    pub old: Vec<Layer>,
    /// `shade`: the capture blurs once each 60 Hz step from the fade's start, ping-ponging between `slot` and this slot, and
    /// shows evenly faded, unmasked (research/scoreboard row 85).
    pub blur: Option<CaptureSlot>,
    /// How many of `old`'s first layers are the stage's ([`Scene::staged`]).
    pub staged: usize,
    /// A screen's sweep: the page and its message window go with the pictures both ways, the old as the last frame
    /// showed them, this window included. `None` for a story change, which sweeps the pictures under the page.
    pub window: Option<Vec<Layer>>,
}

/// An `<ef>` effect: the display, captured into `slot` on the frame at `start`, drawn by `layers` over everything else.
#[derive(Clone, Debug, PartialEq)]
pub struct Effect {
    pub slot: CaptureSlot,
    pub start: Micros,
    /// Bottom first; [`Content::Capture`] layers sample the capture.
    pub layers: Vec<Layer>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Scene {
    /// A white texture, tinted to draw [`Content::Fill`].
    pub white: TextureId,
    /// Bottom first.
    pub layers: Vec<Layer>,
    /// The message window's frame art, bottom first, drawn over `layers` and under the overlap.
    pub window: Vec<Layer>,
    pub overlap: Option<Overlap>,
    pub effect: Option<Effect>,
    /// The stage's shape on the next frame drawn. Every layer is placed for the 16:9 one, whatever this is.
    pub aspect: Aspect,
    /// How many of the first `layers` are the stage's: the rest, the window and the screens, are the same on both.
    pub staged: usize,
}

impl Scene {
    /// A scene with nothing in it, drawing fills with `white`.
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

    /// Schedules an overlap captured at `captured`, its progress running from `start` for `duration`: the current
    /// layers become the old picture. The caller then sets the new layers.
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

    /// Schedules a screen's sweep, as [`Self::begin_overlap`] but with the page and its message window under the
    /// sweep both ways: the current layers and window become the old picture.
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

    /// Schedules a `shade`: an even overlap whose capture blurs each 60 Hz step, between `slot` and `blur`.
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

    /// Each drawn movie's texture with its clock at `time`, the time since its start, and whether it plays once. A
    /// movie that plays once stops its clock one period before its end: the last packet shows from there, or for a
    /// skip the packet drawn a period earlier.
    ///
    /// Packet times are rounded to the ms and frame times down to the us, so a packet due on a frame may read up to half
    /// a ms after it. The clock runs that much ahead: else such a packet waits for the next frame, on which the packet
    /// after it is due too and covers it, as one in three of `mv_03`'s did.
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

    /// Whether the frame at `time` fills a capture that later frames sample: a device that falls behind may step a frame
    /// without drawing it, but not this one. A crossfade's slot is filled again on every frame, so it does not count.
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

    /// The draw list for frame time `time`.
    #[must_use]
    pub fn frame(&self, time: Micros) -> DrawList {
        self.marked_frame(time).0
    }

    /// The draw list for frame time `time` and where its text goes, in the list's order.
    #[must_use]
    pub fn marked_frame(&self, time: Micros) -> (DrawList, Vec<Mark>) {
        match self.aspect {
            Aspect::Wide => self.placed_frame(time),
            Aspect::Standard => self.on_standard().placed_frame(time),
        }
    }

    /// Draws at `aspect` from the frame at `time` on. The running capture is taken again there, a shade's blur from its
    /// start, and an `<ef>`'s ends: each holds the display in the shape it had.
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

    /// The scene with its stage fitted to the 4:3 one.
    fn on_standard(&self) -> Self {
        let mut scene = self.clone();
        fit_stage(&mut scene.layers, self.staged);
        if let Some(overlap) = &mut scene.overlap {
            fit_stage(&mut overlap.old, overlap.staged);
            // A screen's sweep covers the display.
            if let Some(mask) = overlap.mask.as_mut().filter(|_| overlap.window.is_none()) {
                mask.aspect = Aspect::Standard;
            }
        }
        if let Some(effect) = &mut scene.effect {
            effect.layers.extend(bars());
        }
        scene
    }

    /// [`Scene::marked_frame`] of layers fitted to their stage.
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

    /// How many of the first `staged` layers the 4:3 stage shrinks: none in 16:9.
    const fn shrunk(&self, staged: usize) -> usize {
        match self.aspect {
            Aspect::Wide => 0,
            Aspect::Standard => staged,
        }
    }

    /// `layers`, the first `shrunk` of them the 4:3 stage's, drawn into `target` as pass `pass`, the window at their
    /// [`Content::Window`], each text's place added to `marks`.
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

    /// The bars drawn again over a shade, whose blur runs into them.
    fn shade_edges(&self, overlap: &Overlap, time: Micros) -> Vec<Quad> {
        if overlap.blur.is_none() || self.aspect == Aspect::Wide {
            return Vec::new();
        }
        let bars: Vec<Layer> = bars().collect();
        layer_quads(&bars, self.white, time, window_drawn)
    }

    /// The passes that capture a change's old screen on its first frame, a shade's spread past its edges too.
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
        // A story change sweeps the pictures under the page, but a shade blurs the page too (both-switches run
        // `shade2`, frame 2460: 175 glyph quads in the capture). A screen's sweep takes the page along with the
        // story it shows, and a screen covers the page whole.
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

    /// The draw list for frame time `time` without the effect, and where its text goes.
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

/// A shade's blur step period: the PC steps once a frame, and at 60 Hz that is this.
const SHADE_STEP: Micros = 1_000_000 / 60;

impl Overlap {
    /// Whether the page's text stays whole over the change, out of its capture.
    const fn under_the_page(&self) -> bool {
        self.window.is_none() && self.blur.is_none()
    }

    /// When a shade's blur counts its steps from: the first falls on the fade's start, so none runs while the window
    /// hides (both-switches run `shade2`: captured on frame 2460, blurred from 2462, the fade's first).
    fn blur_from(&self) -> Micros {
        self.progress
            .start
            .saturating_sub(SHADE_STEP)
            .max(self.captured)
    }
}

/// The blur steps a shade takes since `from` by `time`, rounded to whole steps.
const fn shade_steps(from: Micros, time: Micros) -> u64 {
    (time.saturating_sub(from) + SHADE_STEP / 2) / SHADE_STEP
}

/// Draws `from`'s picture area into `to` through `program`, with the texels a tap past each edge reads. The PC's capture
/// starts at the picture's top left corner, so a tap past the top or the left repeats the edge. Its 4:3 capture is 960
/// wide in a 1024 texture cleared to black, so a tap past the right reads black, as one past the bottom does in both.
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

/// The passes that take a shade's capture from its steps one frame before `time` to its steps at `time`, and the slot
/// holding the last. Step `n` reads `slots[(n - 1) % 2]` and writes the other. `from` is [`Overlap::blur_from`].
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

/// A quad over the picture area, sampling `uv` of `source`.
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

/// Whether a screen lies over the page in `layers`: a layer past their [`Content::Window`] other than text.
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

/// [`Tile::shown`] for a `size` tile at `at` in a `picture`-sized picture: the tile clipped to the picture.
#[must_use]
pub fn shown(at: [u32; 2], size: [u32; 2], picture: [u32; 2]) -> [u32; 2] {
    [0, 1].map(|axis| size[axis].min(picture[axis].saturating_sub(at[axis])))
}

/// The tiles of a DZI level as laid out on its `pitch`-pixel grid. `texture` gives a named tile's texture and its
/// decoded width and height; an unnamed tile is transparent and has none.
///
/// # Errors
/// The first tile name `texture` does not know.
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

/// The PC draws no window whose alpha is under one 8-bit step: its faded-out logo's last frame drawn is at 0.00427, the
/// next (about 0.0036) is not, and no draw in drawlist-3/4/5's PC runs is under 1/255.
fn window_drawn(opacity: f32) -> bool {
    opacity >= 1.0 / 255.0
}

/// `EFFECT_ef` draws any pass whose alpha is not exactly 0, at byte 0 when under one step or below 0: effect2's pass B
/// from 773 ms on, and at 998 ms, where easeOutExpo's 1.001 scale takes it under 0 (ef-12 run 1 frame 3349); effect1's
/// constant 0 pass A never.
fn effect_drawn(opacity: f32) -> bool {
    opacity.abs() > 0.0
}

/// The quads of `layers` at `time` whose opacity `drawn` keeps.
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
        // Each corner goes through the same arithmetic, so tiles that share an edge share its vertices bit for bit.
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

/// Where the shown part of `tile` lies: left, top, right, bottom in picture pixels.
fn tile_bounds(tile: &Tile) -> [f32; 4] {
    let [x, y] = [tile.x, tile.y].map(|value| to_f32(value.into()));
    let [width, height] = tile.shown.map(|value| to_f32(value.into()));
    [x, y, x + width, y + height]
}

/// The texture coordinates of `part` of `tile`'s bounds, in picture pixels.
fn part_uv(tile: &Tile, [left, top, right, bottom]: [f32; 4]) -> [f32; 4] {
    let [x0, y0, ..] = tile_bounds(tile);
    let [width, height] = tile.shown.map(|value| to_f32(value.into()));
    let [u0, v0, u1, v1] = shown_uv(tile);
    let u = |x: f32| (u1 - u0).mul_add((x - x0) / width, u0);
    let v = |y: f32| (v1 - v0).mul_add((y - y0) / height, v0);
    [u(left), v(top), u(right), v(bottom)]
}

/// What `a` and `b` share, each left, top, right, bottom.
fn overlap(a: [f32; 4], b: [f32; 4]) -> Option<[f32; 4]> {
    let shared = [
        a[0].max(b[0]),
        a[1].max(b[1]),
        a[2].min(b[2]),
        a[3].min(b[3]),
    ];
    (shared[0] < shared[2] && shared[1] < shared[3]).then_some(shared)
}

/// What `bounds` keeps outside `hole`, each left, top, right, bottom: the parts above and below it, then those at its
/// sides.
fn around(bounds: [f32; 4], hole: [f32; 4]) -> impl Iterator<Item = [f32; 4]> {
    let [left, top, right, bottom] = bounds;
    let x0 = hole[0].clamp(left, right);
    let x1 = hole[2].clamp(left, right);
    // A hole beside the bounds leaves them whole, as the part above it.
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

/// A crossfade layer's quads at `time`, its slot drawn at `offset`: the slot over the old and new pictures' bounds, or
/// with a [`Rule`] the old pictures as they stand and the slot over the new's bounds through the rule's weight.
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
    // The PC's quad covers the pictures' bounds rounded out to its own pixels, within its picture area.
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

/// Whether any of `quad` can show: a zoomed camera puts most of a picture's tiles off the display, and a zoom of 8
/// must not draw 64 displays of them.
fn on_display(quad: &Quad) -> bool {
    let [width, height] = [WIDTH, HEIGHT].map(|extent| to_f32(extent.into()));
    let xs = quad.corners.map(|[x, _]| x);
    let ys = quad.corners.map(|[_, y]| y);
    let below = |values: [f32; 4], limit: f32| values.iter().all(|&value| value <= limit);
    let above = |values: [f32; 4], limit: f32| values.iter().all(|&value| value >= limit);
    !(below(xs, 0.0) || below(ys, 0.0) || above(xs, width) || above(ys, height))
}

/// The uv rectangle of `tile`'s shown texels.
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

/// A picture tile's `quad`, sampled where the PC samples pictures and through the layer's `filter`.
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

/// Leans the pictures among `quads`, the 4:3 stage's, towards their full-size level.
fn sharpen(quads: &mut [Quad]) {
    for texels in quads.iter_mut().filter_map(|quad| quad.pc_texels.as_mut()) {
        texels.bias_eighths = STANDARD_BIAS_EIGHTHS;
    }
}

/// The passes that fill the slots of the crossfades among `layers`, the first `shrunk` of them the 4:3 stage's, at
/// `time`, each its old and new pictures summed, premultiplied and weighted, into a transparent target.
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
                // The PC copies what is drawn so far into the slot before the new pictures go in, so a translucent
                // new texel shows what lies under the change (main-7 run `layer2`, frame 2559).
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
            // One byte splits the two weights, as the PC's quad over the display does: they always sum to 1.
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

/// The PC hands alpha to Direct3D as a byte truncated from its float (0.01 x 255 = 2.55 draws as 2, ef-5's 1,308 picture
/// draws), so the quad carries that byte's value; a float under 0 draws as byte 0 (ef-12 run 1 frame 3349).
pub(crate) fn pc_alpha(alpha: f32) -> f32 {
    (alpha * 255.0).floor().max(0.0) / 255.0
}

const fn rect(left: f32, top: f32, right: f32, bottom: f32) -> [[f32; 2]; 4] {
    [[left, top], [left, bottom], [right, top], [right, bottom]]
}

/// [`Program::MaskWeight`]'s sweep byte at `progress`, as the PC's `0x512ec0` computes it: `2p - 1` in single precision,
/// its magnitude times 255 in double precision cut toward zero (`cvttsd2si`), added while `2p - 1` is negative and
/// subtracted after. Matched on 274 PC overlap draws (evidence/mask-fix-3).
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
