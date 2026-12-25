//! The screens of a page that does not fit its frame's box. The backlog, the read marks and the saves count it as one
//! page.

use std::ops::Range;

use format::exec::Exec;
use scene::story::{self, Column, Fonts, Page, Style};
use scene::text::Item;

use crate::voice_pauses;

/// The number of messages on the page, their box and their size.
pub type For = (usize, Column, Style);

#[derive(Debug, Default)]
pub struct Screens {
    made_for: Option<For>,
    all: Vec<Screen>,
    /// The letter each voice starts at.
    voices: Vec<usize>,
    /// The segment waits for its split: a high skip passes it as one screen.
    pub unsplit: bool,
}

#[derive(Debug)]
struct Screen {
    letters: Range<usize>,
    /// In records: letters and their readings.
    end: usize,
    /// False at a click pause or the page's end.
    in_segment: bool,
}

impl Screens {
    pub fn split(
        fonts: &mut Fonts,
        exec: &Exec,
        messages: &[u32],
        column: Column,
        style: Style,
    ) -> Self {
        let mut items = Vec::new();
        let mut voices = Vec::new();
        for &index in messages {
            let units = exec.message_utf16(index).unwrap_or_default();
            let (message, starts) = scene::text::voiced_items(&units);
            voices.extend(starts.into_iter().map(|start| items.len() + start));
            items.extend(message);
        }
        let mut letters = 0;
        let mut records = 0;
        let mut voice_letters = Vec::new();
        let mut before = Vec::new();
        for (at, item) in items.iter().enumerate() {
            voice_letters.extend(voices.iter().filter(|&&voice| voice == at).map(|_| letters));
            match item {
                Item::Char(_) | Item::Picture(_) => {
                    before.push(records);
                    letters += 1;
                    records += 1;
                }
                Item::Reading(_) => records += 1,
                Item::Newline | Item::Pause | Item::Italic(_) | Item::Ruby | Item::Code => {}
            }
        }
        before.push(records);
        let screens = fonts
            .split(&Page::new(&items), column, style)
            .into_iter()
            .map(|screen| Screen {
                end: before[screen.letters.end],
                in_segment: screen.cut.is_some_and(|cut| cut != story::Cut::Pause),
                letters: screen.letters,
            })
            .collect();
        Self {
            made_for: Some((messages.len(), column, style)),
            all: screens,
            voices: voice_letters,
            unsplit: false,
        }
    }

    pub fn unsplit() -> Self {
        Self {
            unsplit: true,
            ..Self::default()
        }
    }

    pub fn is_for(&self, wanted: For) -> bool {
        self.made_for == Some(wanted)
    }

    /// At a screen's end, still that screen.
    pub fn at(&self, to: usize) -> Option<Range<usize>> {
        self.all
            .iter()
            .find(|screen| to <= screen.end)
            .or_else(|| self.all.last())
            .map(|screen| screen.letters.clone())
    }

    /// `segment` is in records.
    pub fn end_in(&self, segment: &Range<usize>) -> usize {
        self.all
            .iter()
            .map(|screen| screen.end)
            .find(|&end| end > segment.start)
            .map_or(segment.end, |end| end.min(segment.end))
    }

    /// None when the screen shows none of the voice's letters. A voice the text does not place covers the page.
    pub fn voice_share(&self, voice: usize, to: usize) -> Option<f32> {
        let shown = self.at(to)?.end;
        let page = self.all.last()?.letters.end;
        let (from, end) = match self.voices.get(voice) {
            Some(&from) => (from, self.voices.get(voice + 1).copied().unwrap_or(page)),
            None => (0, page),
        };
        if shown <= from || end <= from {
            return None;
        }
        #[expect(
            clippy::cast_precision_loss,
            reason = "a page holds a few hundred letters"
        )]
        let share = (shown.min(end) - from) as f32 / (end - from) as f32;
        Some(share)
    }

    /// None on a page of several voices.
    pub fn voice_cuts(&self) -> Vec<voice_pauses::Cut> {
        if self.voices.len() > 1 {
            return Vec::new();
        }
        self.all
            .iter()
            .filter(|screen| screen.in_segment)
            .filter_map(|screen| {
                Some(voice_pauses::Cut {
                    record: screen.end,
                    share: self.voice_share(0, screen.end)?,
                })
            })
            .collect()
    }
}
