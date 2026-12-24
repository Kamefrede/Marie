//! The renderer's textures by id.

const PAGE: usize = 64;

/// Values under ids counted up from 0 and never used twice, so an id kept too long finds nothing rather than another's
/// value.
///
/// The memory follows the values held, not the ids given: ids lie in pages of [`PAGE`], and a page goes with its last
/// value. A long skip gives a hundred thousand ids and holds a few thousand values.
pub struct IdTable<T> {
    pages: Vec<Option<Box<[Option<T>; PAGE]>>>,
    next: usize,
}

impl<T> Default for IdTable<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> IdTable<T> {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            pages: Vec::new(),
            next: 0,
        }
    }

    /// The id the next [`IdTable::push`] gives.
    #[must_use]
    pub const fn next_id(&self) -> usize {
        self.next
    }

    pub fn push(&mut self, value: T) -> usize {
        let id = self.next;
        self.next += 1;
        if id / PAGE == self.pages.len() {
            self.pages.push(None);
        }
        self.pages[id / PAGE].get_or_insert_with(|| Box::new([const { None }; PAGE]))[id % PAGE] =
            Some(value);
        id
    }

    #[must_use]
    pub fn get(&self, id: usize) -> Option<&T> {
        self.pages.get(id / PAGE)?.as_ref()?[id % PAGE].as_ref()
    }

    pub fn get_mut(&mut self, id: usize) -> Option<&mut T> {
        self.place(id)?.as_mut()
    }

    fn place(&mut self, id: usize) -> Option<&mut Option<T>> {
        Some(&mut self.pages.get_mut(id / PAGE)?.as_mut()?[id % PAGE])
    }

    /// Takes the value of `id` out.
    pub fn take(&mut self, id: usize) -> Option<T> {
        let page = self.pages.get_mut(id / PAGE)?;
        let values = page.as_mut()?;
        let value = values[id % PAGE].take();
        if values.iter().all(Option::is_none) {
            *page = None;
        }
        value
    }

    /// Swaps the values of `a` and `b`; false, and nothing changed, unless both have one.
    pub fn swap(&mut self, a: usize, b: usize) -> bool {
        if self.get(a).is_none() || self.get(b).is_none() {
            return false;
        }
        if a == b {
            return true;
        }
        let first = self.place(a).and_then(Option::take);
        let second = self
            .place(b)
            .and_then(|place| std::mem::replace(place, first));
        if let Some(place) = self.place(a) {
            *place = second;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_run_holds_memory_for_the_values_held_alone() {
        let mut table = IdTable::new();
        let kept = table.push(usize::MAX);
        for id in 1..100_000 {
            assert_eq!(table.push(id), id);
            if id > 100 {
                assert_eq!(table.take(id - 100), Some(id - 100));
            }
        }

        assert_eq!(table.pages.iter().flatten().count(), 4);
        assert_eq!(table.get(kept), Some(&usize::MAX));
        assert_eq!(table.get(500), None);
        assert_eq!(table.take(500), None);
        assert_eq!(table.get(99_999), Some(&99_999));
        assert_eq!(table.get(100_000), None);
    }

    #[test]
    fn swapped_values_trade_ids() {
        let mut table = IdTable::new();
        for value in 0..100 {
            table.push(value);
        }
        table.take(7);

        assert!(table.swap(3, 90));
        assert!(table.swap(5, 5));
        assert!(!table.swap(3, 7));

        assert_eq!(
            [3, 90, 5, 7].map(|id| table.get(id).copied()),
            [Some(90), Some(3), Some(5), None]
        );
    }
}
