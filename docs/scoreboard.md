# Scoreboard

What matches the reference and what fits the Vita, per title. A task names the row it moves and updates it when it lands.
Behaviour counts come from trace comparisons against the PC engine; Vita numbers from hardware sessions or the art benchmark.

## Dies irae ~Acta est Fabula~

The reference edition: `data4` mounted over `data1`-`data3`, run by `malie_fabula.exe`.

| Subsystem | Behaviour vs reference | Vita measured | Budget |
|---|---|---|---|
| Archives and title profile | `crates/format` reads all four indices (111,662 merged files); 276 files (5 pictures' DZI, `.tf` and tiles, one BGM) byte-identical to malie-extract; every DZI and `.tf` of `data3`/`data4` parses, 0 unresolved tiles; tile decode (`codec`): WebP identical to libwebp 1.5.0 on 198 `data4` tiles, PNG identical to ffmpeg on 56; benchmark candidates per tile: BC1/BC3 GPU blocks (`texpresso`, no decode on the Vita; min PSNR 33.9 dB) and libjpeg q90/q95 JPEG for sceJpeg (q90 min 37.4 dB), BC frames within 1 of the desktop decode in Vita3K; `crates/res` reads a scene change through one need-by queue of 64 KiB chunks: one background's 35 level-0 and 12 level-1 tiles, with and without `bgm/54.ogg` streaming (desktop and Vita3K) | none yet; Vita3K smoke only | a full change reads and decodes within 250 ms, the shortest common transition |
| Script interpreter | none yet | none yet | 33.3 ms frame |
| Screens (SVG) | none yet | none yet | 33.3 ms frame |
| Title screen (native Rust) | none yet | none yet | 33.3 ms frame |
| Text and fonts | `crates/glyph` (stock FreeType outlines, stem darkening on, plus a safe-Rust port of FreeType 2.7.1's rasteriser) reproduces all 65 glyphs the PC rendered in the prologue byte for byte, at 25 ppem (1280×720 back buffer) and at 19 ppem (960×540, the size the Vita uses), and the PC's layout is identical at both sizes (20 pages, 116 lines, 0 mismatches, `tools text-diff`): 0 box, 0 advance, 0 coverage mismatches (`art-bench/tests/pc_glyphs.rs`); no layout or atlas yet | Vita3K: the same 65 glyphs exact through VitaSDK's FreeType 2.14.3 (art-bench `glyphs` step, 87.6 ms for all 65, emulator time); no hardware run yet | 33.3 ms frame |
| Sound | Vorbis decode (`codec`) within 1 LSB of ffmpeg on 1 voice and 2 BGM | none yet | no gaps |
| Saves | none yet | none yet | none set |
| Movies | `tools bench-prep` converts `data4` WebM to H.264 MP4 at source size, 30 fps (2 movies: AAC, video-only, silent AAC); art-bench `movie` step plays one through `sceAvPlayer` file callbacks into a `YVU420P2_CSC1` texture | none yet; Vita3K's own player ran the AAC movie for its 10 s, then crashed its host on the video-only MP4 | 33.3 ms frame |
| Renderer (GXM) | probe frame (clear plus alpha-blended textured quad, open-shacccg GXP) matches the desktop frame in Vita3K: max channel diff 1 | retail Vita: every `sceGxmDraw` returned 0x805B001F (hw1, cause unknown); the renderer now passes a depth/stencil surface and keeps all quads in one vertex block as libvita2d does, and art-bench `draw-probe` (7 variants, all draw in Vita3K) awaits the next hardware session | 33.3 ms frame |

## Dies irae ~Amantes amentes~

`data1`-`data3` alone. No rows yet. This edition comes after Acta est Fabula.

## Vita budgets

| Budget | Value | Source |
|---|---|---|
| Frame | 33.3 ms, locked 30 fps (60 where it fits) | CLAUDE.md |
| Scene change | loading hidden inside the transition; fades play in full; a late start is a logged defect, target zero | plan, step 1 |
| Memory | not measured yet | hardware session 1 |
