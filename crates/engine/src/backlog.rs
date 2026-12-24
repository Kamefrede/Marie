//! The backlog's record: one entry a page, filed at its `_ms_clear`, as the PC files it (research/screens.md, "The backlog, drawn and
//! driven"; "The backlog's record").

use std::collections::VecDeque;

pub use saves::{LOG_CAP as CAP, LogEntry as Entry};

/// `entry` as [`scene::page::Story`] lays it out.
#[must_use]
pub fn logged(entry: &Entry) -> scene::page::Logged<'_> {
    scene::page::Logged {
        messages: &entry.messages,
        name: entry.speaker.as_deref(),
        flags: entry.flags,
    }
}

#[derive(Debug, Default)]
pub struct Backlog {
    entries: VecDeque<Entry>,
    /// Voices started since the last entry was filed: they belong to the next page filed.
    voices: Vec<String>,
}

impl Backlog {
    /// The entries, oldest first.
    pub fn entries(&self) -> impl ExactSizeIterator<Item = &Entry> + Clone {
        self.entries.iter()
    }

    pub(crate) fn voice(&mut self, name: &str) {
        self.voices.push(name.to_owned());
    }

    /// Files the page `messages` of `records` records with `speaker` and its text flags `flags`. A page with no record
    /// files nothing, as the PC's insert skips an entry with no text (`0x653053`).
    pub(crate) fn file(
        &mut self,
        messages: &[u32],
        records: usize,
        speaker: Option<&str>,
        flags: u8,
    ) {
        if records == 0 {
            return;
        }
        if self.entries.len() == CAP {
            self.entries.pop_front();
        }
        self.entries.push_back(Entry {
            messages: messages.to_vec(),
            speaker: speaker.map(str::to_owned),
            voices: std::mem::take(&mut self.voices),
            flags,
        });
    }

    /// The voices of the page on show, which its entry takes when it is filed.
    pub(crate) fn page_voices(&self) -> &[String] {
        &self.voices
    }

    /// Gives back the log a save held, and the voices of the page it shows.
    pub(crate) fn restore(&mut self, entries: Vec<Entry>, voices: Vec<String>) {
        self.entries = entries.into();
        self.voices = voices;
    }

    /// A label's start empties the log, as the PC's reset does (`0x61ea00` calls `0x652850`, which clears the ring).
    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        self.voices.clear();
    }
}
