use std::fs::{self, DirBuilder, File, OpenOptions};
use std::path::{Path, PathBuf};

use flate2::read::GzDecoder;
use install::movie::Encoder;

const PREFIX: &str = "marie-converter-";
const LOCK: &str = "lock";

pub struct Unpacked {
    pub encoder: Encoder,
    folder: PathBuf,
    lock: Option<File>,
}

impl Unpacked {
    pub fn new(temporary: &Path, ffmpeg: &[u8], ffprobe: &[u8]) -> Result<Self, String> {
        remove_abandoned(temporary);
        let folder = new_folder(temporary)?;
        let path = |name: &str| folder.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
        let mut unpacked = Self {
            encoder: Encoder {
                ffmpeg: path("ffmpeg"),
                ffprobe: path("ffprobe"),
            },
            folder,
            lock: None,
        };
        let lock = unpacked.folder.join(LOCK);
        let held = File::create_new(&lock).map_err(|error| failed(&lock, &error))?;
        held.lock().map_err(|error| failed(&lock, &error))?;
        unpacked.lock = Some(held);
        write_program(&unpacked.encoder.ffmpeg, ffmpeg)?;
        write_program(&unpacked.encoder.ffprobe, ffprobe)?;
        Ok(unpacked)
    }
}

impl Drop for Unpacked {
    fn drop(&mut self) {
        // Windows cannot remove an open file.
        self.lock = None;
        let _ = fs::remove_dir_all(&self.folder);
    }
}

/// Removes the folders of converters stopped by closing their window, which could not clean up. A folder without a
/// lock file is still being made.
fn remove_abandoned(temporary: &Path) {
    let Ok(entries) = fs::read_dir(temporary) else {
        return;
    };
    for entry in entries.flatten() {
        let ours = entry.file_name().to_string_lossy().starts_with(PREFIX);
        let is_folder = entry.file_type().is_ok_and(|kind| kind.is_dir());
        if !ours || !is_folder {
            continue;
        }
        let Ok(lock) = File::open(entry.path().join(LOCK)) else {
            continue;
        };
        if lock.try_lock().is_ok() {
            drop(lock);
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

fn new_folder(temporary: &Path) -> Result<PathBuf, String> {
    let builder = private_folder();
    let mut number = 0;
    loop {
        let folder = temporary.join(format!("{PREFIX}{}-{number}", std::process::id()));
        match builder.create(&folder) {
            Ok(()) => return Ok(folder),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => number += 1,
            Err(error) => return Err(failed(&folder, &error)),
        }
    }
}

#[cfg(unix)]
fn private_folder() -> DirBuilder {
    let mut builder = DirBuilder::new();
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder
}

/// Windows' temporary folder is the user's own.
#[cfg(not(unix))]
fn private_folder() -> DirBuilder {
    DirBuilder::new()
}

fn write_program(path: &Path, packed: &[u8]) -> Result<(), String> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o700);
    let mut file = options.open(path).map_err(|error| failed(path, &error))?;
    std::io::copy(&mut GzDecoder::new(packed), &mut file)
        .map(|_| ())
        .map_err(|error| failed(path, &error))
}

fn failed(path: &Path, error: &std::io::Error) -> String {
    format!("{}: {error}", path.display())
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;
    use std::path::{Path, PathBuf};

    use super::Unpacked;

    fn packed(bytes: &[u8]) -> Vec<u8> {
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(bytes).unwrap();
        encoder.finish().unwrap()
    }

    fn temporary(name: &str) -> PathBuf {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-scratch/converter-unpacked")
            .join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_programs_are_there_until_the_end_and_gone_after() {
        let dir = temporary("whole");
        let unpacked = Unpacked::new(&dir, &packed(b"one"), &packed(b"two")).unwrap();
        assert_eq!(std::fs::read(&unpacked.encoder.ffmpeg).unwrap(), b"one");
        assert_eq!(std::fs::read(&unpacked.encoder.ffprobe).unwrap(), b"two");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&unpacked.folder), 0o700);
            assert_eq!(mode(&unpacked.encoder.ffmpeg), 0o700);
        }
        drop(unpacked);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    }

    #[test]
    fn a_stopped_converters_folder_goes_at_the_next_start() {
        let dir = temporary("stopped");
        let running = Unpacked::new(&dir, &packed(b"one"), &packed(b"two")).unwrap();
        let stopped = dir.join("marie-converter-0-0");
        std::fs::create_dir(&stopped).unwrap();
        std::fs::write(stopped.join("lock"), "").unwrap();
        let other = dir.join("marie-converter-notes");
        std::fs::create_dir(&other).unwrap();

        let next = Unpacked::new(&dir, &packed(b"one"), &packed(b"two")).unwrap();
        assert!(!stopped.exists());
        assert!(other.exists());
        assert!(running.encoder.ffmpeg.exists());
        assert!(next.encoder.ffmpeg.exists());
    }

    #[test]
    fn a_damaged_program_is_an_error_and_leaves_nothing() {
        let dir = temporary("damaged");
        assert!(Unpacked::new(&dir, b"not gzip", &packed(b"two")).is_err());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    }
}
