//! Glyph bitmaps packed into one RGBA texture: white texels whose alpha is the glyph's coverage. Glyphs pack left to
//! right in shelves as tall as their tallest glyph. The texture's size is the byte budget: when a glyph no longer
//! fits, the caller clears the atlas and packs the glyphs it still needs.
#![forbid(unsafe_code)]

use std::collections::HashMap;

use crate::raster::Bitmap;

/// Texels left empty between glyphs, so bilinear sampling at a glyph's edge never reads its neighbour.
const GAP: u32 = 1;

/// Where a glyph's bitmap lies in the atlas, in texels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slot {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// A glyph as the atlas holds it: a code point rasterised at a pixel size, so one atlas can hold a code at two sizes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    pub code: u32,
    pub ppem: u32,
}

/// Places for bitmaps in a square: left to right in shelves as tall as their tallest.
#[derive(Clone, Debug)]
pub struct Shelves {
    size: u32,
    top: u32,
    height: u32,
    pen: u32,
}

impl Shelves {
    #[must_use]
    pub const fn new(size: u32) -> Self {
        Self {
            size,
            top: 0,
            height: 0,
            pen: 0,
        }
    }

    /// The top-left of a free place `width` x `height`, or `None` when there is no room left.
    pub fn insert(&mut self, [width, height]: [u32; 2]) -> Option<[u32; 2]> {
        if self.pen + width > self.size {
            self.top += self.height + GAP;
            self.height = 0;
            self.pen = 0;
        }
        if width > self.size || self.top + height > self.size {
            return None;
        }
        let at = [self.pen, self.top];
        self.pen += width + GAP;
        self.height = self.height.max(height);
        Some(at)
    }
}

pub struct Atlas {
    size: u32,
    rgba: Vec<u8>,
    slots: HashMap<Key, Slot>,
    shelves: Shelves,
    dirty: bool,
}

impl Atlas {
    /// An empty `size` x `size` atlas.
    #[must_use]
    pub fn new(size: u32) -> Self {
        Self {
            size,
            rgba: vec![0; texels(size, size) * 4],
            slots: HashMap::new(),
            shelves: Shelves::new(size),
            dirty: true,
        }
    }

    #[must_use]
    pub const fn size(&self) -> u32 {
        self.size
    }

    /// The atlas texels, rows packed.
    #[must_use]
    pub fn rgba(&self) -> &[u8] {
        &self.rgba
    }

    #[must_use]
    pub fn get(&self, key: Key) -> Option<Slot> {
        self.slots.get(&key).copied()
    }

    /// Every packed glyph's key and slot.
    pub fn slots(&self) -> impl Iterator<Item = (Key, Slot)> + '_ {
        self.slots.iter().map(|(&key, &slot)| (key, slot))
    }

    /// Packs `key`'s bitmap, or returns `None` when the atlas has no room left for it.
    pub fn insert(&mut self, key: Key, bitmap: &Bitmap) -> Option<Slot> {
        if let Some(slot) = self.get(key) {
            return Some(slot);
        }
        let (width, height) = (bitmap.width, bitmap.rows);
        let [x, y] = self.shelves.insert([width, height])?;
        let slot = Slot {
            x,
            y,
            width,
            height,
        };
        for (row, coverage) in bitmap
            .buffer
            .chunks_exact(texels(width, 1).max(1))
            .enumerate()
        {
            let start =
                (texels(self.size, slot.y) + row * texels(self.size, 1) + texels(slot.x, 1)) * 4;
            let row_texels = self.rgba[start..start + coverage.len() * 4]
                .as_chunks_mut::<4>()
                .0;
            for (texel, &alpha) in row_texels.iter_mut().zip(coverage) {
                *texel = [255, 255, 255, alpha];
            }
        }
        self.slots.insert(key, slot);
        self.dirty = true;
        Some(slot)
    }

    /// Empties the atlas.
    pub fn clear(&mut self) {
        self.rgba.fill(0);
        self.slots.clear();
        self.shelves = Shelves::new(self.size);
        self.dirty = true;
    }

    /// Whether the texels changed since the last call.
    pub const fn take_dirty(&mut self) -> bool {
        let dirty = self.dirty;
        self.dirty = false;
        dirty
    }
}

fn texels(width: u32, height: u32) -> usize {
    usize::try_from(u64::from(width) * u64::from(height)).unwrap_or(usize::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bitmap(width: u32, rows: u32) -> Bitmap {
        Bitmap {
            left: 0,
            top: 0,
            width,
            rows,
            buffer: (0..width * rows)
                .map(|value| u8::try_from(value % 251 + 1).unwrap_or(0))
                .collect(),
        }
    }

    const fn key(code: u32) -> Key {
        Key { code, ppem: 19 }
    }

    #[test]
    fn glyphs_pack_in_shelves_until_the_atlas_is_full() {
        let mut atlas = Atlas::new(8);
        let first = atlas.insert(key(1), &bitmap(3, 2));
        let second = atlas.insert(key(2), &bitmap(3, 3));
        let third = atlas.insert(key(3), &bitmap(3, 2));
        assert_eq!(first.map(|slot| [slot.x, slot.y]), Some([0, 0]));
        assert_eq!(second.map(|slot| [slot.x, slot.y]), Some([4, 0]));
        assert_eq!(third.map(|slot| [slot.x, slot.y]), Some([0, 4]));
        assert_eq!(atlas.insert(key(4), &bitmap(8, 2)), None);
        // Texel (5, 1) is the second glyph's fourth coverage value.
        assert_eq!(
            atlas.rgba()[(8 + 5) * 4..(8 + 5) * 4 + 4],
            [255, 255, 255, 5]
        );
        atlas.clear();
        assert_eq!(atlas.get(key(1)), None);
        assert_eq!(
            atlas.insert(key(4), &bitmap(8, 2)).map(|slot| slot.width),
            Some(8)
        );
    }
}
