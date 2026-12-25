//! Which loaded pictures stay resident (architecture §2.2, §3.4).
//!
//! Each loaded key holds its textures and their bytes in the Vita's texture memory. A key is pinned while the engine's layers reference one of its textures, while the
//! frame asked for it, or while the last lookahead named it. Past the byte budget, unpinned keys go least recently
//! used first. Their textures are retired, not freed: the platform frees them once the GPU finished the last frame
//! that could have drawn them. A filtered picture's baked copy counts with the key holding the picture, and goes with it.
//!
//! A resident key may also hold its exact copy: the PC's uncompressed texels, decoded in the background from the DZI's
//! own tiles to replace the BC pack shown at the change. Only keys on screen or named by the lookahead get one. A copy for a
//! key on screen takes the room of what nobody draws ([`Residency::make_exact_room`]). Skipping, or the key leaving the
//! screen and the lookahead, cancels its decode.
//!
//! What the budget evicts, in order: the exact copies of unpinned keys, unpinned keys, the lookahead's exact copies, the
//! lookahead's keys, and last the exact copies on screen, as the player sees such a picture turn back to its BC pack. The
//! last two go for what the screen itself needs, never for a lookahead's load.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use gfx::TextureId;

/// The bytes of main memory the Vita gives picture textures. Desktop runs hold the same budget, in Vita bytes.
pub const PICTURE_BUDGET: usize = 192 << 20;
/// The bytes a picture is expected to take before its size is known: a 70-tile picture of 256x256 BC3 tiles, each
/// with its 128x128 level 1 (5/4 of level 0).
pub const PICTURE_ESTIMATE: usize = 70 * 256 * 256 * 5 / 4;
/// Whether pictures get their exact copies. Off, every picture stays the BC pack it loaded as.
pub const EXACT_PICTURES: bool = true;

/// A key's exact copy.
enum Exact {
    None,
    /// Decoding in the background; the bytes it will take are reserved.
    Decoding(usize),
    Resident {
        bytes: usize,
        textures: Vec<TextureId>,
    },
}

impl Exact {
    /// The bytes of a copy held.
    const fn resident(&self) -> usize {
        match self {
            Self::None | Self::Decoding(_) => 0,
            Self::Resident { bytes, .. } => *bytes,
        }
    }
}

/// What an evicted picture or exact copy leaves to free.
struct Retired {
    /// The last frame that could have drawn it.
    fence: u64,
    bytes: usize,
    textures: Vec<TextureId>,
}

struct Entry {
    key: String,
    bytes: usize,
    textures: Vec<TextureId>,
    /// The baked copies counted in `bytes`, by picture and filter.
    copies: Vec<(TextureId, gfx::Filter)>,
    /// The last frame the key was pinned on, so the last frame that could have drawn its textures.
    used: u64,
    exact: Exact,
    /// [`Residency::frees`] as the exact decode started, and whether the platform then had no memory for the copy.
    tried: u64,
    refused: bool,
}

pub struct Residency {
    budget: usize,
    /// Resident keys by slot; a slot is reused once its key is evicted.
    entries: Vec<Option<Entry>>,
    slots: HashMap<String, usize>,
    /// The slot owning each resident texture, so a frame marks only the keys its textures name without hashing. Ids are
    /// never reused, so a table indexed by them would grow all run.
    owners: BTreeMap<TextureId, usize>,
    resident: usize,
    /// Keys requested and not inserted yet, with the bytes each is expected to take.
    loading: BTreeMap<String, usize>,
    /// Keys the last lookahead named, nearest first.
    ahead: Vec<String>,
    /// Keys asked for in the current frame.
    asked: BTreeSet<String>,
    /// Retired textures with the frame the GPU must have finished before they are freed.
    retired: Vec<Retired>,
    /// The last frame [`Residency::end_frame`] ended; keys used on it are still referenced.
    last: Option<u64>,
    skipping: bool,
    /// Whether keys get exact copies: [`EXACT_PICTURES`] unless [`Residency::with_exact`] says otherwise.
    exact: bool,
    /// The slots the last frame drew or asked for, so on screen now.
    on_screen: Vec<usize>,
    /// The bytes on their way for the keys the last frame asked for: the screen's own loads, not the lookahead's.
    asked_loading: usize,
    /// Keys whose exact decode was cancelled or whose exact copy was evicted, since the last
    /// [`Residency::take_exact_dropped`].
    exact_dropped: Vec<String>,
    /// The evicted exact copies' textures the caller still draws under their pictures' ids, as in `retired`.
    exact_swapped: Vec<Retired>,
    /// Counts the times retired textures were handed out to free, so a refused copy is tried again only after one.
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
            exact: EXACT_PICTURES,
            on_screen: Vec::new(),
            asked_loading: 0,
            exact_dropped: Vec::new(),
            exact_swapped: Vec::new(),
            frees: 0,
        }
    }

    /// This residency with exact copies turned on or off, whatever [`EXACT_PICTURES`] says.
    #[must_use]
    pub const fn with_exact(mut self, exact: bool) -> Self {
        self.exact = exact;
        self
    }

    /// Whether keys get exact copies ([`EXACT_PICTURES`], [`Residency::with_exact`]).
    #[must_use]
    pub const fn exact(&self) -> bool {
        self.exact
    }

    /// The most bytes the resident and loading keys take.
    #[must_use]
    pub const fn budget(&self) -> usize {
        self.budget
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

    /// Whether a lookahead may request `key`, expected to take `bytes`: the pinned and loading bytes, the exact
    /// copies on screen and `bytes` stay within the budget. Pins `key` for the lookahead when it may.
    pub fn admit_ahead(&mut self, key: &str, bytes: usize) -> bool {
        if self.slots.contains_key(key) || self.loading.contains_key(key) {
            self.pin_ahead(key);
            return true;
        }
        let loading = self.loading();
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
            tried: 0,
            refused: false,
        });
    }

    /// Counts `bytes` for `texture`'s copy through `filter` with the key holding `texture`, once per pair. The draw
    /// that bakes a shown picture counts its copy this way; the next [`Residency::end_frame`] evicts unpinned keys
    /// to make room.
    pub fn copy(&mut self, texture: TextureId, filter: gfx::Filter, bytes: usize) {
        let Some(&slot) = self.owners.get(&texture) else {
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
    /// pinned and loading bytes, the exact copies on screen and `bytes` stay within the budget, so the copy pushes out
    /// nothing shown. Counts the copy when it may ([`Residency::copy`]), and the last ended frame as one that drew the
    /// picture: the bake reads it as that frame is drawn, even when the lookahead that queued the bake has let it go.
    pub fn admit_copy(&mut self, texture: TextureId, filter: gfx::Filter, bytes: usize) -> bool {
        let Some(&slot) = self.owners.get(&texture) else {
            return false;
        };
        let counted = self.entries[slot]
            .as_ref()
            .is_some_and(|entry| entry.copies.contains(&(texture, filter)));
        let loading = self.loading();
        if !counted && self.kept() + loading + bytes > self.budget {
            return false;
        }
        self.copy(texture, filter, bytes);
        if let (Some(last), Some(entry)) = (self.last, self.entries[slot].as_mut()) {
            entry.used = entry.used.max(last);
        }
        true
    }

    /// Starts or stops skipping. Skipping cancels every exact decode and starts none: pictures change faster than
    /// they decode.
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

    /// The keys that want an exact copy, in the order to decode them: keys on screen, the larger picture first, then
    /// keys only the lookahead names, nearest first, so the next change's picture is not left behind a later one. None while skipping or with exact copies off ([`EXACT_PICTURES`]).
    #[must_use]
    pub fn exact_wanted(&self) -> Vec<&str> {
        if !self.exact || self.skipping {
            return Vec::new();
        }
        let mut wanted: Vec<(Option<usize>, &Entry)> = (0..self.entries.len())
            .filter_map(|slot| {
                let entry = self.entries[slot].as_ref()?;
                let only_ahead = (!self.on_screen.contains(&slot)
                    && !self.asked.contains(&entry.key))
                .then(|| self.ahead.iter().position(|key| *key == entry.key))
                .flatten();
                (matches!(entry.exact, Exact::None) && self.pinned(entry))
                    .then_some((only_ahead, entry))
            })
            .collect();
        wanted.sort_by(|(a_ahead, a), (b_ahead, b)| {
            (a_ahead, std::cmp::Reverse(a.bytes), &a.key).cmp(&(
                b_ahead,
                std::cmp::Reverse(b.bytes),
                &b.key,
            ))
        });
        wanted
            .into_iter()
            .map(|(_, entry)| entry.key.as_str())
            .collect()
    }

    /// The keys on screen or asked for this frame still without their exact copy, waiting or decoding: a picture a
    /// load restores is asked before any frame draws it. None while skipping or with exact copies off
    /// ([`EXACT_PICTURES`]).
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
            .filter(|entry| !matches!(entry.exact, Exact::Resident { .. }))
            .map(|entry| entry.key.as_str())
            .collect()
    }

    /// Makes room for the exact copy of `key`, taking `bytes`, when the key is on screen: evicts the unpinned keys,
    /// longest undrawn first, then the lookahead's exact copies, until the copy fits the budget, or `bytes` of them after
    /// the platform refused it memory. Call it before [`Residency::admit_exact`]. Returns the evicted keys.
    ///
    /// A key only the lookahead names evicts nothing, and neither does a copy too large to fit beside the pinned keys, nor
    /// a refused one while evicted memory is still on its way back. A pinned key never goes, so the copy cannot evict what
    /// a load brings in for it: a still page's evictions end with its last undrawn picture.
    pub fn make_exact_room(&mut self, key: &str, bytes: usize) -> Vec<String> {
        let Some((slot, entry)) = self.wants_exact(key) else {
            return Vec::new();
        };
        if !self.is_on_screen(slot, entry) {
            return Vec::new();
        }
        let target = if self.awaits_memory(entry) {
            if !self.retired.is_empty() {
                return Vec::new();
            }
            self.resident.saturating_sub(bytes)
        } else {
            let taken = self.promised() + bytes;
            if self.kept() + taken > self.budget {
                return Vec::new();
            }
            self.budget - taken
        };
        let evicted = self.evict_unpinned_to(target);
        self.drop_exact_ahead_to(target);
        evicted
    }

    /// Whether `key`'s exact copy, taking `bytes`, may start decoding: the key wants one ([`Residency::exact_wanted`]),
    /// everything resident, loading or decoding plus `bytes` stay within the budget, and memory came back since the
    /// platform last refused the copy. Reserves `bytes` when it may.
    pub fn admit_exact(&mut self, key: &str, bytes: usize) -> bool {
        let Some((slot, entry)) = self.wants_exact(key) else {
            return false;
        };
        if self.awaits_memory(entry) || self.resident + self.promised() + bytes > self.budget {
            return false;
        }
        if let Some(entry) = self.entries[slot].as_mut() {
            entry.exact = Exact::Decoding(bytes);
            entry.tried = self.frees;
            entry.refused = false;
        }
        true
    }

    /// Records that the platform had no memory for `key`'s exact copy. The key goes on wanting one:
    /// [`Residency::make_exact_room`] evicts for it, and [`Residency::admit_exact`] lets it start again once memory came
    /// back.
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

    /// `key`'s slot and entry, when it is pinned and has no exact copy, held or decoding.
    fn wants_exact(&self, key: &str) -> Option<(usize, &Entry)> {
        if !self.exact || self.skipping {
            return None;
        }
        let slot = *self.slots.get(key)?;
        let entry = self.entries[slot].as_ref()?;
        (matches!(entry.exact, Exact::None) && self.pinned(entry)).then_some((slot, entry))
    }

    /// Whether `entry`'s copy was refused memory and none came back since it was tried.
    const fn awaits_memory(&self, entry: &Entry) -> bool {
        entry.refused && entry.tried == self.frees
    }

    /// The bytes that loads and exact decodes on their way will take.
    fn promised(&self) -> usize {
        let decoding = self
            .entries
            .iter()
            .flatten()
            .map(|entry| match entry.exact {
                Exact::Decoding(bytes) => bytes,
                Exact::None | Exact::Resident { .. } => 0,
            });
        self.loading() + decoding.sum::<usize>()
    }

    /// Records `key`'s exact copy as decoded and uploaded in `textures`, taking the bytes [`Residency::admit_exact`]
    /// reserved. False when the key no longer waits for it (cancelled, evicted) or loads took its room meanwhile: the caller
    /// frees `textures`, which no frame drew. A copy on screen loses its room only to what else the screen shows: for it,
    /// the next [`Residency::end_frame`] evicts what the lookahead loaded.
    pub fn exact_ready(&mut self, key: &str, textures: Vec<TextureId>) -> bool {
        let Some(&slot) = self.slots.get(key) else {
            return false;
        };
        let on_screen = self.entries[slot]
            .as_ref()
            .is_some_and(|entry| self.is_on_screen(slot, entry));
        let stays = if on_screen {
            self.screen_bytes()
        } else {
            self.resident
        };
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
        entry.exact = Exact::Resident { bytes, textures };
        self.resident += bytes;
        true
    }

    /// Records `key`'s exact decode as failed: its reserved bytes are free again, and the caller asks for no copy of it
    /// again.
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

    /// Whether the last ended frame drew or asked for `key`.
    #[must_use]
    pub fn on_screen(&self, key: &str) -> bool {
        self.slots
            .get(key)
            .is_some_and(|slot| self.on_screen.contains(slot))
    }

    /// Whether `key` holds its exact copy.
    #[must_use]
    pub fn is_exact(&self, key: &str) -> bool {
        self.slots.get(key).is_some_and(|&slot| {
            self.entries[slot]
                .as_ref()
                .is_some_and(|entry| matches!(entry.exact, Exact::Resident { .. }))
        })
    }

    /// The keys whose exact decode was cancelled (the caller stops it) or whose exact copy was evicted (the caller
    /// draws the BC pack again from the next frame; [`Residency::fenced`] frees the exact textures, never before this
    /// call: the caller swaps them out first).
    pub fn take_exact_dropped(&mut self) -> Vec<String> {
        self.retired.append(&mut self.exact_swapped);
        std::mem::take(&mut self.exact_dropped)
    }

    /// Ends `frame`: keys holding a texture in `referenced` are marked used, and what no frame draws is evicted
    /// until the resident and loading bytes fit the budget. What is on screen or asked for makes the lookahead's keys and
    /// then the exact copies on screen go too, when it does not fit without. Returns the evicted keys. `frame` is the
    /// caller's own count and never goes back, as [`crate::Engine::frame`] does when an older save loads.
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
        let loading = self.loading();
        let mut evicted = self.evict_undrawn_to(self.budget.saturating_sub(loading));
        let screen = self.budget.saturating_sub(self.asked_loading);
        evicted.extend(self.evict_ahead_to(screen));
        self.drop_exact_shown_to(screen);
        evicted
    }

    /// Evicts pictures of `bytes` in all, whatever the budget, for a load or a filtered copy the platform found no memory
    /// for, in the budget's order. The exact copies on screen stay when every load on its way is the lookahead's. A key
    /// on screen or asked for stays. Returns the evicted keys.
    pub fn make_room(&mut self, bytes: usize) -> Vec<String> {
        let target = self.resident.saturating_sub(bytes);
        let mut evicted = self.evict_undrawn_to(target);
        evicted.extend(self.evict_ahead_to(target));
        if self.loading.is_empty() || self.asked_loading > 0 {
            self.drop_exact_shown_to(target);
        }
        evicted
    }

    /// Evicts what neither the screen needs nor the next change waits for, until `target` resident bytes are left: the
    /// exact copies of unpinned keys, unpinned keys, then the lookahead's exact copies. Returns the evicted keys.
    fn evict_undrawn_to(&mut self, target: usize) -> Vec<String> {
        while self.resident > target {
            let Some(slot) = self.oldest(|_, entry| {
                matches!(entry.exact, Exact::Resident { .. }) && !self.pinned(entry)
            }) else {
                break;
            };
            self.drop_exact(slot);
        }
        let evicted = self.evict_unpinned_to(target);
        self.drop_exact_ahead_to(target);
        evicted
    }

    /// Evicts unpinned keys, their exact copies with them, longest undrawn first, until `target` resident bytes are left.
    /// Returns the evicted keys.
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

    /// Evicts the exact copies of keys only the lookahead names, the furthest first, until `target` resident bytes are
    /// left.
    fn drop_exact_ahead_to(&mut self, target: usize) {
        while self.resident > target {
            let Some(slot) =
                self.furthest_ahead(|entry| matches!(entry.exact, Exact::Resident { .. }))
            else {
                break;
            };
            self.drop_exact(slot);
        }
    }

    /// Evicts the keys only the lookahead names, the furthest first, until `target` resident bytes are left. Returns the
    /// evicted keys.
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

    /// Evicts the exact copies on screen until `target` resident bytes are left.
    fn drop_exact_shown_to(&mut self, target: usize) {
        while self.resident > target {
            let Some(slot) = self.oldest(|slot, entry| {
                matches!(entry.exact, Exact::Resident { .. }) && self.is_on_screen(slot, entry)
            }) else {
                break;
            };
            self.drop_exact(slot);
        }
    }

    /// The slot of the furthest key only the lookahead names, among those `among` takes.
    fn furthest_ahead(&self, among: impl Fn(&Entry) -> bool) -> Option<usize> {
        self.ahead.iter().rev().find_map(|key| {
            let slot = *self.slots.get(key)?;
            let entry = self.entries[slot].as_ref()?;
            (!self.is_on_screen(slot, entry) && among(entry)).then_some(slot)
        })
    }

    /// The least recently used slot among those `among` takes.
    fn oldest(&self, among: impl Fn(usize, &Entry) -> bool) -> Option<usize> {
        self.entries
            .iter()
            .enumerate()
            .filter_map(|(slot, entry)| Some((slot, entry.as_ref()?)))
            .filter(|&(slot, entry)| among(slot, entry))
            .min_by(|(_, a), (_, b)| (a.used, &a.key).cmp(&(b.used, &b.key)))
            .map(|(slot, _)| slot)
    }

    /// The bytes of the loads under way.
    #[must_use]
    pub fn loading(&self) -> usize {
        self.loading.values().sum()
    }

    /// The retired textures the GPU no longer reads once it finished frame `completed`; the caller frees them.
    pub fn fenced(&mut self, completed: u64) -> Vec<TextureId> {
        self.fenced_up_to(completed, usize::MAX)
    }

    /// The first of [`Residency::fenced`]'s textures: pictures until `bytes` are reached, one at least. The others wait
    /// for the next call.
    pub fn fenced_up_to(&mut self, completed: u64, bytes: usize) -> Vec<TextureId> {
        let mut handed = 0;
        let mut textures = Vec::new();
        self.retired.retain_mut(|retired| {
            if retired.fence > completed || handed >= bytes {
                return true;
            }
            handed += retired.bytes;
            textures.append(&mut retired.textures);
            false
        });
        self.frees += u64::from(!textures.is_empty());
        textures
    }

    /// Evicts `slot`'s exact copy, its textures retired as of the last frame the key was used once
    /// [`Residency::take_exact_dropped`] hands the key out.
    fn drop_exact(&mut self, slot: usize) {
        let Some(Some(entry)) = self.entries.get_mut(slot) else {
            return;
        };
        if let Exact::Resident { bytes, textures } =
            std::mem::replace(&mut entry.exact, Exact::None)
        {
            self.resident -= bytes;
            self.exact_swapped.push(Retired {
                fence: entry.used,
                bytes,
                textures,
            });
            self.exact_dropped.push(entry.key.clone());
        }
    }

    /// Removes resident `key`, whatever the budget, unless the last ended frame drew or asked for it; whether it did.
    pub fn forget(&mut self, key: &str) -> bool {
        let unused = self.slots.get(key).copied().filter(|&slot| {
            self.entries[slot]
                .as_ref()
                .is_some_and(|entry| self.last.is_some_and(|last| entry.used < last))
        });
        unused.is_some_and(|slot| self.remove(slot, None).is_some())
    }

    /// Removes `slot`'s key and retires its textures, last drawable on frame `fence`, or on the last frame the key
    /// was used when `fence` is None. Returns the key.
    fn remove(&mut self, slot: usize, fence: Option<u64>) -> Option<String> {
        let entry = self.entries.get_mut(slot)?.take()?;
        self.on_screen.retain(|&shown| shown != slot);
        self.slots.remove(&entry.key);
        self.resident -= entry.bytes;
        for texture in &entry.textures {
            self.owners.remove(texture);
        }
        let fence = fence.unwrap_or(entry.used);
        match entry.exact {
            Exact::None => {}
            Exact::Decoding(_) => self.exact_dropped.push(entry.key.clone()),
            Exact::Resident { bytes, textures } => {
                self.resident -= bytes;
                self.retired.push(Retired {
                    fence,
                    bytes,
                    textures,
                });
                self.exact_dropped.push(entry.key.clone());
            }
        }
        // The platform frees a picture's copies with the picture.
        self.retired.push(Retired {
            fence,
            bytes: entry.bytes,
            textures: entry.textures,
        });
        Some(entry.key)
    }

    /// The bytes a load ahead of its change must leave: the pinned keys and the exact copies on screen.
    fn kept(&self) -> usize {
        self.entries
            .iter()
            .enumerate()
            .filter_map(|(slot, entry)| Some((slot, entry.as_ref()?)))
            .filter(|(_, entry)| self.pinned(entry))
            .map(|(slot, entry)| {
                let shown = self.is_on_screen(slot, entry);
                entry.bytes + if shown { entry.exact.resident() } else { 0 }
            })
            .sum()
    }

    /// The bytes of the keys on screen, their exact copies' and their loads'.
    fn screen_bytes(&self) -> usize {
        let resident = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(slot, entry)| Some((slot, entry.as_ref()?)))
            .filter(|&(slot, entry)| self.is_on_screen(slot, entry))
            .map(|(_, entry)| entry.bytes + entry.exact.resident());
        resident.sum::<usize>() + self.asked_loading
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
