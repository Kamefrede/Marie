//! The message window's marks of the page wait, auto and the skip: ours, the PC has none.
//!
//! One shows at a time, in one place: on a tab that hangs from the frame's lower edge beside
//! the close button's, as if the frame had two.

use gfx::{Blend, TextureId};
use scene::{Content, Layer, Micros, Tile, Tween};

use crate::{Pictures, Upload};

/// The tab, then each mark's glyph in [`Mark::cell`]'s order, straight RGBA (`tools/make-marks.sh`).
const ART: &[u8] = include_bytes!("../marks/marks.rgba");
const ART_SIZE: [u32; 2] = [166, 20];
/// A cell of the art, and the way from one to the next, in display pixels.
const CELL: [u16; 2] = [40, 20];
const STEP: u16 = 42;
/// Where the tab hangs on the display: both frames have their lower edge and their close button in one place.
const PLACE: [u16; 2] = [720, 522];

/// The page wait's slow breath, from full to dim and back, and how dim it gets.
const BREATH: Micros = 2_400_000;
const DIM: f32 = 0.4;
/// How long the page wait's tab and glyph take to come up.
const RISE: Micros = 300_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// The page shows whole since the time given, and the game waits for the player's press.
    Wait {
        since: Micros,
    },
    Auto,
    Skip,
}

impl Mark {
    const fn cell(self) -> u16 {
        match self {
            Self::Wait { .. } => 1,
            Self::Auto => 2,
            Self::Skip => 3,
        }
    }

    /// The opacities of the tab and the glyph at `time`: auto's and the skip's stand still.
    #[expect(
        clippy::cast_precision_loss,
        reason = "a time within one breath, far under 2^24 us"
    )]
    fn opacities(self, time: Micros) -> [f32; 2] {
        let Self::Wait { since } = self else {
            return [1.0, 1.0];
        };
        let age = time.saturating_sub(since);
        let risen = age.min(RISE) as f32 / RISE as f32;
        let turn = (age % BREATH) as f32 / BREATH as f32 * std::f32::consts::TAU;
        let breath = f32::midpoint(1.0, turn.cos());
        [risen, risen * (1.0 - DIM).mul_add(breath, DIM)]
    }
}

/// The display pixels a mark covers: left, top, right, bottom.
#[must_use]
pub fn area() -> [f32; 4] {
    let [left, top] = PLACE;
    [left, top, left + CELL[0], top + CELL[1]].map(f32::from)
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
                return Err(format!("the window's marks: {error}"));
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

/// `mark` at `time` from the marks' `texture`, its glyph over its tab, on a window whose text stands at `alpha`.
///
/// The tab is as clear as the frame it hangs from, at `frame_opacity`; the glyph is as solid as the text.
pub fn layers(
    texture: TextureId,
    mark: Mark,
    time: Micros,
    alpha: f32,
    frame_opacity: f32,
) -> impl Iterator<Item = Layer> {
    let [tab, glyph] = mark.opacities(time);
    [
        layer(texture, 0, tab * alpha * frame_opacity),
        layer(texture, mark.cell(), glyph * alpha),
    ]
    .into_iter()
}

fn layer(texture: TextureId, cell: u16, opacity: f32) -> Layer {
    let [width, height] = ART_SIZE.map(u32::next_power_of_two);
    let left = f32::from(cell * STEP);
    let [cell_width, cell_height] = CELL.map(f32::from);
    let [x, y] = PLACE.map(f32::from);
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
            part: [left, 0.0, left + cell_width, cell_height],
        },
        scale: [1.0, 1.0],
        turn: 0.0,
        offset: [x - left, y],
        opacity: Tween::constant(opacity),
        blend: Blend::Alpha,
        filter: None,
        standard: None,
    }
}
