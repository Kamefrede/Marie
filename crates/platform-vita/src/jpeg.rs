//! Hardware JPEG decoding through `SceJpeg`'s MJPEG decoder: decode to YCbCr, then colour-convert to RGBA.
//!
//! The decoder takes baseline 4:2:0 or 4:2:2 JPEGs from 64x64 up to 2032x1088 (`Vita3K`'s `SceJpegUser.cpp` checks
//! the same). Its buffers sit in one video memory (CDRAM) block: on hardware `sceJpegGetOutputInfo` and the decode
//! return 0x80650053 for input in physically contiguous or ordinary main memory, and accept it only in CDRAM
//! (art-bench `jpeg-probe`, hardware session 2).

use core::ffi::c_void;

use vitasdk_sys::{
    SCE_KERNEL_MEMBLOCK_TYPE_USER_CDRAM_RW, SCE_KERNEL_MEMBLOCK_TYPE_USER_MAIN_PHYCONT_NC_RW,
    SCE_KERNEL_MEMBLOCK_TYPE_USER_MAIN_PHYCONT_RW, SCE_KERNEL_MEMBLOCK_TYPE_USER_RW,
    SceJpegOutputInfo, SceKernelMemBlockType, sceJpegFinishMJpeg, sceJpegGetOutputInfo,
    sceJpegInitMJpeg, sceJpegMJpegCsc, sceKernelAllocMemBlock, sceKernelFreeMemBlock,
    sceKernelGetMemBlockBase,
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
/// CDRAM blocks come in 256 KiB units.
const BLOCK_ALIGN: usize = 256 * 1024;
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
                SCE_KERNEL_MEMBLOCK_TYPE_USER_CDRAM_RW,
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
    /// CDRAM owned by `self` until the next decode.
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

/// The memory a [`probe`] puts the JPEG input in: physically contiguous uncached or cached, video memory (what
/// [`Mjpeg`] uses), or ordinary cached user memory as the control.
#[derive(Clone, Copy)]
pub enum ProbeMemory {
    PhycontNc,
    Phycont,
    Cdram,
    UserRw,
}

impl ProbeMemory {
    pub const ALL: [Self; 4] = [Self::PhycontNc, Self::Phycont, Self::Cdram, Self::UserRw];

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::PhycontNc => "phycont-nc",
            Self::Phycont => "phycont",
            Self::Cdram => "cdram",
            Self::UserRw => "user-rw",
        }
    }

    const fn memblock_type(self) -> SceKernelMemBlockType {
        match self {
            Self::PhycontNc => SCE_KERNEL_MEMBLOCK_TYPE_USER_MAIN_PHYCONT_NC_RW,
            Self::Phycont => SCE_KERNEL_MEMBLOCK_TYPE_USER_MAIN_PHYCONT_RW,
            Self::Cdram => SCE_KERNEL_MEMBLOCK_TYPE_USER_CDRAM_RW,
            Self::UserRw => SCE_KERNEL_MEMBLOCK_TYPE_USER_RW,
        }
    }
}

/// What one [`probe`] placement returned. `decode` is set only when `output_info` passed.
pub struct ProbeOutcome {
    pub output_info: i32,
    pub width: u16,
    pub height: u16,
    pub output_size: u32,
    pub decode: Option<i32>,
    /// Non-zero bytes in the decoded YCbCr planes, which start zeroed: 0 means the decoder wrote nothing.
    pub ycbcr_nonzero: usize,
}

/// 1 MiB is a whole unit of every probed memory type.
const PROBE_BLOCK: usize = 1024 * 1024;
/// Where the YCbCr output starts in the input's block: past any probed input offset plus a 256 KiB file.
const PROBE_YCBCR_OFFSET: usize = PROBE_BLOCK / 2;

/// Calls `sceJpegGetOutputInfo` on `file` in one memory placement, and decodes to YCbCr when that passes.
///
/// The file is copied `input_offset` bytes into a fresh block of `memory`. The output-info struct is on this
/// thread's stack or, when `info_in_phycont`, at the start of its own uncached physically contiguous block. The
/// YCbCr output goes in the input's block. Initialises and finishes the library around the calls and frees every
/// block on every path.
///
/// # Errors
///
/// When the file does not fit, or the library or a block fails to initialise. The probed calls' codes are in the
/// outcome, not errors.
pub fn probe(
    file: &[u8],
    memory: ProbeMemory,
    info_in_phycont: bool,
    input_offset: usize,
) -> Result<ProbeOutcome, Error> {
    if input_offset + file.len() > PROBE_YCBCR_OFFSET {
        return Err(Error::Invalid("jpeg probe file larger than its region"));
    }
    let file_size =
        u32::try_from(file.len()).map_err(|_| Error::Invalid("jpeg file over 4 GiB"))?;
    let _library = Library::init()?;
    let input_block = Block::new(memory.memblock_type())?;
    let info_block = info_in_phycont
        .then(|| Block::new(SCE_KERNEL_MEMBLOCK_TYPE_USER_MAIN_PHYCONT_NC_RW))
        .transpose()?;
    // SAFETY: the block is PROBE_BLOCK bytes, and the file ends before PROBE_YCBCR_OFFSET, checked above.
    let (input, ycbcr) = unsafe {
        let input = input_block.base.cast::<u8>().add(input_offset);
        core::ptr::copy_nonoverlapping(file.as_ptr(), input, file.len());
        let ycbcr = input_block.base.cast::<u8>().add(PROBE_YCBCR_OFFSET);
        core::ptr::write_bytes(ycbcr, 0, PROBE_BLOCK - PROBE_YCBCR_OFFSET);
        (input, ycbcr)
    };
    // SAFETY: an all-zero SceJpegOutputInfo is a valid value of this plain C struct.
    let mut stack_info: SceJpegOutputInfo = unsafe { core::mem::zeroed() };
    let info: *mut SceJpegOutputInfo = info_block.as_ref().map_or(&raw mut stack_info, |block| {
        let info = block.base.cast::<SceJpegOutputInfo>();
        // SAFETY: the block is 1 MiB aligned and far larger than the struct; zero is a valid value.
        unsafe { info.write(core::mem::zeroed()) };
        info
    });
    // SAFETY: `input` holds `file_size` bytes of JPEG and `info` points at a writable SceJpegOutputInfo.
    let output_info =
        unsafe { sceJpegGetOutputInfo(input, file_size, NO_CSC_OUTPUT, MJPEG_WITH_DHT, info) };
    // SAFETY: `info` is valid as above; the firmware has written it or left it zeroed.
    let info = unsafe { info.read() };
    let mut outcome = ProbeOutcome {
        output_info,
        width: info.width,
        height: info.height,
        output_size: info.outputSize,
        decode: None,
        ycbcr_nonzero: 0,
    };
    if output_info < 0 || info.outputSize as usize > PROBE_BLOCK - PROBE_YCBCR_OFFSET {
        return Ok(outcome);
    }
    // SAFETY: the YCbCr region holds `PROBE_BLOCK - PROBE_YCBCR_OFFSET` >= `outputSize` bytes, and a null
    // coefficient buffer is what a baseline decode without split decoding takes.
    let decode = unsafe {
        decode_mjpeg_ycbcr(
            input,
            file_size,
            ycbcr,
            info.outputSize,
            MJPEG_WITH_DHT,
            core::ptr::null_mut(),
            0,
        )
    };
    outcome.decode = Some(decode);
    // SAFETY: the YCbCr region is `outputSize` initialised bytes inside the block, read before the block is freed.
    let planes = unsafe { core::slice::from_raw_parts(ycbcr, info.outputSize as usize) };
    outcome.ycbcr_nonzero = planes.iter().filter(|&&byte| byte != 0).count();
    Ok(outcome)
}

/// The MJPEG library, finished on drop.
struct Library;

impl Library {
    fn init() -> Result<Self, Error> {
        // SAFETY: no arguments, no preconditions.
        check("sceJpegInitMJpeg", unsafe { sceJpegInitMJpeg(1) })?;
        Ok(Self)
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: the library was initialised in `init`.
        unsafe { sceJpegFinishMJpeg() };
    }
}

/// One `PROBE_BLOCK` memory block, freed on drop.
struct Block {
    uid: i32,
    base: *mut c_void,
}

impl Block {
    fn new(memblock_type: SceKernelMemBlockType) -> Result<Self, Error> {
        #[expect(clippy::cast_possible_truncation, reason = "PROBE_BLOCK is 1 MiB")]
        let size = PROBE_BLOCK as u32;
        // SAFETY: the name is a NUL-terminated literal and a null option pointer is documented as "no options".
        let uid = check("sceKernelAllocMemBlock", unsafe {
            sceKernelAllocMemBlock(
                c"jpeg-probe".as_ptr(),
                memblock_type,
                size,
                core::ptr::null_mut(),
            )
        })?;
        let mut block = Self {
            uid,
            base: core::ptr::null_mut(),
        };
        // SAFETY: `uid` is a block we own and `base` is a valid out-pointer.
        check("sceKernelGetMemBlockBase", unsafe {
            sceKernelGetMemBlockBase(uid, &raw mut block.base)
        })?;
        Ok(block)
    }
}

impl Drop for Block {
    fn drop(&mut self) {
        // SAFETY: `uid` came from sceKernelAllocMemBlock and is freed once.
        unsafe { sceKernelFreeMemBlock(self.uid) };
    }
}
