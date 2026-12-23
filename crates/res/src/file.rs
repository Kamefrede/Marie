//! The one positioned file read every desktop [`crate::Storage`] uses, on Unix (the Vita included) and Windows.

use std::fs::File;
use std::io;

/// Fills `buf` from `offset` in `file` without moving a shared cursor that other threads read through.
///
/// # Errors
/// When the read fails, or `file` ends before `buf` is full.
#[cfg(unix)]
pub fn read_exact_at(file: &File, buf: &mut [u8], offset: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(file, buf, offset)
}

/// Fills `buf` from `offset` in `file`. Windows' positioned read moves the file's cursor, which no caller reads.
///
/// # Errors
/// When the read fails, or `file` ends before `buf` is full.
#[cfg(windows)]
pub fn read_exact_at(file: &File, mut buf: &mut [u8], mut offset: u64) -> io::Result<()> {
    use std::os::windows::fs::FileExt as _;
    while !buf.is_empty() {
        match file.seek_read(buf, offset) {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(read) => {
                buf = &mut buf[read..];
                offset += read as u64;
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    /// A read inside the file fills the buffer from the offset; one past its end fails as the end of the file.
    #[test]
    fn reads_at_an_offset_and_fails_past_the_end() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-scratch/res-file");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("bytes");
        std::fs::File::create(&path)
            .unwrap()
            .write_all(&[0, 1, 2, 3, 4, 5])
            .unwrap();
        let file = std::fs::File::open(&path).unwrap();
        let mut buf = [0; 3];
        super::read_exact_at(&file, &mut buf, 2).unwrap();
        assert_eq!(buf, [2, 3, 4]);
        let error = super::read_exact_at(&file, &mut buf, 4).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::UnexpectedEof);
    }
}
