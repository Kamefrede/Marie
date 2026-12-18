//! PNG and WebP decoding through the `VitaSDK`'s C libpng and libwebp, the comparison against the pure-Rust decoders.

use core::ffi::{c_char, c_int, c_void};

use crate::Error;

const PNG_IMAGE_VERSION: u32 = 1;
const PNG_FORMAT_RGBA: u32 = 0x03;

/// libpng's `png_image`, the simplified read API's state (png.h).
#[repr(C)]
struct PngImage {
    opaque: *mut c_void,
    version: u32,
    width: u32,
    height: u32,
    format: u32,
    flags: u32,
    colormap_entries: u32,
    warning_or_error: u32,
    message: [c_char; 64],
}

#[link(name = "png16", kind = "static")]
unsafe extern "C" {
    fn png_image_begin_read_from_memory(
        image: *mut PngImage,
        memory: *const c_void,
        size: usize,
    ) -> c_int;
    fn png_image_finish_read(
        image: *mut PngImage,
        background: *const c_void,
        buffer: *mut c_void,
        row_stride: i32,
        colormap: *mut c_void,
    ) -> c_int;
    fn png_image_free(image: *mut PngImage);
}

// libpng's inflate calls; after libpng so the static link resolves them.
#[link(name = "z", kind = "static")]
unsafe extern "C" {}

#[link(name = "webpdecoder", kind = "static")]
unsafe extern "C" {
    fn WebPGetInfo(
        data: *const u8,
        data_size: usize,
        width: *mut c_int,
        height: *mut c_int,
    ) -> c_int;
    fn WebPDecodeRGBAInto(
        data: *const u8,
        data_size: usize,
        output: *mut u8,
        output_size: usize,
        output_stride: c_int,
    ) -> *mut u8;
}

/// Decodes a PNG file with libpng into `rgba` (RGBA8, rows packed), replacing its contents. Returns width and height.
///
/// # Errors
///
/// When libpng rejects the file.
pub fn decode_png(file: &[u8], rgba: &mut Vec<u8>) -> Result<(u32, u32), Error> {
    let mut image = PngImage {
        opaque: core::ptr::null_mut(),
        version: PNG_IMAGE_VERSION,
        width: 0,
        height: 0,
        format: 0,
        flags: 0,
        colormap_entries: 0,
        warning_or_error: 0,
        message: [0; 64],
    };
    // SAFETY: `image` is initialised as png.h requires (version set, opaque null), and `file` outlives the call.
    if unsafe { png_image_begin_read_from_memory(&raw mut image, file.as_ptr().cast(), file.len()) }
        == 0
    {
        return Err(Error::Invalid("png_image_begin_read_from_memory failed"));
    }
    image.format = PNG_FORMAT_RGBA;
    let (width, height) = (image.width, image.height);
    let Some(stride) = width
        .checked_mul(4)
        .and_then(|stride| i32::try_from(stride).ok())
    else {
        // SAFETY: `image` was begun above and is freed once.
        unsafe { png_image_free(&raw mut image) };
        return Err(Error::Invalid("png too wide"));
    };
    rgba.clear();
    rgba.resize(width as usize * height as usize * 4, 0);
    // SAFETY: `rgba` holds `height` rows of `stride` bytes, exactly what an RGBA8 read of this image writes.
    // A successful or failed finish_read frees `opaque` itself.
    let finished = unsafe {
        png_image_finish_read(
            &raw mut image,
            core::ptr::null(),
            rgba.as_mut_ptr().cast(),
            stride,
            core::ptr::null_mut(),
        )
    };
    if finished == 0 {
        return Err(Error::Invalid("png_image_finish_read failed"));
    }
    Ok((width, height))
}

/// Decodes a WebP file with libwebp into `rgba` (RGBA8, rows packed), replacing its contents. Returns width and height.
///
/// # Errors
///
/// When libwebp rejects the file.
pub fn decode_webp(file: &[u8], rgba: &mut Vec<u8>) -> Result<(u32, u32), Error> {
    let (width, height) = webp_size(file)?;
    rgba.clear();
    rgba.resize(width as usize * height as usize * 4, 0);
    decode_webp_into(file, rgba)
}

/// Decodes a WebP file with libwebp into the front of `rgba` (RGBA8, rows packed). Returns width and height.
///
/// # Errors
///
/// When libwebp rejects the file or `rgba` is too small for it.
pub fn decode_webp_into(file: &[u8], rgba: &mut [u8]) -> Result<(u32, u32), Error> {
    let (width, height) = webp_size(file)?;
    let stride = width as usize * 4;
    let bytes = stride * height as usize;
    if bytes > rgba.len() {
        return Err(Error::Invalid("webp larger than its output buffer"));
    }
    let stride_arg = c_int::try_from(stride).map_err(|_| Error::Invalid("webp too wide"))?;
    // SAFETY: `rgba` has at least `bytes` writable bytes, `height` rows of `stride`, and `file` outlives the call.
    let written = unsafe {
        WebPDecodeRGBAInto(
            file.as_ptr(),
            file.len(),
            rgba.as_mut_ptr(),
            bytes,
            stride_arg,
        )
    };
    if written.is_null() {
        return Err(Error::Invalid("WebPDecodeRGBAInto failed"));
    }
    Ok((width, height))
}

fn webp_size(file: &[u8]) -> Result<(u32, u32), Error> {
    let (mut width, mut height): (c_int, c_int) = (0, 0);
    // SAFETY: `file` outlives the call and the two out-pointers are valid.
    if unsafe { WebPGetInfo(file.as_ptr(), file.len(), &raw mut width, &raw mut height) } == 0 {
        return Err(Error::Invalid("WebPGetInfo failed"));
    }
    let (Ok(width), Ok(height)) = (u32::try_from(width), u32::try_from(height)) else {
        return Err(Error::Invalid("webp size negative"));
    };
    Ok((width, height))
}
