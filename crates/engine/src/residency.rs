//! Which loaded pictures stay resident (architecture §2.2, §3.4).
//!
//! Each loaded key holds its textures and their bytes in the Vita's texture memory. A key is pinned while the engine's layers reference one of its textures, while the
//! frame asked for it, or while the last lookahead named it. Past the byte budget, unpinned keys go least recently
//! used first. Their textures are retired, not freed: the platform frees them once the GPU finished the last frame
//! that could have drawn them.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use gfx::TextureId;

/// The bytes of main memory the Vita gives picture textures. Desktop runs hold the same budget, in Vita bytes.
pub const PICTURE_BUDGET: usize = 192 << 20;
/// The bytes a picture is expected to take before its size is known: a 70-tile picture of 256x256 BC3 tiles.
pub const PICTURE_ESTIMATE: usize = 70 * 256 * 256;

struct Entry {
    bytes: usize,
    textures: Vec<TextureId>,
    /// The last frame the key was pinned on, so the last frame that could have drawn its textures.
    used: u64,
}

pub struct Residency {
    budget: usize,
    entries: BTreeMap<String, Entry>,
    /// The key each resident texture belongs to, so a frame marks only the keys its textures name.
    owners: HashMap<TextureId, String>,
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
            entries: BTreeMap::new(),
            owners: HashMap::new(),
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
        self.entries.contains_key(key)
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
        if self.entries.contains_key(key) || self.loading.contains_key(key) {
            self.ahead.insert(key.to_owned());
            return true;
        }
        let pinned: usize = self
            .entries
            .iter()
            .filter(|(key, entry)| self.pinned(key, entry))
            .map(|(_, entry)| entry.bytes)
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
        if let Some(old) = self.entries.remove(key) {
            self.resident -= old.bytes;
            self.retire(frame, old.textures);
        }
        self.resident += bytes;
        for texture in &textures {
            self.owners.insert(*texture, key.to_owned());
        }
        self.entries.insert(
            key.to_owned(),
            Entry {
                bytes,
                textures,
                used: frame,
            },
        );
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
            let Some(key) = self.owners.get(&texture) else {
                continue;
            };
            if previous == Some(key) {
                continue;
            }
            previous = Some(key);
            if let Some(entry) = self.entries.get_mut(key) {
                entry.used = frame;
            }
        }
        for key in self.asked.iter().chain(&self.ahead) {
            if let Some(entry) = self.entries.get_mut(key) {
                entry.used = frame;
            }
        }
        self.asked.clear();
        self.last = Some(frame);
        let mut evicted = Vec::new();
        while self.resident > self.budget {
            let oldest = self
                .entries
                .iter()
                .filter(|(_, entry)| entry.used < frame)
                .min_by_key(|(_, entry)| entry.used)
                .map(|(key, _)| key.clone());
            let Some(key) = oldest else {
                break;
            };
            if let Some(entry) = self.entries.remove(&key) {
                self.resident -= entry.bytes;
                self.retire(entry.used, entry.textures);
            }
            evicted.push(key);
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

    /// Retires `textures`, last drawable on frame `fence`.
    fn retire(&mut self, fence: u64, textures: Vec<TextureId>) {
        for texture in &textures {
            self.owners.remove(texture);
        }
        self.retired.push((fence, textures));
    }

    fn pinned(&self, key: &str, entry: &Entry) -> bool {
        self.last == Some(entry.used) || self.asked.contains(key) || self.ahead.contains(key)
    }
}
