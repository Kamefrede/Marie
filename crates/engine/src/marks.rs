//! The reader's marks of the page wait, auto and the skip: ours, the PC has none. Their look is that of light's older
//! releases.
//!
//! The page wait's cursor stands after the last letter shown: a triangle that dips onto its bar. Auto's word stands at
//! the picture's top left, the skip's at its top right.

use std::f32::consts::TAU;

use format::tf::Aspect;
use gfx::{Blend, Program, Quad, Source, TextureId};
use scene::{Content, Layer, Micros, Tile, Tween};

use crate::{Pictures, Upload};

/// The marks' cells side by side, straight RGBA (`tools/make-marks.sh`).
const ART: &[u8] = include_bytes!("../marks/marks.rgba");
const ART_SIZE: [u32; 2] = [224, 24];

/// A piece of the art: its left edge there, its top being the art's, and its size, in display pixels.
#[derive(Clone, Copy)]
struct Cell {
    left: f32,
    size: [f32; 2],
}

const AUTO_WORD: Cell = Cell {
    left: 0.0,
    size: [68.0, 24.0],
};
const SKIP_WORD: Cell = Cell {
    left: 68.0,
    size: [68.0, 24.0],
};
const AUTO_ARROW: Cell = Cell {
    left: 136.0,
    size: [20.0, 20.0],
};
const SKIP_ARROW: Cell = Cell {
    left: 156.0,
    size: [20.0, 20.0],
};
const WAIT_ARROW: Cell = Cell {
    left: 176.0,
    size: [24.0, 16.0],
};
const WAIT_BAR: Cell = Cell {
    left: 200.0,
    size: [24.0, 10.0],
};

/// The display's width, and the bar 4:3 leaves on either side of its picture.
const WIDTH: f32 = 960.0;
const STANDARD_BAR: f32 = 120.0;
/// The arrow's and the word's places from the picture's side, and their tops.
const ARROW_IN: f32 = 11.0;
const WORD_IN: f32 = 33.0;
const ARROW_TOP: f32 = 15.0;
const WORD_TOP: f32 = 14.0;
/// How much higher they stand in 4:3, where the tall frame's text runs under them: its topmost reading starts at y 33.
const STANDARD_LIFT: f32 = 6.0;
/// How long the arrows of auto and the skip take to dim and come back, and how dim they get.
const AUTO_BREATH: Micros = 1_600_000;
const SKIP_BREATH: Micros = 600_000;
const DIM: f32 = 0.35;

/// The cursor's place from the end of the last letter's pen, and its parts' tops from the baseline, the triangle's as
/// it touches the bar.
const WAIT_GAP: f32 = 3.0;
const BAR_TOP: f32 = -9.0;
const DIPPED_TOP: f32 = -22.0;
/// How far the triangle rises off its bar, how much it dims up there, and how long it takes from dip to dip.
const RISE: f32 = 3.0;
const RISEN_OPACITY: f32 = 0.75;
const DIP: Micros = 1_100_000;
/// How long the cursor takes to come up.
const COME_UP: Micros = 150_000;

/// A mode that runs by itself, with its word in a corner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Running {
    Auto,
    Skip,
}

impl Running {
    /// The arrow and the word, each with its left edge on the display.
    fn cells(self, aspect: Aspect) -> [(Cell, [f32; 2]); 2] {
        let (margin, raise) = match aspect {
            Aspect::Wide => (0.0, 0.0),
            Aspect::Standard => (STANDARD_BAR, STANDARD_LIFT),
        };
        let (arrow, word) = match self {
            Self::Auto => (AUTO_ARROW, AUTO_WORD),
            Self::Skip => (SKIP_ARROW, SKIP_WORD),
        };
        let left = |cell: Cell, inwards: f32| match self {
            Self::Auto => margin + inwards,
            Self::Skip => WIDTH - margin - inwards - cell.size[0],
        };
        [
            (arrow, [left(arrow, ARROW_IN), ARROW_TOP - raise]),
            (word, [left(word, WORD_IN), WORD_TOP - raise]),
        ]
    }

    /// The display pixels the mode's mark covers: left, top, right, bottom.
    #[must_use]
    pub fn area(self, aspect: Aspect) -> [f32; 4] {
        around(
            self.cells(aspect)
                .map(|(cell, [x, y])| [x, y, x + cell.size[0], y + cell.size[1]]),
        )
    }

    /// The mode's mark at `time` from the marks' `texture`.
    pub fn layers(
        self,
        texture: TextureId,
        aspect: Aspect,
        time: Micros,
    ) -> impl Iterator<Item = Layer> {
        let breath = match self {
            Self::Auto => AUTO_BREATH,
            Self::Skip => SKIP_BREATH,
        };
        let arrow_opacity = (1.0 - DIM).mul_add(-swing(time, breath), 1.0);
        self.cells(aspect)
            .into_iter()
            .zip([arrow_opacity, 1.0])
            .map(move |((cell, place), opacity)| layer(texture, cell, place, opacity))
    }
}

/// The page wait's cursor, `age` after it came: its bar and its triangle, their corners from the end of the last letter's
/// pen and its baseline.
#[must_use]
pub fn wait(texture: TextureId, age: Micros) -> [Quad; 2] {
    let up = swing(age, DIP);
    let come = part(age.min(COME_UP), COME_UP);
    [
        quad(texture, WAIT_BAR, [WAIT_GAP, BAR_TOP], come),
        quad(
            texture,
            WAIT_ARROW,
            [WAIT_GAP, RISE.mul_add(-up, DIPPED_TOP)],
            come * (1.0 - RISEN_OPACITY).mul_add(-up, 1.0),
        ),
    ]
}

/// The most the page wait's cursor covers in its swing, from the end of the last letter's pen and its baseline: left,
/// top, right, bottom.
#[must_use]
pub fn wait_area() -> [f32; 4] {
    let [width, height] = WAIT_ARROW.size;
    let right = WAIT_GAP + width;
    around([
        [WAIT_GAP, DIPPED_TOP - RISE, right, DIPPED_TOP + height],
        [WAIT_GAP, BAR_TOP, right, BAR_TOP + WAIT_BAR.size[1]],
    ])
}

const fn around([one, other]: [[f32; 4]; 2]) -> [f32; 4] {
    [
        one[0].min(other[0]),
        one[1].min(other[1]),
        one[2].max(other[2]),
        one[3].max(other[3]),
    ]
}

/// From 0 to 1 and back once in `period`, still at both ends.
fn swing(time: Micros, period: Micros) -> f32 {
    f32::midpoint(1.0, -(part(time % period, period) * TAU).cos())
}

#[expect(
    clippy::cast_precision_loss,
    reason = "times within one swing, under 2^24 us"
)]
fn part(time: Micros, whole: Micros) -> f32 {
    time as f32 / whole as f32
}

/// The marks' texture.
pub enum Art {
    Asked(Upload),
    Made(TextureId),
    /// It failed, and was reported.
    None,
}

impl Art {
    pub fn ask(pictures: &mut impl Pictures) -> Self {
        let [width, height] = ART_SIZE;
        Self::Asked(pictures.upload(width, height, ART))
    }

    /// Takes the texture once the platform has made it.
    ///
    /// # Errors
    /// When the platform cannot make it: once.
    pub fn take(&mut self, pictures: &mut impl Pictures) -> Result<(), String> {
        let Self::Asked(upload) = *self else {
            return Ok(());
        };
        match pictures.uploaded(upload) {
            Ok(Some(texture)) => *self = Self::Made(texture),
            Ok(None) => {}
            Err(error) => {
                *self = Self::None;
                return Err(format!("the reader's marks: {error}"));
            }
        }
        Ok(())
    }

    #[must_use]
    pub const fn texture(&self) -> Option<TextureId> {
        match self {
            Self::Made(texture) => Some(*texture),
            Self::Asked(_) | Self::None => None,
        }
    }
}

fn quad(texture: TextureId, cell: Cell, [x, y]: [f32; 2], opacity: f32) -> Quad {
    #[expect(clippy::cast_precision_loss, reason = "a small power of two")]
    let [across, down] = ART_SIZE.map(|side| side.next_power_of_two() as f32);
    let [width, height] = cell.size;
    let (right, bottom) = (x + width, y + height);
    Quad {
        source: Source::Texture(texture),
        uv: [
            cell.left / across,
            0.0,
            (cell.left + width) / across,
            height / down,
        ],
        corners: [[x, y], [x, bottom], [right, y], [right, bottom]],
        colour: [1.0, 1.0, 1.0, opacity],
        program: Program::Texture,
        blend: Blend::Alpha,
        pc_texels: None,
    }
}

fn layer(texture: TextureId, cell: Cell, [x, y]: [f32; 2], opacity: f32) -> Layer {
    let [width, height] = ART_SIZE.map(u32::next_power_of_two);
    let [cell_width, cell_height] = cell.size;
    Layer {
        content: Content::Part {
            tiles: vec![Tile {
                texture,
                x: 0,
                y: 0,
                width,
                height,
                shown: ART_SIZE,
                border: 0,
            }],
            part: [cell.left, 0.0, cell.left + cell_width, cell_height],
        },
        scale: [1.0, 1.0],
        turn: 0.0,
        offset: [x - cell.left, y],
        opacity: Tween::constant(opacity),
        blend: Blend::Alpha,
        filter: None,
        standard: None,
    }
}
