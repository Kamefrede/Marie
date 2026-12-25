//! The renderer interface: texture handles, the draw list, capture slots, programs and blend modes, and the one trait
//! each backend implements. Types only; the scene builds draw lists and the backends draw them.
#![no_std]

extern crate alloc;

use alloc::vec::Vec;

mod in_flight;

pub use in_flight::InFlight;

/// The display's size in pixels; every pass target has it.
pub const WIDTH: u32 = 960;
pub const HEIGHT: u32 = 544;

/// RGBA, 0-255 per channel.
pub type Rgba = [u8; 4];

/// A texture a [`Renderer`] holds, from [`Renderer::upload`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TextureId(pub u32);

/// An off-screen target the size of the display, kept for the renderer's life. A pass draws into it, and a later
/// pass samples it like a texture.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CaptureSlot(pub u8);

/// What a quad samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Texture(TextureId),
    Capture(CaptureSlot),
}

/// How a quad's fragment colour is made. Every program samples one texture: the Vita's shader compiler,
/// open-shacccg, refuses a fragment program with two samplers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Program {
    /// The sampled texel times the colour factor.
    Texture,
    /// The transition mask weight `w` in every channel: the sampled texel's alpha read as a transition mask byte `m`,
    /// `w` the factor's alpha times `clamp(255 - m + sweep, 0, 255) / 255`, the PC's `EFFECT_overlap` weight,
    /// worked in whole bytes as its 8-bit texture stages do. `sweep` is the PC's signed TFACTOR byte for the
    /// progress `p`: `trunc(|2p - 1| * 255)`, added while `2p - 1 < 0` and subtracted after (`0x512ec0`), so 255 at
    /// the start and -255 at the end. That is 1 everywhere at the start, 0 everywhere at the end, and in between a
    /// ramp the full mask range wide that uncovers high mask values first. [`Program::RedAsAlpha`] puts the mask
    /// there. The PC draws a mask in two steps, each written to the 8-bit target: this program with [`Blend::Fade`]
    /// scales the new picture by `1 - w`, then [`Program::Mask`] with [`Blend::Sum`] adds `w` times the old one.
    MaskWeight { sweep: i16 },
    /// The sampled texel's colour times the colour factor times the [`Program::MaskWeight`] weight `w` of its
    /// alpha, alpha `w`: the PC's second `EFFECT_overlap` draw.
    Mask { sweep: i16 },
    /// The sampled texel's red channel as alpha, colour black: with [`Blend::ReplaceAlpha`] it writes a
    /// greyscale mask into the target's alpha.
    RedAsAlpha,
    /// The sampled texel times the colour factor, its colour then multiplied by its alpha: the premultiplied source
    /// [`Blend::Screen`] takes.
    Premultiplied,
    /// The sampled texel, its colour run through `filter` as the PC bakes it into the picture's bytes, then its alpha
    /// times the colour factor's; with `premultiply` its colour is then multiplied by its alpha, as
    /// [`Program::Premultiplied`]. The colour factor's rgb must be white: the vertex carries the filter's colour there.
    Filtered { filter: Filter, premultiply: bool },
    /// One blur step of a shade, the PC's `0x545ed0`: four taps of the texture, [`SHADE_TAP`] PC pixels off along
    /// both axes, `3/8` each on one diagonal and `1/8` each on the other, alpha 1. The PC's capture is a 1280x1024
    /// target cleared to black, so a tap below its row 719 pulls black in: each tap is weighted by
    /// `1 - clamp(y - 719.5, 0, 1)`, `y` the tap's row in PC pixels. The vertex colour is [`shade_vertex`]'s.
    Shade,
}

/// How far each of a shade step's taps sits from its pixel, in PC pixels along each axis (`0x721048`).
pub const SHADE_TAP: f32 = 1.5;

/// The PC row of a display-sized capture's `v`, `v * rows[0] + rows[1]`: display row `y` lands on PC row
/// `(y - 2) * 4/3`.
#[allow(
    clippy::cast_precision_loss,
    reason = "the display's height is exact as an f32"
)]
pub const DISPLAY_PC_ROWS: [f32; 2] = [HEIGHT as f32 * 4.0 / 3.0, -8.0 / 3.0];

/// The vertex colour of a [`Program::Shade`] quad over a capture whose `v` lands on PC row `v * rows[0] + rows[1]`
/// and whose width is the PC's 1280: the taps' offset in `u` and `v`, then `rows`.
#[must_use]
pub fn shade_vertex(rows: [f32; 2]) -> [f32; 4] {
    [SHADE_TAP / 1280.0, SHADE_TAP / rows[0], rows[0], rows[1]]
}

/// A picture filter the script sets with `MALIE_CGFILTER` or `MALIE_CHARFILTER` (research/picture-filters.md).
///
/// Both kinds work on a straight texel's colour bytes and leave its alpha. `weight` is the PC's
/// `trunc(amount * 255 / 100)`; 0 leaves the picture as it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Filter {
    /// `inv`: each channel `c + trunc((255 - 2c) * weight / 255)`.
    Inv { weight: u8 },
    /// `col`: each channel mixed by `weight` towards the PC's colour table at the texel's luminance. `hls` is the
    /// colour as the PC stores it to build that table: hue, lightness and saturation bytes.
    Col { weight: u8, hls: [u8; 3] },
}

impl Filter {
    /// The vertex colour and program parameter of a quad drawn through the filter with colour factor `colour`.
    ///
    /// A filtered quad's colour factor is white with an alpha, so the vertex colour's rgb is free: it carries col's
    /// hue, lightness and saturation bytes over 255. The parameter is kind (1 inv, 2 col) | premultiply << 2 |
    /// weight << 3, exact as an `f32`. Vertices keep nine floats; a tenth would cost every quad of a text page.
    ///
    /// # Panics
    /// When `colour`'s rgb is not white: no filtered quad needs a colour factor.
    #[must_use]
    pub fn vertex(self, premultiply: bool, colour: [f32; 4]) -> ([f32; 4], f32) {
        let [red, green, blue, alpha] = colour;
        let white = [red, green, blue].map(f32::to_bits) == [1.0_f32.to_bits(); 3];
        assert!(white, "a filtered quad has no colour factor");
        let (kind, weight, hls) = match self {
            Self::Inv { weight } => (1, weight, [0; 3]),
            Self::Col { weight, hls } => (2, weight, hls),
        };
        let [hue, lightness, saturation] = hls.map(|byte| f32::from(byte) / 255.0);
        let parameter = kind | u16::from(premultiply) << 2 | u16::from(weight) << 3;
        ([hue, lightness, saturation, alpha], f32::from(parameter))
    }

    /// col's 256-entry table as the PC builds it once per colour (`0x583a80`, `0x61cb40`), in doubles: entry `y` is the
    /// colour at luminance `y`, rgb then 255. `inv` has no table: every entry is white.
    #[must_use]
    pub fn table(self) -> [Rgba; 256] {
        let Self::Col { hls, .. } = self else {
            return [[255; 4]; 256];
        };
        let [hue, lightness, saturation] = hls.map(f64::from);
        let hue = hue / 255.0 * 360.0;
        let saturation = saturation / 255.0;
        let (low, high) = if lightness < 128.0 {
            (0.0, 2.0 * lightness)
        } else {
            (2.0 * lightness - 255.0, 255.0)
        };
        let value = |hue: f64, m1: f64, m2: f64| {
            let h = if hue < 0.0 {
                hue + 360.0
            } else if hue >= 360.0 {
                hue - 360.0
            } else {
                hue
            };
            let fraction = if h < 60.0 {
                m1 + (m2 - m1) * h / 60.0
            } else if h < 180.0 {
                m2
            } else if h < 240.0 {
                m1 + (m2 - m1) * (240.0 - h) / 60.0
            } else {
                m1
            };
            #[allow(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "the fraction lies in 0..=1, and the cast truncates as the PC's does"
            )]
            let byte = (255.0 * fraction) as u8;
            byte
        };
        core::array::from_fn(|y| {
            let y = f64::from(u8::try_from(y).unwrap_or(u8::MAX));
            #[allow(
                clippy::cast_possible_truncation,
                reason = "the step lies in 0..=255, and the cast truncates as the PC's does"
            )]
            let step = f64::from((y * (high - low) / 255.0) as i32);
            let l = (low + step) / 255.0;
            let m2 = if l <= 0.5 {
                l * (1.0 + saturation)
            } else {
                l + saturation - l * saturation
            };
            let m1 = 2.0 * l - m2;
            [
                value(hue + 120.0, m1, m2),
                value(hue, m1, m2),
                value(hue - 120.0, m1, m2),
                255,
            ]
        })
    }
}

/// How a quad's colour combines with the target.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Blend {
    /// `src * src_alpha + dst * (1 - src_alpha)`; alpha `src_alpha + dst_alpha * (1 - src_alpha)`.
    Alpha,
    /// The target's colour kept and its alpha replaced by `src_alpha`.
    ReplaceAlpha,
    /// SVG's `feBlend mode='screen'`, the PC screens' `Add` filter: colour `src + dst * (1 - src)`, alpha kept, for a
    /// premultiplied source ([`Program::Premultiplied`]).
    Screen,
    /// The PC's `<ef>` effect `Add` passes (D3D9 `SRCALPHA`, `ONE`): colour `src * src_alpha + dst`, alpha kept.
    Add,
    /// The PC's first `EFFECT_overlap` draw (D3D9 `ZERO`, `INVSRCCOLOR`): colour `dst * (1 - src)`, alpha kept.
    Fade,
    /// The PC's second `EFFECT_overlap` draw (D3D9 `ONE`, `ONE`): colour `src + dst`, alpha kept.
    Sum,
    /// Colour `src + dst` and alpha `src_alpha + dst_alpha`: sums premultiplied quads into a transparent target.
    Accumulate,
    /// A premultiplied source over the target: colour `src + dst * (1 - src_alpha)`, alpha likewise.
    Over,
    /// The source replaces the target, colour and alpha.
    Opaque,
    /// The PC's text-field caret (D3D9 `INVDESTCOLOR`, `ZERO`): colour `src * (1 - dst)`, alpha kept. A white source
    /// inverts the target.
    Invert,
}

/// One textured quad. Textures are sampled bilinearly with clamped edges.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quad {
    pub source: Source,
    /// Left, top, right, bottom in normalised texture coordinates.
    pub uv: [f32; 4],
    /// Corners in pixels from the target's top-left: top-left, bottom-left, top-right, bottom-right.
    pub corners: [[f32; 2]; 4],
    /// Multiplies the program's colour, each channel 0 to 1.
    pub colour: [f32; 4],
    pub program: Program,
    pub blend: Blend,
    /// The texture's texels when the quad samples where the PC samples a picture ([`Quad::sampled_uv`]); `None` samples
    /// at the target's pixel centres, level 0 alone.
    pub pc_texels: Option<PcTexels>,
}

/// How a picture quad reads its texture's two levels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PcTexels {
    /// Width and height.
    pub size: [u32; 2],
    /// Added to the level of detail, in eighths of a level, the step the Vita's sampler takes.
    pub bias_eighths: i8,
}

impl Quad {
    /// What the quad adds to its level of detail, in eighths of a level.
    #[must_use]
    pub fn bias_eighths(&self) -> i8 {
        self.pc_texels.map_or(0, |texels| texels.bias_eighths)
    }

    /// The uv rectangle a backend draws on a target whose pixel spans `pixel` display units. A picture quad
    /// ([`Quad::pc_texels`]) samples as the PC's D3D9 does: at the pixel's corner rather than its centre, with the
    /// picture's coordinates half a texel on. At `s` texels per pixel the PC reads `0.5 - 0.5 s` texels before the
    /// pixel centre, so the rectangle moves by that along each of the quad's axes, whatever its scale, mirroring or
    /// rotation (picture-softness report: marie read 0.125 texel off at 1.25 texels per PC pixel).
    #[must_use]
    #[allow(clippy::suboptimal_flops, reason = "core has no f32::mul_add")]
    pub fn sampled_uv(&self, pixel: f32) -> [f32; 4] {
        let Some(PcTexels {
            size: [width, height],
            ..
        }) = self.pc_texels
        else {
            return self.uv;
        };
        let [left, top, right, bottom] = self.uv;
        let [top_left, bottom_left, top_right, _] = self.corners;
        let across = [top_right[0] - top_left[0], top_right[1] - top_left[1]];
        let down = [bottom_left[0] - top_left[0], bottom_left[1] - top_left[1]];
        let determinant = across[0] * down[1] - across[1] * down[0];
        if determinant == 0.0 {
            return self.uv;
        }
        // The corner's offset from the centre, (-pixel/2, -pixel/2), in units of the quad's two edges.
        let corner = -0.5 * pixel;
        let along_across = corner * (down[1] - down[0]) / determinant;
        let along_down = corner * (across[0] - across[1]) / determinant;
        #[allow(clippy::cast_precision_loss, reason = "texture sizes stay below 2^24")]
        let half_texel = [0.5 / width as f32, 0.5 / height as f32];
        let du = along_across * (right - left) + half_texel[0];
        let dv = along_down * (bottom - top) + half_texel[1];
        [left + du, top + dv, right + du, bottom + dv]
    }
}

/// Where a pass draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Display,
    Capture(CaptureSlot),
}

/// A target cleared to `clear`, then its quads drawn in order.
#[derive(Clone, Debug, PartialEq)]
pub struct Pass {
    pub target: Target,
    pub clear: Rgba,
    pub quads: Vec<Quad>,
}

/// One frame: its passes in order. The last pass draws into the display.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DrawList {
    pub passes: Vec<Pass>,
}

impl DrawList {
    /// The textures its quads sample, one after another as drawn.
    pub fn textures(&self) -> impl Iterator<Item = TextureId> + '_ {
        let quads = self.passes.iter().flat_map(|pass| &pass.quads);
        quads.filter_map(|quad| match quad.source {
            Source::Texture(texture) => Some(texture),
            Source::Capture(_) => None,
        })
    }
}

/// A backend that draws draw lists.
pub trait Renderer {
    type Error;

    /// Uploads a `width` x `height` RGBA image, rows packed.
    ///
    /// # Errors
    /// When `rgba` is not that size, or the backend cannot hold the texture.
    fn upload(&mut self, width: u32, height: u32, rgba: &[u8]) -> Result<TextureId, Self::Error>;

    /// Replaces every texel of `texture`, an [`Renderer::upload`]ed texture, with `rgba` of the same size.
    ///
    /// # Errors
    /// When the texture is unknown, `rgba` is not its size, or the backend fails.
    fn update(&mut self, texture: TextureId, rgba: &[u8]) -> Result<(), Self::Error>;

    /// Writes a `size` rectangle of `texture`, an [`Renderer::upload`]ed texture, from `at` with `rgba`, rows packed. No frame
    /// submitted so far may sample those texels: the renderer does not wait for one.
    ///
    /// # Errors
    /// When the texture is unknown, the rectangle leaves it, `rgba` is not its size, or the backend fails.
    fn write(
        &mut self,
        texture: TextureId,
        at: [u32; 2],
        size: [u32; 2],
        rgba: &[u8],
    ) -> Result<(), Self::Error>;

    /// Draws one frame and presents it.
    ///
    /// # Errors
    /// When the list names an unknown texture, or the backend fails.
    fn submit(&mut self, list: &DrawList) -> Result<(), Self::Error>;

    /// Bakes `texture` through `filter` now, as its first [`Program::Filtered`] draw would, without drawing it, so the
    /// frame that first draws it bakes nothing. A pair already baked costs nothing.
    ///
    /// # Errors
    /// When the texture is unknown or cannot be baked, or the backend fails.
    fn bake_ahead(&mut self, texture: TextureId, filter: Filter) -> Result<(), Self::Error>;

    /// Waits for the last submitted frame and returns the display as RGBA bytes, row-major.
    ///
    /// # Errors
    /// When the backend fails to read it back.
    fn read_frame(&mut self) -> Result<Vec<u8>, Self::Error>;
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::Filter;

    /// The PC truncates col's luminance sum in doubles. f32 is not enough (red 220, green 251, blue 0 sums to just
    /// over 213, which f32 makes 212), so the bake shaders take it in exact integer parts: `parts` here is their
    /// rule, `hundreds` (`298 r + 586 g + 114 b`) and `ones` (`912 r + 611 g + 478 b`) each exact in an f32. It is one
    /// luminance step above the PC's at a single colour, a gap taken rather than a compare in every texel.
    #[test]
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "luminance lies in 0..=255"
    )]
    fn luminance_in_integer_parts_matches_the_pcs_doubles() {
        let parts = |red: u32, green: u32, blue: u32| {
            let hundreds = 298 * red + 586 * green + 114 * blue;
            let ones = 912 * red + 611 * green + 478 * blue;
            let thousands = hundreds / 1000;
            let rest = (hundreds - 1000 * thousands) * 1000 + ones;
            thousands + u32::from(rest >= 1_000_000)
        };
        let (mut floats, mut misses) = (0, std::vec::Vec::new());
        for colour in 0_u32..1 << 24 {
            let [red, green, blue, _] = colour.to_le_bytes();
            let pc = (0.114_478 * f64::from(blue)
                + 0.586_611 * f64::from(green)
                + 0.298_912 * f64::from(red)) as u32;
            let [r, g, b] = [red, green, blue].map(f32::from);
            floats += u32::from((r * 0.298_912 + g * 0.586_611 + b * 0.114_478) as u32 != pc);
            if parts(red.into(), green.into(), blue.into()) != pc {
                misses.push(colour);
            }
        }
        // The one sum of the 18 that land on a whole number which the PC's doubles round just below it.
        assert_eq!(misses, [0x0093_f251], "colours as 0xbbggrr");
        assert!(floats > 0, "f32 matched every colour");
        std::println!("f32 luminance differs from the PC's at {floats} colours");
    }

    /// `white` gives a constant table and `inv` none: every entry white.
    #[test]
    fn white_and_inv_tables_are_white() {
        let white = Filter::Col {
            weight: 255,
            hls: [0, 255, 0],
        };
        assert_eq!(white.table(), [[255; 4]; 256]);
        assert_eq!(Filter::Inv { weight: 255 }.table(), [[255; 4]; 256]);
    }
}
