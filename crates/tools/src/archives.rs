//! The game archives in a directory, mounted in order into one merged index.

use std::fs::File;
use std::path::Path;

use format::cfi::RotateKey;
use format::exec::Exec;
use res::{Source as _, Storage, Vfs};

/// Dies irae's archives with their rotate keys: `data1`-`data3` are Amantes amentes, `data4` Acta est Fabula.
const ARCHIVES: [(&str, RotateKey); 4] = [
    ("data1.dat", RotateKey::AMANTES_AMENTES),
    ("data2.dat", RotateKey::AMANTES_AMENTES),
    ("data3.dat", RotateKey::AMANTES_AMENTES),
    ("data4.dat", RotateKey::ACTA_EST_FABULA),
];

struct Files(Vec<File>);

impl Storage for Files {
    fn read_at(&self, archive: u8, offset: u64, buf: &mut [u8]) -> Result<(), String> {
        res::file::read_exact_at(&self.0[usize::from(archive)], buf, offset)
            .map_err(|error| format!("archive {archive} at {offset}: {error}"))
    }
}

pub struct Archives {
    vfs: Vfs<Files>,
    /// The archive names found and mounted, in mount order.
    pub mounted: Vec<&'static str>,
}

impl Archives {
    /// Mounts every Dies irae archive present in `dir`, skipping absent ones.
    pub fn open(dir: &Path) -> Result<Self, String> {
        let mut files = Vec::new();
        let mut keys = Vec::new();
        let mut mounted = Vec::new();
        for (name, key) in ARCHIVES {
            let Ok(file) = File::open(dir.join(name)) else {
                continue;
            };
            files.push(file);
            keys.push(key);
            mounted.push(name);
        }
        if files.is_empty() {
            return Err(format!("no data1.dat..data4.dat in {}", dir.display()));
        }
        let vfs = Vfs::mount_editions(Files(files), keys)
            .map_err(|error| format!("{}: {error}", dir.display()))?;
        Ok(Self { vfs, mounted })
    }

    /// The script the game plays, the Amantes amentes scenes spliced in when `data3` is there too.
    pub fn script(&self) -> Result<Exec, String> {
        install::script(&self.vfs)
    }

    /// Every path in the merged index.
    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.vfs.index().iter().map(|(path, _)| path)
    }

    /// Whether the merged index holds `path`.
    pub fn exists(&self, path: &str) -> bool {
        self.vfs.lookup(path).is_some()
    }

    /// The first `len` bytes of `path`, or all of it when shorter.
    pub fn read_head(&self, path: &str, len: usize) -> Result<Vec<u8>, String> {
        let entry = self
            .vfs
            .lookup(path)
            .ok_or_else(|| format!("{path} is not in the archives"))?;
        let whole = usize::try_from(entry.read_len()).map_err(|error| error.to_string())?;
        let head = len.next_multiple_of(format::cfi::BLOCK).min(whole);
        let mut bytes = self
            .vfs
            .read(entry, 0, head)
            .map_err(|error| format!("{path}: {error}"))?;
        bytes.truncate(len);
        Ok(bytes)
    }

    pub fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        let entry = self
            .vfs
            .lookup(path)
            .ok_or_else(|| format!("{path} is not in the archives"))?;
        let len = usize::try_from(entry.read_len()).map_err(|error| error.to_string())?;
        self.vfs
            .read(entry, 0, len)
            .map_err(|error| format!("{path}: {error}"))
    }
}
