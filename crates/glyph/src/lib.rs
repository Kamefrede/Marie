//! Glyphs as the PC game draws them: stock FreeType loads each outline with CFF stem darkening on, and a port of
//! FreeType 2.7.1's smooth rasteriser turns it into coverage. FreeType's own renderer gives other bytes since 2.8.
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
