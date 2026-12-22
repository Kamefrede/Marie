//! The file the game remembers itself by across boots, beside the slots: the script's globals by name, and the read
//! marks by label name.
//!
//! The format is ours, little-endian: `MSYS`, a `u32` version, then named sections, each a `u16`-length name and a
//! `u32`-length body. It is versioned apart from [`crate::VERSION`], so a new slot format keeps it. A reader keeps the
//! sections it does not know and writes them back.

use crate::slot::Store;

pub const FILE_NAME: &str = "system.msy";
const MAGIC: &[u8; 4] = b"MSYS";
pub const VERSION: u32 = 1;
/// The section of the script's class-3 globals: a `u32` count, then each name and its bytes.
const GLOBALS: &str = "globals";
/// The section of the read marks: a `u32` count, then each label's name and its mark.
const READ: &str = "read";
/// The section of the Config items: a `u32` count, then each key, by the PC's registry name, and its value as the PC's
/// registry holds it, a string.
const CONFIG: &str = "config";
/// The section of the gallery names marked seen, CG variants and movies as the PC's `cgmode.dat` names them: a `u32`
/// count, then each name.
const SEEN: &str = "seen";
/// The section of the scenes seen, each `<scene caption>`'s caption: a `u32` count, then each caption.
const SCENES: &str = "scenes";
/// The most a system file may hold: far past what a script's globals take.
const MAX_LEN: usize = 16 << 20;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct System {
    /// Each script global by name with its bytes.
    pub globals: Vec<(String, Vec<u8>)>,
    /// Per label name, the highest message index the reader passed shown whole: the label's text up to it is read.
    pub read: Vec<(String, u32)>,
    /// Each Config item the player set, by the PC's key name, with its value as the PC's registry string.
    pub config: Vec<(String, String)>,
    /// The gallery names the player has seen, in the order first seen: only names the PC's table lists.
    pub seen: Vec<String>,
    /// The `<scene caption>` captions the player has passed, in the order first passed.
    pub scenes: Vec<String>,
    /// Sections this build does not know, in their order, written back as read.
    pub unknown: Vec<(String, Vec<u8>)>,
}

/// What a boot found in the store.
#[derive(Debug, PartialEq, Eq)]
pub enum Found {
    Missing,
    Read(System),
    /// The file could not be read: its bytes went to `set_aside`, and the game starts as new.
    Damaged {
        error: String,
        set_aside: String,
    },
}

impl System {
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut globals = Vec::new();
        put_len(&mut globals, self.globals.len());
        for (name, bytes) in &self.globals {
            put_name(&mut globals, name);
            put_len(&mut globals, bytes.len());
            globals.extend_from_slice(bytes);
        }
        let mut read = Vec::new();
        put_len(&mut read, self.read.len());
        for (name, mark) in &self.read {
            put_name(&mut read, name);
            read.extend(mark.to_le_bytes());
        }
        let mut config = Vec::new();
        put_len(&mut config, self.config.len());
        for (key, value) in &self.config {
            put_name(&mut config, key);
            put_name(&mut config, value);
        }
        let seen = names(&self.seen);
        let scenes = names(&self.scenes);
        let mut out = MAGIC.to_vec();
        out.extend(VERSION.to_le_bytes());
        let known = [
            (GLOBALS, globals.as_slice()),
            (READ, read.as_slice()),
            (CONFIG, config.as_slice()),
            (SEEN, seen.as_slice()),
            (SCENES, scenes.as_slice()),
        ];
        let sections = known.into_iter().chain(
            self.unknown
                .iter()
                .map(|(name, body)| (name.as_str(), body.as_slice())),
        );
        for (name, body) in sections {
            put_name(&mut out, name);
            put_len(&mut out, body.len());
            out.extend_from_slice(body);
        }
        out
    }

    /// # Errors
    /// When `bytes` is not a system file of a version this build reads, or ends inside a field.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        let mut read = Reader(bytes);
        if read.take(4)? != MAGIC {
            return Err("not a system file".into());
        }
        let version = read.u32()?;
        if version != VERSION {
            return Err(format!(
                "system file version {version}, this build reads {VERSION}"
            ));
        }
        let mut system = Self::default();
        while !read.0.is_empty() {
            let name = read.name()?;
            let len = read.len()?;
            let body = read.take(len)?;
            if name == READ {
                let mut marks = Reader(body);
                for _ in 0..marks.len()? {
                    let label = marks.name()?;
                    system.read.push((label, marks.u32()?));
                }
                continue;
            }
            if name == CONFIG {
                let mut items = Reader(body);
                for _ in 0..items.len()? {
                    let key = items.name()?;
                    system.config.push((key, items.name()?));
                }
                continue;
            }
            if name == SEEN || name == SCENES {
                let mut items = Reader(body);
                let list = if name == SEEN {
                    &mut system.seen
                } else {
                    &mut system.scenes
                };
                for _ in 0..items.len()? {
                    list.push(items.name()?);
                }
                continue;
            }
            if name != GLOBALS {
                system.unknown.push((name, body.to_vec()));
                continue;
            }
            let mut globals = Reader(body);
            for _ in 0..globals.len()? {
                let name = globals.name()?;
                let len = globals.len()?;
                system.globals.push((name, globals.take(len)?.to_vec()));
            }
        }
        Ok(system)
    }
}

/// Reads the system file from `store`. A damaged one is copied whole to a name of its own first, so the next write
/// cannot lose it.
///
/// # Errors
/// When the store cannot be listed or read, or the damaged file cannot be set aside.
pub fn load(store: &mut impl Store) -> Result<Found, String> {
    let names: Vec<String> = store.list()?.into_iter().map(|entry| entry.name).collect();
    if !names.iter().any(|name| name == FILE_NAME) {
        return Ok(Found::Missing);
    }
    let bytes = store.read(FILE_NAME, MAX_LEN)?;
    let error = match System::from_bytes(&bytes) {
        Ok(system) => return Ok(Found::Read(system)),
        Err(error) => error,
    };
    // One more name than the store holds always leaves one free.
    let set_aside = (1..=names.len() + 1)
        .map(|number| format!("system-damaged-{number}.msy"))
        .find(|name| !names.contains(name))
        .ok_or("no name left to set the damaged system file aside")?;
    store.write(&set_aside, &bytes)?;
    Ok(Found::Damaged { error, set_aside })
}

/// Writes `system` over the store's system file, as a slot's write does: the old file stands until the new one is whole.
///
/// # Errors
/// When the store cannot write it.
pub fn store(store: &mut impl Store, system: &System) -> Result<(), String> {
    store.write(FILE_NAME, &system.to_bytes())
}

fn names(list: &[String]) -> Vec<u8> {
    let mut out = Vec::new();
    put_len(&mut out, list.len());
    for name in list {
        put_name(&mut out, name);
    }
    out
}

fn put_len(out: &mut Vec<u8>, len: usize) {
    out.extend(u32::try_from(len).unwrap_or(u32::MAX).to_le_bytes());
}

fn put_name(out: &mut Vec<u8>, name: &str) {
    out.extend(u16::try_from(name.len()).unwrap_or(u16::MAX).to_le_bytes());
    out.extend_from_slice(name.as_bytes());
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> Result<&'a [u8], String> {
        if len > self.0.len() {
            return Err("system file ends inside a field".into());
        }
        let (head, rest) = self.0.split_at(len);
        self.0 = rest;
        Ok(head)
    }

    fn u32(&mut self) -> Result<u32, String> {
        let bytes = self.take(4)?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn len(&mut self) -> Result<usize, String> {
        usize::try_from(self.u32()?).map_err(|error| error.to_string())
    }

    fn name(&mut self) -> Result<String, String> {
        let bytes = self.take(2)?;
        let len = usize::from(u16::from_le_bytes([bytes[0], bytes[1]]));
        String::from_utf8(self.take(len)?.to_vec()).map_err(|error| error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::slot::Memory;

    fn system() -> System {
        System {
            globals: vec![
                ("g_pro".into(), vec![1, 0, 0, 0]),
                ("g_cv01".into(), vec![0; 8]),
            ],
            read: vec![("start".into(), 12)],
            config: vec![("MessageSpeed".into(), "7".into())],
            seen: vec!["mv_101".into(), "ev_01a".into()],
            scenes: vec!["first".into()],
            unknown: vec![("later".into(), vec![9, 9])],
        }
    }

    #[test]
    fn a_system_file_reads_back_with_the_sections_it_does_not_know() {
        let system = system();
        assert_eq!(System::from_bytes(&system.to_bytes()).unwrap(), system);
    }

    #[test]
    fn a_damaged_file_is_set_aside_and_never_written_over() {
        let mut store = Memory::default();
        let mut bytes = system().to_bytes();
        bytes.truncate(bytes.len() - 1);
        store.write(FILE_NAME, &bytes).unwrap();
        let found = load(&mut store).unwrap();
        let Found::Damaged { set_aside, .. } = found else {
            panic!("{found:?}");
        };
        super::store(&mut store, &System::default()).unwrap();
        assert_eq!(store.read(&set_aside, usize::MAX).unwrap(), bytes);
        assert_eq!(load(&mut store).unwrap(), Found::Read(System::default()));
    }
}
