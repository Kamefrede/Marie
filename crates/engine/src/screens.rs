//! The screens a page takes in the story's own text ([`scene::story`]), in the engine's counts: a page that does not
//! fit its frame's box shows a screen at a time and stays one page to the backlog, the read marks and the saves.

use std::ops::Range;

use format::exec::Exec;
use scene::story::{self, Column, Fonts, Page, Style};
use scene::text::Item;

use crate::voice_pauses;

/// What a split was made for: the messages on the page, their box and their size.
pub type For = (usize, Column, Style);

#[derive(Debug, Default)]
pub struct Screens {
    made_for: Option<For>,
    all: Vec<Screen>,
    /// The letter each of the page's voices starts at.
    voices: Vec<usize>,
    /// Whether the segment waits for its split: a high skip passes it unseen, and it counts as one screen.
    pub unsplit: bool,
}

#[derive(Debug)]
struct Screen {
    letters: Range<usize>,
    /// The page's records up to the screen's end: its letters and their readings.
    end: usize,
    /// Whether it ends inside a segment, not at a click pause or the page's end.
    in_segment: bool,
}

impl Screens {
    /// Splits the page of `messages`.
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
        // The records before each letter, and before the page's end.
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

    /// A page still to be split.
    pub fn unsplit() -> Self {
        Self {
            unsplit: true,
            ..Self::default()
        }
    }

    pub fn is_for(&self, wanted: For) -> bool {
        self.made_for == Some(wanted)
    }

    /// The letters of the screen that shows the page up to record `to`: at a screen's end, still that screen.
    pub fn at(&self, to: usize) -> Option<Range<usize>> {
        self.all
            .iter()
            .find(|screen| to <= screen.end)
            .or_else(|| self.all.last())
            .map(|screen| screen.letters.clone())
    }

    /// The record the first screen of `segment`, given in records, ends at: the segment's end at most.
    pub fn end_in(&self, segment: &Range<usize>) -> usize {
        self.all
            .iter()
            .map(|screen| screen.end)
            .find(|&end| end > segment.start)
            .map_or(segment.end, |end| end.min(segment.end))
    }

    /// How much of the page's voice number `voice` the screen up to record `to` has shown: its letters so far over those
    /// up to the next voice or the page's end. A voice the text does not place covers the page. None when the screen
    /// shows none of its letters.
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

    /// The cuts inside a segment that fall in the page's voice, none on a page of several.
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
