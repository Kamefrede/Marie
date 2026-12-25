//! Exact copies that wait to be swapped in: one whose picture shows through a filter first has its own filtered copies
//! baked, a few a frame, so the swap's frame bakes nothing.

use gfx::{Filter, TextureId};

struct Waiting {
    key: String,
    textures: Vec<TextureId>,
    bakes: Vec<(TextureId, Filter)>,
}

#[derive(Default)]
pub struct ExactSwaps {
    waiting: Vec<Waiting>,
}

impl ExactSwaps {
    /// Holds `key`'s exact `textures`, which replace `shown` slot for slot, until every one of the picture's `copies` has
    /// its like.
    pub fn hold(
        &mut self,
        key: String,
        shown: &[TextureId],
        textures: Vec<TextureId>,
        copies: &[(TextureId, Filter)],
    ) {
        let bakes = shown
            .iter()
            .zip(&textures)
            .flat_map(|(shown, &exact)| {
                let ours = copies.iter().filter(move |(picture, _)| picture == shown);
                ours.map(move |&(_, filter)| (exact, filter))
            })
            .collect();
        self.waiting.push(Waiting {
            key,
            textures,
            bakes,
        });
    }

    pub fn next_bake(&mut self) -> Option<(TextureId, Filter)> {
        self.waiting.iter_mut().find_map(|held| held.bakes.pop())
    }

    /// The exact copies with nothing left to bake.
    pub fn take_ready(&mut self) -> Vec<(String, Vec<TextureId>)> {
        self.waiting
            .extract_if(.., |held| held.bakes.is_empty())
            .map(|held| (held.key, held.textures))
            .collect()
    }

    /// Lets `key`'s go, its picture gone or its copy evicted.
    pub fn forget(&mut self, key: &str) {
        self.waiting.retain(|held| held.key != key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEPIA: Filter = Filter::Inv { weight: 255 };

    /// Run 07-skip-normal, frames 1663 and 4371: the exact swap of a filtered character baked its copies in the draw.
    #[test]
    fn a_filtered_pictures_exact_copy_waits_for_its_own_copies() {
        let ids = |from: u32| (from..from + 3).map(TextureId).collect::<Vec<_>>();
        let mut swaps = ExactSwaps::default();
        let copies: Vec<_> = ids(0).into_iter().map(|id| (id, SEPIA)).collect();
        swaps.hold("filtered".to_owned(), &ids(0), ids(10), &copies);
        swaps.hold("plain".to_owned(), &ids(20), ids(30), &copies);
        assert_eq!(swaps.take_ready(), [("plain".to_owned(), ids(30))]);
        let mut baked = Vec::new();
        while let Some((id, _)) = swaps.next_bake() {
            assert!(swaps.take_ready().is_empty() || baked.len() == 2);
            baked.push(id);
        }
        baked.sort_unstable();
        assert_eq!(baked, ids(10));
        swaps.forget("filtered");
        assert_eq!(swaps.take_ready(), Vec::new());
    }
}
