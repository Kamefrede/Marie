# Scoreboard

What matches the reference and what fits the Vita, per title. A task names the row it moves and updates it when it lands.
Behaviour counts come from trace comparisons against the PC engine; Vita numbers from hardware sessions or the art benchmark.

## Dies irae ~Acta est Fabula~

The reference edition: `data4` mounted over `data1`-`data3`, run by `malie_fabula.exe`.

| Subsystem | Behaviour vs reference | Vita measured | Budget |
|---|---|---|---|
| Archives and title profile | `crates/format` reads all four indices (111,662 merged files); 276 files (5 pictures' DZI, `.tf` and tiles, one BGM) byte-identical to malie-extract; every DZI and `.tf` of `data3`/`data4` parses, 0 unresolved tiles; tile decode (`codec`): WebP identical to libwebp 1.5.0 on 198 `data4` tiles, PNG identical to ffmpeg on 56; benchmark candidates per tile: BC1/BC3 GPU blocks (`texpresso`, no decode on the Vita; min PSNR 33.9 dB) and libjpeg q90/q95 JPEG for sceJpeg (q90 min 37.4 dB), BC frames within 1 of the desktop decode in Vita3K; BC + LZ4 picture packs, one per DZI level (`tools vita-install`, [picture-pack](../research/picture-pack.md)): 612 sample packs decode byte-exact to texpresso's decode, all 66,350 tiles convert in about 4 desktop minutes; `crates/res` reads a scene change through one need-by queue of 64 KiB chunks: one background's 35 level-0 and 12 level-1 tiles, with and without `bgm/54.ogg` streaming (desktop and Vita3K); `res::pack` reads a picture pack in one pass and LZ4-inflates each tile into texture memory as its block arrives, art-bench `pack` step draws it as swizzled BC in Vita3K (bg L0 35 tiles, event L0 70, event L1 20; with and without BGM; host-speed times, not Vita) | hardware sessions 2-3 (stock clocks): card reads 10.6-11.0 MB/s; one full picture change read + made drawable: BC GPU tiles (no decode, read-bound) bg L0 35 tiles 226 ms, event L0 70 tiles 432; libwebp on 2 workers 371 and 578 (476 and 746 with BGM streaming); level 1: BC 87-137, libwebp 136-196; hardware JPEG 1.0-1.9 s at level 0 (slowest); Rust WebP 3.7-4.7x slower than libwebp; frames: WebP, raw and BC exact against the desktop decode, hardware JPEG within 8 | a full change reads and decodes within 250 ms, the shortest common transition |
| Script interpreter | `crates/vm` runs `data4`'s `exec.dat` headless from label `main` with stub natives (`tools vm-run`); against the prologue recorder traces (`tools trace-align`) every reference script call, native (name and arguments), native `tag` and anchor (`label`, `msg`, `choice`, derived alike on both sides from `FrameLayer_SendMessage` 250/224/115-117 and `System_GetResult`) matches in order: 518 of 518 (recorder 14: 194 calls, 278 natives, 23 tags, 3 labels, 20 messages) and 523 of 523 (recorder 16, both back buffers); the reference traces end first; the 3 `MALIE_WAIT`s match their declared 1500/600/600 ms within -5 to +38 ms of reference engine time (clock scale 4); choices answered from an input log, first four choices branch to the expected labels (Marie only: the recorder now logs native returns and answers choices by key, reference run through the choices not made yet); flags not compared yet; the full prologue (skip-mode reference run anchors-1) matches its first 3,136 items in order, to the title dialog; the `marie` binary (headless, `natives` + `engine` + render-wgpu) keeps the prologue match while drawing: 62 `<cg>` picture changes from first boot to the first choice (frame 1,296), 5 unresolved (3 pictures named outside `picture/event` and `picture/bg`, 1 mask, 1 movie name); `layer`, `char`, sound and message-window tags counted, not drawn | none yet | 33.3 ms frame |
| Screens (SVG) | none yet | none yet | 33.3 ms frame |
| Title screen (native Rust) | none yet | none yet | 33.3 ms frame |
| Text and fonts | `crates/glyph` (stock FreeType outlines, stem darkening on, plus a safe-Rust port of FreeType 2.7.1's rasteriser) reproduces all 65 glyphs the PC rendered in the prologue byte for byte, at 25 ppem (1280×720 back buffer) and at 19 ppem (960×540, the size the Vita uses), and the PC's layout is identical at both sizes (20 pages, 116 lines, 0 mismatches, `tools text-diff`): 0 box, 0 advance, 0 coverage mismatches (`art-bench/tests/pc_glyphs.rs`); no layout or atlas yet | hardware session 1: the 65 PC glyphs exact at 25 and 19 ppem through VitaSDK's FreeType 2.14.3 | 33.3 ms frame |
| Sound | Vorbis decode (`codec`) within 1 LSB of ffmpeg on 1 voice and 2 BGM | hardware session 2: one 11-minute BGM streamed whole: symphonia Vorbis 15.8x realtime (about 6% of a core), SceAudiodec AAC 6.0x and MP3 8.5x | no gaps |
| Saves | none yet | none yet | none set |
| Movies | `tools bench-prep` converts `data4` WebM to H.264 MP4 at source size, 30 fps (2 movies: AAC, video-only, silent AAC); art-bench `movie` step plays one through `sceAvPlayer` file callbacks into a `YVU420P2_CSC1` texture | hardware session 3: all three movies play through sceAvPlayer with 0 late or skipped frames; first frame 486-613 ms after open | 33.3 ms frame |
| Renderer (GXM) | probe frame (clear plus alpha-blended textured quad, open-shacccg GXP) matches the desktop frame in Vita3K: max channel diff 1. `gfx::Renderer` draw list (libshacccg GXP, `tools/build-shaders-vita3k.sh`) replays build step 3's scene change in Vita3K: frames 0, 1, 22 max channel diff 0, 0, 1; mid-mask frames 6, 11, 16 max 4, 98% of the >1 pixels inside the mask ramp (cause unproven; not source half precision: `gfx_mask_f.cg` is all `float`). libshacccg (SceShaccCg import, `ShaderCompiler`) sits behind platform-vita's `shacccg` feature, enabled by art-bench only. Not run on hardware | hardware session 2: textured quads draw (7 draw-probe variants); every WebP and raw picture step drew | 33.3 ms frame |

## Dies irae ~Amantes amentes~

`data1`-`data3` alone. No rows yet. This edition comes after Acta est Fabula.

## Vita budgets

| Budget | Value | Source |
|---|---|---|
| Frame | 33.3 ms, locked 30 fps (60 where it fits) | CLAUDE.md |
| Scene change | loading hidden inside the transition; fades play in full; a late start is a logged defect, target zero | plan, step 1 |
| Memory | not measured yet | hardware session 1 |
