//! The archives `marie` reads, merged as the PC merges them: with a PC game directory, that copy's `data1`-`data3`
//! under `data4`, so a later archive's file overrides an earlier one at the same path. Pictures and sound both read
//! from the merge: `data4` holds no sound file, and some pictures (`blood/N`) sit only in `data1`-`data3`.

use std::fs::File;
use std::path::{Path, PathBuf};

use format::cfi::RotateKey;
use res::{Storage, Vfs};

/// The mounted archives, one file each, in mount order.
pub struct Archives(Vec<(PathBuf, File)>);

impl Storage for Archives {
    fn read_at(&self, archive: u8, offset: u64, buf: &mut [u8]) -> Result<(), String> {
        let (path, file) = self
            .0
            .get(usize::from(archive))
            .ok_or("unmounted archive")?;
        res::file::read_exact_at(file, buf, offset)
            .map_err(|error| format!("{} at {offset}: {error}", path.display()))
    }
}

pub fn mount(data4: &Path, pc: Option<&Path>) -> Result<Vfs<Archives>, String> {
    let mut archives = Vec::new();
    if let Some(pc) = pc {
        for name in ["data1.dat", "data2.dat", "data3.dat"] {
            archives.push((pc.join(name), RotateKey::AMANTES_AMENTES));
        }
    }
    archives.push((data4.to_owned(), RotateKey::ACTA_EST_FABULA));
    let mut files = Vec::new();
    let mut keys = Vec::new();
    for (path, key) in archives {
        let file = File::open(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        files.push((path, file));
        keys.push(key);
    }
    Vfs::mount_editions(Archives(files), keys)
}

/// The Vita install in `folder`, mounted as the Vita mounts it.
pub fn mount_install(folder: &Path) -> Result<Vfs<Archives>, String> {
    let mut files = Vec::new();
    for name in [res::GAME, res::PACKS] {
        let path = folder.join(name);
        let file = File::open(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        files.push((path, file));
    }
    Vfs::mount(Archives(files), [Some(res::GAME_KEY), None])
}
