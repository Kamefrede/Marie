//! The screens a page takes in the story's own text ([`scene::story`]), in the engine's counts: a page that does not
//! fit its frame's box shows a screen at a time and stays one page to the backlog, the read marks and the saves.

use std::ops::Range;

use scene::story::{Column, Fonts, Page, Style};
use scene::text::Item;

/// What a split was made for: the messages on the page, their box and their size.
pub type For = (usize, Column, Style);

#[derive(Debug, Default)]
pub struct Screens {
    made_for: Option<For>,
    all: Vec<Screen>,
    /// The letter each of the page's voices starts at.
    voices: Vec<usize>,
}

#[derive(Debug)]
struct Screen {
    letters: Range<usize>,
    /// The page's records up to the screen's end: its letters and their readings.
    end: usize,
}

impl Screens {
    /// Splits the page of `items`, whose voices start at the items `voices`.
    pub fn split(fonts: &mut Fonts, made_for: For, items: &[Item], voices: &[usize]) -> Self {
        let (_, column, style) = made_for;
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
            .split(&Page::new(items), column, style)
            .into_iter()
            .map(|screen| Screen {
                end: before[screen.letters.end],
                letters: screen.letters,
            })
            .collect();
        Self {
            made_for: Some(made_for),
            all: screens,
            voices: voice_letters,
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

    /// The record the screen that shows what follows record `from` ends at.
    pub fn end_after(&self, from: usize) -> Option<usize> {
        self.all
            .iter()
            .map(|screen| screen.end)
            .find(|&end| end > from)
    }

    /// Whether a screen ends at record `to` and another follows it.
    pub fn more_after(&self, to: usize) -> bool {
        self.all
            .split_last()
            .is_some_and(|(_, cut)| cut.iter().any(|screen| screen.end == to))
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
}
