//! The filtered copies an exact copy needs before it goes in under a load's black: the scene is drawn there, so a swap
//! without them would bake them all in its own frame.

use std::collections::HashMap;

use gfx::{Filter, TextureId};

#[derive(Default)]
pub struct SwapBakes {
    /// By key, what is still to bake.
    waiting: HashMap<String, Vec<(TextureId, Filter)>>,
}

impl SwapBakes {
    /// Whether every one of the renderer's `copies` of `key`'s `shown` textures has its like on `exact`, which replaces
    /// them slot for slot. What misses is handed out by [`SwapBakes::next_bake`], once.
    pub fn done(
        &mut self,
        key: &str,
        shown: &[TextureId],
        exact: &[TextureId],
        copies: &[(TextureId, Filter)],
    ) -> bool {
        let bakes = self.waiting.entry(key.to_owned()).or_insert_with(|| {
            shown
                .iter()
                .zip(exact)
                .flat_map(|(shown, &exact)| {
                    let ours = copies.iter().filter(move |(picture, _)| picture == shown);
                    ours.map(move |&(_, filter)| (exact, filter))
                })
                .collect()
        });
        bakes.is_empty()
    }

    pub fn next_bake(&mut self) -> Option<(TextureId, Filter)> {
        self.waiting.values_mut().find_map(Vec::pop)
    }

    /// Lets `key`'s go: it went in, or its picture or its copy is gone.
    pub fn forget(&mut self, key: &str) {
        self.waiting.remove(key);
    }

    /// Lets all go: the black has begun to lift.
    pub fn clear(&mut self) {
        self.waiting.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEPIA: Filter = Filter::Inv { weight: 255 };

    /// Run 09-long-skip on the Vita: four exact copies went in under a load's black, and each one's frame baked its 8 or
    /// 9 filtered copies, 58 to 65 ms.
    #[test]
    fn a_filtered_pictures_exact_copy_waits_for_its_filtered_copies() {
        let ids = |from: u32| (from..from + 3).map(TextureId).collect::<Vec<_>>();
        let copies: Vec<_> = ids(0).into_iter().map(|id| (id, SEPIA)).collect();
        let mut bakes = SwapBakes::default();
        assert!(bakes.done("plain", &ids(20), &ids(30), &copies));
        let mut made = Vec::new();
        while !bakes.done("filtered", &ids(0), &ids(10), &copies) {
            made.extend(bakes.next_bake());
        }
        made.sort_unstable_by_key(|(id, _)| *id);
        let wanted: Vec<_> = ids(10).into_iter().map(|id| (id, SEPIA)).collect();
        assert_eq!(made, wanted);
        assert_eq!(bakes.next_bake(), None);
    }

    #[test]
    fn a_copy_that_goes_or_comes_too_late_leaves_no_bakes() {
        let copies = [(TextureId(0), SEPIA)];
        let mut bakes = SwapBakes::default();
        assert!(!bakes.done("gone", &[TextureId(0)], &[TextureId(10)], &copies));
        bakes.forget("gone");
        assert_eq!(bakes.next_bake(), None);
        assert!(!bakes.done("seen", &[TextureId(0)], &[TextureId(10)], &copies));
        bakes.clear();
        assert_eq!(bakes.next_bake(), None);
    }
}
