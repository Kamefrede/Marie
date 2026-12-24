//! Archive storage on sceIo: each archive opened once and again after a standby, then positioned reads (`sceIoPread`).

use core::ffi::c_void;
use std::ffi::CString;

use vitasdk_sys::{
    SCE_O_RDONLY, SceIoStat, SceSize, SceUID, sceIoClose, sceIoGetstat, sceIoOpen, sceIoPread,
};

use crate::{Error, check};

/// The size of the file at `path`. `std::fs::metadata` reports a file past 2 GiB sign-extended from 32 bits (`Vita3K`:
/// 2,513,795,072 B as 18,446,744,071,928,379,392); `sceIoGetstat`'s size is 64-bit.
///
/// # Errors
/// When `path` holds a NUL byte or `sceIoGetstat` refuses it.
pub fn file_size(path: &str) -> Result<u64, Error> {
    let path = CString::new(path).map_err(|_| Error::Invalid("path holds a NUL byte"))?;
    // SAFETY: SceIoStat is plain data, valid all zero.
    let mut stat: SceIoStat = unsafe { core::mem::zeroed() };
    // SAFETY: `path` is NUL-terminated and `stat` writable; both outlive the call.
    check("sceIoGetstat", unsafe {
        sceIoGetstat(path.as_ptr(), &raw mut stat)
    })?;
    u64::try_from(stat.st_size).map_err(|_| Error::Invalid("negative file size"))
}

/// The open archives, in mount order: one a standby killed the handle of is opened again.
pub type Archives = res::reopen::Reopening<SceIo>;

/// The system's files.
pub struct SceIo;

/// An open file's descriptor, closed as it drops.
pub struct Descriptor(SceUID);

impl Drop for Descriptor {
    fn drop(&mut self) {
        // SAFETY: the descriptor came from sceIoOpen and is closed only here.
        unsafe { sceIoClose(self.0) };
    }
}

impl res::reopen::FileSystem for SceIo {
    type Handle = Descriptor;
    type Error = Error;

    fn open(&self, path: &str) -> Result<Descriptor, Error> {
        let path = CString::new(path).map_err(|_| Error::Invalid("path holds a NUL byte"))?;
        // SAFETY: `path` is NUL-terminated and outlives the call; mode is ignored for read-only opens.
        check("sceIoOpen", unsafe {
            sceIoOpen(path.as_ptr(), SCE_O_RDONLY.cast_signed(), 0)
        })
        .map(Descriptor)
    }

    fn read(&self, handle: &Descriptor, at: u64, buf: &mut [u8]) -> Result<usize, Error> {
        let len = SceSize::try_from(buf.len()).unwrap_or(SceSize::MAX);
        let at = i64::try_from(at).map_err(|_| Error::Invalid("offset too large"))?;
        // SAFETY: `buf` is writable for `len` bytes and outlives the call; the descriptor is open until it drops.
        let read = check("sceIoPread", unsafe {
            sceIoPread(handle.0, buf.as_mut_ptr().cast::<c_void>(), len, at)
        })?;
        usize::try_from(read).map_err(|_| Error::Invalid("negative read count"))
    }

    fn wakes(&self) -> u32 {
        crate::power::wakes()
    }
}
