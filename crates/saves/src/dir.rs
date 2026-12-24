//! Slot files in one folder, on the desktop and the Vita alike.
//!
//! A write goes to a `.new` file, flushed, then the old save steps aside as `.old` before `.new` takes the slot's name:
//! no step leaves the slot without a whole save, whether the write fails (a full card) or the power goes. The step aside is ours because the Vita's newlib `rename` removes an
//! existing target before `sceIoRename`, which refuses one: a crash between the two would lose the save.

use std::fs;
use std::io::Write as _;
use std::path::PathBuf;
use std::time::UNIX_EPOCH;

use crate::slot::{Entry, Store, Thumbnail};

pub struct Dir {
    pub path: PathBuf,
    /// The story's frame as last drawn without a screen over it, set by the renderer's read back.
    pub frame: Option<Thumbnail>,
    /// The platform was asked for a new `frame` and has not handed it over yet.
    pub frame_due: bool,
}

impl Dir {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            frame: None,
            frame_due: false,
        }
    }
}

/// The steps of a write, in order: a test stops after one to stand in for a crash there.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Step {
    New,
    OldAside,
    Renamed,
    Done,
}

impl Dir {
    /// Puts back a slot whose write stopped with the old save set aside, or drops the `.old` once the new one stands.
    fn restore(&self, name: &str) -> std::io::Result<()> {
        let old = self.path.join(format!("{name}.old"));
        if !old.exists() {
            return Ok(());
        }
        if self.path.join(name).exists() {
            fs::remove_file(old)
        } else {
            fs::rename(old, self.path.join(name))
        }
    }

    fn write_steps(
        &self,
        name: &str,
        previous: Option<&str>,
        bytes: &[u8],
        stop: Step,
    ) -> Result<(), String> {
        let path = self.path.join(name);
        let new = self.path.join(format!("{name}.new"));
        let old = self.path.join(format!("{name}.old"));
        fs::create_dir_all(&self.path).map_err(at(&self.path))?;
        self.restore(name).map_err(at(&old))?;
        let mut file = fs::File::create(&new).map_err(at(&new))?;
        // On the Vita, newlib's `fsync` is `sceIoSyncByFd`.
        file.write_all(bytes)
            .and_then(|()| file.sync_all())
            .map_err(at(&new))?;
        drop(file);
        if stop == Step::New {
            return Ok(());
        }
        match fs::rename(&path, &old) {
            Err(first) if first.kind() == std::io::ErrorKind::NotFound => {}
            set_aside => set_aside.map_err(at(&path))?,
        }
        if stop == Step::OldAside {
            return Ok(());
        }
        if let Err(failed) = fs::rename(&new, &path) {
            self.restore(name).map_err(at(&old))?;
            return Err(at(&path)(failed));
        }
        if stop == Step::Renamed {
            return Ok(());
        }
        let cleared = match previous {
            Some(previous) => fs::rename(&old, self.path.join(previous)),
            None => fs::remove_file(&old),
        };
        match cleared {
            Err(first) if first.kind() == std::io::ErrorKind::NotFound => Ok(()),
            removed => removed.map_err(at(&old)),
        }
    }
}

/// A name and its last extension, as this store writes them: the stand-ins' are lower case.
fn split(name: &str) -> (&str, Option<&str>) {
    name.rsplit_once('.')
        .map_or((name, None), |(slot, extension)| (slot, Some(extension)))
}

fn at(path: &std::path::Path) -> impl Fn(std::io::Error) -> String + '_ {
    move |error| format!("{}: {error}", path.display())
}

impl Store for Dir {
    fn list(&self) -> Result<Vec<Entry>, String> {
        let error = |error| format!("{}: {error}", self.path.display());
        // Asked first: Vita3K's `read_dir` of a missing folder fails with ENOTDIR, not ENOENT (vita-checks-5).
        if !self.path.try_exists().map_err(error)? {
            return Ok(Vec::new());
        }
        let entries = fs::read_dir(&self.path).map_err(error)?;
        let names = entries
            .map(|entry| entry.map(|entry| entry.file_name().to_string_lossy().into_owned()))
            .collect::<Result<Vec<_>, _>>()
            .map_err(error)?;
        for name in &names {
            let (slot, extension) = split(name);
            if extension == Some("old") {
                self.restore(slot).map_err(error)?;
            } else if extension == Some("new") {
                fs::remove_file(self.path.join(name)).map_err(error)?;
            }
        }
        let mut out = Vec::new();
        for entry in fs::read_dir(&self.path).map_err(error)? {
            let entry = entry.map_err(error)?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if matches!(split(&name).1, Some("new" | "old")) {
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
        self.restore(name).map_err(error)?;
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
        self.write_steps(name, None, bytes, Step::Done)
    }

    fn write_over(&mut self, name: &str, previous: &str, bytes: &[u8]) -> Result<(), String> {
        self.write_steps(name, Some(previous), bytes, Step::Done)
    }

    fn thumbnail(&mut self) -> Result<Thumbnail, String> {
        self.frame
            .clone()
            .ok_or_else(|| "no frame drawn yet".into())
    }

    fn thumbnail_due(&self) -> bool {
        self.frame_due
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
        fs::remove_dir(dir.path.join("save-02.msv.new")).unwrap();
        assert_eq!(dir.list().unwrap().len(), 1);
        fs::remove_dir_all(&dir.path).unwrap();
    }

    /// A crash after each step of a write, the folder listed again: never fewer saves, and the slot reads whole.
    #[test]
    fn a_crash_at_any_step_keeps_a_whole_save() {
        for (index, stop) in [Step::New, Step::OldAside, Step::Renamed, Step::Done]
            .into_iter()
            .enumerate()
        {
            let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!(
                "../../target/slots-crash-{}-{index}",
                std::process::id()
            ));
            let mut dir = Dir::new(path);
            dir.write("save-03.msv", b"old").unwrap();
            dir.write_steps("save-03.msv", None, b"new", stop).unwrap();
            let crashed = Dir::new(dir.path.clone());
            let listed = crashed.list().unwrap();
            assert_eq!(listed.len(), 1, "step {index}");
            let kept = crashed.read("save-03.msv", usize::MAX).unwrap();
            let expected: &[u8] = if stop >= Step::Renamed {
                b"new"
            } else {
                b"old"
            };
            assert_eq!(kept, expected, "step {index}");
            assert_eq!(fs::read_dir(&dir.path).unwrap().count(), 1, "step {index}");
            fs::remove_dir_all(&dir.path).unwrap();
        }
    }

    /// On Windows a slot another program holds open without delete sharing (a virus scan, a backup) cannot be renamed:
    /// the write fails, the old save stays whole, and a write after the other program lets go lands.
    #[cfg(windows)]
    #[test]
    fn a_write_to_a_slot_held_open_elsewhere_keeps_the_old_save() {
        use std::os::windows::fs::OpenOptionsExt as _;
        const FILE_SHARE_READ: u32 = 1;

        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join(format!("../../target/slots-held-{}", std::process::id()));
        let mut dir = Dir::new(path);
        dir.write("save-05.msv", b"old").unwrap();
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(dir.path.join("save-05.msv"))
            .unwrap();
        assert!(dir.write("save-05.msv", b"new").is_err());
        assert_eq!(dir.read("save-05.msv", usize::MAX).unwrap(), b"old");
        drop(held);
        assert_eq!(dir.list().unwrap().len(), 1);
        dir.write("save-05.msv", b"new").unwrap();
        assert_eq!(dir.read("save-05.msv", usize::MAX).unwrap(), b"new");
        fs::remove_dir_all(&dir.path).unwrap();
    }

    /// A read before any list finds the save a crash set aside.
    #[test]
    fn a_read_before_a_list_restores_the_set_aside_save() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join(format!("../../target/slots-read-{}", std::process::id()));
        let mut dir = Dir::new(path);
        dir.write("save-04.msv", b"old").unwrap();
        dir.write_steps("save-04.msv", None, b"new", Step::OldAside)
            .unwrap();
        assert_eq!(dir.read("save-04.msv", usize::MAX).unwrap(), b"old");
        fs::remove_dir_all(&dir.path).unwrap();
    }
}
