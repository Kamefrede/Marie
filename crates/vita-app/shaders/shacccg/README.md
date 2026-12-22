# GXP from libshacccg

Sony's runtime Cg compiler (libshacccg.suprx, SDK 3.0.0 shacc r13225) compiled these from our own Cg sources one
folder up, run in Vita3K through art-bench's `shacccg` step. They are the shaders open-shacccg 26da8eb refuses:
more than one varying, arithmetic on a sampled texel.

Regenerate: `tools/build-shaders-vita3k.sh gfx_v gfx_texture_f gfx_red_alpha_f gfx_mask_f gfx_premultiplied_f gfx_mask_weight_f gfx_filtered_f gfx_shade_v gfx_shade_f`. Two runs give the same
bytes. The compiler itself is the owner's copy and is never committed.
