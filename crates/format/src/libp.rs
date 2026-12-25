//! The LIBP archive index. All little-endian: a 16-byte header (`LIBP`, record count, offset count, 0), 32-byte
//! records, a `u32` offset table, then file data from the next 1 KiB boundary.

use std::fmt;

const MAGIC: &[u8; 4] = b"LIBP";
const RECORD: usize = 32;
const NAME: usize = 0x16;
const ALIGN: u64 = 0x400;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    BadMagic,
    Truncated,
    BadName {
        record: u32,
    },
    BadRecord {
        record: u32,
    },
    /// The directory tree shares or loops children.
    BadTree,
    TooManyArchives,
    TooLarge,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadMagic => f.write_str("not a LIBP archive, or the wrong key"),
            Self::Truncated => f.write_str("the index is shorter than its header says"),
            Self::BadName { record } => write!(f, "record {record} has a bad name"),
            Self::BadRecord { record } => write!(f, "record {record} points outside the index"),
            Self::BadTree => f.write_str("the directory tree shares or loops children"),
            Self::TooManyArchives => f.write_str("more than 255 archives"),
            Self::TooLarge => f.write_str("an offset or path is too large"),
        }
    }
}

impl std::error::Error for Error {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub records: u32,
    pub offsets: u32,
}

impl Header {
    pub const LEN: usize = 16;

    pub fn parse(block: &[u8; Self::LEN]) -> Result<Self, Error> {
        if &block[..4] != MAGIC {
            return Err(Error::BadMagic);
        }
        Ok(Self {
            records: u32_at(block, 4),
            offsets: u32_at(block, 8),
        })
    }

    fn index_len(self) -> u64 {
        Self::LEN as u64 + u64::from(self.records) * RECORD as u64 + u64::from(self.offsets) * 4
    }

    #[must_use]
    pub fn index_read_len(self) -> u64 {
        self.index_len().next_multiple_of(crate::cfi::BLOCK as u64)
    }

    fn data_base(self) -> u64 {
        self.index_len().next_multiple_of(ALIGN)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    /// In mount order.
    pub archive: u8,
    pub offset: u64,
    pub size: u32,
}

impl Entry {
    /// Data is 1 KiB aligned, so the rounded length always lies in the archive.
    #[must_use]
    pub const fn read_len(self) -> u64 {
        (self.size as u64).next_multiple_of(crate::cfi::BLOCK as u64)
    }
}

#[derive(Debug, Clone, Copy)]
struct Slot {
    path_start: u32,
    path_len: u16,
    archive: u8,
    offset_kib: u32,
    size: u32,
}

/// A later archive's file overrides an earlier one at the same path.
#[derive(Debug, Default)]
pub struct IndexBuilder {
    paths: String,
    slots: Vec<Slot>,
    archives: u8,
}

impl IndexBuilder {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn mount(&mut self, index: &[u8]) -> Result<(), Error> {
        let header_bytes = index
            .first_chunk::<{ Header::LEN }>()
            .ok_or(Error::Truncated)?;
        let header = Header::parse(header_bytes)?;
        if (index.len() as u64) < header.index_len() {
            return Err(Error::Truncated);
        }
        let archive = self.archives;
        self.archives = archive.checked_add(1).ok_or(Error::TooManyArchives)?;
        let rollback = (self.paths.len(), self.slots.len());
        let walked = self.walk(index, header, archive);
        if walked.is_err() {
            self.paths.truncate(rollback.0);
            self.slots.truncate(rollback.1);
            self.archives = archive;
        }
        walked
    }

    /// Mounts what `folder` names a second time as `name`, so a later archive's files at `folder` leave it reachable.
    /// Both are folded, and a folder ends in `/`.
    pub fn also_as(&mut self, folder: &str, name: &str) -> Result<(), Error> {
        for at in 0..self.slots.len() {
            let slot = &self.slots[at];
            let path = &self.paths[slot.path_start as usize..][..usize::from(slot.path_len)];
            let Some(rest) = path.strip_prefix(folder) else {
                continue;
            };
            let path = format!("{name}{rest}");
            let (archive, offset_kib, size) = (slot.archive, slot.offset_kib, slot.size);
            self.push_slot(&path, archive, offset_kib, size)?;
        }
        Ok(())
    }

    fn walk(&mut self, index: &[u8], header: Header, archive: u8) -> Result<(), Error> {
        let records = &index[Header::LEN..Header::LEN + header.records as usize * RECORD];
        let offset_table = &index[Header::LEN + records.len()..];
        let data_base_kib =
            u32::try_from(header.data_base() / ALIGN).map_err(|_| Error::TooLarge)?;
        let record = |i: u32| Record::parse(records, i);

        let root = record(0)?;
        if !root.is_dir {
            return Err(Error::BadRecord { record: 0 });
        }
        let mut path = String::new();
        let mut visits = 0u32;
        let mut stack = vec![children(root, 0, header.records, 0)?];
        while let Some(frame) = stack.last_mut() {
            let Some(i) = frame.0.next() else {
                stack.pop();
                continue;
            };
            visits += 1;
            if visits > header.records {
                return Err(Error::BadTree);
            }
            path.truncate(frame.1);
            let rec = record(i)?;
            if !path.is_empty() {
                path.push('/');
            }
            push_folded(&mut path, Record::name(records, i)?);
            if rec.is_dir {
                stack.push(children(rec, i, header.records, path.len())?);
                continue;
            }
            let table_at = rec
                .first
                .checked_mul(4)
                .ok_or(Error::BadRecord { record: i })? as usize;
            let offset_kib = offset_table
                .get(table_at..)
                .and_then(<[u8]>::first_chunk::<4>)
                .map(|bytes| u32::from_le_bytes(*bytes))
                .ok_or(Error::BadRecord { record: i })?;
            self.push_slot(
                &path,
                archive,
                data_base_kib
                    .checked_add(offset_kib)
                    .ok_or(Error::TooLarge)?,
                rec.second,
            )?;
        }
        Ok(())
    }

    fn push_slot(
        &mut self,
        path: &str,
        archive: u8,
        offset_kib: u32,
        size: u32,
    ) -> Result<(), Error> {
        let path_start = u32::try_from(self.paths.len()).map_err(|_| Error::TooLarge)?;
        let path_len = u16::try_from(path.len()).map_err(|_| Error::TooLarge)?;
        self.paths.push_str(path);
        self.slots.push(Slot {
            path_start,
            path_len,
            archive,
            offset_kib,
            size,
        });
        Ok(())
    }

    #[must_use]
    pub fn finish(self) -> MergedIndex {
        let Self {
            paths: mounted,
            mut slots,
            ..
        } = self;
        let path_of = |slot: &Slot| {
            &mounted.as_bytes()[slot.path_start as usize..][..usize::from(slot.path_len)]
        };
        // Stable, so files at one path stay in mount order and the last one wins.
        slots.sort_by(|a, b| path_of(a).cmp(path_of(b)));
        let mut kept: Vec<Slot> = Vec::with_capacity(slots.len());
        for slot in slots {
            match kept.last_mut() {
                Some(last) if path_of(last) == path_of(&slot) => *last = slot,
                _ => kept.push(slot),
            }
        }
        kept.shrink_to_fit();
        let mut paths =
            String::with_capacity(kept.iter().map(|slot| usize::from(slot.path_len)).sum());
        for slot in &mut kept {
            let start = paths.len();
            paths.push_str(&mounted[slot.path_start as usize..][..usize::from(slot.path_len)]);
            // Fits: the kept paths are a subset of the mounted ones, whose offsets fit `u32`.
            #[allow(clippy::cast_possible_truncation)]
            {
                slot.path_start = start as u32;
            }
        }
        MergedIndex { paths, slots: kept }
    }
}

type Children = (std::ops::Range<u32>, usize);

fn children(dir: Record, i: u32, records: u32, path_len: usize) -> Result<Children, Error> {
    let end = dir
        .first
        .checked_add(dir.second)
        .ok_or(Error::BadRecord { record: i })?;
    if dir.first <= i || end > records {
        return Err(Error::BadRecord { record: i });
    }
    Ok((dir.first..end, path_len))
}

#[derive(Debug, Clone, Copy)]
struct Record {
    is_dir: bool,
    /// A directory's first child record, or a file's offset-table index.
    first: u32,
    /// A directory's child count, or a file's size in bytes.
    second: u32,
}

impl Record {
    fn parse(records: &[u8], i: u32) -> Result<Self, Error> {
        let bytes = records
            .get(i as usize * RECORD..(i as usize + 1) * RECORD)
            .ok_or(Error::BadRecord { record: i })?;
        let flags = u16::from_le_bytes([bytes[NAME], bytes[NAME + 1]]);
        // Flags 0 marks a directory. Files carry 1, and one `data2` file carries 2.
        Ok(Self {
            is_dir: flags == 0,
            first: u32_at(bytes, 0x18),
            second: u32_at(bytes, 0x1c),
        })
    }

    fn name(records: &[u8], i: u32) -> Result<&str, Error> {
        let field = &records[i as usize * RECORD..][..NAME];
        let len = field.iter().position(|&b| b == 0).unwrap_or(NAME);
        let name = &field[..len];
        let printable = name.iter().all(|&b| b.is_ascii_graphic() || b == b' ');
        if name.is_empty() || !printable || name.contains(&b'/') || name.contains(&b'\\') {
            return Err(Error::BadName { record: i });
        }
        std::str::from_utf8(name).map_err(|_| Error::BadName { record: i })
    }
}

/// DZI tile names use backslashes.
const fn fold(byte: u8) -> u8 {
    if byte == b'\\' {
        b'/'
    } else {
        byte.to_ascii_lowercase()
    }
}

fn push_folded(path: &mut String, name: &str) {
    path.extend(name.bytes().map(|b| char::from(fold(b))));
}

#[derive(Debug)]
pub struct MergedIndex {
    paths: String,
    slots: Vec<Slot>,
}

impl MergedIndex {
    #[must_use]
    pub fn lookup(&self, path: &str) -> Option<Entry> {
        let query = path.bytes().map(fold);
        let found = self
            .slots
            .binary_search_by(|slot| self.path(slot).bytes().cmp(query.clone()));
        found.ok().map(|i| entry(&self.slots[i]))
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, Entry)> {
        self.slots.iter().map(|slot| (self.path(slot), entry(slot)))
    }

    #[must_use]
    pub const fn len(&self) -> usize {
        self.slots.len()
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    #[must_use]
    pub const fn heap_bytes(&self) -> usize {
        self.paths.capacity() + self.slots.capacity() * size_of::<Slot>()
    }

    fn path(&self, slot: &Slot) -> &str {
        &self.paths[slot.path_start as usize..][..usize::from(slot.path_len)]
    }
}

fn entry(slot: &Slot) -> Entry {
    Entry {
        archive: slot.archive,
        offset: u64::from(slot.offset_kib) * ALIGN,
        size: slot.size,
    }
}

const fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

const _: () = assert!(size_of::<Slot>() == 16);
