use alloc::vec::Vec;

use crate::{DrawList, Quad, Source, TextureId};

/// Which writes land on texels the last submitted frame reads. A GPU may still draw that frame, so each such write has
/// to wait for it. Frames before the last are done.
#[derive(Debug, Default)]
pub struct InFlight {
    submits: u64,
    reads: Vec<(TextureId, [f32; 4])>,
    pub writes: Vec<(u64, TextureId)>,
}

impl InFlight {
    pub fn submitted(&mut self, list: &DrawList) {
        self.submits += 1;
        self.reads.clear();
        let quads = list.passes.iter().flat_map(|pass| &pass.quads);
        self.reads
            .extend(quads.filter_map(|quad: &Quad| match quad.source {
                Source::Texture(texture) => Some((texture, quad.uv)),
                Source::Capture(_) => None,
            }));
    }

    pub fn updated(&mut self, texture: TextureId) {
        if self.reads.iter().any(|&(read, _)| read == texture) {
            self.writes.push((self.submits, texture));
        }
    }

    #[allow(clippy::cast_precision_loss, reason = "texture sizes stay below 2^24")]
    pub fn written(&mut self, texture: TextureId, at: [u32; 2], size: [u32; 2], whole: [u32; 2]) {
        // Bilinear sampling reads half a texel past a quad's edge.
        let meets = |uv: &[f32; 4]| {
            [0, 1].into_iter().all(|axis| {
                let [from, to] = [uv[axis], uv[axis + 2]].map(|edge| edge * whole[axis] as f32);
                (at[axis] as f32) < to + 0.5 && ((at[axis] + size[axis]) as f32) > from - 0.5
            })
        };
        if self
            .reads
            .iter()
            .any(|(read, uv)| *read == texture && meets(uv))
        {
            self.writes.push((self.submits, texture));
        }
    }
}
