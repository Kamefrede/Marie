//! Hardware JPEG decoding through `SceJpeg`'s MJPEG decoder: decode to YCbCr, then colour-convert to RGBA.
//!
//! The decoder takes baseline 4:2:0 or 4:2:2 JPEGs from 64x64 up to 2032x1088 (`Vita3K`'s `SceJpegUser.cpp` checks
//! the same). Its buffers sit in one physically contiguous block: the decoder hardware reads and writes them by
//! physical address.

use core::ffi::c_void;

use vitasdk_sys::{
    SCE_KERNEL_MEMBLOCK_TYPE_USER_MAIN_PHYCONT_NC_RW, SceJpegOutputInfo, sceJpegFinishMJpeg,
    sceJpegGetOutputInfo, sceJpegInitMJpeg, sceJpegMJpegCsc, sceKernelAllocMemBlock,
    sceKernelFreeMemBlock, sceKernelGetMemBlockBase,
};

use crate::{Error, check};

// vita-headers declares this with `mode` third, but the firmware takes the output buffer third: a hook on a retail
// game (GrapheneCt/HonRipper) and Vita3K's SceJpegUser.cpp both use this order. With the header's order the output
// pointer receives `mode`, 0, and Vita3K decodes into nothing, leaving the planes zero.
unsafe extern "C" {
    #[link_name = "sceJpegDecodeMJpegYCbCr"]
    fn decode_mjpeg_ycbcr(
        jpeg: *const u8,
        jpeg_size: u32,
        ycbcr: *mut u8,
        ycbcr_size: u32,
        mode: i32,
        coefficients: *mut c_void,
        coefficients_size: u32,
    ) -> i32;
}

const MJPEG_WITH_DHT: i32 = 0;
const NO_CSC_OUTPUT: i32 = -1;
const PIXEL_RGBA8888: i32 = 0;
/// Physically contiguous blocks come in 1 MiB units.
const BLOCK_ALIGN: usize = 1024 * 1024;
const BUFFER_ALIGN: usize = 256;

/// The MJPEG library with its buffers, sized for JPEGs up to the size given to [`Mjpeg::new`]. Finishes the
/// library on drop.
pub struct Mjpeg {
    uid: i32,
    base: *mut u8,
    input_capacity: usize,
    ycbcr_capacity: usize,
    rgba_capacity: usize,
}

impl Mjpeg {
    /// Initialises the MJPEG library and allocates buffers for files up to `max_file_bytes` decoding to at most
    /// `max_width` by `max_height` pixels.
    ///
    /// # Errors
    ///
    /// When the library or the memory block fails to initialise.
    pub fn new(max_file_bytes: usize, max_width: u32, max_height: u32) -> Result<Self, Error> {
        let pixels = max_width as usize * max_height as usize;
        let input_capacity = max_file_bytes.next_multiple_of(BUFFER_ALIGN);
        // 4:2:2 is the largest sampling the decoder takes: two bytes a pixel, plus MCU padding of 16 rows.
        let ycbcr_capacity = (pixels * 2 + max_width as usize * 32).next_multiple_of(BUFFER_ALIGN);
        let rgba_capacity = (pixels * 4).next_multiple_of(BUFFER_ALIGN);
        let size = (input_capacity + ycbcr_capacity + rgba_capacity).next_multiple_of(BLOCK_ALIGN);
        let size_arg =
            u32::try_from(size).map_err(|_| Error::Invalid("jpeg buffers over 4 GiB"))?;
        // SAFETY: no arguments, no preconditions.
        check("sceJpegInitMJpeg", unsafe { sceJpegInitMJpeg(1) })?;
        // SAFETY: the name is a NUL-terminated literal and a null option pointer is documented as "no options".
        let uid = check("sceKernelAllocMemBlock", unsafe {
            sceKernelAllocMemBlock(
                c"jpeg".as_ptr(),
                SCE_KERNEL_MEMBLOCK_TYPE_USER_MAIN_PHYCONT_NC_RW,
                size_arg,
                core::ptr::null_mut(),
            )
        })
        .inspect_err(|_| {
            // SAFETY: the library was initialised just above.
            unsafe { sceJpegFinishMJpeg() };
        })?;
        // Built before the base lookup so that a failed lookup still frees the block and finishes the library.
        let mut mjpeg = Self {
            uid,
            base: core::ptr::null_mut(),
            input_capacity,
            ycbcr_capacity,
            rgba_capacity,
        };
        let mut base: *mut c_void = core::ptr::null_mut();
        // SAFETY: `uid` is a block we own and `base` is a valid out-pointer.
        check("sceKernelGetMemBlockBase", unsafe {
            sceKernelGetMemBlockBase(uid, &raw mut base)
        })?;
        mjpeg.base = base.cast();
        Ok(mjpeg)
    }

    /// Decodes one JPEG file and returns its width, height and RGBA8 pixels (rows packed). The pixels live in
    /// uncached memory owned by `self` until the next decode.
    ///
    /// # Errors
    ///
    /// When the file is larger than the buffers or the decoder rejects it.
    pub fn decode(&mut self, file: &[u8]) -> Result<(u32, u32, &[u8]), Error> {
        if file.len() > self.input_capacity {
            return Err(Error::Invalid("jpeg file larger than its buffer"));
        }
        let input = self.base;
        // SAFETY: the block holds input, YCbCr and RGBA regions in that order, each within the block.
        let (ycbcr, rgba) = unsafe {
            let ycbcr = input.add(self.input_capacity);
            (ycbcr, ycbcr.add(self.ycbcr_capacity))
        };
        // SAFETY: `file` fits the input region, and the regions never overlap `file`, which is caller memory.
        unsafe { core::ptr::copy_nonoverlapping(file.as_ptr(), input, file.len()) };
        let file_size =
            u32::try_from(file.len()).map_err(|_| Error::Invalid("jpeg file over 4 GiB"))?;
        // SAFETY: an all-zero SceJpegOutputInfo is a valid value of this plain C struct.
        let mut info: SceJpegOutputInfo = unsafe { core::mem::zeroed() };
        // SAFETY: `input` holds `file_size` bytes of JPEG and `info` is a valid out-pointer.
        check("sceJpegGetOutputInfo", unsafe {
            sceJpegGetOutputInfo(
                input,
                file_size,
                NO_CSC_OUTPUT,
                MJPEG_WITH_DHT,
                &raw mut info,
            )
        })?;
        let (width, height) = (u32::from(info.width), u32::from(info.height));
        if info.outputSize as usize > self.ycbcr_capacity
            || width as usize * height as usize * 4 > self.rgba_capacity
        {
            return Err(Error::Invalid("jpeg larger than the decoder's buffers"));
        }
        // SAFETY: the YCbCr region is `ycbcr_capacity` >= `outputSize` bytes in the block, and a null coefficient
        // buffer is what a baseline decode without split decoding takes.
        let pitch = check("sceJpegDecodeMJpegYCbCr", unsafe {
            decode_mjpeg_ycbcr(
                input,
                file_size,
                ycbcr,
                info.outputSize,
                MJPEG_WITH_DHT,
                core::ptr::null_mut(),
                0,
            )
        })?;
        // The decode returns the YCbCr pitch as width << 16 | height; the conversion takes it as its size.
        let xy_size = pitch.cast_unsigned();
        let frame_width = i32::from(info.width);
        // Sampling is the colour space's low half, 0x202 for 4:2:0 and 0x201 for 4:2:2.
        let sampling = info.colorSpace & 0xFFFF;
        // SAFETY: `ycbcr` holds the decoded planes and `rgba` holds `rgba_capacity` >= width * height * 4 bytes.
        check("sceJpegMJpegCsc", unsafe {
            sceJpegMJpegCsc(rgba, ycbcr, xy_size, frame_width, PIXEL_RGBA8888, sampling)
        })?;
        // SAFETY: the RGBA region holds width * height * 4 initialised bytes, borrowed with `self`.
        let pixels =
            unsafe { core::slice::from_raw_parts(rgba, width as usize * height as usize * 4) };
        Ok((width, height, pixels))
    }
}

impl Drop for Mjpeg {
    fn drop(&mut self) {
        // SAFETY: `uid` came from sceKernelAllocMemBlock and is freed once; the library was initialised in `new`.
        unsafe {
            sceKernelFreeMemBlock(self.uid);
            sceJpegFinishMJpeg();
        }
    }
}
