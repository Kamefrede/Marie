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

/// How a quad's fragment colour is made. Every program multiplies its result by the quad's colour factor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Program {
    /// The sampled texel.
    Texture,
    /// The sampled texel, its alpha scaled by a transition mask at `progress` (0 to 1). `mask` is stretched over
    /// the quad and its red channel `m` (0 to 1) gives the factor `clamp((m + R - progress * (1 + R)) / R, 0, 1)`
    /// with `R` = [`MASK_RAMP`]: 1 everywhere at progress 0, 0 everywhere at 1, and in between a ramp `R` wide that
    /// sweeps from low mask values to high.
    Mask { mask: TextureId, progress: f32 },
}

/// How a quad's colour combines with the target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blend {
    /// `src * src_alpha + dst * (1 - src_alpha)`; alpha `src_alpha + dst_alpha * (1 - src_alpha)`.
    Alpha,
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

/// The width of [`Program::Mask`]'s ramp in mask units.
pub const MASK_RAMP: f32 = 0.25;
