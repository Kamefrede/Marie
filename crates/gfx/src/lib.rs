//! The renderer interface: texture handles, the draw list, capture slots, programs and blend modes, and the one trait
//! each backend implements. Types only; the scene builds draw lists and the backends draw them.
#![no_std]

extern crate alloc;

use alloc::vec::Vec;

/// The display's size in pixels; every pass target has it.
pub const WIDTH: u32 = 960;
pub const HEIGHT: u32 = 544;

/// RGBA, 0-255 per channel.
pub type Rgba = [u8; 4];

/// A texture a [`Renderer`] holds, from [`Renderer::upload`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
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

    /// Draws one frame and presents it.
    ///
    /// # Errors
    /// When the list names an unknown texture, or the backend fails.
    fn submit(&mut self, list: &DrawList) -> Result<(), Self::Error>;

    /// Waits for the last submitted frame and returns the display as RGBA bytes, row-major.
    ///
    /// # Errors
    /// When the backend fails to read it back.
    fn read_frame(&mut self) -> Result<Vec<u8>, Self::Error>;
}
