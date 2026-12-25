//! `game.dat`, a LIBP archive of every game file the Vita opens. Of files at the same path it holds the one from the
//! archive the PC game mounts last.

use std::fs::{self, File};
use std::io::{BufWriter, Write as _};
use std::path::Path;
use std::time::Instant;

use format::libp::Entry;
use res::{Source, Storage, Vfs};
use sha2::{Digest, Sha256};

use crate::Progress;
use crate::libp::{ALIGN, Records};

pub use res::{GAME, GAME_KEY as KEY};

/// Holds the SHA-256 of what `game.dat` was written from.
pub(crate) const SOURCE: &str = "marie-source";

/// A `WebM` keeps a zero-byte entry, since `res::picture::find` tells a movie by its name in the index.
///
/// A DZI's full-size tiles stay whole: the Vita decodes uncompressed texels from them to replace a block-compressed
/// pack. The packs of the screens' pictures are uncompressed already, so their tiles are dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kept {
    Whole,
    Name,
    Dropped,
}

/// `path` is lower case with `/` separators.
#[must_use]
pub fn kept(path: &str) -> Kept {
    let mut folders = path.split('/').rev().skip(1);
    let full_size_tile = folders.next() == Some("0") && folders.nth(1) == Some("tex");
    if full_size_tile && !path.starts_with(crate::EXACT) {
        Kept::Whole
    } else if path.split('/').rev().skip(1).any(|folder| folder == "tex") {
        Kept::Dropped
    } else if path
        .rsplit_once('.')
        .is_some_and(|(_, extension)| extension == "webm")
    {
        Kept::Name
    } else {
        Kept::Whole
    }
}

enum From {
    Archives(Entry),
    Install(Vec<u8>),
}

struct Placed {
    path: String,
    from: From,
    size: u32,
    offset: u64,
}

pub struct Layout {
    index: Vec<u8>,
    files: Vec<Placed>,
    source: [u8; 32],
    len: u64,
}

impl Layout {
    /// A file of `own` replaces the archive's file at the same path.
    pub fn of<'a>(
        index: impl IntoIterator<Item = (&'a str, Entry)>,
        own: Vec<(&str, Vec<u8>)>,
    ) -> Result<Self, String> {
        let mut source = Sha256::new();
        let mut files = Vec::new();
        for (path, entry) in index {
            source.update(format!(
                "{path}\0{}\0{}\0{}\n",
                entry.archive, entry.offset, entry.size
            ));
            if own.iter().any(|(made, _)| *made == path) {
                continue;
            }
            let size = match kept(path) {
                Kept::Whole => entry.size,
                Kept::Name => 0,
                Kept::Dropped => continue,
            };
            files.push(Placed {
                path: path.to_owned(),
                from: From::Archives(entry),
                size,
                offset: 0,
            });
        }
        for (name, bytes) in &own {
            source.update(format!("{name}\0{}\0", bytes.len()));
            source.update(bytes);
        }
        let source: [u8; 32] = source.finalize().into();
        for (name, bytes) in own.into_iter().chain([(SOURCE, source.to_vec())]) {
            files.push(Placed {
                path: name.to_owned(),
                size: u32::try_from(bytes.len()).map_err(|_| format!("{name}: too large"))?,
                from: From::Install(bytes),
                offset: 0,
            });
        }

        let sizes: Vec<(&str, u32)> = files
            .iter()
            .map(|file| (file.path.as_str(), file.size))
            .collect();
        let records = Records::of(&sizes)?;
        let base = (records.len() as u64).next_multiple_of(ALIGN);
        let mut offsets = Vec::with_capacity(records.order.len());
        let mut data = 0_u64;
        for &n in &records.order {
            offsets.push(u32::try_from(data / ALIGN).map_err(|_| "game.dat passes 4 TiB")?);
            files[n].offset = base + data;
            data += u64::from(files[n].size).next_multiple_of(ALIGN);
        }
        let mut index = records.index(&offsets)?;
        index.resize(usize::try_from(base).map_err(|_| "index too large")?, 0);
        KEY.encrypt(0, &mut index);
        files.sort_by_key(|file| file.offset);
        Ok(Self {
            index,
            files,
            source,
            len: base + data,
        })
    }

    #[must_use]
    pub const fn bytes(&self) -> u64 {
        self.len
    }

    #[must_use]
    pub fn is_written(&self, folder: &Path) -> bool {
        let Ok(file) = File::open(folder.join(GAME)) else {
            return false;
        };
        if file.metadata().map(|meta| meta.len()).ok() != Some(self.len) {
            return false;
        }
        let Some(placed) = self.files.iter().find(|file| file.path == SOURCE) else {
            return false;
        };
        let mut index = vec![0; self.index.len()];
        let mut source = [0; 32];
        res::file::read_exact_at(&file, &mut index, 0).is_ok()
            && res::file::read_exact_at(&file, &mut source, placed.offset).is_ok()
            && index == self.index
            && {
                KEY.decrypt(placed.offset, &mut source);
                source == self.source
            }
    }

    /// Writes to a temporary name, renamed when whole. Returns whether it wrote.
    pub fn write(
        &self,
        archives: &impl Source,
        folder: &Path,
        progress: impl Fn(Progress),
    ) -> Result<bool, String> {
        let path = folder.join(GAME);
        let total = self.files.len();
        if self.is_written(folder) {
            progress(Progress::at(total, 0, total, std::time::Duration::ZERO));
            return Ok(false);
        }
        fs::create_dir_all(folder).map_err(|error| crate::io_error(folder, &error))?;
        let partial = path.with_extension("dat.part");
        let file = File::create(&partial).map_err(|error| crate::io_error(&partial, &error))?;
        let mut out = BufWriter::with_capacity(1 << 22, file);
        let write_error = |error: std::io::Error| crate::io_error(&partial, &error);
        out.write_all(&self.index).map_err(write_error)?;
        let started = Instant::now();
        let mut shown = Instant::now();
        for (done, placed) in self.files.iter().enumerate() {
            let mut bytes = match &placed.from {
                From::Install(bytes) => bytes.clone(),
                From::Archives(_) if placed.size == 0 => Vec::new(),
                From::Archives(entry) => {
                    let len = usize::try_from(entry.read_len()).map_err(|_| "file too large")?;
                    archives
                        .read(*entry, 0, len)
                        .map_err(|error| format!("{}: {error}", placed.path))?
                }
            };
            let len = usize::try_from(u64::from(placed.size).next_multiple_of(ALIGN))
                .map_err(|_| "file too large")?;
            bytes.resize(len, 0);
            KEY.encrypt(placed.offset, &mut bytes);
            out.write_all(&bytes).map_err(write_error)?;
            if shown.elapsed().as_millis() >= 250 || done + 1 == total {
                shown = Instant::now();
                progress(Progress::at(done + 1, done + 1, total, started.elapsed()));
            }
        }
        let file = out
            .into_inner()
            .map_err(|error| write_error(error.into_error()))?;
        file.sync_all().map_err(write_error)?;
        drop(file);
        fs::rename(&partial, &path).map_err(|error| crate::io_error(&path, &error))?;
        Ok(true)
    }
}

pub fn mount(folder: &Path) -> Result<Vfs<impl Storage + use<>>, String> {
    let path = folder.join(GAME);
    let file = File::open(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    Vfs::mount(crate::Files(vec![file]), vec![KEY])
}

#[cfg(test)]
mod tests {
    use format::libp::Entry;

    use super::{Kept, Layout, kept};

    #[test]
    fn install_replaces_tiles_and_movies_and_keeps_full_size_tiles_and_the_movies_names() {
        assert_eq!(kept("data/picture/bg/a/tex/0/0_0.webp"), Kept::Dropped);
        assert_eq!(kept("data/picture/bg/tex/bg_01/0/00.webp"), Kept::Whole);
        assert_eq!(kept("data/picture/bg/tex/bg_01/1/00.webp"), Kept::Dropped);
        assert_eq!(kept("data/screen/title/tex/logo/0/00.webp"), Kept::Dropped);
        assert_eq!(kept("data/picture/bg/a.webm"), Kept::Name);
        assert_eq!(kept("data/picture/bg/tex.svg"), Kept::Whole);
        assert_eq!(kept("data/picture/bg/a.dzi"), Kept::Whole);
    }

    struct Made(Vec<Vec<u8>>);

    impl res::Source for Made {
        fn read(&self, entry: Entry, _: u64, _: usize) -> Result<Vec<u8>, String> {
            Ok(self.0[usize::try_from(entry.offset).unwrap()].clone())
        }
    }

    fn made(files: &[(&'static str, Vec<u8>)]) -> (Vec<(&'static str, Entry)>, Made) {
        let index = files
            .iter()
            .zip(0..)
            .map(|((path, bytes), offset)| {
                let size = u32::try_from(bytes.len()).unwrap();
                (
                    *path,
                    Entry {
                        archive: 0,
                        offset,
                        size,
                    },
                )
            })
            .collect();
        (
            index,
            Made(files.iter().map(|(_, bytes)| bytes.clone()).collect()),
        )
    }

    #[test]
    fn game_dat_holds_what_the_vita_reads_and_a_rerun_keeps_it_only_from_the_same_archives() {
        use res::Source as _;
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-scratch/install-game");
        let _ = std::fs::remove_dir_all(&dir);
        let files = [
            ("data/picture/bg/a.dzi", b"dzi".to_vec()),
            ("data/picture/bg/a/tex/0_0.webp", vec![2; 100]),
            ("data/picture/bg/m.webm", vec![3; 2000]),
            ("data/sound/bgm/1.ogg", vec![4; 5000]),
            ("data/system/exec.dat", vec![1_u8; 3000]),
        ];
        let (index, archives) = made(&files);
        let own = |bytes: &[u8]| vec![("own", bytes.to_vec())];
        let layout = Layout::of(index.iter().copied(), own(b"made")).unwrap();
        assert!(layout.write(&archives, &dir, |_| {}).unwrap());
        let game = super::mount(&dir).unwrap();
        assert_eq!(
            game.read(game.lookup("own").unwrap(), 0, 16).unwrap(),
            b"made"
        );
        for (path, bytes) in [&files[0], &files[3], &files[4]] {
            let entry = game.lookup(path).unwrap();
            let read = game
                .read(entry, 0, usize::try_from(entry.read_len()).unwrap())
                .unwrap();
            assert_eq!(&read, bytes, "{path}");
        }
        assert_eq!(game.lookup("data/picture/bg/m.webm").unwrap().size, 0);
        assert!(game.lookup("data/picture/bg/a/tex/0_0.webp").is_none());
        let len = std::fs::metadata(dir.join(super::GAME)).unwrap().len();
        assert_eq!(len, layout.bytes());
        assert!(!layout.write(&archives, &dir, |_| {}).unwrap());

        let layout = Layout::of(index.iter().copied(), own(b"Made")).unwrap();
        assert!(!layout.is_written(&dir), "its own file is another");

        let (mut other, _) = made(&files);
        other[3].1.size = 4999;
        let layout = Layout::of(other.iter().copied(), own(b"made")).unwrap();
        assert!(layout.write(&archives, &dir, |_| {}).unwrap());
        let game = super::mount(&dir).unwrap();
        assert_eq!(game.lookup("data/sound/bgm/1.ogg").unwrap().size, 4999);
        assert!(!dir.join("game.dat.part").exists());
    }

    #[test]
    fn the_title_folder_and_cg_list_data4_hides_reach_game_dat_under_their_own_names() {
        use res::Source as _;
        let scratch = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-scratch/install-editions");
        let _ = std::fs::remove_dir_all(&scratch);
        let archive = |name: &str, files: &[(&'static str, Vec<u8>)]| {
            let (index, archives) = made(files);
            let dir = scratch.join(name);
            let layout = Layout::of(index, Vec::new()).unwrap();
            layout.write(&archives, &dir, |_| {}).unwrap();
            std::fs::File::open(dir.join(super::GAME)).unwrap()
        };
        let amantes = archive(
            "data3",
            &[
                ("data/extra/cg.csv", b"cg,301_a".to_vec()),
                ("data/picture/event/h18_a.dzi", b"own".to_vec()),
                ("data/picture/event/h18_a_files/0/0_0.png", b"tile".to_vec()),
                ("data/picture/event/thumbnl/h18_a.png", b"thumb".to_vec()),
                ("data/screen/extra/extra.svg", b"old".to_vec()),
                ("data/screen/title/story_n.dzi", b"story".to_vec()),
                ("data/screen/title/title.svg", b"amantes".to_vec()),
                ("data/system/exec.dat", b"exec".to_vec()),
            ],
        );
        let fabula = archive(
            "data4",
            &[
                ("data/extra/cg.csv", b"other,14_a".to_vec()),
                ("data/picture/event/h18_a.dzi", b"other".to_vec()),
                ("data/screen/extra/extra.svg", b"new".to_vec()),
                ("data/screen/title/title.svg", b"fabula".to_vec()),
                ("data/system/exec.dat", b"exec".to_vec()),
            ],
        );
        let editions = res::Vfs::mount_editions(
            crate::Files(vec![amantes, fabula]),
            vec![super::KEY, super::KEY],
        )
        .unwrap();
        // The generated archives are `game.dat`s, and their own hash is not a game file.
        let files = editions
            .index()
            .iter()
            .filter(|(path, _)| *path != super::SOURCE);
        let layout = Layout::of(files, Vec::new()).unwrap();
        layout
            .write(&editions, &scratch.join("game"), |_| {})
            .unwrap();
        let game = super::mount(&scratch.join("game")).unwrap();
        let read = |path: &str| {
            let entry = game.lookup(path)?;
            let mut bytes = game
                .read(entry, 0, usize::try_from(entry.read_len()).unwrap())
                .unwrap();
            bytes.truncate(usize::try_from(entry.size).unwrap());
            Some(String::from_utf8(bytes).unwrap())
        };
        for (path, text) in [
            ("data/screen/title/title.svg", Some("fabula")),
            ("data/screen/title.aa/title.svg", Some("amantes")),
            ("data/screen/title.aa/story_n.dzi", Some("story")),
            ("data/extra/cg.csv", Some("other,14_a")),
            ("data/extra/cg.aa.csv", Some("cg,301_a")),
            ("data/picture/event/h18_a.dzi", Some("other")),
            ("data/picture/event/h18aa_a.dzi", Some("own")),
            ("data/picture/event/h18aa_a_files/0/0_0.png", Some("tile")),
            ("data/picture/event/thumbnl/h18aa_a.png", Some("thumb")),
            ("data/screen/extra/extra.svg", Some("new")),
            ("data/screen/extra.aa/extra.svg", None),
        ] {
            assert_eq!(read(path).as_deref(), text, "{path}");
        }
    }
}
