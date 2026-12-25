//! The slot files: one file a slot, our own head before the [`Save`], kept by a platform's [`Store`].
//!
//! A file is `MRSH`, a `u32` version, the CRC-32 of every byte after it, the `u64` time of the save, the head's length,
//! the head (the comment, the label id, the thumbnail), then the save's bytes. The time is the player's local clock, in
//! seconds since 1970. The PC shows the file's write time (`FindFirstFileW`, screens-10), which a copy from a backup can
//! change, so ours is kept in the file.

use crate::{Reader, Save, Writer};

const MAGIC: &[u8; 4] = b"MRSH";
pub const HEAD_VERSION: u32 = 2;
/// The bytes up to the checksum's end, then those up to the end of the save's rank.
const CHECKED_FROM: usize = 12;
pub(crate) const RANKED: usize = CHECKED_FROM + 8;
/// Slots the Save and Load screens page through: 8 pages of 6 (`itemMax: 48`, screens-8).
pub const SLOTS: u32 = 48;
/// The thumbnail's stored size, the PC's (its config defaults at `0x638ca0`).
///
/// The 16:9 frame is squeezed to 4:3, then drawn into the slot's `item_thumbnl` rect. At 960x544 this beats storing
/// the rect's own 197x111 (files-24).
pub const THUMB_WIDTH: u16 = 213;
pub const THUMB_HEIGHT: u16 = 160;
const THUMB_BYTES: usize = THUMB_WIDTH as usize * THUMB_HEIGHT as usize * 4;
/// The longest comment a head keeps, in bytes.
pub const COMMENT_MAX: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Save,
    Quick,
    Auto,
}

/// A slot: its kind and its number from 1, as the PC's `Save <n>`, `Quick Save <n>` and `Auto Save <n>`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Slot {
    pub kind: Kind,
    pub number: u32,
}

impl Slot {
    #[must_use]
    pub const fn save(number: u32) -> Self {
        Self {
            kind: Kind::Save,
            number,
        }
    }

    #[must_use]
    pub fn file_name(self) -> String {
        let kind = match self.kind {
            Kind::Save => "save",
            Kind::Quick => "quick",
            Kind::Auto => "auto",
        };
        format!("{kind}-{:02}.msv", self.number)
    }

    #[must_use]
    pub fn from_file_name(name: &str) -> Option<Self> {
        let stem = name.strip_suffix(".msv")?;
        let (kind, number) = stem.split_once('-')?;
        let kind = match kind {
            "save" => Kind::Save,
            "quick" => Kind::Quick,
            "auto" => Kind::Auto,
            _ => return None,
        };
        let number = number.parse().ok()?;
        Some(Self { kind, number })
    }
}

/// The story's frame without any screen over it, RGBA8, [`THUMB_WIDTH`] × [`THUMB_HEIGHT`]: six are 0.8 MiB.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Thumbnail(pub Vec<u8>);

impl Thumbnail {
    /// A whole RGBA8 frame `width` × `height` averaged down to the thumbnail, each texel the mean of the frame's
    /// texels it covers, as the PC's `0x61ba70`. Every platform's capture ends here.
    #[must_use]
    pub fn scaled(width: usize, height: usize, rgba: &[u8]) -> Self {
        let (out_width, out_height) = (usize::from(THUMB_WIDTH), usize::from(THUMB_HEIGHT));
        let mut out = Vec::with_capacity(THUMB_BYTES);
        for y in 0..out_height {
            let rows = y * height / out_height
                ..((y + 1) * height / out_height).max(y * height / out_height + 1);
            for x in 0..out_width {
                let columns = x * width / out_width
                    ..((x + 1) * width / out_width).max(x * width / out_width + 1);
                let mut sum = [0usize; 4];
                for row in rows.clone() {
                    for column in columns.clone() {
                        let at = (row * width + column) * 4;
                        for (total, value) in sum.iter_mut().zip(&rgba[at..at + 4]) {
                            *total += usize::from(*value);
                        }
                    }
                }
                let count = rows.len() * columns.len();
                out.extend(sum.map(|total| u8::try_from(total / count).unwrap_or(u8::MAX)));
            }
        }
        Self(out)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Head {
    pub comment: String,
    /// The script label the story stood in, for the slot's title.
    pub label: u32,
    pub thumbnail: Thumbnail,
}

/// Where a platform keeps the slot files. A write goes to a new file that is then renamed over the old one, so a
/// crash or a full card leaves the old save whole.
pub trait Store {
    /// The player's local clock, in seconds since 1970: what a save made now carries.
    fn now(&self) -> u64;
    /// Every file's name.
    /// # Errors
    /// When the store cannot be listed.
    fn list(&self) -> Result<Vec<String>, String>;
    /// The file's first `len` bytes, or all of it when shorter.
    /// # Errors
    /// When the file cannot be read.
    fn read(&self, name: &str, len: usize) -> Result<Vec<u8>, String>;
    /// # Errors
    /// When the new file cannot be written or renamed; the old one then stands.
    fn write(&mut self, name: &str, bytes: &[u8]) -> Result<(), String>;
    /// [`Store::write`], the file it replaces kept as `previous`.
    /// # Errors
    /// As [`Store::write`]'s.
    fn write_over(&mut self, name: &str, previous: &str, bytes: &[u8]) -> Result<(), String>;
    /// The story's frame as it stands without any screen over it, scaled to the thumbnail.
    /// # Errors
    /// When the platform cannot read its frame back.
    fn thumbnail(&mut self) -> Result<Thumbnail, String>;
    /// Whether the platform is still making the thumbnail it was asked for: a save waits until it is there.
    fn thumbnail_due(&self) -> bool {
        false
    }
    /// Whether [`Store::list`] and a whole [`Store::read`] of each of `slots` answer without waiting for the card. If not,
    /// the store reads them meanwhile: ask again next frame.
    fn ready(&mut self, _slots: &[Slot]) -> bool {
        true
    }
    /// Whether a write that returned is still on its way: it is safe, or in [`Store::take_failed`], once none is.
    fn writing(&self) -> bool {
        false
    }
    /// Waits until no write is on its way.
    fn wait(&self) {}
    /// The errors of the writes that failed after they returned, since the last call.
    fn take_failed(&mut self) -> Vec<String> {
        Vec::new()
    }
}

/// What a slot shows on the Save and Load screens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Empty,
    Filled {
        head: Head,
        time: u64,
    },
    /// A file this build cannot read, with its name and why: shown as such, and overwritten only after a question.
    Unreadable(String),
    /// A file from a newer build: shown as such, and overwritten only after a question.
    Newer(u32),
}

impl State {
    /// Whether saving over the slot asks first.
    #[must_use]
    pub const fn asks_before_save(&self) -> bool {
        !matches!(self, Self::Empty)
    }
}

/// # Errors
/// When the head's fields do not fit: a comment over [`COMMENT_MAX`] bytes or a thumbnail of the wrong size.
fn to_bytes(head: &Head, rank: u64, time: u64, save: &Save) -> Result<Vec<u8>, String> {
    if head.comment.len() > COMMENT_MAX {
        return Err(format!("a comment of {} bytes", head.comment.len()));
    }
    if head.thumbnail.0.len() != THUMB_BYTES {
        return Err(format!("a thumbnail of {} bytes", head.thumbnail.0.len()));
    }
    let mut fields = Writer(Vec::new());
    fields.str(&head.comment);
    fields.u32(head.label);
    fields.u32(u32::from(THUMB_WIDTH) | u32::from(THUMB_HEIGHT) << 16);
    fields.0.extend_from_slice(&head.thumbnail.0);
    let mut out = Writer(MAGIC.to_vec());
    out.u32(HEAD_VERSION);
    let mut body = Writer(rank.to_le_bytes().to_vec());
    body.0.extend_from_slice(&time.to_le_bytes());
    body.len(fields.0.len());
    body.0.extend_from_slice(&fields.0);
    body.0.extend_from_slice(&save.to_bytes()?);
    out.u32(crc32fast::hash(&body.0));
    out.0.extend_from_slice(&body.0);
    Ok(out.0)
}

enum Parsed<'a> {
    Head(Head, u64, &'a [u8]),
    Newer(u32),
}

fn parse(bytes: &[u8]) -> Result<Parsed<'_>, String> {
    let mut input = Reader(bytes);
    if input.take(4)? != MAGIC {
        return Err("not a slot file".into());
    }
    let version = input.u32()?;
    if version > HEAD_VERSION {
        return Ok(Parsed::Newer(version));
    }
    if version != HEAD_VERSION {
        return Err(format!("slot version {version}"));
    }
    if input.u32()? != crc32fast::hash(input.0) {
        return Err("damaged: its checksum does not match".into());
    }
    let _rank = input.u64()?;
    let time = input.u64()?;
    let len = input.u32()? as usize;
    let mut fields = Reader(input.take(len)?);
    let comment = fields.str()?;
    let label = fields.u32()?;
    if fields.u32()? != u32::from(THUMB_WIDTH) | u32::from(THUMB_HEIGHT) << 16 {
        return Err("a thumbnail of another size".into());
    }
    let thumbnail = Thumbnail(fields.take(THUMB_BYTES)?.to_vec());
    if !fields.0.is_empty() {
        return Err(format!("{} bytes after the head", fields.0.len()));
    }
    Ok(Parsed::Head(
        Head {
            comment,
            label,
            thumbnail,
        },
        time,
        input.0,
    ))
}

/// Every slot of `kind` the store holds, by number, with its state for a game of `script` ([`Save::script`]); a missing number is [`State::Empty`].
/// # Errors
/// When the store cannot be listed. A file that cannot be read or parsed, or whose save this build cannot load, is
/// [`State::Unreadable`], not an error.
pub fn page(
    store: &impl Store,
    kind: Kind,
    numbers: std::ops::Range<u32>,
    script: u64,
) -> Result<Vec<State>, String> {
    let entries = store.list()?;
    Ok(numbers
        .map(|number| {
            let slot = Slot { kind, number };
            let name = slot.file_name();
            if !entries.contains(&name) {
                return State::Empty;
            }
            match store.read(&name, usize::MAX).map(|bytes| {
                parse(&bytes).map(|parsed| match parsed {
                    Parsed::Head(head, time, save) if crate::loads(save, script) => {
                        State::Filled { head, time }
                    }
                    Parsed::Head(..) => {
                        State::Unreadable(format!("{name}: a save of another version or script"))
                    }
                    Parsed::Newer(version) => State::Newer(version),
                })
            }) {
                Ok(Ok(state)) => state,
                Ok(Err(error)) => State::Unreadable(format!("{name}: {error}")),
                Err(error) => State::Unreadable(error),
            }
        })
        .collect())
}

/// The rank a slot file of this version carries, read from its first bytes alone.
fn rank(prefix: &[u8]) -> Option<u64> {
    let ours = prefix.starts_with(MAGIC) && prefix.get(4..8)? == HEAD_VERSION.to_le_bytes();
    ours.then_some(u64::from_le_bytes(
        prefix.get(CHECKED_FROM..RANKED)?.try_into().ok()?,
    ))
}

/// The newest slot of `kind` with its rank, which counts the kind's saves: the clock may go back, at summer time's end
/// or when the Vita's battery ran empty.
///
/// A file that gives no rank is older than any that does, and
/// a damaged one still counts: Quick Load names the newest save rather than load an older one in its place.
fn newest_ranked(store: &impl Store, kind: Kind) -> Result<Option<(Slot, u64)>, String> {
    let entries = store.list()?;
    Ok(entries
        .iter()
        .filter_map(|name| Slot::from_file_name(name))
        .filter(|slot| slot.kind == kind)
        .map(|slot| {
            let prefix = store.read(&slot.file_name(), RANKED).unwrap_or_default();
            (slot, rank(&prefix).unwrap_or_default())
        })
        .max_by_key(|(slot, rank)| (*rank, slot.number)))
}

/// The slot of `kind` saved last, a damaged one too.
/// # Errors
/// When the store cannot be listed.
pub fn newest(store: &impl Store, kind: Kind) -> Result<Option<Slot>, String> {
    Ok(newest_ranked(store, kind)?.map(|(slot, _)| slot))
}

/// # Errors
/// When the file is missing, unreadable, newer, or its save is not of this build.
pub fn load(store: &impl Store, slot: Slot) -> Result<(Head, Save), String> {
    let name = slot.file_name();
    let bytes = store.read(&name, usize::MAX)?;
    match parse(&bytes).map_err(|error| format!("{name}: {error}"))? {
        Parsed::Head(head, _, save) => Ok((
            head,
            Save::from_bytes(save).map_err(|error| format!("{name}: {error}"))?,
        )),
        Parsed::Newer(version) => Err(format!(
            "{name}: slot version {version}, this build reads {HEAD_VERSION}"
        )),
    }
}

/// # Errors
/// When the head does not fit or the store cannot write; the slot's old file then stands.
pub fn store(store: &mut impl Store, slot: Slot, head: &Head, save: &Save) -> Result<(), String> {
    let rank = newest_ranked(store, slot.kind)?.map_or(0, |(_, rank)| rank);
    let bytes = to_bytes(head, rank.saturating_add(1), store.now(), save)?;
    store.write(&slot.file_name(), &bytes)
}

/// A store in memory, for tests and tools. Its clock counts writes, so the latest save is the newest.
#[derive(Default)]
pub struct Memory {
    pub files: Vec<(String, Vec<u8>)>,
    pub clock: u64,
    /// The thumbnail [`Store::thumbnail`] gives.
    pub frame: Option<Thumbnail>,
    /// Makes the next write fail, as a full card does.
    pub full: bool,
    /// What [`Store::thumbnail_due`] gives.
    pub frame_due: bool,
}

impl Store for Memory {
    fn now(&self) -> u64 {
        self.clock + 1
    }

    fn list(&self) -> Result<Vec<String>, String> {
        Ok(self.files.iter().map(|(name, _)| name.clone()).collect())
    }

    fn read(&self, name: &str, len: usize) -> Result<Vec<u8>, String> {
        let (_, bytes) = self
            .files
            .iter()
            .find(|(kept, _)| kept == name)
            .ok_or_else(|| format!("{name}: no such file"))?;
        Ok(bytes[..len.min(bytes.len())].to_vec())
    }

    fn write(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        if self.full {
            return Err(format!("{name}: no space"));
        }
        self.clock += 1;
        self.files.retain(|(kept, _)| kept != name);
        self.files.push((name.into(), bytes.to_vec()));
        Ok(())
    }

    fn write_over(&mut self, name: &str, previous: &str, bytes: &[u8]) -> Result<(), String> {
        let replaced = self.read(name, usize::MAX);
        self.write(name, bytes)?;
        replaced.map_or(Ok(()), |replaced| self.write(previous, &replaced))
    }

    fn thumbnail(&mut self) -> Result<Thumbnail, String> {
        self.frame.clone().ok_or_else(|| "no frame".into())
    }

    fn thumbnail_due(&self) -> bool {
        self.frame_due
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn save(frame: u64) -> Save {
        Save {
            script: 9,
            frame,
            vm: vm::State {
                memory: vec![1, 2, 3],
                stack: vec![4],
                ip: 5,
                sp: 6,
                fp: 7,
            },
            natives: natives::State {
                options: None,
                shown: None,
                unanswered: None,
                track: 0,
                effect_loop: false,
                records: Vec::new(),
            },
            page: vec![8],
            reveal: [0, 1],
            speaker: None,
            log: Vec::new(),
            voices: vec!["v".into()],
            voice: Some("v".into()),
            scene: Vec::new(),
        }
    }

    #[test]
    fn a_log_with_an_odd_entry_is_an_error() {
        let entry = crate::LogEntry {
            messages: vec![3],
            speaker: Some("A".into()),
            voices: vec!["v".into()],
            flags: 0x11,
        };
        let mut whole = save(1);
        whole.log = vec![entry.clone(); crate::LOG_CAP];
        let bytes = whole.to_bytes().unwrap();
        assert_eq!(Save::from_bytes(&bytes), Ok(whole.clone()));
        for cut in 1..bytes.len() {
            assert!(Save::from_bytes(&bytes[..cut]).is_err(), "cut at {cut}");
        }

        let long = Save {
            log: vec![entry.clone(); crate::LOG_CAP + 1],
            ..whole.clone()
        };
        let no_message = crate::LogEntry {
            messages: Vec::new(),
            ..entry
        };
        for odd in [
            long,
            Save {
                log: vec![no_message],
                ..whole
            },
        ] {
            assert!(
                Save::from_bytes(&odd.to_bytes().unwrap()).is_err(),
                "{:?}",
                odd.log.len()
            );
        }
    }

    fn head(label: u32) -> Head {
        Head {
            comment: String::new(),
            label,
            thumbnail: Thumbnail(vec![0x5a; THUMB_BYTES]),
        }
    }

    #[test]
    fn a_saved_slot_lists_and_loads_whole() {
        let mut memory = Memory::default();
        store(&mut memory, Slot::save(2), &head(9), &save(40)).unwrap();
        let states = page(&memory, Kind::Save, 1..7, save(1).script).unwrap();
        assert_eq!(states[0], State::Empty);
        assert_eq!(
            states[1],
            State::Filled {
                head: head(9),
                time: 1
            }
        );
        assert!(states[1].asks_before_save());
        assert!(!states[0].asks_before_save());
        assert_eq!(load(&memory, Slot::save(2)).unwrap(), (head(9), save(40)));
    }

    /// One bad byte or a cut anywhere in the file shows the slot as unreadable, and no load takes it.
    #[test]
    fn a_damaged_or_short_file_is_unreadable_wherever_the_damage_is() {
        let whole = to_bytes(&head(1), 1, 5, &save(1)).unwrap();
        let last = whole.len() - 1;
        let mut damaged = Vec::new();
        for at in [CHECKED_FROM - 1, CHECKED_FROM, RANKED + 48, last - 30, last] {
            let mut flipped = whole.clone();
            flipped[at] ^= 0x10;
            damaged.push(flipped);
            damaged.push(whole[..at].to_vec());
        }
        for bytes in damaged {
            let mut memory = Memory::default();
            memory.write(&Slot::save(1).file_name(), &bytes).unwrap();
            assert!(matches!(
                page(&memory, Kind::Save, 1..2, save(1).script).unwrap()[..],
                [State::Unreadable(_)]
            ));
            assert!(load(&memory, Slot::save(1)).is_err());
        }
    }

    /// Saves copied back from a backup in any order keep their dates and their newest one.
    #[test]
    fn copied_saves_keep_their_times_and_the_newest() {
        let mut memory = Memory::default();
        for number in [4, 2] {
            store(&mut memory, Slot::save(number), &head(1), &save(1)).unwrap();
        }
        let mut copied = Memory::default();
        for (name, bytes) in memory.files.iter().rev() {
            copied.write(name, bytes).unwrap();
        }
        assert_eq!(newest(&copied, Kind::Save).unwrap(), Some(Slot::save(2)));
        assert_eq!(
            page(&copied, Kind::Save, 2..5, save(1).script).unwrap(),
            page(&memory, Kind::Save, 2..5, save(1).script).unwrap()
        );
    }

    /// Summer time ends, or an empty battery resets the clock: the save made last is the newest all the same.
    #[test]
    fn the_save_made_last_is_the_newest_though_the_clock_went_back() {
        let mut memory = Memory {
            clock: 7200,
            ..Memory::default()
        };
        store(&mut memory, Slot::save(4), &head(1), &save(1)).unwrap();
        memory.clock = 3600;
        store(&mut memory, Slot::save(2), &head(1), &save(1)).unwrap();
        assert_eq!(newest(&memory, Kind::Save).unwrap(), Some(Slot::save(2)));
    }

    /// The newest save with a damaged body is still the newest: an older one does not take its place unsaid.
    #[test]
    fn a_damaged_newest_save_is_still_the_newest() {
        let mut memory = Memory::default();
        for number in [1, 2] {
            store(&mut memory, Slot::save(number), &head(1), &save(1)).unwrap();
        }
        let (_, bytes) = memory.files.last_mut().unwrap();
        *bytes.last_mut().unwrap() ^= 1;
        assert_eq!(newest(&memory, Kind::Save).unwrap(), Some(Slot::save(2)));
    }

    #[test]
    fn a_failed_write_keeps_the_old_save() {
        let mut memory = Memory::default();
        store(&mut memory, Slot::save(1), &head(1), &save(1)).unwrap();
        memory.full = true;
        assert!(store(&mut memory, Slot::save(1), &head(2), &save(2)).is_err());
        assert_eq!(load(&memory, Slot::save(1)).unwrap(), (head(1), save(1)));
    }

    #[test]
    fn an_unreadable_or_newer_file_shows_as_such_and_asks() {
        let mut memory = Memory::default();
        memory
            .write(&Slot::save(1).file_name(), b"garbage")
            .unwrap();
        let mut newer = to_bytes(&head(1), 1, 5, &save(1)).unwrap();
        newer[4..8].copy_from_slice(&(HEAD_VERSION + 1).to_le_bytes());
        memory.write(&Slot::save(2).file_name(), &newer).unwrap();
        let states = page(&memory, Kind::Save, 1..3, save(1).script).unwrap();
        assert!(matches!(states[0], State::Unreadable(_)));
        assert_eq!(states[1], State::Newer(HEAD_VERSION + 1));
        assert!(states.iter().all(State::asks_before_save));
        assert!(load(&memory, Slot::save(2)).is_err());
    }

    /// A save of another `saves::VERSION` shows as unreadable on the page, before any load is tried.
    #[test]
    fn a_save_of_another_build_shows_unreadable_on_the_page() {
        let mut memory = Memory::default();
        let mut older = to_bytes(&head(1), 1, 5, &save(1)).unwrap();
        let head_len = older.len() - save(1).to_bytes().unwrap().len();
        older[head_len + 4..head_len + 8].copy_from_slice(&(crate::VERSION - 1).to_le_bytes());
        let checksum = crc32fast::hash(&older[CHECKED_FROM..]);
        older[CHECKED_FROM - 4..CHECKED_FROM].copy_from_slice(&checksum.to_le_bytes());
        memory.write(&Slot::save(1).file_name(), &older).unwrap();
        assert!(matches!(
            page(&memory, Kind::Save, 1..2, save(1).script).unwrap()[..],
            [State::Unreadable(_)]
        ));
        assert!(load(&memory, Slot::save(1)).is_err());
    }

    #[test]
    fn the_newest_slot_is_the_latest_written() {
        let mut memory = Memory::default();
        assert_eq!(newest(&memory, Kind::Save).unwrap(), None);
        store(&mut memory, Slot::save(5), &head(1), &save(1)).unwrap();
        store(&mut memory, Slot::save(3), &head(1), &save(1)).unwrap();
        store(&mut memory, Slot::save(3), &head(1), &save(1)).unwrap();
        store(
            &mut memory,
            Slot {
                kind: Kind::Quick,
                number: 1,
            },
            &head(1),
            &save(1),
        )
        .unwrap();
        assert_eq!(newest(&memory, Kind::Save).unwrap(), Some(Slot::save(3)));
    }

    #[test]
    fn a_frame_scales_to_the_thumbnail() {
        let (width, height) = (960, 544);
        let mut rgba = vec![0; width * height * 4];
        for pixel in rgba.chunks_mut(4).take(width * height / 2) {
            pixel.copy_from_slice(&[200, 100, 50, 255]);
        }
        let thumbnail = Thumbnail::scaled(width, height, &rgba);
        assert_eq!(thumbnail.0.len(), THUMB_BYTES);
        assert_eq!(thumbnail.0[..4], [200, 100, 50, 255]);
        assert_eq!(thumbnail.0[THUMB_BYTES - 4..], [0, 0, 0, 0]);
    }

    #[test]
    fn file_names_round_trip() {
        for kind in [Kind::Save, Kind::Quick, Kind::Auto] {
            let slot = Slot { kind, number: 48 };
            assert_eq!(Slot::from_file_name(&slot.file_name()), Some(slot));
        }
        assert_eq!(Slot::from_file_name("save-01.msv.new"), None);
    }
}
