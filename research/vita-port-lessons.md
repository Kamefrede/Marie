# Vita port lessons

These lessons come from an earlier port that ran the Android `libmalie.so` on the PS Vita through a loader. They cover its Vita build, its desktop build and its PC reference. Lessons about the loader's own mechanics are left out.

How to read a lesson:

- Each lesson states the fact and its number with the unit.
- A tag says how the number was found. **hardware** is a PCH-1000-series Vita (a PCH-1004 on firmware 3.65). **Vita3K** is the emulator. **static** is a read of code or data. **estimate** is arithmetic on other numbers. **host** is the PC the work ran on.
- **unverified** marks a number with no measurement on disk, or a behaviour nobody ran.
- `evidence/…` paths sit under `~/.cache/marie/evidence/`. A path is given only when the file holds more than the lesson.
- Addresses are ELF virtual addresses of the Android `libmalie.so` (APK v1.0.6), as in `research/libmalie.md`.

Vita3K timing is not hardware timing. With the stall-probe build, Vita3K frames took 50–150 ms, mostly in the swap. Other screens ran faster: the title took 25 ms a frame once the unneeded `glFinish` waits were gone. A tile decodes in about 2 ms in Vita3K against 15 ms or more on a Vita. Vita3K memory figures are trustworthy, because Vita3K charges memory blocks and thread stacks against the game's budget. So measure time on a Vita, and count bytes, uploads and draws in Vita3K.

## Card and file I/O

The original engine's file layer is described in `research/libmalie.md`, "Storage and data paths": the archive order, the `.webp` probe before each `.png` tile, one archive reopen per file, and field-by-field header reads. The lessons below are what those habits cost.

- **The card is the bottleneck, and the host hides it.** A save load showed 3–4.6 s of black on hardware. In Vita3K the same load frame took 99 ms, because the host's file cache and CPU absorb the reads. **hardware vs Vita3K**, `evidence/stalls/causes.md`.
- **Card read speed: 2.9 MB/s on an SD2Vita.** Every tile estimate below uses it. **unverified**: the note that quotes it calls it measured, but no raw measurement exists on disk.
- **Failed lookups are card reads too.** One config screen open made 3,945 opens, 2,883 of them failed, on the load threads, plus 316 (249 failed) on the game thread. A backlog open made 104 (83 failed) on the game thread. That is 3,132 failed lookups per config open, of all kinds. How many of them were `.webp` probes for PNG tiles is unsettled: one note says 3,185, more than the total, and a commit message says about 1,500 without a measurement. The save folder added 125 failed slot probes per run. A boot-time listing of every file answers a miss without touching the card. **Vita3K**, `evidence/stall-work/causes.md`.
- **Open each archive once.** The engine reopened the whole archive for every file and every read-ahead cluster: about 1,060 card opens per config open, 42 per backlog open. One handle per archive, read with positioned reads (`sceIoPread`), took that to 0 and cut config-open open time on the load threads from 171.8 ms to 27.5 ms, and menu open from 21.2 ms to 0.8 ms. **Vita3K**, `evidence/stall-work2/causes.md`.
- **Never read a header field by field from the card.** The Ogg page parser made nine reads per page header: 4,671 card reads to walk one music file. A 512-byte read-ahead per archive handle cut that file to 524 reads.

  | Run | Archive reads | Card reads with read-ahead |
  |---|---|---|
  | Save load | 35,055 | 3,139 |
  | Config open | 35,554 | 3,662 |
  | Backlog open | 33,898 | 3,917 |

  **Vita3K**, `evidence/stall-work2/causes.md`.
- **A save load read 83 KiB in 4,678 `read()` calls**, 18 B each, on other threads. The save file itself took 484 reads for 3 KiB. Read a save whole, then parse it in memory. **Vita3K**.
- **Read a tile in one card read.** A 12.3 KB config tile reads in 4–5 ms at 2.9 MB/s. **estimate, unverified speed**.
- **Data folder and saves.** A homebrew app reads its data from `ux0:data/<name>/`. Installing or deleting a VPK never touches `ux0:data`, so saves there survive a reinstall. A data update that swaps the whole folder deletes them. **static**.
- **A path holds at most 10 names after its device.** An eleventh gives 0x80010016 on `sceIoGetstat`, with the file there. `ux0:data/marie/dies-irae/install/data/picture/chara/…/0.mpk` had 11. **Vita3K** (its `io.cpp`, `IO_PATH_NAMES_MAX`), not tried on a Vita by us.
- **Vita paths accept a double slash** (`ux0:data/marie//savedata/…`). **Vita3K**.
- **"Unhandled SIGSEGV at rip" in Vita3K's log is no fault.** Dynarmic prints it, then hands the signal to Vita3K's own write
  watch, which handles it: about 30 lines a second, one a frame, in every run. A fault nobody handled says "Unhandled access
  to" and traps. **Vita3K**, soak-2.
- **Symlinked data files open in Vita3K.** **Vita3K**.
- **Install writes survive an interrupt** when they go to `.<id>.partial` and swap in by rename. **static**.
- **Space.** The PC `data1.dat` alone is 2.0 GB. `data1` and `data2` together are 3.44 GB (3,441,593,344 B), and a whole converted tree was 4.5 GB. Install instructions must state the space needed on the PC and on the memory card. **static**.

## Decoding and textures

The DZI format is in `research/system-screens.md`, "The DZI format".

- **Palette depth.** Config tiles: 1,074 palette 8-bit, 40 palette 4-bit, 509 RGBA 8-bit. Title tiles: 128, all palette 8-bit. A decoder must handle 4-bit palettes. **static**.
- **Tile counts and mean sizes in `data4`:**

  | Screen | Level 0 (full) | Level 1 | Level 2 (coarsest) |
  |---|---|---|---|
  | config | 753 tiles, 12.3 KB | 472, 6.1 KB | 398, 2.6 KB |
  | title | 61, 20.6 KB | 38, 8.7 KB | 29, 3.6 KB |

  **static**.
- **What one tile costs.** On the host (Ryzen 5 5600, libpng and zlib) a config level-0 tile decodes in 307 µs and expands to RGBA in 154 µs. On a Vita one config tile is about 9–19 ms: read 4–5 ms, decode 3–9 ms, expand 1.5–4.5 ms, upload about 1 ms. A title tile is 11–17 ms. Tiles of 15 ms or more were seen on hardware. **estimate** (decode scaled ×10 to ×30 from the host, read from the **unverified** 2.9 MB/s), `evidence/tile-cost/causes.md`.
- **A no-decode format reads slower than PNG decodes.** At 2.9 MB/s, where 1 MB/s is 10^6 B/s:

  | Tile format | Size | Read |
  |---|---|---|
  | PNG | 12.3 KB mean | 4 ms, plus 5–13 ms decode |
  | PVRTC 4bpp (lossy) | 32 KiB | 11 ms |
  | P8 or DXT5 | 64 KiB | 23 ms |
  | raw RGBA | 256 KiB | 90 ms |

  **estimate, unverified speed**.
- **A tile expanded to RGBA is 256 KiB.** **static**.
- **Load what is about to show, not everything.** One config open loads 126 DZI files, and they hold 205 full-level tiles: 51 MiB as RGBA. The 753 level-0 tiles in the table above count every tile under `screen/config/` in `data4`, including files that one open does not load. The worst screen had 11.9 MiB of VRAM free, so prefetching every full tile at screen creation does not fit. Its 46 visible full tiles are 0.57 MB, about 0.2 s of reads. The title buttons' full level is 7 tiles, 1.75 MiB. **static + Vita3K**, `evidence/tile-cost/causes.md`.
- **Share a file's tiles.** The engine registers each use of a `.dzi` apart, so `knob.dzi` loaded 50 times and one config open built 1,001 pictures from 126 files. Only 131 textures uploaded, because the first build of a file does the upload. **Vita3K**, `evidence/tile-ahead/handoff.md`.
- **Loading every button state ahead is too much.** Loading the hidden states during a screen build doubled config's level-0 tile loads (2,384 to 4,328). The boot VRAM peak rose from 94,577 KiB to about 113,500 KiB, and spill to the RAM pool from 29,580 KiB to about 46,200 KiB. **Vita3K**, `evidence/tile-ahead/handoff.md`.
- **Hardware results of the engine's own tile path.** Full tiles landed 1.1 s after a screen opened, and 2.2 s for the title's buttons. Config open took 24.5–24.7 s from tap to settled screen. The config screen then ran at 33 fps with a second core near 100 %, cause unmeasured. **hardware**.
- **16-bit-per-channel PNGs drew nothing** through the Android engine's uploader, and 8-bit copies did. A new decoder may differ. **Vita3K**.

### Glyphs and fonts

The glyph atlas and FreeType path are in `research/italics.md`, "Q2". Fonts and encoding are in `research/english-text.md`.

- **The atlas never fills.** The converted script uses 214 distinct glyph codes: 89 ASCII, 1 half-width, 53 italic aliases, 71 two-byte Shift_JIS. Prefilling all 214 at boot took 0.12 s in Vita3K. On hardware the prefill finished 5.7–5.9 s after launch, about 0.3 s after the log line before it; its own duration was not logged. **Vita3K + hardware**, `evidence/hw2/log-run.txt`.
- **Base size 28 px.** At 28 px AnticCezannePro's widest glyph `W` is 24.6 px, its ink spans 28.4 px (23.5 up, 4.9 down), and U+2014 is 28.0 px wide upright, 28.3 px slanted 15°. All fit the 32 px cell. **static**.
- **The PC ships no italic face.** The earlier port bundled Literata Italic 3.103 (OFL 1.1, no Reserved Font Name, `fsType` 0), static opsz 12, weight 400. It matched AnticCezannePro's x-height (479 against Literata's 521 units) at `28 × 479 / 521` = 25.74 px, `FT_Set_Char_Size(face, 0, 1647, 72, 72)`. At that size `W` is 25.8 px and the ink spans 27.1 px, so it fits the cell. **static**.
- **Subset recipe:** `pyftsubset Literata-Italic.ttf --unicodes=U+0020-007E,U+2014,U+2015 --layout-features= --no-hinting --name-IDs='*'` gives 12,976 B (sha256 `0633443c4fb36dfbba30660778fb27aac714a879a0c30690e963d22bb1150ae0`). A full Latin subset (U+0020–U+024F, U+2010–U+203A) per style is 26–72 KB. The recipe keeps ASCII and the two dashes only, so it drops every accented letter. The engine's `jis2ucs` table maps 183 accented Latin letters, and the English text (57,280 segments) uses 14 of them, plus curly quotes, en dash and ellipsis: counts in `research/english-text.md`, "What the text uses". Whether italic runs hold any accented letter was not counted. **static**.
- **Italic advances differ from upright ones** (Public Sans `n`: 557 units italic, 577 upright), so an italic face needs its own advance path. A 15° shear of the upright face keeps the advance. **static**.
- **OFL obligations.** Ship the copyright statement, the licence notice and the licence text. A font with a Reserved Font Name must be renamed when subset. Runners-up: Public Sans 2.001 and Inter 4.1 (OFL, no reserved name). Plex and Source Sans 3 have reserved names. **static**.
- **FreeType memory per face is small.** A 10 KB italic subset used about 24 KB at peak. AnticCezannePro used 119,560 B after open and 128,592 B at peak (host FreeType, not the engine's copy). **host**.

## GPU, GXM and the display

What the original renderer uses (one 1280×720 target, four shaders, three blend modes, one readback) is in `research/libmalie.md`, "Render size and GL surface", and in `evidence/research-graphics/design.md`.

- **The engine needs no depth, stencil or MSAA.** It draws a 2D layer tree into one 1280×720 RGB target and presents it as one scaled quad, so MSAA on the display buys nothing. **static**.
- **vitaGL gives every framebuffer a depth buffer.** A 1280×720 target gets 1280×736 × 4 B = 3.6 MiB of depth at its first draw. With global 4× MSAA that became 15,073,280 B (14.4 MiB), and the display's depth buffer went from 2.0 to 8.0 MiB. A 1280×720 RGB colour target is 2.6 MiB. Raw GXM avoids the depth cost. **static**.
- **A render target per transition is expensive.** The overlap transition captured the screen into a new 1280×720 target on every `<cg>` change. In one boot, 134 of the 137 framebuffers created were these captures. A second run created 144 framebuffers in 1,111 frames. Keeping one capture target alive cut that to 4 and the VRAM peak from 62.6 to 50.6 MiB. In skip, transitions come 1 to 12 frames apart. **Vita3K**.
- **Writing to data the GPU still reads costs a copy.** vitaGL copies a buffer or texture the GPU drew in the last 4 frames before a `glBufferSubData` or `glTexSubImage2D`, and frees the copy 4 to 7 frames later. The engine rewrote one 384 KiB vertex buffer at offset 0 for every quad: 2,902 writes of 96 to 25,056 B allocated 85 MiB in 3 frames. Append-and-orphan streaming cut the VRAM peak from 108.4 to 75.3 MiB. A new glyph in a drawn atlas cost a 4 MiB copy. With raw GXM, ring-buffer per-frame data and never write what the last frames read. **Vita3K**.
- **Wait for the GPU only before a CPU read.** The engine calls `glFinish` from six places and `glFlush` from four. vitaGL's `glFlush` ends the open scene without waiting, so only the six `glFinish` calls wait. The only CPU read of GPU memory is the save thumbnail, which needs its `glFinish`. Removing the other five `glFinish` calls took a skip span from 18.6 to 14.5 s, skip from 11.4 to 15.2 frames/s, and the title from 35.5 to 39.3 frames/s. `makeFont_GLES` waited about 150 ms per glyph in Vita3K. **Vita3K**.
- **Thumbnail readback on hardware.** A 1280×720 RGB target read back as RGBA returned one flat colour, about RGB (255, 140, 64), on a PCH-1004, while Vita3K drew the scene. vitaGL converts `U8U8U8_BGR` to `U8U8U8U8_ABGR` with `sceGxmTransferCopy` there. Copying rows as RGB with `memcpy` gave real pixels. Vita3K skips a transfer copy between differing formats unless patched, so its result there does not predict hardware. **hardware**.
- **The engine's thumbnail** is 148×83, scaled from the 1280×720 capture and stored as PNG inside the save. **static**.
- **Texture memory runs out silently.** vitaGL sets no GL error when a texture allocation fails, and the bound texture keeps no data. Its allocators fall through VRAM, RAM, physically contiguous memory (phycont) and the dialog pool without a word. A 14.4 MiB depth buffer once landed in the 26 MiB phycont pool that movie frames need. **static + Vita3K**.
- **Spill with free VRAM.** VRAM spilled to RAM while 2.7–10 MiB was free, because the largest free block was 0.37–1.8 MiB. Allocate large, long-lived surfaces first. **Vita3K**.
- **Shaders.** Runtime GLSL under vitaGL needs the real `libshacccg.suprx` in `ur0:data/` on the user's Vita. A compile costs 3–6 s per program in Vita3K, and a first boot took over a minute. Precompiled GXP avoids both. The SDK's `psp2cgc` is not redistributable. **static + Vita3K**.
- **YUV in hardware.** `sceGxmTextureInitLinear(tex, frame, SCE_GXM_TEXTURE_FORMAT_YVU420P2_CSC1, w, h, 0)` points a texture at a decoder frame, and the texture unit converts NV12 to RGB with no upload. vitaGL's names are swapped: `VGL_YUV420P_NV12_BT709` maps to `YVU420P2_CSC1`, which is BT.709. Another port reports CSC1 as confirmed on hardware. **static**.
- **Colour range.** The engine's shader treats VP8 output as full range, and GXM's CSC is presumably limited range. **unverified**.
- **Frame pacing on hardware.** The earlier port held a mean frame of 16.8–17.3 ms over 14,557 frames in a 250 s run, with a 494 ms worst frame and 29 frames over 33 ms. Through a transition the loop advanced one vblank per frame with 17–34 draws a frame. **hardware**, `evidence/hw2/log-run.txt`, `evidence/flash/003-transition.txt`.
- **The screen runs at 60,000 / 1,001 Hz.** 59.940 vblanks a second of process time in 23 runs of 430 to 900 s (`flipped_vcount` over `at_us`). At 30.000 frames a second one frame in 33 s has no flip of its own, so a story frame is two vblanks. Vita3K's screen runs at 60.00 Hz. **hardware**, `evidence/session-4-prep/three-files/hw`.
- **Draw and upload load per frame.** At most 151 draws and 35 uploads in one frame, mean 36.8 draws, and at most 8,960 KiB uploaded in one frame, in Vita3K. On hardware: up to 64 draws (mean about 33), and an upload field peaking at 1,792 whose unit the log does not state (likely KiB). **Vita3K + hardware**.
- **Per-screen VRAM after the streaming and pool changes** (Vita3K, MiB, out of the 112 MiB CDRAM vitaGL takes there): title 42.2–44.3, menu 49.1–51.4, backlog 51.9, save 55.9 (72.6 with a message box), load 56.3–59.8, gallery 59.9–62.6, music room 75.7, config 82.0–100.1. Story play peaked at 75–77 MiB. On hardware steady story play peaked at 53,701 KiB of VRAM. The hardware runs gave vitaGL a 96 MiB VRAM pool, so config's 100.1 MiB Vita3K peak would not fit it; config VRAM was never measured on hardware. **Vita3K + hardware**.
- **Black frames came from GL state changed under a draw.** The engine's texture create ends with `glBindTexture(GL_TEXTURE_2D, 0)` and sets unpack alignment 4. Restoring the bound texture around draws removed every flash in a hardware capture sweep. A renderer that sets all draw state per draw avoids the class. **hardware**, `evidence/hw3/sweep-fixed.md`.
- **On-device frame recording costs 4.0–4.9 ms per frame** for a downscaled RGB565 copy (65,440 B a frame, 128-frame ring). **hardware**, `evidence/flash/003-transition.txt`.

## The engine clock, fades and timing

Frame pacing (render per loop pass, 1 ms sleep, vblank-paced swap, `Game_fps` 30 unused for sleeps) is in `research/controls.md`, "Frame pacing".

- **One thread does logic, screen loads and rendering.** `App_UpdateScreen` runs logic, then `App_gameUpdate` renders and swaps. Every screen open, close and load runs inside one message dispatch, so no frame draws until it returns. **static + Vita3K**, `evidence/stalls/causes.md`.
- **The engine clock is the wall clock.** Tweens, layer timers, `MalieSystem_Fade` and `System_Wait` read a clock set from `timeGetTime` once per frame. The frame after a stall therefore advances every effect by the whole stall: a fade's opening is skipped, and a load's 500 ms fade-in ends in one frame. In the Vita3K stall-probe build, backlog-open frames took 697–840 ms and the mean frame was about 113–124 ms. Capping the clock step at 2× that mean turned backlog-open steps into 226–248 ms. A new engine should load off the frame thread, or cap the clock step. **static + Vita3K**, `evidence/stalls/causes.md`.
- **A text segment's reveal is one start and the animators' clock.** In the PC prologue (main-28 run p, Wine), all 29 revealing segments and their 1,101 frames fit one rule: glyph i shows once the animators' clock `0x7e56fc` reaches start + 25 i ms, start being that clock as the pass before the segment's first frame stepped it. Only the frames' spacing differs between machines. **Wine trace**, `evidence/leftovers-39/scripts/one_start.py`.
- **A constant lead of a few ms against the PC can be the frame grid's phase.** cut01's slide led ours by 2 ms on every line (main-28 run p). Moving every one of our frame times by 1, 2 and 5 ms (a throwaway build) moved the lead by exactly that on the modal 12 of 35 lines, and by more on the rest; the slide rule itself (start at the animators' clock as last stepped) was already the PC's. **Wine trace + desktop**, `evidence/leftovers-39/i3/`, `scripts/lead_by_order.py`.
- **Stalls the player sees on hardware:**

  | Event | Hardware | Vita3K |
  |---|---|---|
  | Save load | 3–4.6 s black; one 952 ms frozen frame in one hardware run; one 355.9 ms frame (21 vblanks) in a second | 99 ms load frame |
  | Backlog open | one 945 ms frozen frame | one 735–974 ms frame, 550–607 ms of it game-thread work |
  | Backlog close | 585 ms–1.1 s | 59–104 ms |

  **hardware vs Vita3K**, `evidence/stalls/causes.md`, `evidence/hw3/sweep-fixed.md`, `evidence/flash/005-load.txt`.
- **Fades that "pop".** On hardware, fades on config tabs, the save screen, the quick-save notice and title buttons lost their first frames, because the first visible frame queued the tile loads. **hardware**, `evidence/hw3/sweep-fixed-scan.txt`.
- **Where a backlog open goes.** 468–551 ms from open to drawn: `Backlog_Setup` 170–195 ms, because it re-lays out every logged page on every open (20,500 reads with 32 pages logged), SVG load 48–61 ms, DZI 33–38 ms, PNG 13–17 ms. The cost grows with the log. Caching layout per page left about 42 ms. **Vita3K**, `evidence/stall-work/causes.md`.
- **Where a save load goes.** `GlobalLoad` took 564–605 ms on the game thread. About 270 ms was the message window's show tween, run frame by frame under the load's black fade. Clearing the screen layers took 66–232 ms over 10 calls. Page text layout took under 1 ms. **Vita3K**, `evidence/stall-work2/causes.md`.
- **Where a config open goes.** With the stall-probe build on base commit `a2064c0`: 3.06–3.09 s to ready, 3.67–3.91 s to drawn, with 915 DZI builds (1.38–1.42 s summed on load threads) and 140–150 PNG decodes. **Vita3K**, `evidence/stall-work/causes.md`.
- **A phone-sized loader budget.** The engine lets its load threads spend 15 ms of wall time per frame in total, then sleep 16 ms. One Vita tile fills that budget, so only 1–2 tiles start per frame. Lifting the budget and holding the frame until DZI loads finished took config-open coarse frames from 42 to 0 in Vita3K with a probe that charged 40 ms per image. **static + Vita3K**, `evidence/tile-cost/causes.md`, `evidence/192b2/handoff.md` (Ghidra trace of the load-thread budget).
- **Content loads from its first draw.** `drawDZI` queues a picture's full tiles, and the draw walk skips hidden and alpha-0 layers. So a picture fading in from alpha 0 loads on its first visible frame, and the title's buttons draw 1–3 coarse frames. **Vita3K**, `evidence/tile-vram/handoff.md`.
- **A useful profiler split.** frame = logic (script, screen open and close) + render (draw to swap) + swap (GPU wait and queued uploads). Count time and calls for open, read, SVG load, DZI, PNG, layer clear, release, and lock and event waits. Log only frames over 100 ms. Hardware timing: take `sceKernelGetProcessTimeWide()` deltas between swaps and report p50, p99 and frames over 16.7 and 33.3 ms per scene type. **method**, `evidence/stall-probe/hardware-run.md`. No hardware numbers from this probe exist: **unverified**.
- **Narrow time math wraps.** A clock rate multiplied in a 32-bit `time_t` wraps every 4,295 s. Vita3K's `sceRtcSetTime_t` does this under newlib's `localtime_r`. Widen to 64 bits before scaling. **Vita3K**.
- **Dates to the second.** The engine dates save slots by file `stat` time in whole seconds and keeps the earlier slot on a tie. Vita3K's `stat` drops sub-seconds too. **static + Vita3K**.
- **Boot timings on hardware:** library loaded 1.2 s, GL ready 3.9 s, glyphs prefilled 5.7–5.9 s, first frames 7.3 s. In Vita3K boot to title took about 35 s. **hardware + Vita3K**, `evidence/hw2/log-run.txt`.

## Threads, priorities and locks

The engine's thread list, the resource flags and the class-mutex and context lock order are in `research/libmalie.md`, "Engine threads" and "Resource flags and the load queue".

- **The Vita scheduler is strictly by priority.** A ready thread runs only when no higher-priority thread is ready for its cores. VitaSDK pthreads start at priority 159, one above the default 160 (`0x10000100`). So every engine pthread outranked the OpenSL ES playback thread, and a busy load starved audio. Run every deadline thread (audio feed, movie audio) at a higher priority than the work threads. Audio and movie audio at priority 150 (`0x10000100 - 10`) no longer starved. **hardware**.
- **Vita3K ignores guest thread priorities**, so priority starvation never shows there. **Vita3K**.
- **newlib's heap lock lends no priority.** It is a recursive `SceKernelLwMutex` (attribute 2, `mlock.c`), so a low thread cut off inside `malloc` holds up every thread that allocates. `platform-vita`'s `heap_lock.rs` replaces it. **static**.
- **A context lock held for a whole frame.** `App_gameUpdate` holds the GL context lock from the first draw through the swap's GPU wait: 139 ms of a 162 ms Vita3K frame. Any load-thread GL work waits for the gap. `DZI_createFromFile` took that lock around CPU-only work, 1,001 times per config open: 45 ms per build against 4 ms without the lock, and two config opens went from 58 and 57 s to 19 and 17 s when the lock was dropped there. Upload waits averaged 80–117 ms (max 470 ms). Decoding without the lock and handing uploads to the context holder took config open from 24 s to 5–8.5 s and the mean wait to 1.3–1.8 ms. No build or probe is recorded for these four config-open times, and they are far slower than the 3.06 s stall-probe figure: **unverified**. A new engine should decode on workers and upload on the render thread. **Vita3K**.
- **The lock-order inversion deadlocks.** The texture class mutex and the GL context are taken in both orders. In a probe the render thread took the class mutex under the context every run, and a load thread took the context under the class mutex in 5 of 6 runs. 3 of 6 config-open runs froze once a load-ahead change added traffic. **Vita3K**, `evidence/211/repro-before/summary.txt` (per-run lock-order probe output), `evidence/tile-vram/handoff.md`.
- **`sceKernelDeleteThread returned … ILLEGAL_THREAD_ID` in a log is no fault.** A detached pthread deletes itself at its end: pthread-embedded calls `sceKernelDeleteThread` on its own id, which refuses, then `sceKernelExitDeleteThread`. Vita3K logs the refusal once a run, so the line marks the first such end. **static + Vita3K**, `evidence/soak-hang/report.md`.
- **A condvar's wake gets lost on the Vita.** pthread-embedded's `sem_post`, up to 11d2e57 (the August 2026 VitaSDK), signals the kernel's semaphore even when nobody waits. The count left there opens the lock that holds a condvar's new waiters back while a notify is under way, so a new waiter takes an older one's wake, and the older sleeps for ever. Two threads that wait on one condvar in turn stood still after 2 to 1,109 rounds; the library counted 1 where the kernel's semaphore held 6. Upstream's 808fe17 fixes it; until our VitaSDK has that, `platform-vita` links its own `sem_post` (`thread.rs`), and 100,000 rounds pass. **static + Vita3K**, `evidence/soak-hang-2/report.md`. On a real Vita two threads stood still at round 37, and 100,000 rounds pass with ours.
- **Condition variables wake spuriously on the Vita.** VitaSDK's pthread-embedded uses an algorithm with no spurious-wake prevention. The engine's event wait took any wake as "set", and the menu returned before its SVG load in 2 of about 15 opens. Always re-check the predicate. **Vita3K**.
- **Closing a screen during its load corrupts the next screen.** The load thread kept writing into the freed screen. Join or cancel a screen's loads before freeing it. **Vita3K**.
- **Emptying a table under its readers crashed about 1 boot in 24.** `reloadLib` nulled the archive slots while read-ahead threads read them without a lock. **Vita3K**.
- **errno values differ between C libraries.** Bionic's `ETIMEDOUT` is 110 and newlib's is 116, and `EDEADLK` differs too. Codes up to 34 match. Use the named constant. **static**.
- **Thread stacks come from the game's memory budget.** Vita3K charges each stack to the 365 MiB partition, as it models hardware. A GL heap that took all but 6 MiB made `sceKernelCreateThread` fail (`0x80020001`), and audio init failed with it. Leave headroom for every thread started after the heap is sized. **Vita3K**.
- **Stack high-water marks** can be read from the kernel's fill pattern after wrapping `sceKernelCreateThread` and the two delete calls with `-Wl,--wrap`. **static**.

## Movies

The original engine's movie contract is in `research/movie-backend.md`. That note also counts the PC movies and gives their sizes. The PC movie set is VP8 `yuv420p` at 30 fps with Vorbis audio at 44.1 kHz: about 69.5 minutes and 1,276,705,011 B in all. **static**.

- **Load SceAvPlayer before the first call.** It is an optional system module: without `sceSysmoduleLoadModule(SCE_SYSMODULE_AVPLAYER)` its imports stay unresolved and `sceAvPlayerInit` jumps to address 0 (prefetch abort, LR right after the call; SceAvPlayer absent from the dump's module list). Vita3K resolves the imports anyway, so only hardware shows it. **hardware**, `evidence/hw1-decoders/report.md`.
- **The Vita plays H.264 through SceAvPlayer.** Its decoder takes only 4:2:0, and SceAvPlayer shows no picture for anything taller than 720 lines. **static** (other ports' sources).
- **Encode used:** H.264 High 3.1, `yuv420p`, native size, 30 fps CFR, AAC-LC stereo. The command was `-c:v libx264 -preset slow -crf 20 -profile:v high -level:v 3.1 -pix_fmt yuv420p -fps_mode cfr -r 30 -g 60 -bf 2 -maxrate 4M -bufsize 8M -c:a aac -b:a 128k -ac 2 -movflags +faststart`. 800×600 needs level 3.1: 1,900 macroblocks per frame, and level 3.0 allows 1,620. **static**.
- **Converted size: roughly 1.0–1.4 GB.** **estimate**.
- **A film's clock is its sound's** (not yet settled on hardware: the `film` bench of `evidence/film-clock/vita` decides). SceAvPlayer plays as fast as `sceAvPlayerGetAudioData` is called, so take the sound no faster than it plays, even when it is not heard. The system has one BGM port. With the mixer on it, each film's own `sceAudioOutOpenPort` for a second was refused, the code threw the sound away as it came, and the player ran at about 2.35 times its pace: `mv_01e` showed 6 pictures in 5 s, and no film was ever heard (`audio_samples` 0 in every film run of 2026-12-25, **hardware**). A film now takes a MAIN port, 48 kHz only. Vita3K grants a second BGM port, so it never showed this.
- **A film's player trails by the packet it was paused on.** It hands a packet out only once its own clock is there, and a resume goes on from where the pause stood. `mv_01e` trailed the PC by a packet on all 8,279 frames of one run and on none of 309 in another: only the second had handed out packet 1 on the frame of the resume, so its pause had fallen past packet 1's time. `mv_10` trailed on 84 of 90. **hardware**, runs 20261225-173823 and 20261225-174831.
- **A 30 fps film on a 30 fps story aliases on 1 us.** `mv_03`'s clock read 66,666 us where packet 2 is at 66,667, so the counts went 2, 2, 4, 5, 5, 7 and one picture in three was never asked for. **hardware**, run 20261225-174831, frames 11217 to 11223.
- **A video-only MP4 plays, at its pace.** `mv_07` without a track: 300 frames, none skipped, 33.4 ms at p99 (**hardware**, hw1's art-bench). It needs no silent AAC track. 84 of the 95 installed MP4s have a track of their own (`evidence/film-clock/tracks.txt`). For FFmpeg: end a silent track with `-t`, because `-shortest` with `-fps_mode cfr` never ends (**toolchain**).
- **Vita3K's sound port runs 4 to 5% fast** in most runs, a BGM one as a MAIN one. The film then leads the story, and past a few pictures' lead the player drops what nobody takes: 225 to 324 of 673 pictures of `mv_01e` shown. Compare film counts there only between runs whose `audio_ms` keeps to `clock_us`. **Vita3K**, `evidence/film-clock/report.md`.
- **Name the file `.mp4`.** `sceAvPlayerAddSource` rejects a `.webm` extension with `0x806a0002` before it opens anything. The file callbacks can then read any path. **Vita3K** running the firmware module.
- **One player at a time.** SceAvPlayer keeps its state in module globals. A second `sceAvPlayerInit` while one plays replaces that state, and the playing decoder frees into the new heap: an abort 25–60 ms after the first frame in 4 of 4 runs. **Vita3K** running the firmware module, so hardware should match.
- **Start sequence: firmware versions disagree.** In firmware 3.74, which Vita3K runs, the working order was: own event callback with `autoStart` off, wait for READY (55–143 ms after open), enable the first video and audio stream, then `sceAvPlayerStart`. First frames reached the screen 0.22–0.45 s after open. On a PCH-1004 with firmware 3.65 that same order failed: both `sceAvPlayerEnableStream` calls returned `0x806a0002`, 0 frames decoded, and the player had already started by itself. Shipped ports use `autoStart` on, no event callback, and never call `EnableStream` or `Start`. That pattern was never run on hardware here: **unverified**. **hardware + Vita3K + static**, `evidence/198/` (SceAvPlayer probe logs and test code), `evidence/hw2/log-run.txt`.
- **Loop flag timing.** In 3.74 a looping movie shorter than the buffering threshold never leaves buffering when looping is set before start: a 1.67 s movie stuck. Setting looping at the first decoded frame worked. Movies of 6.4 s and longer looped either way. The threshold was not measured. **Vita3K** running the firmware module.
- **Join the audio thread before stopping.** `sceAvPlayerGetAudioData` reads a decoder pointer that the internal stop clears, so a poll during `sceAvPlayerStop` faulted at `NULL + 0x10`. **Vita3K** running the firmware module.
- **SceAvPlayer never plays audio itself.** PCM comes from `sceAvPlayerGetAudioData`. AAC frames are 1,024 samples, so a 1,024-sample `sceAudioOut` port fits. The engine's movie volume `v / 100` maps to `sceAudioOutSetVolume(port, L|R, v * 32768 / 100)`. **static**.
- **Movie memory is phycont.** One 800×600 movie needs about 19.5 MiB of the 26 MiB pool on hardware: 15 MiB for the AVC decoder, 1 MiB for AAC and 3,648,000 B for five 800×608 NV12 output frames. Blocks are 1 MiB-aligned, and an allocator that pads each block by its alignment reaches 21.5 MiB. Vita3K asks only 8.5 MiB, because its decoder size query returns a fake value. Keep phycont free for movies. **hardware + static + Vita3K**, `evidence/198/vdec.c` (decoder memory query test).
- **Closing a player mid-start leaked 18,432 KiB of phycont**: the 15 MiB and 1 MiB codec blocks, each padded by its 1 MiB alignment to 16 + 2 = 18 MiB, for the rest of the run on hardware. **hardware**, `evidence/hw2/log-run.txt`.
- **Decoder frames must be phycont and GPU-mapped.** Plain RAM gave an error event in another port. Frames are padded: 600 lines become 608 and 450 become 464. The frame allocator runs on a SceAvPlayer thread inside start. **static + Vita3K**; the hardware layout is **unverified**.
- **The decoder runs from phycont alone.** Given CDRAM for its 15 MiB block, the player gives the film up 100 to 330 ms after the open, with no error and no refusal counted: 12 films, three opens each; CDRAM stood 16 to 20 MiB lower at each `memory.csv` row that fell in one. Phycont blocks take addresses from the 256 MiB that pictures use too, so the kernel refuses one with the pool wholly free (7 of the 12, with 173 to 188 MB of pictures). Take the films' memory once, at boot, and share it out yourself (`texture_memory::FilmPool`, 24 MiB: 20 for a film, 4 for the frames the one before still shows). **Each block must be a kernel block of its own**: with the 15 MiB handed out as a part of one 24 MiB block, the player gave `mv_01e` up 465 to 800 ms after each open, nothing refused; with four blocks (4, 4, 1, 15 MiB) it plays, its first frame after 0.93 s (hardware, 2026-12-25, runs 06-skip-high and 11-film). Vita3K plays both. **hardware**, run 06-skip-high of 2026-12-25 (`memory.csv`, `tty.txt`). Vita3K plays from CDRAM.
- **A film's first frame comes 530 to 570 ms after its open** (14 of the 17 opens that worked; `mv_01e` took 0.9 s once and 1.27 s twice). **hardware**, the same run, 02-films and 10-story-films.
- **Keep enough decoder buffers.** Each `sceAvPlayerGetVideoData` hands the previous buffer back to the decoder. Taking two frames per engine frame handed back a buffer the GPU had not drawn yet, and the picture stepped back 26 times in one movie. Take one frame per draw, after the previous draw is done, and keep at least 4 output buffers with triple buffering, or 3 with double. The vitaGL sample and another port use 5. Taking two frames per engine frame, Vita3K presented 1,910 of about 3,600 decoded frames; one frame per draw presented 3,557 of 3,557. **Vita3K**, `evidence/208/causes.md` (movie frames stepping back at shot changes).
- **One unexplained miss.** One of two movie runs on the same build decoded 0 frames and the other 270 of 270. **Vita3K**.

## Sound

- **The engine has one audio output.** One OpenSL ES buffer queue of 4 buffers of 2 KiB (512 frames). The refill callback mixes on the playback thread. Six sound threads decode into 1.1 s rings, sleeping 1 ms while a ring is under half full and about 140 ms otherwise. **static**.
- **Small grains starve under load.** Feeding `sceAudioOut` 2 × 128-frame grains (5.8 ms) at priority 160 ran dry during a backlog open. Priority 150 with 512-frame grains gave 23 ms of slack. **hardware**.
- **Vita3K's `sceAudioOutOutput` sleeps half a grain**, and feed gaps up to 190 ms there are Vita3K's own. **Vita3K**.
- **Decode songs in frames, never whole.** BGM tracks run to 11 minutes: 128 MB of 48 kHz stereo PCM. Growing one `Vec` to that aborted the app on hardware (`memory allocation of 134217728 bytes failed`). Hardware decoded frames at unaligned `pEs` offsets without complaint; each frame is still copied to a 256-byte-aligned buffer, as `SCE_AUDIODEC_ALIGNMENT_SIZE` asks. **hardware + static**, `evidence/hw1-decoders/report.md`.
- **Volume is not linear on the PC.** `malie_fabula.exe` gives a sound v = play volume x kind volume / 100 (fresh install: BGM 45, SE 70, voice 90 for characters 1-16 and 72 for the rest, system SE 40) and hands DirectSound -0.004 x (100 - v)^2 dB; a fade moves play volume in a straight line over engine ms, the curve after. Measured: the curve on 1,866 of 1,866 SetVolume values, play x kind on 1,864. The linear gain `v / 100` holds for the Android movie player only. **runtime (Wine)**, `evidence/sound-volume/report.md`.
- **The PC clock for voices and music is the audio clock.** Voice waits and `getbgmtime` follow the audio position, not `timeGetTime`. **static, unverified at runtime**.

## Input

The original engine's keys, touch and the Vita button map are in `research/controls.md`.

- **The pad is sampled every 16.7 ms.** A press shorter than one sample is lost, and a starved thread samples less often. Hold an automated press until the engine has dispatched it. **Vita3K**.
- **The engine drops input while a screen loads or a page types out.** A screen that enters its modal loop before its load ends can take a close while its load thread still writes into it. Gate input on the screen being ready, not on a timer. **Vita3K**.
- **Held keys repeat after 400 ms, then every 50 ms**, as Android does. Holding Up in the backlog for 3 s gave 54 key events. Lists, menus and save pages move one step per press without it. **hardware + Vita3K**.
- **A button sees every notification.** The engine calls a button's command proc for click (0), focus (1), focus lost (2), over (5) and out (6), and a tap sends focus before the click. Opening a message box from the focus notification hung its load. Act on the click only. **static + Vita3K**.
- **Touch maps by scale.** On a 960×544 frame the engine's scale is 960/1280 = 0.75, so a tap at (x, y) lands at (x/0.75, y/0.75) in 1280×720. The front panel grid is 1920×1088. **static**.
- **Japanese Vita releases confirm on ○.** The system setting is `SCE_SYSTEM_PARAM_ID_ENTER_BUTTON`. A port should read it and swap Cross and Circle to match, not hard-code Cross as confirm. **static**.

## Saves

What `system.dat` holds and when it is written is in `research/settings-toggle.md` and `research/feature-gaps.md`.

- **A save stores a script code offset.** Any script edit before a save point breaks old saves. **static**.
- **Save layout.** `saveGame(slot)` writes `system.dat` first, then `savedata/save<slot+1>.dat` with chunks `INF4`, a route flag, `THUB` (thumbnail) and `DATA`. Android's `INF4` starts with 16 zero bytes where a PC save keeps its date. The PC adds chunks `ROU1` and `QJI1`. **static**.
- **Slot dates come from the file's mtime**, in whole seconds. **static**.
- **Saves happen only at a paused page.** The menu opens only at a pause. An autosave is taken at a choice, so loading it returns to the choice. **Vita3K**.
- **A load fades in with `MalieSystem_Fade(0, 500)`** and restores the page already paused, with no pause call. **static**.
- **State kept across a load.** The wait cursor kept its own shown flag through a load, so it stayed where the previous page had it. Reset every per-page flag on load. **static + Vita3K**.
- **A cache filled from outside its owner goes stale.** The file screen caches three windows of thumbnails, but quick save and autosave overwrite a record behind it. **static**.
- **Read state persists.** Skip honours pages read in a previous boot. **Vita3K**.
- **Writing `system.dat` took 25,369 B** after three pages of a fresh run. **Vita3K, unverified** (one run).

## Memory

- **PCH-1000 budget** (as Vita3K models it and as measured):

  | Pool | Size |
  |---|---|
  | User RW, with `ATTRIBUTE2=12` in `param.sfo` | 256 + 109 = 365 MiB |
  | VRAM (CDRAM) | 112 MiB |
  | Physically contiguous (phycont) | 26 MiB |
  | Common dialog | 9 MiB |

  **static + Vita3K**.
- **Pools given to vitaGL on hardware:** VRAM 96 MiB, RAM 85 MiB, phycont 26 MiB. vitaGL's own buffers took 15,095 KiB of VRAM and 29,581 KiB of RAM at init. **hardware**, `evidence/hw2/log-run.txt`.
- **Heap use.** The heap peaked at 80.3 MiB in a first route run and 45–62.7 MiB in later runs, with 45–50 MiB in steady use. One unrepeated one-second spike reached 119.6 MiB; the trimmed log did not show its cause. The sizing rule used was 2.5× the peak, rounded up to a multiple of 8 MiB: 200.75 MiB became 208 MiB. **Vita3K**.
- **Unbounded texture pools grow forever.** The engine kept every released 256×256 texture: 219 idle tiles, 55 MiB, after the config screen. A bound of 16 idle tiles (4 MiB) kept 90 % of the reuse (520 of 578 releases), and bounds of 32 or 64 reused no more. **Vita3K**.
- **Resource caches are off.** Every class starts with cache size 0, so a resource is freed when its last reference goes. **static**.
- **Measuring memory.** Wrap `_sbrk_r` with `-Wl,--wrap` for an exact heap peak; newlib's `mallinfo().usmblks` reads low in Vita3K. `malloc_stats()` at exit gives newlib's "max system bytes". Read vitaGL's pools only after `vglInitExtended` returns; reading mid-init faulted. **Vita3K**.
- **Free memory reports.** `sceKernelGetFreeMemorySize` reports user RAM in whole MiB, minus 2 MiB, in Vita3K. **Vita3K**.
- **A ring for per-frame vertices.** Only the config and choice screens used vitaGL's vertex ring, 3.5 MiB in one frame. 24 MiB sufficed. **Vita3K**.
- **Log to a file on hardware.** A Vita shows `sceClibPrintf` nowhere without a plugin. A 400 s idle on the title logged 71 KiB. A card log flushed once a second, with the rest on a clean quit, worked. **hardware**.

## Vita3K quirks

- **Build at or after Vita3K commit `5c3aaef`.** From there Vita3K charges memory blocks and thread stacks against the game partition, so out-of-memory failures match hardware. **Vita3K**.
- **Vita3K runs the firmware SceAvPlayer from firmware 3.74 by default** (low-level emulation). Hardware on firmware 3.65 behaved differently: see "Start sequence" under Movies. **Vita3K**.
- **Vita3K skips what it cannot do.** It logs "Unhandled …" once and returns without the work for a transfer copy or downscale between differing formats. A path only proven in Vita3K, or in a patched Vita3K, needs a hardware check. **Vita3K**.
- **Its surface cache keeps stale copies.** The OpenGL backend keys a host copy by guest address and misses CPU writes. A colour texture at a freed depth buffer's address drew as solid red. The Vulkan backend write-protects surface memory instead. A Vita3K colour bug was once taken for a shader bug. **Vita3K**, `evidence/105/` (Vita3K surface-cache logs and verdicts).
- **Draws vanish while a host shader compiles** unless `disable-surface-sync: false` and `async-pipeline-compilation: false`; readbacks then read zeros. **Vita3K**.
- **Faults do not stop it.** A guest fault logs `[invalid_access]` and carries on. A fault loop wrote 45 million lines and filled a 9.8 GB tmpfs. Thousands of `Unhandled SIGSEGV at rip 0x7f…` lines per run are benign page-protection traffic. A guest crash ends with `[ExceptionRaised]`. Its dlmalloc aborts silently on a bad free: look for `mspace_free` in a core. **Vita3K**.
- **The host GPU decodes BC1.** Vita3K hands BC textures to the host, so their texels carry the host's rounding: on an NVIDIA card, rgbcx's nv mode reproduced a baked copy's 81,920 texels exactly, where the ideal (2a+b)/3 decode leaves 2-3 off in green. A BC texel diff of a few steps in Vita3K is the host's decoder, not ours. **Vita3K**, `evidence/leftovers-39/scripts/bc1_models.py`.
- **Page 0 reads as 0** and every exclusive write there fails, so an `ldrex`/`strex` retry on a null object never ends. Fault pcs are approximate. **Vita3K**.
- **Logging.** `sceClibPrintf` reaches `vita3k.log` as `*** TTY:`. The logger merges a line identical to the previous one within 2 s into `Skipped 1 duplicate messages..`. The file sink at `$XDG_CACHE_HOME/Vita3K/vita3k.log` is always on. With engine debug output a log grew about 11 MB per 7 minutes. **Vita3K**.
- **Frontends.** The Qt frontend showed a black window on about half of launches; `--frontend sdl` rendered reliably but took no `xdotool` keys. A mouse press is a front touch, the right button a rear touch. Vita3K ignores SIGTERM. Under Xvfb, X key auto-repeat turns a held key into release-press pairs (60 in 3 s); run Xvfb with `-noreset` so `xset r off` sticks. **Vita3K + host**.
- **`sceClibPrintf` and `sceKernelDelayThread` leave 0 in r0**, and `stat` drops sub-seconds. **Vita3K**.
- **Debugging.** `gdbstub: true` waits for gdb on port 2159 at boot. `interrupt` is not honoured, so stop with a breakpoint. **Vita3K**.

## Toolchain and builds

- **Pin the SDK.** VitaSDK snapshots are pre-releases that never become stable, so keep verified downloads. The installer script installs whatever is newest and runs `sudo`. Simplest pin: download each package by URL, check its SHA-256, and install with `vdpm pacman -- -U --noconfirm <files>`. **static**.
- **One SDK per project.** `vdpm` installs into the SDK tree itself, so a shared SDK lets one project change another's build. An SDK is selected only by `VITASDK` and `PATH`; build scripts should export `VITASDK`. **static**.
- **vdpm traps.** `vdpm install` without a terminal stops at pacman's prompt and exits 1 unless `VDPM_NONINTERACTIVE=1`. `vdpm refresh` stages in `${TMPDIR:-/tmp}`. **static**.
- **Hard float unless a binary forces softfp.** The earlier port needed softfp only for the Android library. Hard-float and softfp libraries cannot mix (`readelf -A` shows `Tag_ABI_VFP_args`). On the shimmed softfp SDK, vitaGL built with `SOFTFP_ABI=1` wraps `sceGxmSetViewport` twice and every viewport gets wrong floats while linking cleanly. **static**.
- **GCC 15 libstdc++ no longer pulls in `<cerrno>`**: include `<errno.h>` yourself. GCC 15 warns that a `noreturn` function returns when it ends in `sceClibAbort()`. **static**.
- **Reserve module headroom.** `vita-elf-create` needs about 5 KiB after the code segment, or the build fails with "segment 1 overlaps" as code grows. `__sce_headroom=0x4000` reserves it. **toolchain**.
- **Output-less build steps always rerun.** `vita_create_self` and `vita_create_vpk` are output-less custom targets, and `vita-pack-vpk` stores input mtimes, so the VPK hash changes every build. **toolchain**.
- **Stale objects.** An mtime-only rebuild keeps stale objects after a reverted file; `file(COPY)` keeps submodule mtimes; vitaGL's Makefile tracks no header dependencies; `ar -rc` keeps stale members. **toolchain**.
- **vitaGL flags.** `HAVE_SHADER_CACHE=1` caches compiled shaders in `ux0:data/shader_cache/<titleid>`. Leave `READBACKS_SPEEDHACK` off (glitched thumbnails) and `TEXTURES_SPEEDHACK` off (non-compliant sub-image uploads). A vitaGL header bug needs `CPATH=<vitagl>/source` on revisions before `96c41a1`. **static**.
- **vitaGL is LGPL-3.0.** Its debug thread check (`DEBUG_THREAD_SAFENESS`) silently drops GL calls from any thread other than the one that ran `vglInit`. **static + Vita3K**.
- **Build times.** A small vitaGL-linked program built in 35 s from clean on 12 threads with GCC 15, 18 s with GCC 10 on another day. **host**.
- **FFmpeg licensing.** libx264 makes a linked FFmpeg GPL v2+. A separate `ffmpeg` executable driven by arguments is aggregation. OpenH264 (BSD) encodes Constrained Baseline only. Fedora's default `ffmpeg-free` lacks libx264; Ubuntu's includes it; Windows has no system FFmpeg. **static**.
- **Firmware modules can be read.** A firmware SELF decrypts with the keys in Vita3K's `sce_utils.cpp` and loads in Ghidra as raw Thumb at `0x81000000`. **toolchain**, `evidence/198/selfdec.py`, `evidence/198/imports.py`.
- **Ghidra refuses project paths with a dot folder** such as `~/.cache`; use a `/tmp` symlink. It misses ARM-mode PIC string loads and calls through function pointers. `llvm-objdump --triple=thumbv7` plus resolving `ldr`/`add pc` recovers string arguments. **toolchain**.
- **Hardware runs can be scripted.** A host tool uploaded files to `ux0:`, launched and closed the app by title id, sent timed button and touch input as JSON and fetched the log. **hardware**, `evidence/flash/detect.sh`.
- **Title IDs** are nine upper-case alphanumerics, and retail IDs start with `PCS`. Installing a VPK whose ID exists replaces that app. A VPK with only `param.sfo` and `eboot.bin` installs with the default bubble. LiveArea sizes: `icon0.png` 128×128, `pic0.png` 960×544, `bg0.png` 840×500, `startup.png` 280×158. **static**.

### The desktop build

- **wgpu hides Mesa's Dozen (Vulkan on D3D12) under WSL2** unless `InstanceFlags::ALLOW_UNDERLYING_NONCOMPLIANT_ADAPTER` is set. The environment variable works only through the `*_from_env()` constructors. Without the flag a high-performance request picks GL on Mesa d3d12. **host**, `evidence/wgpu-dozen/report.md`.
- **Dozen and GL-on-d3d12 render correctly.** Two blended textured quads at 960×544 matched a CPU reference within 1/255; llvmpipe was within 2/255. **host**.
- **Frame cost at 960×544** (ms per frame, pipelined/synced):

  | Backend | 1 layer | 32 layers | Readback |
  |---|---|---|---|
  | Vulkan Dozen | 0.247 / 0.299 | 0.357 / 0.510 | 0.66 / 0.77 |
  | GL d3d12 | 0.328 / 0.443 | 0.415 / 0.657 | 1.27 / 1.43 |
  | Vulkan llvmpipe | 1.055 / 1.089 | 8.877 / 9.333 | 1.31 / 10.2 |
  | GL llvmpipe | 0.662 / 0.712 | 8.377 / 8.790 | 0.91 / 9.34 |

  sRGB, MSAA, window presentation and long runs were not covered. **host**.

## The original engine's behaviour

The kept notes hold the engine's spec. These facts surfaced while porting and are not in them.

- **Size of the job.** The Android engine proper is 4,570 functions, 526,036 B of code. That is 21.3 % of the 2,472,038 B of instructions Ghidra finds, and 19.2 % of `.text` (2,743,904 B). Shares of that: SVG screens and widgets 33.6 %, game system layer 67 KB, text and fonts 45 KB, effects 33 KB, pictures 32 KB, script VM and natives 31.5 KB, script compiler 24 KB, resources and XML 26 KB, save and load 15 KB, sound 11 KB, movies 8 KB, backlog 7 KB. **static**, `evidence/research-inventory/inventory.md`.
- **The engine carries a script compiler** used at runtime for expressions and parameter scripts. **static**.
- **The VM.** The dispatcher bounds opcodes at 0x33 and jumps through a 52-entry table: 50 handled, 0x0B and 0x10 are errors. Only 8 natives are handled by name; every other native returns 0. **static**, `evidence/research-inventory/inventory.md`.
- **The renderer is small.** The D3D9 layer is a 2,460 B state tracker of 50 exports, 14 of them empty stubs. It honours one render state (texture factor). Four shaders: texture, colour, Gaussian blur, YUV. Draws reach the GPU through 7 functions. The one D3D-only effect draw calls the stub `DrawPrimitive`, so it draws nothing on Android; what the PC draws there is unchecked. **static**, `evidence/research-graphics/design.md`.
- **Effect classes:** blur, break, ef, hana, run, overlap, layers, chip, shake. **static**.
- **A missing SVG id is not always safe.** `SetUI` skips one, but `XMLTag_Insert`, `SVGUISlider_setPos` and `refMC`'s frame read dereference it. An undefined `#id` reference draws nothing, which the PC data uses for blank states. **static**.
- **A `use` element's `x`/`y` are ignored**; only `transform` places it. No game SVG puts `x`/`y` on a `use` (7,450 tags scanned). **static**.
- **A layer takes touch only when it and every parent up to the modal layer are enabled.** The Android text window's frame layer is never enabled, so taps on its close button dropped. **static + Vita3K**.
- **The PNG decoder and the uploader disagree.** The decoder keeps 1-, 2- and 4-bit palette PNGs at their depth, the uploader takes only 8- and 32-bit images, and greyscale PNGs return nothing. Transition masks are drawn in code, so `picture/mask/cross.png` is never loaded. **static + Vita3K**.
- **Paged lists keep keyboard focus apart from touch.** A tap hides the cursor; the next cursor move only reveals it. Page buttons go through that rule in the gallery and music screens. A gallery page turn tweens 2,560 px over 0.5 s (20 items a page). **static**, `evidence/206-207/causes.md` (gallery and music focus traces).
- **Gallery rows unlock only when a scene shows them.** No script native marks one. **static**.
- **Some Android UI text is in the binary**, as Japanese UTF-8 in `.rodata`: 157 strings, 31 message-box calls. **static**.
- **Message boxes focus differ.** Android focuses No for yes/no boxes; the PC always focuses Yes. **static**.
- **Skip modes.** Config `+0x2e4`: 0 skips read pages, 1 skips all, 2 auto-skips read pages. Skip stays on across choices. **static**.
- **Label entry.** A label started directly (`ExtraStory_play`) skips the main script's frame setup, so the scene's own tags set the frame. `SetFlagInt` ignores an unknown variable name. **static**.
- **Debug output carries script text** (choices, chapter titles, names), through 371 gated call sites. Keep it out of shared logs. **static**.
- **Faults the shipped title data causes.** The PC `title.svg` lacks an id the engine reads, and the title faulted twice at `SVGLayer2_refMC` on every boot. **Vita3K**.
- **Squirrel drives only the PC title screen.** The PC embeds Squirrel 3.0.7 (UTF-16 build) for `title.nut`, and Android reimplements the same title natively. `data3`'s `title.nut` line 445 raises an error after every tween is queued. The PC title script API is listed in the evidence. **static**, `evidence/squirrel-why/report.md`.
- **What varies across Malie titles:** archive set and order, path root, container (LIBU or LIBP) and alignment, cipher and keys, script encoding, native list, image pipeline, logical resolution, SVG ids per screen, and `title.nut` use. Every readable `exec.dat` from 2011 on shares opcodes 0x00–0x33 and the same 42 natives; this game's PC script adds only `qj_flag`. **static**, `evidence/title-survey/table.md`.

### The PC engine as a reference

All of this is a static read of the PC `malie.exe` (PE timestamp 2017-06-02, 4,170,240 B). None of it was run: **unverified**. `evidence/reference-place/report.md` has the addresses.

- **Two executables.** The 18+ script (`data4`) runs under `malie_fabula.exe`, which refuses to start unless the base game's global save has `g_ex` set. Every `malie.exe` address must be found again there.
- **The store client must run.** Startup calls `SteamAPI_Init` and exits on failure, and checks two DLC packages.
- **The clock.** `timeGetTime` is the engine clock (90 call sites). Voice waits and music time follow the audio clock. Movies decode with built-in libvpx on the same clock.
- **Input.** A Win32 message loop plus `GetAsyncKeyState` for held keys (Ctrl skip) and DirectInput 8.
- **Loading a save from the command line.** `malie.exe <savefile>` loads that save at first idle. This is the cheapest way to reach a scene on the PC.
- **Command ids:** `WM_COMMAND` ids 40041 next choice, 40071 previous choice, 40040 quick save, 40039 quick load, 40052 title. Whether F7 and F6 reach the two choice commands is **unverified**: the live accelerator table (6 entries) was not dumped, and `data4`'s shortcut list has no F6 or F7.
- **Debug logs are off in retail.** Both log sinks are gated by flags nothing sets. Debug dialogs exist as resources but nothing opens them.
- **Running it from WSL.** A WSL shell starts a `.exe` only when `wsl.exe` started that shell; launches from systemd or ssh fail with exit 1, and Session 0 launches fail with `0xc0000142`.
