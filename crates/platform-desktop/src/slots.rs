//! The desktop's slot files: one directory, each write to a `.new` file renamed over the slot's.

use std::fs;
use std::io::Write as _;
use std::path::PathBuf;
use std::time::UNIX_EPOCH;

use saves::slot::{Entry, Store, Thumbnail};

pub struct Dir {
    pub path: PathBuf,
    /// The story's frame as last drawn without a screen over it, set by the renderer's read back.
    pub frame: Option<Thumbnail>,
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
            let modified = entry
                .metadata()
                .and_then(|meta| meta.modified())
                .map_err(error)?;
            out.push(Entry {
                name: entry.file_name().to_string_lossy().into_owned(),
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
        fs::rename(&new, &path).map_err(|error| format!("{}: {error}", path.display()))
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
        let mut dir = Dir { path, frame: None };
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
}
