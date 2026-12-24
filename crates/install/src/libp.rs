//! Writing a LIBP archive's index (`format::libp` reads it).

use std::collections::BTreeMap;

use format::libp::Header;

/// Where an archive's file data may start.
pub const ALIGN: u64 = 1024;
const RECORD: usize = 32;
const NAME: usize = 0x16;

#[derive(Default)]
struct Dir<'a> {
    dirs: BTreeMap<&'a str, Self>,
    files: BTreeMap<&'a str, usize>,
}

/// The index's records for a list of files, and the list's positions in the order of the offset table.
pub struct Records {
    records: Vec<[u8; RECORD]>,
    pub order: Vec<usize>,
}

fn record(name: &str) -> Result<[u8; RECORD], String> {
    let mut record = [0; RECORD];
    record
        .get_mut(..name.len())
        .filter(|_| name.len() <= NAME)
        .ok_or_else(|| format!("{name}: longer than an index name holds"))?
        .copy_from_slice(name.as_bytes());
    Ok(record)
}

impl Records {
    /// The records of `files`, each a `/`-separated path and a size.
    ///
    /// # Errors
    /// When a path's folder or name does not fit a record.
    pub fn of(files: &[(&str, u32)]) -> Result<Self, String> {
        let mut root = Dir::default();
        for (n, (path, _)) in files.iter().enumerate() {
            let mut parts: Vec<&str> = path.split('/').collect();
            let name = parts.pop().ok_or("empty path")?;
            let mut dir = &mut root;
            for part in parts {
                dir = dir.dirs.entry(part).or_default();
            }
            dir.files.insert(name, n);
        }
        // Breadth first: each folder's children take one run of records after it, as LIBP requires.
        let mut records: Vec<([u8; RECORD], Option<&Dir>)> = vec![([0; RECORD], Some(&root))];
        let mut order = Vec::new();
        let mut at = 0;
        while at < records.len() {
            if let Some(dir) = records[at].1 {
                let first = u32::try_from(records.len()).map_err(|_| "too many records")?;
                let count = u32::try_from(dir.dirs.len() + dir.files.len())
                    .map_err(|_| "too many records")?;
                records[at].0[0x18..0x1c].copy_from_slice(&first.to_le_bytes());
                records[at].0[0x1c..0x20].copy_from_slice(&count.to_le_bytes());
                for (name, sub) in &dir.dirs {
                    records.push((record(name)?, Some(sub)));
                }
                for (name, &n) in &dir.files {
                    let mut file = record(name)?;
                    file[NAME] = 1;
                    let slot = u32::try_from(order.len()).map_err(|_| "too many files")?;
                    file[0x18..0x1c].copy_from_slice(&slot.to_le_bytes());
                    file[0x1c..0x20].copy_from_slice(&files[n].1.to_le_bytes());
                    order.push(n);
                    records.push((file, None));
                }
            }
            at += 1;
        }
        Ok(Self {
            records: records.into_iter().map(|(record, _)| record).collect(),
            order,
        })
    }

    /// The bytes the header, the records and the offset table take.
    pub const fn len(&self) -> usize {
        Header::LEN + self.records.len() * RECORD + self.order.len() * 4
    }

    /// The index, `offsets` its offset table: each file's in KiB from the first file's data, in [`Self::order`]. A
    /// longer table's rest is padding.
    ///
    /// # Errors
    /// When there are too many records.
    pub fn index(&self, offsets: &[u32]) -> Result<Vec<u8>, String> {
        let mut index = b"LIBP".to_vec();
        for count in [self.records.len(), offsets.len(), 0] {
            let count = u32::try_from(count).map_err(|_| "too many records")?;
            index.extend_from_slice(&count.to_le_bytes());
        }
        for record in &self.records {
            index.extend_from_slice(record);
        }
        for offset in offsets {
            index.extend_from_slice(&offset.to_le_bytes());
        }
        Ok(index)
    }
}
