//! Glyphs as the PC draws them. Stock FreeType loads each glyph's outline with CFF stem darkening on, and our port
//! of FreeType 2.7.1's smooth rasteriser turns the outline into 8-bit coverage. That pairing reproduces the PC's
//! glyph bitmaps byte for byte, which no stock FreeType release since 2.8 does with its own renderer.
//!
//! Portions of this software are copyright © 2016-2024 The FreeType Project (www.freetype.org). All rights reserved.
//! `raster` is a port of FreeType 2.7.1's `ftgrays.c`, `ftoutln.c` and `ftsmooth.c`, used under the FreeType License
//! (FTL).
#![deny(unsafe_code)]

mod atlas;
mod face;
pub mod raster;
mod spacing;
pub mod story;

pub use atlas::{Atlas, Key, Shelves, Slot};
pub use face::{Error, Face, Font, Glyph};
pub use spacing::Spacing;
