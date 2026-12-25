use std::collections::VecDeque;

pub use saves::{LOG_CAP as CAP, LogEntry as Entry};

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
    pub fn entries(&self) -> impl ExactSizeIterator<Item = &Entry> + Clone {
        self.entries.iter()
    }

    pub(crate) fn voice(&mut self, name: &str) {
        self.voices.push(name.to_owned());
    }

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

    pub(crate) fn page_voices(&self) -> &[String] {
        &self.voices
    }

    pub(crate) fn restore(&mut self, entries: Vec<Entry>, voices: Vec<String>) {
        self.entries = entries.into();
        self.voices = voices;
    }

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        self.voices.clear();
    }
}
