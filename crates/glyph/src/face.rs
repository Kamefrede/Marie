//! The one FreeType binding: open a CFF face from bytes, set its pixel size, load unhinted outlines with stem
//! darkening on. Every raw pointer stays inside this module.

use std::ffi::c_long;
use std::fmt;
use std::ptr;
use std::sync::Arc;

use freetype_sys as ft;

use crate::raster::{Outline, Vector};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// A FreeType call returned a non-zero error code.
    FreeType { call: &'static str, code: i32 },
    /// The face maps no glyph to this code point.
    Missing(u32),
    /// The loaded glyph is a bitmap or another non-outline format.
    NotOutline(u32),
    /// A coordinate or advance of this code point's glyph does not fit 32 bits.
    OutOfRange(u32),
    /// The font is larger than FreeType's `FT_Long` size argument holds.
    TooLarge,
    /// The font's `hhea` or `hmtx` table is missing or shorter than its glyph count needs.
    BadMetrics,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::FreeType { call, code } => {
                write!(f, "{call} failed with FreeType error {code:#x}")
            }
            Self::Missing(code_point) => write!(f, "no glyph for U+{code_point:04X}"),
            Self::NotOutline(code_point) => {
                write!(f, "the glyph for U+{code_point:04X} is not an outline")
            }
            Self::OutOfRange(code_point) => write!(
                f,
                "the glyph for U+{code_point:04X} exceeds 32-bit coordinates"
            ),
            Self::TooLarge => f.write_str("font file too large"),
            Self::BadMetrics => f.write_str("the font's hhea or hmtx table is missing or short"),
        }
    }
}

impl std::error::Error for Error {}

const fn check(call: &'static str, code: ft::FT_Error) -> Result<(), Error> {
    if code == 0 {
        Ok(())
    } else {
        Err(Error::FreeType { call, code })
    }
}

/// One glyph's advance and outline, copied out of FreeType's glyph slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Glyph {
    /// Horizontal advance in 26.6 pixels.
    pub advance: i32,
    /// The left side bearing the font stores in `hmtx`, in unscaled font units.
    pub side_bearing: i16,
    /// Unhinted outline box from the slot's metrics, 26.6 pixels: top bearing (up is positive), width and height.
    pub bearing_y: i32,
    pub width: i32,
    pub height: i32,
    pub points: Vec<Vector>,
    pub tags: Vec<u8>,
    pub contours: Vec<u16>,
    pub flags: i32,
}

impl Glyph {
    #[must_use]
    pub fn outline(&self) -> Outline<'_> {
        Outline {
            points: &self.points,
            tags: &self.tags,
            contours: &self.contours,
            flags: self.flags,
        }
    }
}

/// A FreeType library with one face opened on bytes it owns. The library is private to the face, so a face never
/// shares FreeType state with another and needs no locking beyond `&mut self`.
pub struct Face {
    library: ft::FT_Library,
    handle: ft::FT_Face,
    /// `hmtx`'s long metrics (advance, side bearing) then its lone side bearings, big-endian.
    hmtx: Box<[u8]>,
    long_metrics: usize,
    // FreeType reads the font from this buffer for as long as the face lives.
    font: Arc<[u8]>,
}

impl Face {
    /// Opens the first face in `bytes` with CFF stem darkening on, at FreeType's default darkening parameters.
    ///
    /// # Errors
    /// When FreeType cannot start, rejects the darkening property, or cannot parse the font.
    #[allow(unsafe_code)]
    pub fn new(bytes: Arc<[u8]>) -> Result<Self, Error> {
        let size = c_long::try_from(bytes.len()).map_err(|_| Error::TooLarge)?;
        let mut library = ptr::null_mut();
        // SAFETY: FT_Init_FreeType writes a new library handle through a valid out pointer.
        check("FT_Init_FreeType", unsafe {
            ft::FT_Init_FreeType(&raw mut library)
        })?;
        let mut face = Self {
            library,
            handle: ptr::null_mut(),
            hmtx: Box::default(),
            long_metrics: 0,
            font: bytes,
        };
        let no_stem_darkening: ft::FT_Bool = 0;
        // SAFETY: the library is live, the names are NUL-terminated, and "no-stem-darkening" takes an FT_Bool.
        check("FT_Property_Set", unsafe {
            ft::FT_Property_Set(
                face.library,
                c"cff".as_ptr(),
                c"no-stem-darkening".as_ptr(),
                (&raw const no_stem_darkening).cast(),
            )
        })?;
        // SAFETY: the buffer outlives the face: `Drop` frees the library, and with it the face, before `font`.
        check("FT_New_Memory_Face", unsafe {
            ft::FT_New_Memory_Face(
                face.library,
                face.font.as_ptr(),
                size,
                0,
                &raw mut face.handle,
            )
        })?;
        let hhea = face.table(*b"hhea")?;
        let long_metrics = hhea.get(34..36).ok_or(Error::BadMetrics)?;
        face.long_metrics = usize::from(u16::from_be_bytes([long_metrics[0], long_metrics[1]]));
        face.hmtx = face.table(*b"hmtx")?.into_boxed_slice();
        Ok(face)
    }

    /// Copies the sfnt table `tag` out of the font.
    #[allow(unsafe_code)]
    fn table(&self, tag: [u8; 4]) -> Result<Vec<u8>, Error> {
        let tag = ft::FT_ULong::from(u32::from_be_bytes(tag));
        let mut length: ft::FT_ULong = 0;
        // SAFETY: the face is live; a null buffer asks FreeType for the table's length only.
        check("FT_Load_Sfnt_Table", unsafe {
            ft::FT_Load_Sfnt_Table(self.handle, tag, 0, ptr::null_mut(), &raw mut length)
        })
        .map_err(|_| Error::BadMetrics)?;
        let mut table = vec![0; usize::try_from(length).map_err(|_| Error::BadMetrics)?];
        // SAFETY: the buffer holds the `length` bytes FreeType just reported for this table.
        check("FT_Load_Sfnt_Table", unsafe {
            ft::FT_Load_Sfnt_Table(self.handle, tag, 0, table.as_mut_ptr(), &raw mut length)
        })?;
        Ok(table)
    }

    /// The `hmtx` left side bearing of glyph `index`. Past the long metrics, the table holds side bearings alone.
    fn side_bearing(&self, index: usize) -> Result<i16, Error> {
        let offset = if index < self.long_metrics {
            4 * index + 2
        } else {
            4 * self.long_metrics + 2 * (index - self.long_metrics)
        };
        let bytes = self.hmtx.get(offset..offset + 2).ok_or(Error::BadMetrics)?;
        Ok(i16::from_be_bytes([bytes[0], bytes[1]]))
    }

    /// The face's ascender in font units, and its units per em.
    #[allow(unsafe_code)]
    #[must_use]
    pub fn ascender(&self) -> (i16, u16) {
        // SAFETY: the face is live for as long as `self`, and FreeType fills these fields when it opens the face.
        unsafe { ((*self.handle).ascender, (*self.handle).units_per_EM) }
    }

    /// Sets the em size in whole pixels, as `FT_Set_Char_Size` at 72 dpi does.
    ///
    /// # Errors
    /// When FreeType rejects the size.
    #[allow(unsafe_code)]
    pub fn set_pixel_size(&mut self, ppem: u32) -> Result<(), Error> {
        // SAFETY: the face is live for as long as `self`.
        check("FT_Set_Pixel_Sizes", unsafe {
            ft::FT_Set_Pixel_Sizes(self.handle, 0, ppem)
        })
    }

    /// Loads the glyph for `code_point` unhinted (`FT_LOAD_NO_HINTING`) and copies out its outline.
    ///
    /// # Errors
    /// When the face has no glyph for the code point, the load fails, or the glyph is not an outline.
    #[allow(unsafe_code)]
    pub fn load(&mut self, code_point: u32) -> Result<Glyph, Error> {
        // SAFETY: the face is live for as long as `self`.
        let index = unsafe { ft::FT_Get_Char_Index(self.handle, ulong(code_point)) };
        if index == 0 {
            return Err(Error::Missing(code_point));
        }
        // SAFETY: as above, and the index came from this face's charmap.
        check("FT_Load_Glyph", unsafe {
            ft::FT_Load_Glyph(self.handle, index, ft::FT_LOAD_NO_HINTING)
        })?;
        // SAFETY: after a successful load the face's glyph slot is valid until the next load on this face, which
        // `&mut self` rules out while `slot` is alive.
        let slot = unsafe { &*(*self.handle).glyph };
        if slot.format != ft::FT_GLYPH_FORMAT_OUTLINE {
            return Err(Error::NotOutline(code_point));
        }
        let outline = &slot.outline;
        // FreeType 2.13.3 made both counts unsigned short. The binding still says short; the bits are the same.
        let point_count = usize::from(outline.n_points.cast_unsigned());
        let contour_count = usize::from(outline.n_contours.cast_unsigned());
        let (points, tags, contours) = if point_count == 0 {
            (Vec::new(), Vec::new(), Vec::new())
        } else {
            // SAFETY: a loaded outline holds `n_points` points and tags and `n_contours` contour ends.
            let (points, tags, contours) = unsafe {
                (
                    std::slice::from_raw_parts(outline.points, point_count),
                    std::slice::from_raw_parts(outline.tags.cast::<u8>(), point_count),
                    std::slice::from_raw_parts(outline.contours, contour_count),
                )
            };
            (
                points
                    .iter()
                    .map(|p| {
                        Ok(Vector {
                            x: pos(p.x, code_point)?,
                            y: pos(p.y, code_point)?,
                        })
                    })
                    .collect::<Result<_, _>>()?,
                tags.to_vec(),
                contours.iter().map(|&end| end.cast_unsigned()).collect(),
            )
        };
        Ok(Glyph {
            advance: pos(slot.advance.x, code_point)?,
            side_bearing: self
                .side_bearing(usize::try_from(index).map_err(|_| Error::BadMetrics)?)?,
            bearing_y: pos(slot.metrics.horiBearingY, code_point)?,
            width: pos(slot.metrics.width, code_point)?,
            height: pos(slot.metrics.height, code_point)?,
            points,
            tags,
            contours,
            flags: outline.flags,
        })
    }
}

/// `FT_Pos` is a C `long`: 32 bits on the Vita, 64 on the desktop. The rasteriser computes in 32 bits, as the PC's
/// 32-bit build did, so a coordinate past that is refused rather than wrapped.
#[allow(
    clippy::useless_conversion,
    reason = "a C long is i32 on the Vita and i64 on the desktop"
)]
fn pos(value: ft::FT_Pos, code_point: u32) -> Result<i32, Error> {
    i32::try_from(value).map_err(|_| Error::OutOfRange(code_point))
}

#[allow(
    clippy::useless_conversion,
    reason = "a C unsigned long is u32 on the Vita and u64 on the desktop"
)]
fn ulong(value: u32) -> ft::FT_ULong {
    value.into()
}

impl Drop for Face {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: the library is live and nothing borrows it past `self`. Freeing it frees the face too.
        unsafe { ft::FT_Done_FreeType(self.library) };
    }
}
