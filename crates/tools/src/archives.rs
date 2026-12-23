//! The game archives in a directory, mounted in order into one merged index.

use std::fs::File;
use std::path::Path;

use format::cfi::RotateKey;
use format::libp::{Header, IndexBuilder, MergedIndex};

/// Dies irae's archives with their rotate keys: `data1`-`data3` are Amantes amentes, `data4` Acta est Fabula.
const ARCHIVES: [(&str, RotateKey); 4] = [
    ("data1.dat", RotateKey::AMANTES_AMENTES),
    ("data2.dat", RotateKey::AMANTES_AMENTES),
    ("data3.dat", RotateKey::AMANTES_AMENTES),
    ("data4.dat", RotateKey::ACTA_EST_FABULA),
];

pub struct Archives {
    files: Vec<(File, RotateKey)>,
    index: MergedIndex,
    /// The archive names found and mounted, in mount order.
    pub mounted: Vec<&'static str>,
}

impl Archives {
    /// Mounts every Dies irae archive present in `dir`, skipping absent ones.
    pub fn open(dir: &Path) -> Result<Self, String> {
        let mut builder = IndexBuilder::new();
        let mut files = Vec::new();
        let mut mounted = Vec::new();
        for (name, key) in ARCHIVES {
            let path = dir.join(name);
            let Ok(file) = File::open(&path) else {
                continue;
            };
            let mut first = [0u8; Header::LEN];
            res::file::read_exact_at(&file, &mut first, 0)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            key.decrypt(0, &mut first);
            let header =
                Header::parse(&first).map_err(|error| format!("{}: {error}", path.display()))?;
            let len =
                usize::try_from(header.index_read_len()).map_err(|error| error.to_string())?;
            let mut index = vec![0; len];
            res::file::read_exact_at(&file, &mut index, 0)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            key.decrypt(0, &mut index);
            builder
                .mount(&index)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            files.push((file, key));
            mounted.push(name);
        }
        if files.is_empty() {
            return Err(format!("no data1.dat..data4.dat in {}", dir.display()));
        }
        Ok(Self {
            files,
            index: builder.finish(),
            mounted,
        })
    }

    /// Every path in the merged index.
    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.index.iter().map(|(path, _)| path)
    }

    /// Whether the merged index holds `path`.
    pub fn exists(&self, path: &str) -> bool {
        self.index.lookup(path).is_some()
    }

    /// The first `len` bytes of `path`, or all of it when shorter.
    pub fn read_head(&self, path: &str, len: usize) -> Result<Vec<u8>, String> {
        let entry = self
            .index
            .lookup(path)
            .ok_or_else(|| format!("{path} is not in the archives"))?;
        let (file, key) = &self.files[usize::from(entry.archive)];
        let head = u64::try_from(len)
            .map_err(|error| error.to_string())?
            .next_multiple_of(format::cfi::BLOCK as u64)
            .min(entry.read_len());
        let mut bytes = vec![0; usize::try_from(head).map_err(|error| error.to_string())?];
        res::file::read_exact_at(file, &mut bytes, entry.offset)
            .map_err(|error| format!("{path}: {error}"))?;
        key.decrypt(entry.offset, &mut bytes);
        bytes.truncate(len.min(entry.size as usize));
        Ok(bytes)
    }

    pub fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        let entry = self
            .index
            .lookup(path)
            .ok_or_else(|| format!("{path} is not in the archives"))?;
        let (file, key) = &self.files[usize::from(entry.archive)];
        let mut bytes =
            vec![0; usize::try_from(entry.read_len()).map_err(|error| error.to_string())?];
        res::file::read_exact_at(file, &mut bytes, entry.offset)
            .map_err(|error| format!("{path}: {error}"))?;
        key.decrypt(entry.offset, &mut bytes);
        bytes.truncate(entry.size as usize);
        Ok(bytes)
    }
}
