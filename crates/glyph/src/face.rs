//! The one FreeType binding. Every raw pointer stays inside this module.

use std::ffi::c_long;
use std::fmt;
use std::ptr;
use std::sync::Arc;

use freetype_sys as ft;

use crate::raster::{Outline, Vector};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    FreeType { call: &'static str, code: i32 },
    NotOutline(u32),
    OutOfRange(u32),
    Raster(u32),
    TooLarge,
    BadMetrics,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::FreeType { call, code } => {
                write!(f, "{call} failed with FreeType error {code:#x}")
            }
            Self::NotOutline(code_point) => {
                write!(f, "the glyph for U+{code_point:04X} is not an outline")
            }
            Self::OutOfRange(code_point) => write!(
                f,
                "the glyph for U+{code_point:04X} exceeds 32-bit coordinates"
            ),
            Self::Raster(index) => write!(f, "glyph {index} does not rasterise"),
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Glyph {
    /// In 26.6 pixels.
    pub advance: i32,
    /// As `hmtx` stores it, in unscaled font units.
    pub side_bearing: i16,
    /// Unhinted outline box, 26.6 pixels: top bearing (up is positive), width and height.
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

/// The library is private to the face, so a face shares no FreeType state and needs no locking beyond `&mut self`.
pub struct Face {
    library: ft::FT_Library,
    handle: ft::FT_Face,
    hmtx: Box<[u8]>,
    long_metrics: usize,
    // FreeType reads the font from this buffer for as long as the face lives.
    font: Font,
}

pub enum Font {
    Shared(Arc<[u8]>),
    Static(&'static [u8]),
}

impl Font {
    fn bytes(&self) -> &[u8] {
        match self {
            Self::Shared(bytes) => bytes,
            Self::Static(bytes) => bytes,
        }
    }
}

impl From<Arc<[u8]>> for Font {
    fn from(bytes: Arc<[u8]>) -> Self {
        Self::Shared(bytes)
    }
}

impl From<&'static [u8]> for Font {
    fn from(bytes: &'static [u8]) -> Self {
        Self::Static(bytes)
    }
}

impl Face {
    #[allow(unsafe_code)]
    pub fn new(font: impl Into<Font>) -> Result<Self, Error> {
        let font = font.into();
        let size = c_long::try_from(font.bytes().len()).map_err(|_| Error::TooLarge)?;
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
            font,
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
                face.font.bytes().as_ptr(),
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

    fn side_bearing(&self, index: usize) -> Result<i16, Error> {
        let offset = if index < self.long_metrics {
            4 * index + 2
        } else {
            4 * self.long_metrics + 2 * (index - self.long_metrics)
        };
        let bytes = self.hmtx.get(offset..offset + 2).ok_or(Error::BadMetrics)?;
        Ok(i16::from_be_bytes([bytes[0], bytes[1]]))
    }

    #[allow(unsafe_code)]
    #[must_use]
    pub fn ascender(&self) -> (i16, u16) {
        // SAFETY: the face is live for as long as `self`, and FreeType fills these fields when it opens the face.
        unsafe { ((*self.handle).ascender, (*self.handle).units_per_EM) }
    }

    #[allow(unsafe_code)]
    pub fn set_pixel_size(&mut self, ppem: u32) -> Result<(), Error> {
        // SAFETY: the face is live for as long as `self`.
        check("FT_Set_Pixel_Sizes", unsafe {
            ft::FT_Set_Pixel_Sizes(self.handle, 0, ppem)
        })
    }

    #[allow(unsafe_code)]
    pub fn load(&mut self, code_point: u32) -> Result<Glyph, Error> {
        // A code point the charmap lacks maps to index 0, the face's `.notdef` box, which the PC game draws too.
        // SAFETY: the face is live for as long as `self`.
        let index = unsafe { ft::FT_Get_Char_Index(self.handle, ulong(code_point)) };
        self.load_index(index, ft::FT_LOAD_NO_HINTING, code_point)
    }

    #[allow(unsafe_code)]
    #[must_use]
    pub fn index(&self, code_point: u32) -> Option<u32> {
        // SAFETY: the face is live for as long as `self`.
        let index = unsafe { ft::FT_Get_Char_Index(self.handle, ulong(code_point)) };
        (index != 0).then_some(index)
    }

    /// Light hinting fits heights to the pixel grid and leaves widths alone.
    pub fn load_light(&mut self, index: u32) -> Result<Glyph, Error> {
        self.load_index(
            index,
            ft::FT_LOAD_NO_BITMAP | ft::FT_LOAD_TARGET_LIGHT,
            index,
        )
    }

    #[must_use]
    pub fn spacing(&self) -> crate::Spacing {
        let table = |tag| self.table(tag).unwrap_or_default();
        crate::Spacing::new(
            self.hmtx.to_vec(),
            self.long_metrics,
            table(*b"GPOS"),
            table(*b"GSUB"),
        )
    }

    /// The light-hinted outline stroked `radius` 26.6 pixels to each side with round caps and joins.
    #[allow(unsafe_code)]
    pub fn load_stroked(&mut self, index: u32, radius: c_long) -> Result<Glyph, Error> {
        let mut glyph = self.load_light(index)?;
        if glyph.points.is_empty() {
            return Ok(glyph);
        }
        let mut stroker = ptr::null_mut();
        // SAFETY: the library is live and the out pointer valid.
        check("FT_Stroker_New", unsafe {
            ft::FT_Stroker_New(self.library, &raw mut stroker)
        })?;
        // SAFETY: the stroker is live until `FT_Stroker_Done`, and the slot still holds the outline just loaded.
        let copied = unsafe {
            ft::FT_Stroker_Set(
                stroker,
                radius,
                ft::FT_STROKER_LINECAP_ROUND,
                ft::FT_STROKER_LINEJOIN_ROUND,
                0,
            );
            self.stroke_slot(stroker, index)
        };
        // SAFETY: the stroker is live and used no more.
        unsafe { ft::FT_Stroker_Done(stroker) };
        (glyph.points, glyph.tags, glyph.contours, glyph.flags) = copied?;
        Ok(glyph)
    }

    /// # Safety
    /// `stroker` must be live, and the face's slot must hold a loaded outline.
    #[allow(unsafe_code)]
    unsafe fn stroke_slot(&self, stroker: ft::FT_Stroker, name: u32) -> Result<Parts, Error> {
        let (mut points, mut contours) = (0, 0);
        // SAFETY: the caller holds the stroker and the loaded slot.
        check("FT_Stroker_ParseOutline", unsafe {
            let outline = &raw mut (*(*self.handle).glyph).outline;
            ft::FT_Stroker_ParseOutline(stroker, outline, 0)
        })?;
        // SAFETY: both out pointers are valid.
        check("FT_Stroker_GetCounts", unsafe {
            ft::FT_Stroker_GetCounts(stroker, &raw mut points, &raw mut contours)
        })?;
        let contour_count = ft::FT_Int::try_from(contours).map_err(|_| Error::TooLarge)?;
        // SAFETY: an all-zero FT_Outline is FreeType's own empty outline.
        let mut outline: ft::FT_Outline = unsafe { std::mem::zeroed() };
        // SAFETY: FreeType allocates room for exactly the counts the stroker gave.
        check("FT_Outline_New", unsafe {
            ft::FT_Outline_New(self.library, points, contour_count, &raw mut outline)
        })?;
        outline.n_points = 0;
        outline.n_contours = 0;
        // SAFETY: `FT_Stroker_Export` appends to an outline with room for the counts, which it has; the copy ends
        // before the outline is freed.
        unsafe {
            ft::FT_Stroker_Export(stroker, &raw mut outline);
            let copied = parts(&outline, name);
            ft::FT_Outline_Done(self.library, &raw mut outline);
            copied
        }
    }

    #[allow(unsafe_code)]
    fn load_index(&mut self, index: u32, flags: i32, code_point: u32) -> Result<Glyph, Error> {
        // SAFETY: the face is live for as long as `self`; FreeType refuses an index past the font's glyphs.
        check("FT_Load_Glyph", unsafe {
            ft::FT_Load_Glyph(self.handle, index, flags)
        })?;
        // SAFETY: after a successful load the face's glyph slot is valid until the next load on this face, which
        // `&mut self` rules out while `slot` is alive.
        let slot = unsafe { &*(*self.handle).glyph };
        if slot.format != ft::FT_GLYPH_FORMAT_OUTLINE {
            return Err(Error::NotOutline(code_point));
        }
        // SAFETY: the slot holds a loaded outline.
        let (points, tags, contours, flags) = unsafe { parts(&slot.outline, code_point) }?;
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
            flags,
        })
    }
}

type Parts = (Vec<Vector>, Vec<u8>, Vec<u16>, i32);

/// # Safety
/// `outline` must be one FreeType filled.
#[allow(unsafe_code)]
unsafe fn parts(outline: &ft::FT_Outline, code_point: u32) -> Result<Parts, Error> {
    // FreeType 2.13.3 made both counts unsigned short. The binding still says short; the bits are the same.
    let point_count = usize::from(outline.n_points.cast_unsigned());
    let contour_count = usize::from(outline.n_contours.cast_unsigned());
    if point_count == 0 {
        return Ok((Vec::new(), Vec::new(), Vec::new(), outline.flags));
    }
    // SAFETY: a filled outline holds `n_points` points and tags and `n_contours` contour ends.
    let (points, tags, contours) = unsafe {
        (
            std::slice::from_raw_parts(outline.points, point_count),
            std::slice::from_raw_parts(outline.tags.cast::<u8>(), point_count),
            std::slice::from_raw_parts(outline.contours, contour_count),
        )
    };
    let points = points
        .iter()
        .map(|p| {
            Ok(Vector {
                x: pos(p.x, code_point)?,
                y: pos(p.y, code_point)?,
            })
        })
        .collect::<Result<_, _>>()?;
    let contours = contours.iter().map(|&end| end.cast_unsigned()).collect();
    Ok((points, tags.to_vec(), contours, outline.flags))
}

/// `FT_Pos` is a C `long`: 32 bits on the Vita, 64 on the desktop. The rasteriser computes in 32 bits, so a coordinate
/// past that is refused rather than wrapped.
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
