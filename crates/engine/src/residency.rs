//! Which loaded pictures stay resident (architecture §2.2, §3.4).
//!
//! Each loaded key holds its textures and their bytes in the Vita's texture memory. A key is pinned while the engine's layers reference one of its textures, while the
//! frame asked for it, or while the last lookahead named it. Past the byte budget, unpinned keys go least recently
//! used first. Their textures are retired, not freed: the platform frees them once the GPU finished the last frame
//! that could have drawn them. A filtered picture's baked copy counts with the key holding the picture, and goes with it.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use gfx::TextureId;

/// The bytes of main memory the Vita gives picture textures. Desktop runs hold the same budget, in Vita bytes.
pub const PICTURE_BUDGET: usize = 192 << 20;
/// The bytes a picture is expected to take before its size is known: a 70-tile picture of 256x256 BC3 tiles, each
/// with its 128x128 level 1 (5/4 of level 0).
pub const PICTURE_ESTIMATE: usize = 70 * 256 * 256 * 5 / 4;

struct Entry {
    key: String,
    bytes: usize,
    textures: Vec<TextureId>,
    /// The baked copies counted in `bytes`, by picture and filter.
    copies: Vec<(TextureId, gfx::Filter)>,
    /// The last frame the key was pinned on, so the last frame that could have drawn its textures.
    used: u64,
}

pub struct Residency {
    budget: usize,
    /// Resident keys by slot; a slot is reused once its key is evicted.
    entries: Vec<Option<Entry>>,
    slots: HashMap<String, usize>,
    /// The slot owning each resident texture, indexed by texture id, so a frame marks only the keys its textures
    /// name without hashing.
    owners: Vec<Option<usize>>,
    resident: usize,
    /// Keys requested and not inserted yet, with the bytes each is expected to take.
    loading: BTreeMap<String, usize>,
    /// Keys the last lookahead named.
    ahead: BTreeSet<String>,
    /// Keys asked for in the current frame.
    asked: BTreeSet<String>,
    /// Retired textures with the frame the GPU must have finished before they are freed.
    retired: Vec<(u64, Vec<TextureId>)>,
    /// The last frame [`Residency::end_frame`] ended; keys used on it are still referenced.
    last: Option<u64>,
}

impl Residency {
    #[must_use]
    pub fn new(budget: usize) -> Self {
        Self {
            budget,
            entries: Vec::new(),
            slots: HashMap::new(),
            owners: Vec::new(),
            resident: 0,
            loading: BTreeMap::new(),
            ahead: BTreeSet::new(),
            asked: BTreeSet::new(),
            retired: Vec::new(),
            last: None,
        }
    }

    /// The bytes every resident key takes.
    #[must_use]
    pub const fn resident(&self) -> usize {
        self.resident
    }

    #[must_use]
    pub fn is_resident(&self, key: &str) -> bool {
        self.slots.contains_key(key)
    }

    /// Records that the current frame asked for `key`, pinning it for this frame.
    pub fn ask(&mut self, key: &str) {
        self.asked.insert(key.to_owned());
    }

    /// Starts a new lookahead: the keys the last one named are no longer pinned for it.
    pub fn begin_look_ahead(&mut self) {
        self.ahead.clear();
    }

    /// Whether a lookahead may request `key`, expected to take `bytes`: the pinned and loading bytes plus `bytes`
    /// stay within the budget. Pins `key` for the lookahead when it may.
    pub fn admit_ahead(&mut self, key: &str, bytes: usize) -> bool {
        if self.slots.contains_key(key) || self.loading.contains_key(key) {
            self.ahead.insert(key.to_owned());
            return true;
        }
        let pinned: usize = self
            .entries
            .iter()
            .flatten()
            .filter(|entry| self.pinned(entry))
            .map(|entry| entry.bytes)
            .sum();
        let loading: usize = self.loading.values().sum();
        if pinned + loading + bytes > self.budget {
            return false;
        }
        self.ahead.insert(key.to_owned());
        true
    }

    /// Records a request for `key`, expected to take `bytes`, until [`Residency::insert`] or
    /// [`Residency::failed`].
    pub fn request(&mut self, key: &str, bytes: usize) {
        self.loading.insert(key.to_owned(), bytes);
    }

    /// Records that `key`'s load failed.
    pub fn failed(&mut self, key: &str) {
        self.loading.remove(key);
    }

    /// Records `key` as resident on `frame` with its textures and their bytes.
    pub fn insert(&mut self, key: &str, bytes: usize, textures: Vec<TextureId>, frame: u64) {
        self.loading.remove(key);
        if let Some(&slot) = self.slots.get(key) {
            self.remove(slot, Some(frame));
        }
        let slot = self
            .entries
            .iter()
            .position(Option::is_none)
            .unwrap_or(self.entries.len());
        if slot == self.entries.len() {
            self.entries.push(None);
        }
        self.resident += bytes;
        for texture in &textures {
            let index = owner_index(*texture);
            if index >= self.owners.len() {
                self.owners.resize(index + 1, None);
            }
            self.owners[index] = Some(slot);
        }
        self.slots.insert(key.to_owned(), slot);
        self.entries[slot] = Some(Entry {
            key: key.to_owned(),
            bytes,
            textures,
            copies: Vec::new(),
            used: frame,
        });
    }

    /// Counts `bytes` for `texture`'s copy through `filter` with the key holding `texture`, once per pair. The draw
    /// that bakes a shown picture counts its copy this way; the next [`Residency::end_frame`] evicts unpinned keys
    /// to make room.
    pub fn copy(&mut self, texture: TextureId, filter: gfx::Filter, bytes: usize) {
        let Some(&Some(slot)) = self.owners.get(owner_index(texture)) else {
            return;
        };
        let Some(Some(entry)) = self.entries.get_mut(slot) else {
            return;
        };
        if entry.copies.contains(&(texture, filter)) {
            return;
        }
        entry.copies.push((texture, filter));
        entry.bytes += bytes;
        self.resident += bytes;
    }

    /// Whether `texture`'s copy through `filter`, taking `bytes`, may be baked ahead of the frame that draws it: the
    /// pinned and loading bytes plus `bytes` stay within the budget, so the copy pushes out no shown picture. Counts
    /// the copy when it may ([`Residency::copy`]).
    pub fn admit_copy(&mut self, texture: TextureId, filter: gfx::Filter, bytes: usize) -> bool {
        let Some(&Some(slot)) = self.owners.get(owner_index(texture)) else {
            return false;
        };
        if self.entries[slot]
            .as_ref()
            .is_some_and(|entry| entry.copies.contains(&(texture, filter)))
        {
            return true;
        }
        let pinned: usize = self
            .entries
            .iter()
            .flatten()
            .filter(|entry| self.pinned(entry))
            .map(|entry| entry.bytes)
            .sum();
        let loading: usize = self.loading.values().sum();
        if pinned + loading + bytes > self.budget {
            return false;
        }
        self.copy(texture, filter, bytes);
        true
    }

    /// Ends `frame`: keys holding a texture in `referenced` are marked used, and unpinned keys are evicted least
    /// recently used first until the resident bytes fit the budget. Returns the evicted keys.
    pub fn end_frame(
        &mut self,
        frame: u64,
        referenced: impl IntoIterator<Item = TextureId>,
    ) -> Vec<String> {
        let mut previous = None;
        for texture in referenced {
            let Some(&Some(slot)) = self.owners.get(owner_index(texture)) else {
                continue;
            };
            if previous == Some(slot) {
                continue;
            }
            previous = Some(slot);
            if let Some(Some(entry)) = self.entries.get_mut(slot) {
                entry.used = frame;
            }
        }
        for key in self.asked.iter().chain(&self.ahead) {
            if let Some(&slot) = self.slots.get(key)
                && let Some(Some(entry)) = self.entries.get_mut(slot)
            {
                entry.used = frame;
            }
        }
        self.asked.clear();
        self.last = Some(frame);
        let mut evicted = Vec::new();
        while self.resident > self.budget {
            let oldest = (0..self.entries.len())
                .filter_map(|slot| Some((slot, self.entries[slot].as_ref()?)))
                .filter(|(_, entry)| entry.used < frame)
                .min_by(|(_, a), (_, b)| (a.used, &a.key).cmp(&(b.used, &b.key)))
                .map(|(slot, _)| slot);
            let Some(slot) = oldest else {
                break;
            };
            if let Some(key) = self.remove(slot, None) {
                evicted.push(key);
            }
        }
        evicted
    }

    /// The retired textures the GPU no longer reads once it finished frame `completed`; the caller frees them.
    pub fn fenced(&mut self, completed: u64) -> Vec<TextureId> {
        let (free, keep) = std::mem::take(&mut self.retired)
            .into_iter()
            .partition(|(fence, _)| *fence <= completed);
        self.retired = keep;
        free.into_iter()
            .flat_map(|(_, textures): (u64, Vec<TextureId>)| textures)
            .collect()
    }

    /// Removes `slot`'s key and retires its textures, last drawable on frame `fence`, or on the last frame the key
    /// was used when `fence` is None. Returns the key.
    fn remove(&mut self, slot: usize, fence: Option<u64>) -> Option<String> {
        let entry = self.entries.get_mut(slot)?.take()?;
        self.slots.remove(&entry.key);
        self.resident -= entry.bytes;
        for texture in &entry.textures {
            if let Some(owner) = self.owners.get_mut(owner_index(*texture)) {
                *owner = None;
            }
        }
        let fence = fence.unwrap_or(entry.used);
        // The platform frees a picture's copies with the picture.
        self.retired.push((fence, entry.textures));
        Some(entry.key)
    }

    fn pinned(&self, entry: &Entry) -> bool {
        self.last == Some(entry.used)
            || self.asked.contains(&entry.key)
            || self.ahead.contains(&entry.key)
    }
}

fn owner_index(texture: TextureId) -> usize {
    usize::try_from(texture.0).unwrap_or(usize::MAX)
}
