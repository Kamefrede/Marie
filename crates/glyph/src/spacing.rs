//! A font's advances and pair kerning, unrounded: FreeType's `FT_Get_Kerning` reads the old `kern` table only, which
//! Literata lacks.
//!
//! Kerning takes the `kern` feature's pair lookups of `GPOS` (type 2, or 9 around it), the first glyph's advance alone:
//! all that Literata's `kern` holds. The `rvrn` feature's single substitutions of `GSUB` give the shapes a font has for its
//! place in the variation space: the cut Literata Italic keeps its text `v` and `w` there.
#![forbid(unsafe_code)]

/// A big-endian table read by offset; `None` past its end.
#[derive(Clone, Copy)]
struct Table<'a>(&'a [u8]);

impl Table<'_> {
    fn u16(self, at: usize) -> Option<usize> {
        let bytes = self.0.get(at..at + 2)?;
        Some(usize::from(u16::from_be_bytes([bytes[0], bytes[1]])))
    }

    fn i16(self, at: usize) -> Option<i16> {
        let bytes = self.0.get(at..at + 2)?;
        Some(i16::from_be_bytes([bytes[0], bytes[1]]))
    }

    fn u32(self, at: usize) -> Option<usize> {
        let bytes = self.0.get(at..at + 4)?;
        usize::try_from(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])).ok()
    }

    fn at(self, offset: usize) -> Option<Self> {
        self.0.get(offset..).map(Self)
    }

    /// The index of `glyph` among `count` records of `size` bytes from `from`, sorted by their leading glyph.
    fn search(self, from: usize, count: usize, size: usize, glyph: usize) -> Option<usize> {
        let (mut low, mut high) = (0, count);
        while low < high {
            let middle = usize::midpoint(low, high);
            let first = self.u16(from + middle * size)?;
            match first.cmp(&glyph) {
                core::cmp::Ordering::Equal => return Some(middle),
                core::cmp::Ordering::Less => low = middle + 1,
                core::cmp::Ordering::Greater => high = middle,
            }
        }
        None
    }

    /// The last of `count` 6-byte range records from `from` whose start is at or before `glyph`, when it holds it.
    fn range(self, from: usize, count: usize, glyph: usize) -> Option<usize> {
        let (mut low, mut high) = (0, count);
        while low < high {
            let middle = usize::midpoint(low, high);
            if self.u16(from + middle * 6)? <= glyph {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        let record = from + low.checked_sub(1)? * 6;
        (glyph <= self.u16(record + 2)?).then_some(record)
    }

    /// `glyph`'s index in this Coverage table.
    fn coverage(self, glyph: usize) -> Option<usize> {
        let count = self.u16(2)?;
        if self.u16(0)? == 1 {
            return self.search(4, count, 2, glyph);
        }
        let record = self.range(4, count, glyph)?;
        Some(self.u16(record + 4)? + glyph - self.u16(record)?)
    }

    /// `glyph`'s class in this `ClassDef` table, 0 when it names none.
    fn class(self, glyph: usize) -> Option<usize> {
        if self.u16(0)? == 1 {
            let index = glyph.checked_sub(self.u16(2)?);
            return match index {
                Some(index) if index < self.u16(4)? => self.u16(6 + 2 * index),
                _ => Some(0),
            };
        }
        self.range(4, self.u16(2)?, glyph)
            .map_or(Some(0), |record| self.u16(record + 4))
    }
}

/// A layout feature's tag, the type of its lookups to read, and the type that wraps one of them.
type Feature = (&'static [u8; 4], usize, usize);
const PAIR_KERNING: Feature = (b"kern", 2, 9);
const VARIANT_SHAPES: Feature = (b"rvrn", 1, 7);
const X_ADVANCE: usize = 0x4;

/// A font's advances and pair kerning, in font units.
pub struct Spacing {
    hmtx: Vec<u8>,
    long_metrics: usize,
    gpos: Vec<u8>,
    /// Each pair subtable's offset in `gpos`, by lookup.
    pairs: Vec<Vec<usize>>,
    gsub: Vec<u8>,
    /// Each single substitution's offset in `gsub`, by lookup.
    variants: Vec<Vec<usize>>,
}

impl Spacing {
    /// Reads the font's `hmtx`, `GPOS` and `GSUB`. One of the last two that is missing or cut short changes nothing.
    #[must_use]
    pub fn new(hmtx: Vec<u8>, long_metrics: usize, gpos: Vec<u8>, gsub: Vec<u8>) -> Self {
        let pairs = subtables(Table(&gpos), PAIR_KERNING).unwrap_or_default();
        let variants = subtables(Table(&gsub), VARIANT_SHAPES).unwrap_or_default();
        Self {
            hmtx,
            long_metrics,
            gpos,
            pairs,
            gsub,
            variants,
        }
    }

    /// The glyph to draw for glyph `index`: the font's own shape for its size, else `index`.
    #[must_use]
    pub fn variant(&self, index: u32) -> u32 {
        let substituted = |glyph: usize, subtables: &Vec<usize>| {
            subtables
                .iter()
                .find_map(|&at| substitute(Table(&self.gsub).at(at)?, glyph))
                .unwrap_or(glyph)
        };
        usize::try_from(index)
            .map(|glyph| self.variants.iter().fold(glyph, substituted))
            .ok()
            .and_then(|glyph| u32::try_from(glyph).ok())
            .unwrap_or(index)
    }

    /// Glyph `index`'s advance.
    #[must_use]
    pub fn advance(&self, index: u32) -> f32 {
        let Ok(index) = usize::try_from(index) else {
            return 0.0;
        };
        // The glyphs past the long metrics share the last one's advance.
        let record = index.min(self.long_metrics.saturating_sub(1));
        let advance = Table(&self.hmtx).u16(4 * record).unwrap_or(0);
        u16::try_from(advance).map_or(0.0, f32::from)
    }

    /// What `left`'s advance changes by before `right`, in font units.
    #[must_use]
    pub fn pair(&self, left: u32, right: u32) -> f32 {
        let (Ok(left), Ok(right)) = (usize::try_from(left), usize::try_from(right)) else {
            return 0.0;
        };
        self.pairs
            .iter()
            .filter_map(|subtables| {
                subtables
                    .iter()
                    .find_map(|&at| subtable(Table(&self.gpos).at(at)?, left, right))
            })
            .sum()
    }
}

/// The glyph a `SingleSubst` subtable puts for `glyph`, `None` when it names none.
fn substitute(table: Table, glyph: usize) -> Option<usize> {
    let covered = table.at(table.u16(2)?)?.coverage(glyph)?;
    if table.u16(0)? == 1 {
        // The delta wraps at 16 bits.
        return Some((glyph + table.u16(4)?) & 0xffff);
    }
    table.u16(6 + 2 * covered)
}

/// The first glyph's advance change by a `PairPos` subtable, `None` when the lookup goes on to its next one.
fn subtable(table: Table, left: usize, right: usize) -> Option<f32> {
    let formats = [table.u16(4)?, table.u16(6)?];
    let sizes = formats.map(|format| 2 * format.count_ones() as usize);
    let covered = table.at(table.u16(2)?)?.coverage(left)?;
    let value = if table.u16(0)? == 1 {
        let at = table.u16(10 + 2 * covered)?;
        let set = table.at(at)?;
        let size = 2 + sizes[0] + sizes[1];
        at + 2 + set.search(2, set.u16(0)?, size, right)? * size + 2
    } else {
        let left_class = table.at(table.u16(8)?)?.class(left)?;
        let right_class = table.at(table.u16(10)?)?.class(right)?;
        let right_classes = table.u16(14)?;
        16 + (left_class * right_classes + right_class) * (sizes[0] + sizes[1])
    };
    if formats[0] & X_ADVANCE == 0 {
        return Some(0.0);
    }
    let before = 2 * (formats[0] & (X_ADVANCE - 1)).count_ones() as usize;
    table.i16(value + before).map(f32::from)
}

/// The subtables of each lookup the Latin script's `feature` names, in lookup order.
fn subtables(table: Table, (tag, wanted, extension): Feature) -> Option<Vec<Vec<usize>>> {
    let scripts = table.at(table.u16(4)?)?;
    let features = table.at(table.u16(6)?)?;
    let lookups = table.u16(8)?;
    let script = (0..scripts.u16(0)?)
        .map(|index| 2 + 6 * index)
        .find(|&record| scripts.0.get(record..record + 4) == Some(b"latn"))?;
    let script = scripts.at(scripts.u16(script + 4)?)?;
    let language = script.at(script.u16(0)?)?;
    let mut indices = Vec::new();
    for index in 0..language.u16(4)? {
        let record = 2 + 6 * language.u16(6 + 2 * index)?;
        if features.0.get(record..record + 4) != Some(tag) {
            continue;
        }
        let feature = features.at(features.u16(record + 4)?)?;
        for lookup in 0..feature.u16(2)? {
            indices.push(feature.u16(4 + 2 * lookup)?);
        }
    }
    indices.sort_unstable();
    indices.dedup();
    let mut out = Vec::new();
    for index in indices {
        let at = lookups + table.u16(lookups + 2 + 2 * index)?;
        let lookup = table.at(at)?;
        let mut subtables = Vec::new();
        for subtable in 0..lookup.u16(4)? {
            let mut at = at + lookup.u16(6 + 2 * subtable)?;
            let mut kind = lookup.u16(0)?;
            if kind == extension {
                kind = table.u16(at + 2)?;
                at += table.u32(at + 4)?;
            }
            if kind == wanted {
                subtables.push(at);
            }
        }
        out.push(subtables);
    }
    Some(out)
}
