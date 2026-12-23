//! Archive storage on sceIo: each archive opened once, then positioned reads (`sceIoPread`).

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

/// The open archives, in mount order.
pub struct Archives {
    fds: Vec<SceUID>,
}

impl Archives {
    /// Opens every path read-only; on failure the ones already open are closed.
    ///
    /// # Errors
    /// The first path with a NUL byte or that `sceIoOpen` refuses.
    pub fn open(paths: &[String]) -> Result<Self, Error> {
        let mut archives = Self { fds: Vec::new() };
        for path in paths {
            let path =
                CString::new(path.as_str()).map_err(|_| Error::Invalid("path holds a NUL byte"))?;
            // SAFETY: `path` is NUL-terminated and outlives the call; mode is ignored for read-only opens.
            let fd = check("sceIoOpen", unsafe {
                sceIoOpen(path.as_ptr(), SCE_O_RDONLY.cast_signed(), 0)
            })?;
            archives.fds.push(fd);
        }
        Ok(archives)
    }
}

impl Drop for Archives {
    fn drop(&mut self) {
        for &fd in &self.fds {
            // SAFETY: `fd` came from sceIoOpen and is closed only here.
            unsafe { sceIoClose(fd) };
        }
    }
}

impl res::Storage for Archives {
    fn read_at(&self, archive: u8, offset: u64, buf: &mut [u8]) -> Result<(), String> {
        let fd = *self
            .fds
            .get(usize::from(archive))
            .ok_or_else(|| format!("archive {archive} is not open"))?;
        let mut done = 0;
        while done < buf.len() {
            let rest = &mut buf[done..];
            let len = SceSize::try_from(rest.len()).unwrap_or(SceSize::MAX);
            let at = i64::try_from(offset + done as u64).map_err(|_| "offset too large")?;
            // SAFETY: `rest` is writable for `len` bytes and outlives the call; `fd` is open until drop.
            let read = unsafe { sceIoPread(fd, rest.as_mut_ptr().cast::<c_void>(), len, at) };
            let read = check("sceIoPread", read)
                .map_err(|error| format!("archive {archive} at {at}: {error}"))?;
            if read == 0 {
                return Err(format!("archive {archive} ends before {at}"));
            }
            done += usize::try_from(read).map_err(|_| "bad read count")?;
        }
        Ok(())
    }
}
