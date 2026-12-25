#![no_std]

extern crate alloc;

use alloc::vec::Vec;

mod in_flight;

pub use in_flight::InFlight;

pub const WIDTH: u32 = 960;
pub const HEIGHT: u32 = 544;

pub type Rgba = [u8; 4];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TextureId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CaptureSlot(pub u8);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Texture(TextureId),
    Capture(CaptureSlot),
}

/// Every program samples one texture: the Vita's shader compiler, open-shacccg, refuses a fragment program with two
/// samplers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Program {
    Texture,
    /// The transition weight `w` in every channel: the factor's alpha times `clamp(255 - m + sweep, 0, 255) / 255`,
    /// where `m` is the texel's alpha. `sweep` runs from 255 at the start to -255 at the end. A mask is drawn in two
    /// steps, as on the PC: this program with [`Blend::Fade`], then [`Program::Mask`] with [`Blend::Sum`].
    MaskWeight {
        sweep: i16,
    },
    Mask {
        sweep: i16,
    },
    /// The sampled texel's red channel as alpha, colour black: with [`Blend::ReplaceAlpha`] it writes a greyscale mask
    /// into the target's alpha.
    RedAsAlpha,
    Premultiplied,
    /// The sampled texel with its colour run through `filter` and its alpha times the colour factor's. The colour
    /// factor's rgb must be white: the vertex carries the filter's colour there.
    Filtered {
        filter: Filter,
        premultiply: bool,
    },
    /// One blur step of a shade: four taps [`SHADE_TAP`] PC pixels off along both axes, `3/8` each on one diagonal and
    /// `1/8` each on the other. The PC's capture is black below its row 719, so taps there fade to black. The vertex
    /// colour is [`shade_vertex`]'s.
    Shade,
}

pub const SHADE_TAP: f32 = 1.5;

/// The PC row of a display-sized capture's `v`, as `v * rows[0] + rows[1]`: display row `y` lands on PC row `(y - 2) *
/// 4/3`.
#[allow(
    clippy::cast_precision_loss,
    reason = "the display's height is exact as an f32"
)]
pub const DISPLAY_PC_ROWS: [f32; 2] = [HEIGHT as f32 * 4.0 / 3.0, -8.0 / 3.0];

#[must_use]
pub fn shade_vertex(rows: [f32; 2]) -> [f32; 4] {
    [SHADE_TAP / 1280.0, SHADE_TAP / rows[0], rows[0], rows[1]]
}

/// A picture filter set with `MALIE_CGFILTER` or `MALIE_CHARFILTER`. It works on straight colour bytes and leaves the
/// alpha. `weight` is `trunc(amount * 255 / 100)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Filter {
    Inv {
        weight: u8,
    },
    /// Each channel is mixed by `weight` towards a colour table at the texel's luminance. `hls` is hue, lightness and
    /// saturation bytes.
    Col {
        weight: u8,
        hls: [u8; 3],
    },
}

impl Filter {
    /// The vertex colour and program parameter of a quad drawn through the filter. The vertex rgb carries `hls` over
    /// 255. The parameter is kind (1 inv, 2 col) | premultiply << 2 | weight << 3, exact as an `f32`.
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Blend {
    Alpha,
    ReplaceAlpha,
    /// `src + dst * (1 - src)`, alpha kept, for a premultiplied source ([`Program::Premultiplied`]).
    Screen,
    /// `src * src_alpha + dst`, alpha kept.
    Add,
    /// `dst * (1 - src)`, alpha kept.
    Fade,
    /// `src + dst`, alpha kept.
    Sum,
    /// `src + dst` and alpha `src_alpha + dst_alpha`: sums premultiplied quads into a transparent target.
    Accumulate,
    /// A premultiplied source over the target: `src + dst * (1 - src_alpha)`, alpha likewise.
    Over,
    Opaque,
    /// `src * (1 - dst)`, alpha kept. A white source inverts the target.
    Invert,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quad {
    pub source: Source,
    pub uv: [f32; 4],
    /// In pixels from the target's top-left: top-left, bottom-left, top-right, bottom-right.
    pub corners: [[f32; 2]; 4],
    pub colour: [f32; 4],
    pub program: Program,
    pub blend: Blend,
    /// Set when the quad samples where the PC samples a picture ([`Quad::sampled_uv`]). `None` samples at the target's
    /// pixel centres, level 0 alone.
    pub pc_texels: Option<PcTexels>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PcTexels {
    pub size: [u32; 2],
    /// Added to the level of detail, in eighths of a level, the step the Vita's sampler takes.
    pub bias_eighths: i8,
}

impl Quad {
    #[must_use]
    pub fn bias_eighths(&self) -> i8 {
        self.pc_texels.map_or(0, |texels| texels.bias_eighths)
    }

    /// The uv rectangle a backend draws on a target whose pixel spans `pixel` display units. A picture quad samples as
    /// D3D9 does: at the pixel's corner, with the picture's coordinates half a texel on. At `s` texels per pixel that
    /// is `0.5 - 0.5 s` texels before the pixel centre.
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Display,
    Capture(CaptureSlot),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pass {
    pub target: Target,
    pub clear: Rgba,
    pub quads: Vec<Quad>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DrawList {
    pub passes: Vec<Pass>,
}

impl DrawList {
    pub fn textures(&self) -> impl Iterator<Item = TextureId> + '_ {
        let quads = self.passes.iter().flat_map(|pass| &pass.quads);
        quads.filter_map(|quad| match quad.source {
            Source::Texture(texture) => Some(texture),
            Source::Capture(_) => None,
        })
    }
}

pub trait Renderer {
    type Error;

    fn upload(&mut self, width: u32, height: u32, rgba: &[u8]) -> Result<TextureId, Self::Error>;

    fn update(&mut self, texture: TextureId, rgba: &[u8]) -> Result<(), Self::Error>;

    /// Writes a `size` rectangle of `texture` from `at`, rows packed. No frame submitted so far may sample those
    /// texels: the renderer does not wait for one.
    fn write(
        &mut self,
        texture: TextureId,
        at: [u32; 2],
        size: [u32; 2],
        rgba: &[u8],
    ) -> Result<(), Self::Error>;

    fn submit(&mut self, list: &DrawList) -> Result<(), Self::Error>;

    fn bake_ahead(&mut self, texture: TextureId, filter: Filter) -> Result<(), Self::Error>;

    fn read_frame(&mut self) -> Result<Vec<u8>, Self::Error>;
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::Filter;

    /// The bake shaders take the luminance sum in exact integer parts, because an f32 sum rounds some colours to the
    /// wrong step. `parts` is their rule.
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
        assert_eq!(misses, [0x0093_f251], "colours as 0xbbggrr");
        assert!(floats > 0, "f32 matched every colour");
        std::println!("f32 luminance differs from the PC's at {floats} colours");
    }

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
