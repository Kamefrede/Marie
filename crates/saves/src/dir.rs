//! Slot files in one folder, on the desktop and the Vita alike: each write goes to a `.new` file, flushed, then renamed
//! over the slot's, so a write that fails (a full card) keeps the old save.

use std::fs;
use std::io::Write as _;
use std::path::PathBuf;
use std::time::UNIX_EPOCH;

use crate::slot::{Entry, Store, Thumbnail};

pub struct Dir {
    pub path: PathBuf,
    /// The story's frame as last drawn without a screen over it, set by the renderer's read back.
    pub frame: Option<Thumbnail>,
}

impl Dir {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            frame: None,
        }
    }
}

impl Store for Dir {
    fn list(&self) -> Result<Vec<Entry>, String> {
        let error = |error| format!("{}: {error}", self.path.display());
        let entries = match fs::read_dir(&self.path) {
            Ok(entries) => entries,
            Err(missing) if missing.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(other) => return Err(error(other)),
        };
        let mut out = Vec::new();
        for entry in entries {
            let entry = entry.map_err(error)?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if std::path::Path::new(&name)
                .extension()
                .is_some_and(|extension| extension == "new")
            {
                continue;
            }
            let modified = entry
                .metadata()
                .and_then(|meta| meta.modified())
                .map_err(error)?;
            out.push(Entry {
                name,
                time: modified
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |since| since.as_secs()),
            });
        }
        Ok(out)
    }

    fn read(&self, name: &str, len: usize) -> Result<Vec<u8>, String> {
        let path = self.path.join(name);
        let error = |error| format!("{}: {error}", path.display());
        let file = fs::File::open(&path).map_err(error)?;
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(
            &mut std::io::Read::take(file, u64::try_from(len).unwrap_or(u64::MAX)),
            &mut bytes,
        )
        .map_err(error)?;
        Ok(bytes)
    }

    fn write(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        let path = self.path.join(name);
        let new = self.path.join(format!("{name}.new"));
        let error = |error| format!("{}: {error}", new.display());
        fs::create_dir_all(&self.path).map_err(error)?;
        let mut file = fs::File::create(&new).map_err(error)?;
        file.write_all(bytes)
            .and_then(|()| file.sync_all())
            .map_err(error)?;
        let renamed = fs::rename(&new, &path).or_else(|_| {
            // The Vita's sceIoRename refuses an existing target, where POSIX replaces it.
            fs::remove_file(&path).and_then(|()| fs::rename(&new, &path))
        });
        renamed.map_err(|error| format!("{}: {error}", path.display()))
    }

    fn thumbnail(&mut self) -> Result<Thumbnail, String> {
        self.frame
            .clone()
            .ok_or_else(|| "no frame drawn yet".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_write_replaces_the_slot_whole_and_lists_its_time() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join(format!("../../target/slots-dir-{}", std::process::id()));
        let mut dir = Dir::new(path);
        assert_eq!(dir.list().unwrap(), []);
        dir.write("save-01.msv", b"one").unwrap();
        dir.write("save-01.msv", b"second").unwrap();
        let listed = dir.list().unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "save-01.msv");
        assert!(listed[0].time > 0);
        assert_eq!(dir.read("save-01.msv", 3).unwrap(), b"sec");
        assert_eq!(dir.read("save-01.msv", usize::MAX).unwrap(), b"second");
        fs::remove_dir_all(&dir.path).unwrap();
    }

    /// A full card fails the `.new` file's write, stood in for by a folder in its place: the old save stays whole.
    #[test]
    fn a_failed_write_keeps_the_old_save() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join(format!("../../target/slots-full-{}", std::process::id()));
        let mut dir = Dir::new(path);
        dir.write("save-02.msv", b"old").unwrap();
        fs::create_dir_all(dir.path.join("save-02.msv.new")).unwrap();
        assert!(dir.write("save-02.msv", b"new").is_err());
        assert_eq!(dir.read("save-02.msv", usize::MAX).unwrap(), b"old");
        assert_eq!(dir.list().unwrap().len(), 1);
        fs::remove_dir_all(&dir.path).unwrap();
    }
}
