//! The file the game remembers itself by across boots, beside the slots: the script's globals by name, the read
//! marks by label name, and the choice options picked.
//!
//! The format is ours, little-endian: `MSYS`, a `u32` version, the CRC-32 of every byte after it, then named sections,
//! each a `u16`-length name and a `u32`-length body. It is versioned apart from [`crate::VERSION`], so a new slot format keeps it. A reader keeps the
//! sections it does not know and writes them back.

use crate::slot::Store;

pub const FILE_NAME: &str = "system.msy";
/// The system file before its last write, read when [`FILE_NAME`] does not read.
pub const PREVIOUS_NAME: &str = "system-previous.msy";
const MAGIC: &[u8; 4] = b"MSYS";
pub const VERSION: u32 = 2;
/// The section of the script's class-3 globals: a `u32` count, then each name and its bytes.
const GLOBALS: &str = "globals";
/// The section of the read marks: a `u32` count, then each label's name and its mark.
const READ: &str = "read";
/// The section of the choice options picked: a `u32` count, then each option's label name, its choice's bytes past the
/// label's start and its place among the choice's options.
const PICKED: &str = "picked";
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
    /// Each choice option the player ever picked: the label, its choice's bytes past the label's start, and the option's
    /// place in the choice.
    pub picked: Vec<(String, u32, u32)>,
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
    /// The file is lost, by `error`, and the one before it stands in its place.
    Previous {
        system: System,
        error: String,
    },
    /// Neither the file nor the one before it reads: the bytes are kept, by `error`, and the game starts as new.
    Damaged {
        error: String,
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
        let mut picked = Vec::new();
        put_len(&mut picked, self.picked.len());
        for (label, offset, option) in &self.picked {
            put_name(&mut picked, label);
            picked.extend(offset.to_le_bytes());
            picked.extend(option.to_le_bytes());
        }
        let mut config = Vec::new();
        put_len(&mut config, self.config.len());
        for (key, value) in &self.config {
            put_name(&mut config, key);
            put_name(&mut config, value);
        }
        let seen = names(&self.seen);
        let scenes = names(&self.scenes);
        let mut out = Vec::new();
        let known = [
            (GLOBALS, globals.as_slice()),
            (READ, read.as_slice()),
            (PICKED, picked.as_slice()),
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
        let head = [
            *MAGIC,
            VERSION.to_le_bytes(),
            crc32fast::hash(&out).to_le_bytes(),
        ];
        [head.as_flattened(), &out].concat()
    }

    /// # Errors
    /// When `bytes` is not a system file of a version this build reads, does not match its checksum, or ends inside a field.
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
        if read.u32()? != crc32fast::hash(read.0) {
            return Err("the checksum does not match".into());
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
            if name == PICKED {
                let mut options = Reader(body);
                for _ in 0..options.len()? {
                    let label = options.name()?;
                    let offset = options.u32()?;
                    system.picked.push((label, offset, options.u32()?));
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

/// Reads the system file from `store`, or the one before it when it does not read. A damaged file is copied whole to a
/// name of its own first, so the next write cannot lose it.
///
/// # Errors
/// When the store cannot be listed or read, or a damaged file cannot be set aside.
pub fn load(store: &mut impl Store) -> Result<Found, String> {
    let names: Vec<String> = store.list()?;
    let mut errors = Vec::new();
    for name in [FILE_NAME, PREVIOUS_NAME] {
        if !names.iter().any(|listed| listed == name) {
            continue;
        }
        let bytes = store.read(name, MAX_LEN)?;
        let error = match System::from_bytes(&bytes) {
            Ok(system) if name == FILE_NAME => return Ok(Found::Read(system)),
            Ok(system) => {
                // The next write keeps the file it replaces as the previous one: that must be this one.
                store.write(FILE_NAME, &bytes)?;
                errors.push(format!("{PREVIOUS_NAME} loaded in its place"));
                return Ok(Found::Previous {
                    system,
                    error: errors.join(", "),
                });
            }
            Err(error) => error,
        };
        let set_aside = set_aside(store, &bytes)?;
        errors.push(format!("{name}: {error}, set aside as {set_aside}"));
    }
    if errors.is_empty() {
        return Ok(Found::Missing);
    }
    Ok(Found::Damaged {
        error: errors.join(", "),
    })
}

/// Copies a damaged file's `bytes` to a free name.
fn set_aside(store: &mut impl Store, bytes: &[u8]) -> Result<String, String> {
    let names: Vec<String> = store.list()?;
    // One more name than the store holds always leaves one free.
    let name = (1..=names.len() + 1)
        .map(|number| format!("system-damaged-{number}.msy"))
        .find(|name| !names.contains(name))
        .ok_or("no name left to set the damaged system file aside")?;
    store.write(&name, bytes)?;
    Ok(name)
}

/// Writes `system` over the store's system file, as a slot's write does: the old file stands until the new one is whole,
/// and is then kept as [`PREVIOUS_NAME`].
///
/// # Errors
/// When the store cannot write it.
pub fn store(store: &mut impl Store, system: &System) -> Result<(), String> {
    store.write_over(FILE_NAME, PREVIOUS_NAME, &system.to_bytes())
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
            picked: vec![("start".into(), 40, 1)],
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

    /// A file from before the picked options were kept has no section of them.
    #[test]
    fn a_system_file_without_picked_options_loads_with_none() {
        let system = system();
        let bytes = system.to_bytes();
        let mut section = Vec::new();
        put_name(&mut section, PICKED);
        let at = bytes
            .windows(section.len())
            .position(|window| window == section)
            .unwrap();
        // The section's count, then its one option: a name of 5 bytes and its length, and two numbers.
        let body = 4 + (2 + 5) + 4 + 4;
        let sections = [&bytes[12..at], &bytes[at + section.len() + 4 + body..]].concat();
        let checksum = crc32fast::hash(&sections).to_le_bytes();
        let older = [&bytes[..8], &checksum, &sections].concat();

        let expected = System {
            picked: Vec::new(),
            ..system
        };
        assert_eq!(System::from_bytes(&older).unwrap(), expected);
    }

    /// [`system`]'s bytes, cut short.
    fn damaged() -> Vec<u8> {
        let mut bytes = system().to_bytes();
        bytes.pop();
        bytes
    }

    #[test]
    fn a_write_keeps_the_file_before_and_a_damaged_one_gives_way_to_it() {
        let mut store = Memory::default();
        super::store(&mut store, &system()).unwrap();
        super::store(&mut store, &System::default()).unwrap();
        store.write(FILE_NAME, &damaged()).unwrap();

        let found = load(&mut store).unwrap();
        let Found::Previous { system: loaded, .. } = found else {
            panic!("{found:?}");
        };
        assert_eq!(loaded, system());
        assert_eq!(
            store.read("system-damaged-1.msy", usize::MAX).unwrap(),
            damaged()
        );
        super::store(&mut store, &System::default()).unwrap();
        assert_eq!(
            store.read(PREVIOUS_NAME, usize::MAX).unwrap(),
            system().to_bytes(),
            "the next write keeps the good one, not the damaged one"
        );
    }

    /// A byte gone bad inside a value leaves every field readable: the checksum alone finds it.
    #[test]
    fn a_changed_byte_inside_a_value_gives_way_to_the_file_before() {
        let mut store = Memory::default();
        super::store(&mut store, &System::default()).unwrap();
        super::store(&mut store, &system()).unwrap();
        let mut bytes = system().to_bytes();
        *bytes.last_mut().unwrap() ^= 1;
        store.write(FILE_NAME, &bytes).unwrap();
        let found = load(&mut store).unwrap();
        assert!(
            matches!(&found, Found::Previous { system, .. } if *system == System::default()),
            "{found:?}"
        );
    }

    #[test]
    fn a_missing_file_gives_way_to_the_one_before() {
        let mut store = Memory::default();
        store.write(PREVIOUS_NAME, &system().to_bytes()).unwrap();
        assert!(matches!(load(&mut store), Ok(Found::Previous { .. })));
        assert_eq!(load(&mut store), Ok(Found::Read(system())));
    }

    #[test]
    fn two_damaged_files_are_both_kept_and_the_game_starts_as_new() {
        let mut store = Memory::default();
        store.write(FILE_NAME, &damaged()).unwrap();
        store.write(PREVIOUS_NAME, b"MSYS").unwrap();
        assert!(matches!(load(&mut store), Ok(Found::Damaged { .. })));
        super::store(&mut store, &System::default()).unwrap();
        for (name, bytes) in [
            ("system-damaged-1.msy", damaged()),
            ("system-damaged-2.msy", b"MSYS".to_vec()),
        ] {
            assert_eq!(store.read(name, usize::MAX).unwrap(), bytes);
        }
        assert_eq!(load(&mut store).unwrap(), Found::Read(System::default()));
    }
}
