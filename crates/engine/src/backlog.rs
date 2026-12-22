//! The backlog's record: one entry a page, filed at its `_ms_clear`, as the PC files it (research/screens.md, "The backlog, drawn and
//! driven"; "The backlog's record").

use std::collections::VecDeque;

pub use saves::{LOG_CAP as CAP, LogEntry as Entry};

#[derive(Debug, Default)]
pub struct Backlog {
    entries: VecDeque<Entry>,
    /// Voices started since the last entry was filed: they belong to the next page filed.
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

    /// Files the records `records` of the page `messages` with `speaker`. An empty segment files nothing, as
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

    /// Gives back the log a save held.
    pub(crate) fn restore(&mut self, entries: Vec<Entry>) {
        self.entries = entries.into();
    }

    /// A label's start empties the log, as the PC's reset does (`0x61ea00` calls `0x652850`, which clears the ring).
    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        self.voices.clear();
    }
}
