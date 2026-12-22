//! The backlog's record: one entry a segment, as the PC files it (research/screens.md, "The backlog, drawn and
//! driven"; "The backlog's record").

use std::collections::VecDeque;

/// The PC's log is a ring of 32 entries: the 33rd drops the oldest (`0x653040`, `cmp $0x20`).
pub const CAP: usize = 32;

/// One segment as the reader saw it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    /// The page's message indices up to this segment's end, in arrival order: the text lays out as the page did.
    pub messages: Vec<u32>,
    /// The segment's records on its page, the first and one past the last.
    pub records: (usize, usize),
    /// Who spoke, message 172's name.
    pub speaker: Option<String>,
    /// The voices started since the entry before was filed, in order.
    pub voices: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Backlog {
    entries: VecDeque<Entry>,
    /// Voices started since the last entry was filed: they belong to the next segment shown.
    voices: Vec<String>,
}

impl Backlog {
    /// The entries, oldest first.
    pub fn entries(&self) -> impl ExactSizeIterator<Item = &Entry> {
        self.entries.iter()
    }

    pub(crate) fn voice(&mut self, name: &str) {
        self.voices.push(name.to_owned());
    }

    /// Files the segment `records` of the page `messages` as shown with `speaker`. An empty segment files nothing, as
    /// the PC's insert skips an entry with no text (`0x653053`).
    pub(crate) fn file(
        &mut self,
        messages: &[u32],
        records: (usize, usize),
        speaker: Option<&str>,
    ) {
        if records.0 >= records.1 {
            return;
        }
        if self.entries.len() == CAP {
            self.entries.pop_front();
        }
        self.entries.push_back(Entry {
            messages: messages.to_vec(),
            records,
            speaker: speaker.map(str::to_owned),
            voices: std::mem::take(&mut self.voices),
        });
    }

    /// A label's start empties the log, as the PC's reset does (`0x61ea00` calls `0x652850`, which clears the ring).
    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        self.voices.clear();
    }
}
