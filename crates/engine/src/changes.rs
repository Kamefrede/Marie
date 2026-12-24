//! The picture changes of a run, numbered from its start. One engine lasts as long as the app, so only the last ones
//! are kept.

use crate::Change;

/// The changes kept at least: the trace writes one when its transition ends, seconds after it starts, and a skipped
/// one within a frame.
const KEPT: usize = 256;

#[derive(Debug, Default)]
pub struct Changes {
    dropped: usize,
    kept: Vec<Change>,
}

impl Changes {
    pub(crate) fn push(&mut self, change: Change) {
        if self.kept.len() == 2 * KEPT {
            self.kept.drain(..KEPT);
            self.dropped += KEPT;
        }
        self.kept.push(change);
    }

    /// How many changes the run made, the dropped ones included.
    #[must_use]
    pub const fn count(&self) -> usize {
        self.dropped + self.kept.len()
    }

    /// The changes from number `first` on, without those dropped.
    #[must_use]
    pub fn since(&self, first: usize) -> &[Change] {
        &self.kept[first.saturating_sub(self.dropped)..]
    }

    /// How many changes are held in memory.
    #[must_use]
    pub const fn held(&self) -> usize {
        self.kept.len()
    }
}
