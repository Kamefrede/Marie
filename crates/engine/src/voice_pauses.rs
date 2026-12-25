//! Where auto mode leaves a page's screen under its voice: the middle of a pause in the reading.
//!
//! The install step finds the pauses. A screen that ends at no pause leaves once its share of the voice's letters is
//! read.

use std::collections::BTreeMap;

use format::exec::Exec;
use scene::story::{Column, Fonts, Style};

use crate::screens::Screens;

pub const FILE: &str = "marie-voice-pauses";

/// The last byte is the version.
const MAGIC: [u8; 8] = *b"MRIEVP\0\x01";
const HEAD: usize = 16;
const ENTRY: usize = 12;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cut {
    /// The page's records before the cut. They name it in [`VoicePauses`], as the page may split elsewhere in another
    /// box.
    pub record: usize,
    /// The share of the voice's letters before the cut.
    pub share: f32,
}

#[must_use]
pub fn cuts(
    exec: &Exec,
    fonts: &mut Fonts,
    messages: &[u32],
    column: Column,
    style: Style,
) -> Vec<Cut> {
    Screens::split(fonts, exec, messages, column, style).voice_cuts()
}

/// The ms into its voice at which each cut's screen leaves, by message and [`Cut::record`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VoicePauses {
    leaves: BTreeMap<(u32, u32), u32>,
}

impl VoicePauses {
    pub fn insert(&mut self, message: u32, record: usize, ms: u32) {
        if let Ok(record) = u32::try_from(record) {
            self.leaves.insert((message, record), ms);
        }
    }

    #[must_use]
    pub const fn len(&self) -> usize {
        self.leaves.len()
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.leaves.is_empty()
    }

    #[must_use]
    pub fn leaves_ms(&self, message: u32, record: usize) -> Option<u32> {
        let record = u32::try_from(record).ok()?;
        self.leaves.get(&(message, record)).copied()
    }

    #[must_use]
    pub fn to_bytes(&self, exec: &Exec) -> Vec<u8> {
        let mut bytes = MAGIC.to_vec();
        bytes.extend(self.script(exec).to_le_bytes());
        for (&(message, record), &ms) in &self.leaves {
            bytes.extend([message, record, ms].into_iter().flat_map(u32::to_le_bytes));
        }
        bytes
    }

    #[must_use]
    pub fn from_bytes(bytes: &[u8], exec: &Exec) -> Option<Self> {
        let (head, entries) = bytes.split_at_checked(HEAD)?;
        let script = u64::from_le_bytes(head.strip_prefix(&MAGIC)?.try_into().ok()?);
        let (entries, []) = entries.as_chunks::<ENTRY>() else {
            return None;
        };
        let leaves = entries
            .iter()
            .map(|entry| {
                let word = |at: usize| {
                    u32::from_le_bytes([entry[at], entry[at + 1], entry[at + 2], entry[at + 3]])
                };
                ((word(0), word(4)), word(8))
            })
            .collect();
        let table = Self { leaves };
        (table.script(exec) == script).then_some(table)
    }

    /// A hash of the listed messages alone: the whole script is megabytes to hash at the Vita's boot.
    fn script(&self, exec: &Exec) -> u64 {
        let mut text = Vec::new();
        for &(message, _) in self.leaves.keys() {
            let units = exec.message_utf16(message).unwrap_or_default();
            text.extend(units.into_iter().flat_map(u16::to_le_bytes));
        }
        trace::fnv1a64(&text)
    }
}
