//! Which pictures stay in texture memory.
//!
//! Past the budget, unpinned keys go first, the least recently used before the others. The GPU may still read a retired
//! texture until it has finished the last frame that drew it.
//!
//! An exact copy is a picture's uncompressed texels. It replaces the BC pack only while the picture is out of view, so
//! a picture never changes while the player looks at it.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use gfx::TextureId;

/// In the bytes the pictures take on the Vita, on the desktop too.
pub const PICTURE_BUDGET: usize = 192 << 20;
/// 70 BC3 tiles of 256x256, each with its 128x128 level 1.
pub const PICTURE_ESTIMATE: usize = 70 * 256 * 256 * 5 / 4;
pub const EXACT_PICTURES: bool = true;

enum Exact {
    None,
    /// The bytes reserved for the copy.
    Decoding(usize),
    Resident {
        /// The bytes of the copy and of `copies`.
        bytes: usize,
        textures: Vec<TextureId>,
        copies: Vec<(TextureId, gfx::Filter)>,
        shown: bool,
    },
}

impl Exact {
    const fn resident(&self) -> usize {
        match self {
            Self::None | Self::Decoding(_) => 0,
            Self::Resident { bytes, .. } => *bytes,
        }
    }

    const fn is_shown(&self) -> bool {
        matches!(self, Self::Resident { shown: true, .. })
    }

    const fn is_resident(&self) -> bool {
        matches!(self, Self::Resident { .. })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ExactViews {
    pub exact: usize,
    pub compressed: usize,
    /// Copies that were ready only once their picture was in view, so they waited.
    pub late: usize,
    pub swaps_in_view: usize,
}

struct Entry {
    key: String,
    bytes: usize,
    textures: Vec<TextureId>,
    copies: Vec<(TextureId, gfx::Filter)>,
    /// The last frame that could have drawn the textures.
    used: u64,
    exact: Exact,
    compressed: bool,
    /// [`Residency::frees`] as the exact decode started.
    tried: u64,
    refused: bool,
}

#[derive(Default)]
struct View {
    /// The slots drawn by the last frame that reached the screen.
    seen: BTreeSet<usize>,
    /// The slots in this frame's draw list.
    listed: BTreeSet<usize>,
    drawn: bool,
    /// Whether a load's black hides this frame.
    covered: bool,
}

pub struct Residency {
    budget: usize,
    /// A slot is reused once its key is evicted.
    entries: Vec<Option<Entry>>,
    slots: HashMap<String, usize>,
    /// A map, because ids are never reused and a table indexed by them would grow all run.
    owners: BTreeMap<TextureId, usize>,
    resident: usize,
    /// The bytes each key is expected to take.
    loading: BTreeMap<String, usize>,
    /// Nearest first.
    ahead: Vec<String>,
    asked: BTreeSet<String>,
    /// By the frame the GPU must finish before they are freed.
    retired: Vec<(u64, Vec<TextureId>)>,
    last: Option<u64>,
    skipping: bool,
    view: View,
    views: ExactViews,
    exact: bool,
    on_screen: Vec<usize>,
    asked_loading: usize,
    exact_dropped: Vec<String>,
    /// As `retired`, but the caller draws them until [`Residency::take_exact_dropped`].
    exact_swapped: Vec<(u64, Vec<TextureId>)>,
    /// Counts the releases of textures, so a refused copy is tried again only after one.
    frees: u64,
}

impl Residency {
    #[must_use]
    pub fn new(budget: usize) -> Self {
        Self {
            budget,
            entries: Vec::new(),
            slots: HashMap::new(),
            owners: BTreeMap::new(),
            resident: 0,
            loading: BTreeMap::new(),
            ahead: Vec::new(),
            asked: BTreeSet::new(),
            retired: Vec::new(),
            last: None,
            skipping: false,
            view: View::default(),
            views: ExactViews::default(),
            exact: EXACT_PICTURES,
            on_screen: Vec::new(),
            asked_loading: 0,
            exact_dropped: Vec::new(),
            exact_swapped: Vec::new(),
            frees: 0,
        }
    }

    #[must_use]
    pub const fn with_exact(mut self, exact: bool) -> Self {
        self.exact = exact;
        self
    }

    #[must_use]
    pub const fn exact(&self) -> bool {
        self.exact
    }

    #[must_use]
    pub const fn resident(&self) -> usize {
        self.resident
    }

    #[must_use]
    pub fn is_resident(&self, key: &str) -> bool {
        self.slots.contains_key(key)
    }

    pub fn ask(&mut self, key: &str) {
        self.asked.insert(key.to_owned());
    }

    pub fn begin_look_ahead(&mut self) {
        self.ahead.clear();
    }

    /// Pins `key` for the lookahead when it returns true.
    pub fn admit_ahead(&mut self, key: &str, bytes: usize) -> bool {
        if self.slots.contains_key(key) || self.loading.contains_key(key) {
            self.pin_ahead(key);
            return true;
        }
        let loading: usize = self.loading.values().sum();
        if self.kept() + loading + bytes > self.budget {
            return false;
        }
        self.pin_ahead(key);
        true
    }

    fn pin_ahead(&mut self, key: &str) {
        if !self.ahead.iter().any(|ahead| ahead == key) {
            self.ahead.push(key.to_owned());
        }
    }

    pub fn request(&mut self, key: &str, bytes: usize) {
        self.loading.insert(key.to_owned(), bytes);
    }

    pub fn failed(&mut self, key: &str) {
        self.loading.remove(key);
    }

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
            self.owners.insert(*texture, slot);
        }
        self.slots.insert(key.to_owned(), slot);
        self.entries[slot] = Some(Entry {
            key: key.to_owned(),
            bytes,
            textures,
            copies: Vec::new(),
            used: frame,
            exact: Exact::None,
            compressed: false,
            tried: 0,
            refused: false,
        });
    }

    pub fn copy(&mut self, texture: TextureId, filter: gfx::Filter, bytes: usize) {
        let Some(&slot) = self.owners.get(&texture) else {
            return;
        };
        let Some(Some(entry)) = self.entries.get_mut(slot) else {
            return;
        };
        let (copies, total) = match &mut entry.exact {
            Exact::Resident {
                bytes,
                copies,
                shown: true,
                ..
            } => (copies, bytes),
            _ => (&mut entry.copies, &mut entry.bytes),
        };
        if copies.contains(&(texture, filter)) {
            return;
        }
        copies.push((texture, filter));
        *total += bytes;
        self.resident += bytes;
    }

    /// Counts the copy when it returns true. The bake reads the picture as the last ended frame is drawn, so that
    /// frame counts as one that drew it.
    pub fn admit_copy(&mut self, texture: TextureId, filter: gfx::Filter, bytes: usize) -> bool {
        let Some(&slot) = self.owners.get(&texture) else {
            return false;
        };
        let counted = self.entries[slot].as_ref().is_some_and(|entry| {
            let copies = match &entry.exact {
                Exact::Resident {
                    copies,
                    shown: true,
                    ..
                } => copies,
                _ => &entry.copies,
            };
            copies.contains(&(texture, filter))
        });
        let loading: usize = self.loading.values().sum();
        if !counted && self.kept() + loading + bytes > self.budget {
            return false;
        }
        self.copy(texture, filter, bytes);
        if let (Some(last), Some(entry)) = (self.last, self.entries[slot].as_mut()) {
            entry.used = entry.used.max(last);
        }
        true
    }

    /// Skipping changes pictures faster than they decode, so it cancels every exact decode.
    pub fn set_skipping(&mut self, skipping: bool) {
        self.skipping = skipping;
        if !skipping {
            return;
        }
        for entry in self.entries.iter_mut().flatten() {
            if matches!(entry.exact, Exact::Decoding(_)) {
                entry.exact = Exact::None;
                self.exact_dropped.push(entry.key.clone());
            }
        }
    }

    pub fn compressed(&mut self, key: &str) {
        if let Some(&slot) = self.slots.get(key)
            && let Some(entry) = self.entries[slot].as_mut()
        {
            entry.compressed = true;
        }
    }

    /// Call it after [`Residency::end_frame`]. `covered`: a load's black hides the whole frame.
    pub fn view(&mut self, list: impl IntoIterator<Item = TextureId>, drawn: bool, covered: bool) {
        let listed = std::mem::take(&mut self.view.listed);
        if self.view.drawn {
            self.view.seen = listed;
        }
        self.view.drawn = drawn;
        self.view.covered = drawn && covered;
        if self.view.covered {
            self.view.seen.clear();
            return;
        }
        self.view.listed = list
            .into_iter()
            .filter_map(|texture| self.owners.get(&texture).copied())
            .collect();
        if !drawn {
            return;
        }
        for slot in self.view.listed.difference(&self.view.seen) {
            if let Some(entry) = self.entries[*slot]
                .as_ref()
                .filter(|entry| entry.compressed)
            {
                if entry.exact.is_shown() {
                    self.views.exact += 1;
                } else {
                    self.views.compressed += 1;
                }
            }
        }
    }

    fn in_view(&self, slot: usize) -> bool {
        self.view.listed.contains(&slot) || (!self.view.drawn && self.view.seen.contains(&slot))
    }

    pub fn exact_to_show(
        &mut self,
        mut ready: impl FnMut(&str, &[TextureId]) -> bool,
    ) -> Vec<(String, Vec<TextureId>)> {
        let mut going_in = Vec::new();
        for slot in 0..self.entries.len() {
            if self.in_view(slot) {
                continue;
            }
            let Some(entry) = &mut self.entries[slot] else {
                continue;
            };
            if let Exact::Resident {
                textures, shown, ..
            } = &mut entry.exact
                && !*shown
                && ready(&entry.key, textures)
            {
                *shown = true;
                going_in.push((entry.key.clone(), textures.clone()));
            }
        }
        going_in
    }

    /// Returns whether the player saw the swap.
    pub fn swapped(&mut self, key: &str) -> bool {
        let seen = self.slots.get(key).is_some_and(|&slot| self.in_view(slot));
        self.views.swaps_in_view += usize::from(seen);
        seen
    }

    #[must_use]
    pub const fn views(&self) -> ExactViews {
        self.views
    }

    /// In the order to decode them: those a load's black hides, the largest first, then the lookahead's, nearest
    /// first.
    #[must_use]
    pub fn exact_wanted(&self) -> Vec<&str> {
        let mut wanted: Vec<(usize, &Entry)> = (0..self.entries.len())
            .filter_map(|slot| {
                let entry = self.entries[slot].as_ref()?;
                Some((self.exact_turn(slot, entry)?, entry))
            })
            .collect();
        wanted.sort_by_key(|(turn, entry)| (*turn, std::cmp::Reverse(entry.bytes), &entry.key));
        wanted
            .into_iter()
            .map(|(_, entry)| entry.key.as_str())
            .collect()
    }

    /// 0 under a load's black, then the place in the lookahead from 1.
    fn exact_turn(&self, slot: usize, entry: &Entry) -> Option<usize> {
        if !self.exact || self.skipping || !matches!(entry.exact, Exact::None) {
            return None;
        }
        if self.view.covered && self.is_on_screen(slot, entry) {
            return Some(0);
        }
        self.ahead_at(entry)
    }

    fn ahead_at(&self, entry: &Entry) -> Option<usize> {
        self.ahead
            .iter()
            .position(|key| *key == entry.key)
            .map(|at| at + 1)
    }

    #[must_use]
    pub fn exact_missing_on_screen(&self) -> Vec<&str> {
        if !self.exact || self.skipping {
            return Vec::new();
        }
        self.entries
            .iter()
            .enumerate()
            .filter(|(slot, entry)| {
                entry
                    .as_ref()
                    .is_some_and(|entry| self.asked.contains(&entry.key))
                    || self.on_screen.contains(slot)
            })
            .filter_map(|(_, entry)| entry.as_ref())
            .filter(|entry| !entry.exact.is_shown())
            .map(|entry| entry.key.as_str())
            .collect()
    }

    /// Call it before [`Residency::admit_exact`]. It evicts nothing for a copy too large to fit beside what must stay,
    /// or while evicted memory is still on its way back.
    pub fn make_exact_room(&mut self, key: &str, bytes: usize) -> Vec<String> {
        let Some((turn, entry)) = self.wants_exact(key) else {
            return Vec::new();
        };
        let target = if self.awaits_memory(entry) {
            if !self.retired.is_empty() {
                return Vec::new();
            }
            self.resident.saturating_sub(bytes)
        } else {
            let taken = self.promised() + bytes;
            let (keys, copies) = self.staying(turn);
            if keys + copies + taken > self.budget
                || copies + self.decoding() + bytes > self.exact_most()
            {
                return Vec::new();
            }
            self.budget - taken
        };
        let evicted = self.evict_unpinned_to(target);
        self.drop_spare_exact(turn, |residency| residency.resident > target);
        self.drop_spare_exact(turn, |residency| {
            residency.exact_bytes() + bytes > residency.exact_most()
        });
        evicted
    }

    /// No copy in view makes room for a load, so half the budget stays free of copies.
    const fn exact_most(&self) -> usize {
        self.budget / 2
    }

    fn exact_bytes(&self) -> usize {
        let held = self.entries.iter().flatten();
        held.map(|entry| entry.exact.resident()).sum::<usize>() + self.decoding()
    }

    /// The bytes of the pinned keys, and of the exact copies in view or due before `turn`.
    fn staying(&self, turn: usize) -> (usize, usize) {
        let mut bytes = (0, 0);
        for (slot, entry) in self.entries.iter().enumerate() {
            let Some(entry) = entry.as_ref().filter(|entry| self.pinned(entry)) else {
                continue;
            };
            bytes.0 += entry.bytes;
            if self.shows_exact(slot, entry) || self.ahead_at(entry).is_some_and(|at| at < turn) {
                bytes.1 += entry.exact.resident();
            }
        }
        bytes
    }

    fn shows_exact(&self, slot: usize, entry: &Entry) -> bool {
        entry.exact.is_shown() && (self.is_on_screen(slot, entry) || self.in_view(slot))
    }

    fn drop_spare_exact(&mut self, turn: usize, over: impl Fn(&Self) -> bool) {
        while over(self) {
            let spare =
                |slot, entry: &Entry| entry.exact.is_resident() && !self.shows_exact(slot, entry);
            let undrawn = self.oldest(|slot, entry| spare(slot, entry) && !self.pinned(entry));
            let waiting =
                || self.oldest(|slot, entry| spare(slot, entry) && self.ahead_at(entry).is_none());
            let ahead = || {
                (0..self.entries.len())
                    .filter_map(|slot| {
                        let entry = self.entries[slot].as_ref()?;
                        let at = self.ahead_at(entry).filter(|&at| at > turn)?;
                        spare(slot, entry).then_some((at, slot))
                    })
                    .max()
                    .map(|(_, slot)| slot)
            };
            let Some(slot) = undrawn.or_else(waiting).or_else(ahead) else {
                break;
            };
            self.drop_exact(slot);
        }
    }

    /// Reserves `bytes` when it returns true.
    pub fn admit_exact(&mut self, key: &str, bytes: usize) -> bool {
        let Some((_, entry)) = self.wants_exact(key) else {
            return false;
        };
        if self.awaits_memory(entry)
            || self.resident + self.promised() + bytes > self.budget
            || self.exact_bytes() + bytes > self.exact_most()
        {
            return false;
        }
        if let Some(&slot) = self.slots.get(key)
            && let Some(entry) = self.entries[slot].as_mut()
        {
            entry.exact = Exact::Decoding(bytes);
            entry.tried = self.frees;
            entry.refused = false;
        }
        true
    }

    pub fn exact_refused(&mut self, key: &str) {
        let Some(&slot) = self.slots.get(key) else {
            return;
        };
        if let Some(entry) = self.entries[slot].as_mut()
            && matches!(entry.exact, Exact::Decoding(_))
        {
            entry.exact = Exact::None;
            entry.refused = true;
        }
    }

    fn wants_exact(&self, key: &str) -> Option<(usize, &Entry)> {
        let slot = *self.slots.get(key)?;
        let entry = self.entries[slot].as_ref()?;
        Some((self.exact_turn(slot, entry)?, entry))
    }

    const fn awaits_memory(&self, entry: &Entry) -> bool {
        entry.refused && entry.tried == self.frees
    }

    fn promised(&self) -> usize {
        self.loading.values().sum::<usize>() + self.decoding()
    }

    fn decoding(&self) -> usize {
        let decoding = self
            .entries
            .iter()
            .flatten()
            .map(|entry| match entry.exact {
                Exact::Decoding(bytes) => bytes,
                Exact::None | Exact::Resident { .. } => 0,
            });
        decoding.sum()
    }

    /// False when the key no longer waits for the copy or its room is gone: the caller then frees `textures`.
    pub fn exact_ready(&mut self, key: &str, textures: Vec<TextureId>) -> bool {
        let Some(&slot) = self.slots.get(key) else {
            return false;
        };
        let stays = self.kept();
        let Some(entry) = self.entries[slot].as_mut() else {
            return false;
        };
        let Exact::Decoding(bytes) = entry.exact else {
            return false;
        };
        if stays + bytes > self.budget {
            entry.exact = Exact::None;
            return false;
        }
        entry.exact = Exact::Resident {
            bytes,
            textures,
            copies: Vec::new(),
            shown: false,
        };
        self.resident += bytes;
        self.views.late += usize::from(self.in_view(slot));
        true
    }

    pub fn exact_failed(&mut self, key: &str) {
        let Some(&slot) = self.slots.get(key) else {
            return;
        };
        if let Some(entry) = self.entries[slot].as_mut()
            && matches!(entry.exact, Exact::Decoding(_))
        {
            entry.exact = Exact::None;
        }
    }

    #[must_use]
    pub fn on_screen(&self, key: &str) -> bool {
        self.slots
            .get(key)
            .is_some_and(|slot| self.on_screen.contains(slot))
    }

    #[must_use]
    pub fn is_exact(&self, key: &str) -> bool {
        self.slots.get(key).is_some_and(|&slot| {
            self.entries[slot]
                .as_ref()
                .is_some_and(|entry| matches!(entry.exact, Exact::Resident { .. }))
        })
    }

    /// The caller stops their decodes and draws the BC packs again. [`Residency::fenced`] frees the exact textures
    /// only after this call.
    pub fn take_exact_dropped(&mut self) -> Vec<String> {
        self.retired.append(&mut self.exact_swapped);
        std::mem::take(&mut self.exact_dropped)
    }

    /// Returns the evicted keys. `frame` must never go back, unlike [`crate::Engine::frame`] when an older save loads.
    pub fn end_frame(
        &mut self,
        frame: u64,
        referenced: impl IntoIterator<Item = TextureId>,
    ) -> Vec<String> {
        let mut previous = None;
        self.on_screen.clear();
        for texture in referenced {
            let Some(&slot) = self.owners.get(&texture) else {
                continue;
            };
            if previous == Some(slot) {
                continue;
            }
            previous = Some(slot);
            if let Some(Some(entry)) = self.entries.get_mut(slot) {
                entry.used = frame;
                self.on_screen.push(slot);
            }
        }
        for key in self.asked.iter().chain(&self.ahead) {
            if let Some(&slot) = self.slots.get(key)
                && let Some(Some(entry)) = self.entries.get_mut(slot)
            {
                entry.used = frame;
                if self.asked.contains(key) {
                    self.on_screen.push(slot);
                }
            }
        }
        self.asked_loading = self
            .loading
            .iter()
            .filter(|(key, _)| self.asked.contains(*key))
            .map(|(_, bytes)| bytes)
            .sum();
        self.asked.clear();
        self.last = Some(frame);
        for entry in self.entries.iter_mut().flatten() {
            if entry.used < frame && matches!(entry.exact, Exact::Decoding(_)) {
                entry.exact = Exact::None;
                self.exact_dropped.push(entry.key.clone());
            }
        }
        // Room for a load is made as it is asked for, not once its bytes are in.
        let loading: usize = self.loading.values().sum();
        let mut evicted = self.evict_undrawn_to(self.budget.saturating_sub(loading));
        let screen = self.budget.saturating_sub(self.asked_loading);
        evicted.extend(self.evict_ahead_to(screen));
        evicted
    }

    /// For a load or a filtered copy the platform found no memory for, whatever the budget.
    pub fn make_room(&mut self, bytes: usize) -> Vec<String> {
        let target = self.resident.saturating_sub(bytes);
        let mut evicted = self.evict_undrawn_to(target);
        evicted.extend(self.evict_ahead_to(target));
        evicted
    }

    fn evict_undrawn_to(&mut self, target: usize) -> Vec<String> {
        while self.resident > target {
            let Some(slot) = self.oldest(|slot, entry| {
                entry.exact.is_resident() && !self.pinned(entry) && !self.shows_exact(slot, entry)
            }) else {
                break;
            };
            self.drop_exact(slot);
        }
        let evicted = self.evict_unpinned_to(target);
        self.drop_spare_exact(0, |residency| residency.resident > target);
        evicted
    }

    fn evict_unpinned_to(&mut self, target: usize) -> Vec<String> {
        let mut evicted = Vec::new();
        while self.resident > target {
            let Some(slot) = self.oldest(|_, entry| entry.bytes > 0 && !self.pinned(entry)) else {
                break;
            };
            evicted.extend(self.remove(slot, None));
        }
        evicted
    }

    fn evict_ahead_to(&mut self, target: usize) -> Vec<String> {
        let mut evicted = Vec::new();
        while self.resident > target {
            let Some(slot) = self.furthest_ahead(|entry| entry.bytes > 0) else {
                break;
            };
            evicted.extend(self.remove(slot, None));
        }
        evicted
    }

    fn furthest_ahead(&self, among: impl Fn(&Entry) -> bool) -> Option<usize> {
        self.ahead.iter().rev().find_map(|key| {
            let slot = *self.slots.get(key)?;
            let entry = self.entries[slot].as_ref()?;
            (!self.is_on_screen(slot, entry) && among(entry)).then_some(slot)
        })
    }

    fn oldest(&self, among: impl Fn(usize, &Entry) -> bool) -> Option<usize> {
        self.entries
            .iter()
            .enumerate()
            .filter_map(|(slot, entry)| Some((slot, entry.as_ref()?)))
            .filter(|&(slot, entry)| among(slot, entry))
            .min_by(|(_, a), (_, b)| (a.used, &a.key).cmp(&(b.used, &b.key)))
            .map(|(slot, _)| slot)
    }

    pub fn fenced(&mut self, completed: u64) -> Vec<TextureId> {
        let (free, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut self.retired)
            .into_iter()
            .partition(|(fence, _)| *fence <= completed);
        self.retired = keep;
        self.frees += u64::from(!free.is_empty());
        free.into_iter()
            .flat_map(|(_, textures): (u64, Vec<TextureId>)| textures)
            .collect()
    }

    fn drop_exact(&mut self, slot: usize) {
        let Some(Some(entry)) = self.entries.get_mut(slot) else {
            return;
        };
        if let Exact::Resident {
            bytes, textures, ..
        } = std::mem::replace(&mut entry.exact, Exact::None)
        {
            self.resident -= bytes;
            self.exact_swapped.push((entry.used, textures));
            self.exact_dropped.push(entry.key.clone());
        }
    }

    /// Returns false when the last ended frame drew or asked for `key`.
    pub fn forget(&mut self, key: &str) -> bool {
        let unused = self.slots.get(key).copied().filter(|&slot| {
            self.entries[slot]
                .as_ref()
                .is_some_and(|entry| self.last.is_some_and(|last| entry.used < last))
        });
        unused.is_some_and(|slot| self.remove(slot, None).is_some())
    }

    /// `fence` is the last frame that could draw the textures, by default the last that used the key.
    fn remove(&mut self, slot: usize, fence: Option<u64>) -> Option<String> {
        let entry = self.entries.get_mut(slot)?.take()?;
        self.on_screen.retain(|&shown| shown != slot);
        self.view.seen.remove(&slot);
        self.view.listed.remove(&slot);
        self.slots.remove(&entry.key);
        self.resident -= entry.bytes;
        for texture in &entry.textures {
            self.owners.remove(texture);
        }
        let fence = fence.unwrap_or(entry.used);
        match entry.exact {
            Exact::None => {}
            Exact::Decoding(_) => self.exact_dropped.push(entry.key.clone()),
            Exact::Resident {
                bytes, textures, ..
            } => {
                self.resident -= bytes;
                self.retired.push((fence, textures));
                self.exact_dropped.push(entry.key.clone());
            }
        }
        // The platform frees a picture's copies with the picture.
        self.retired.push((fence, entry.textures));
        Some(entry.key)
    }

    fn kept(&self) -> usize {
        self.entries
            .iter()
            .enumerate()
            .filter_map(|(slot, entry)| Some((slot, entry.as_ref()?)))
            .filter(|(_, entry)| self.pinned(entry))
            .map(|(slot, entry)| {
                let shown = self.shows_exact(slot, entry);
                entry.bytes + if shown { entry.exact.resident() } else { 0 }
            })
            .sum()
    }

    fn is_on_screen(&self, slot: usize, entry: &Entry) -> bool {
        self.on_screen.contains(&slot) || self.asked.contains(&entry.key)
    }

    fn pinned(&self, entry: &Entry) -> bool {
        self.last == Some(entry.used)
            || self.asked.contains(&entry.key)
            || self.ahead.contains(&entry.key)
    }
}
