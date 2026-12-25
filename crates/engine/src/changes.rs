use crate::Change;

/// A skipped change lasts one frame, but the trace reads a change only when its transition ends, seconds after its
/// start. At least this many are kept for it.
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

    #[must_use]
    pub const fn count(&self) -> usize {
        self.dropped + self.kept.len()
    }

    #[must_use]
    pub fn since(&self, first: usize) -> &[Change] {
        &self.kept[first.saturating_sub(self.dropped)..]
    }

    #[must_use]
    pub const fn held(&self) -> usize {
        self.kept.len()
    }
}
