# Marie engine architecture

This is the design a newcomer builds Marie from. Every claim names the fact it rests on. Every guess is marked
**assumption**, and section 7 lists each one with the test that settles it.

Citations: `[R: note]` points at a note in [research/](../research/). `[L: section]` points at a section of
[the lessons note](../research/vita-port-lessons.md). A fact marked **measured (not in repo)** comes from a measurement
whose files live outside the repository.

Terms used throughout:

- **Vita3K** is the PS Vita emulator. It runs the same eboot (the Vita executable) as a retail Vita, but it does not
  model time [L: [intro](../research/vita-port-lessons.md)].
- A **hardware session** is a scheduled run on a retail Vita. Section 5 numbers them 1 to 4 and lists what each proves.
- The **art benchmark** is the first Vita app built (§5, step 1). It measures card reads, decoders and draws on
  hardware before the engine design is built on them.
- The **reference** is the PC engine running light's own data, recorded by the trace recorder (§4.1).

## 0. The shape in one paragraph

A deterministic engine core (formats, script VM, scene model) takes ticks, input, finished loads and audio positions.
It returns a **draw list**, audio commands, load requests and **trace events**. The core does no I/O, spawns no threads
and reads no clock. Two thin platform layers own everything else. The Vita layer is the only `unsafe` crate: GXM, sceIo,
sceAudioOut, sceCtrl, sceTouch, sceAvPlayer and threads. The desktop layer uses wgpu, winit, cpal and gilrs. Two inputs
depend on the platform: when a load finishes and where the audio is. So every input is logged per frame, and a
**compare mode** fixes those two inputs (§3.5). Under compare mode, the desktop build and the eboot under Vita3K produce
the same draw list for frame N. A desktop-vs-Vita comparison then reduces to one question: do two renderers draw one draw list alike (§4.4)?

## 1. Crates and their boundaries

The workspace uses edition 2024 and sets `unsafe_code = "forbid"` at workspace level. Clippy's all, pedantic and nursery
groups are denied. Builds use `panic = "abort"`, line-tables-only debuginfo and dependencies at opt-level 2.
`platform-vita` and `glyph` override the forbid with `deny` plus a per-item `#[allow]`. So each unsafe block is
visible and fenced.

| Crate | Owns | May depend on | Must not |
|---|---|---|---|
| `format` | Pure parsers over `&[u8]`: LIBP index (the archive container), CFI cipher (the archives' block cipher; Camellia later), DZI (tiled picture descriptors), `exec.dat`, the XML/SVG tokenizer, CSV, `malie.ini`, `.tf` sidecars (per-picture framing for the 16:9 and 4:3 aspect modes) | nothing | do I/O, allocate per block in hot loops |
| `codec` | Thin wrappers over third-party decoders: PNG, WebP, Ogg Vorbis. One function per format, output into a caller-owned buffer | `format`, the decoder crates (§6) | know about textures or GPUs |
| `audio` | The mixer: BGM, SE, voice and system-voice channels, linear volume and fades, a clamped stereo mix at the PCM's rate (no resampling). Fed decoded PCM; publishes each channel's position and an underrun count (§2.6) | `codec` | do I/O, spawn threads, read a clock |
| `glyph` | Glyph outlines and coverage as the PC draws them: the FreeType binding (`face`, the crate's only unsafe code) loads unhinted CFF outlines with stem darkening on, and `raster`, a safe port of FreeType 2.7.1's smooth rasteriser (`#![forbid(unsafe_code)]`), turns them into 8-bit coverage (§6) | `freetype-sys` | know about textures or GPUs, expose FreeType handles |
| `gfx` | Renderer interface: texture handles, the draw list, capture slots, programs and blend modes. Types and one trait, no logic | nothing | depend on the scene |
| `trace` | Trace and input-log event types and a hand-formatted JSON Lines writer | nothing | read, align or diff traces |
| `profile` | The title profiles as typed Rust constants (§2.1) | nothing | — |
| `vm` | The Malie VM: opcodes 0x00-0x33, variable memory, call stack, natives as a trait, yields for waits. Emits the script-function trace events (opcode `0x2D` calls) and the `label` and `msg` anchors (§4.1). The prefetch pass over the loaded script (§3.4) | `format`, `trace` | know about screens or time |
| `scene` | Layer tree, SVG screen model and widgets, tweens and easing, text layout and the glyph cache policy, effects and transitions, DZI level choice. Builds the draw list | `format`, `gfx` | touch the VM, read files |
| `res` | The VFS over a `Storage` trait. The resource manager: requests, need-by order, chunked streams (§2.1), caches, byte budgets, fenced frees. `res::file::read_exact_at`, the one positioned read every file `Storage` calls, on Unix and Windows | `format`, `gfx`, `profile` | do I/O of its own accord, spawn threads, read a clock |
| `natives` | `tag`, `FrameLayer_SendMessage`, `System_*`, `qj_flag`: native calls become scene commands and resource requests. Emits the `tag` and `native` trace events (§4.1) | `vm`, `scene`, `res`, `trace` | — |
| `saves` | Save format and slots: VM memory and scene state to bytes and back | `vm`, `natives`, `scene` | do I/O (bytes go to the platform) |
| `title` | The Dies irae title screen, native Rust copied from `title.nut` (§2.4) | `vm`, `scene` | — |
| `engine` | **Thin.** The frame step and the wiring of the crates above. The `Platform` traits. The input log and compare mode (§3.5) | all of the above | own logic another crate could own |
| `render-wgpu` | `gfx::Renderer` on wgpu (§2.6) | `gfx`, wgpu | — |
| `platform-desktop` | Desktop `Platform`: files, threads with decrypt and decode workers, the `audio` mix out through cpal (headless: to a WAV), winit window or headless, gilrs pads. The `marie` binary | `engine`, `render-wgpu`, `codec`, `audio`, winit, cpal, gilrs | — |
| `platform-vita` | **The platform's unsafe crate.** SDK bindings from `vitasdk-sys`, with our own bindgen run only for what it lacks. `gfx::Renderer` on GXM. sceIo storage, the `audio` mix out through sceAudioOut, pad and touch, sceAvPlayer. Thread creation with priority and core affinity. The compare-mode frame readback (§4.4). The `eboot` binary | `engine`, `gfx`, `codec`, `audio` | expose raw pointers past its API |
| `tools` | Desktop-only bins: the trace reader, aligner and differ (`trace diff`), `frame compare`, archive lister, the tag sweeps of §7, the draw-list builder of build step 3 (§5) | anything desktop, `serde_json` | ship |
| `install` | The PC-side install step, shipped in the converter: the player's archives to the Vita install folder. The picture packs ([picture-pack](../research/picture-pack.md)), blurred ones included, their manifest, and the movies through an FFmpeg program the caller names | `format`, `codec`, `res`, `scene`, `natives`, `engine`, texpresso, `lz4_flex`, `sha2` | run on the Vita, bundle an encoder |
| `converter` | `marie-converter`, the program a player runs: finds the Steam folder and a memory card, asks for the rest in windows, calls `install`, and writes the VPK with the home screen's pictures |
| `art-bench` | The art benchmark Vita app (§5), and the PC glyph check it runs on the Vita and the desktop | `platform-vita`, `format`, `codec`, `glyph`, `res` | — |

The graph, written as "crate <- the crates that depend on it". The reference recorder (§4.1) is its own Rust crate
outside the workspace. It is one more place `unsafe` is allowed.

```
format  <- codec, vm, scene, res          gfx   <- scene, res, render-wgpu, platform-vita
profile <- res                            trace <- vm, natives, engine
vm, scene <- natives, saves, title        res   <- natives
natives <- saves
natives, saves, title <- engine           engine <- platform-desktop (marie), platform-vita (eboot)
codec   <- audio, platform-desktop, platform-vita
audio   <- platform-desktop, platform-vita
glyph   <- art-bench (the atlas fill in scene's platforms later)
```

`trace` has no dependencies, so the eboot never links `serde_json`. Only `tools` reads traces.

The **installer** is `install`. It runs on the player's PC, in a program of its own, and writes the Vita install
folder. Today it converts pictures to BC + LZ4 packs ([picture-pack](../research/picture-pack.md)). The movie conversion
to H.264 (§2.2) and any audio conversion join it later.

Why this cut:

- **The core never sees a platform.** Everything up to `engine` runs headless in `cargo test` on the desktop, in
  compare mode (§3.5). Trace replays of whole scenes run there.
- **`gfx` is a leaf**, so a replayed draw list needs no engine.
- **`codec` isolates the art benchmark's choices.** A decoder swap touches one crate (§6).
- **Turnaround is a layout rule, not an assumption.** Cargo re-runs rustc on every dependent of a changed crate, even
  for a private body edit. In a one-crate engine of 16,001 generated lines, every leaf edit cost 1.46-1.53 s
  (**measured (not in repo)**). So the crate that depends on everything stays thin. An edit pays for its own crate plus
  its slowest chain of dependents.

What an edit recompiles. The measured analogue (**measured (not in repo)**): the same 400 generated modules split into 8
crates of about 2,000 lines under a 15-line wiring crate. It ran on a desktop host with 12 threads, 5 rounds each. The
one-crate control rerun gave 1.47-1.53 s.

| Edit in | Rebuilds | Analogue measured | Time |
|---|---|---|---|
| `engine` | `engine`, one binary | edit in the wiring crate | 0.16-0.17 s |
| `natives`, `saves` or `title` | itself, `engine`, one binary | edit in one of the 8 crates (the crate 0.20 s, the wiring crate 0.02 s, the binary 0.13 s) | 0.35 s |
| `vm`, `scene`, `res` | itself, up to 3 middle crates in parallel, `engine`, one binary | lies between the rows around it | not measured |
| `format`, `gfx` | itself and every crate above it, in parallel | edit in a leaf used by all 8 crates (each 0.29-0.33 s) | 0.50-0.53 s |

Limits of the analogue: generated code is not real code. Nothing linked wgpu or packaged a Vita build. Vita
packaging adds about 30 ms (**measured (not in repo)**). The wide-leaf row spends about 2.5 s of CPU (**measured (not in
repo)**), so it slows on fewer cores. The rule: time the
edit-to-binary turnaround on every new crate and on every crate past about 2,000 lines. Split a crate whose own compile
passes 0.5 s.

## 2. Data flow

```
data1..N.dat + title profile
   -> format (LIBP index, CFI) -> res VFS (one merged index, one handle per archive)
   -> res requests -> platform workers (calling codec): chunked reads, decrypt, decode into texture or PCM memory
   -> engine frame step: logged inputs (t, input, completions, audio positions) -> VM -> natives -> scene at time t
   -> scene builds gfx::DrawList + audio commands; vm and natives emit trace events
   -> platform: Renderer::submit(draw list), audio commands to the `audio` mixer, trace sink
```

### 2.1 Archives and the title profile

- **Profile.** Each title and edition gets one typed Rust constant. A data format comes only when enough titles need
  one. A profile holds the archive set and mount order, path root, container and alignment, cipher and rotate key, exec
  location and text encoding, extra natives (`qj_flag`), image pipeline, logical resolution and SVG id bindings. Dies
  irae `data3` and `data4` are two editions with different rotate keys
  [R: [pc-data "Archive format and keys"](../research/pc-data.md#archive-format-and-keys)]. The engine targets the LIBP
  generation first.
- **One merged index at boot.** Mount `data1..dataN` in order. A later archive overrides a path: `data4` overrides
  41,031 paths [R: [pc-data](../research/pc-data.md#archive-format-and-keys)]. The merged index is a sorted,
  case-insensitive path table [R: [system-screens](../research/system-screens.md#the-dzi-format)]. A lookup miss never
  touches the card. The old engine made 3,132 failed lookups per config open
  [L: [Card and file I/O](../research/vita-port-lessons.md#card-and-file-io)].
- **One handle per archive, positioned reads.** The old engine reopened the archive per file and read field by field.
  That cost 1,060 opens per config open and 4,671 reads per music file
  [L: [Card and file I/O](../research/vita-port-lessons.md#card-and-file-io)]. Marie reads a file with `pread` over its
  byte range and decrypts it in place, block by block. Data is 1 KiB aligned [R: [pc-data](../research/pc-data.md)].
- **Every read is at most one chunk (64 KiB).** **Assumption**: a card read in flight cannot be pre-empted, so read
  size bounds how long an urgent tile waits. `data1`'s 51 BGM files average 3,089,243 B, with a maximum of 6,023,447 B. `data4`'s largest, `bgm/54.ogg`, is 16,826,898 B
  [R: [pc-data "File sizes"](../research/pc-data.md#file-sizes)]. Read whole at the unverified 2.9 MB/s, one file blocks
  the queue 1.07 s (5.8 s for `data4`'s largest). A 64 KiB chunk takes about 22 ms, under a frame. Picture tiles average
  7,311 B with a maximum of 53,508 B, so every tile is one chunk. Voices average 68,718 B, and 11,047 of 29,998 span two
  chunks or more [R: [pc-data "File sizes"](../research/pc-data.md#file-sizes)]. The largest music file is 257 reads, against the old engine's 4,671 for a
  smaller file. **Assumption**: 64 KiB reads reach near full card speed. The art benchmark measures 64 KiB, 256 KiB and
  1 MiB reads and sets the size.
- **Index cost.** `data1` has 82,346 records [R: [pc-data](../research/pc-data.md)], 2.6 MB at 32 B each.
  **Assumption**: all four indices read at boot in under 2 s. The art benchmark measures the card speed
  [L: [Card and file I/O](../research/vita-port-lessons.md#card-and-file-io)]. The fallback caches the merged index on
  `ux0:`.

### 2.2 Resources: decode, caches, budgets

- **Requests, not calls.** The core asks `res` for a resource by path and kind: texture tile, PCM clip, BGM stream, font,
  SVG or CSV. Platform workers read, decrypt and decode. Completions come back as messages. The frame step drains them
  once per frame and logs them (§3.5). Outside compare mode the frame thread never waits on a load (§3).
- **Streams are chunk sequences.** BGM, voices over one chunk and movies are streams. `res` queues each stream's next
  chunk with a need-by time equal to its ring's underflow time. A music change needs only its first chunks urgently. The
  rest queue behind pictures. A stopped stream drops its queued chunks.
- **Decode straight into GPU-visible memory.** The worker writes into the texture's own memory. On the Vita that memory
  is GXM-mapped, so there is no upload step and no GL context. This departs from the lesson "decode on workers and
  upload on the render thread" on purpose. That rule came from GL context contention: the context lock and the texture
  mutex taken in both orders
  [L: [Threads, priorities and locks](../research/vita-port-lessons.md#threads-priorities-and-locks)]. A GXM texture is
  plain mapped memory with no context to contend for. The worker finishes writing before it posts the completion, and
  the frame thread first draws the texture after it drains that completion. On the desktop the worker writes staging
  memory, which `render-wgpu` uploads.
- **Fenced frees.** A released texture is freed only after the GPU finished the last frame that drew it. Writing what the
  GPU still reads caused the old port's 85 MiB vertex blow-up
  [L: [GPU, GXM and the display](../research/vita-port-lessons.md#gpu-gxm-and-the-display)].
- **Budgets.** Fixed pools are sized at boot: 365 MiB user RAM with `ATTRIBUTE2=12` in `param.sfo` (the eboot's
  system parameter file), 112 MiB CDRAM (video memory), 26 MiB phycont (physically contiguous memory)
  [L: [Memory](../research/vita-port-lessons.md#memory)]. These are PCH-1000 numbers. **Assumption**: every Vita model
  gives the same pools. A second model's test checks it (§7). Phycont belongs to sceAvPlayer: one 800x600 movie needs about
  19.5-21.5 MiB [L: [Movies](../research/vita-port-lessons.md#movies)]. Long-lived surfaces (display buffers, capture
  targets) are allocated first, since VRAM spilled with 2.7-10 MiB free through fragmentation
  [L: [GPU](../research/vita-port-lessons.md#gpu-gxm-and-the-display)]. Thread stacks count in the RAM budget
  [L: [Threads](../research/vita-port-lessons.md#threads-priorities-and-locks)].
- **Caches.** Each pool has a byte-bounded LRU. One texture serves each tile file, shared by every use. The old engine
  loaded `knob.dzi` 50 times per config open
  [L: [Decoding and textures](../research/vita-port-lessons.md#decoding-and-textures)]. Idle-texture reuse is bounded:
  16 tiles kept 90 % [L: [Memory](../research/vita-port-lessons.md#memory)].
- **DZI level by on-screen scale.** The scene picks the coarsest level that is not magnified on this display.
  **Assumption with a large payoff**: a 1600x1200 picture is drawn at `scale(0.5)`
  [R: [pc-data "Images"](../research/pc-data.md#images)], about 750 px wide on a 960 px screen. So level 1 (800 px)
  suffices, and level 0 (4x the tiles) never loads on the Vita. The art benchmark checks this against real layouts. If
  it holds, picture reads drop about 4x.
- **Formats.** Picture tiles are 256x256 lossy WebP. Screen tiles are PNG, including 4-bit palettes, except the 22
  WebP tiles under `screen/messageframe/tex/`. The tile loader takes the extension the DZI names
  [R: [system-screens "The DZI format"](../research/system-screens.md#the-dzi-format)]. Masks are mixed-type 8-bit PNGs.
  A mask transition loads the mask file the script names. **Assumption**: the PC draws every mask from its file. Android
  drew transition masks in code and never loaded `picture/mask/cross.png`
  [L: [The original engine's behaviour](../research/vita-port-lessons.md#the-original-engines-behaviour)], so the
  reference traces settle which masks the PC loads. Audio is Ogg Vorbis. Movies are WebM VP8
  [R: [pc-data "Images"](../research/pc-data.md#images), ["Audio and movies"](../research/pc-data.md#audio-and-movies)]
  [L: [Decoding and textures](../research/vita-port-lessons.md#decoding-and-textures)]. The Vita's movie player,
  SceAvPlayer, plays H.264 [L: [Movies](../research/vita-port-lessons.md#movies)]. **Assumption**: it plays no VP8.
  So movies are converted to H.264 MP4 by the installer (§1). Whether pictures are also converted at install waits on
  the art benchmark. Its picture candidates are the original WebP/PNG, raw, GPU-compressed and hardware JPEG
  (`sceJpeg`). **Assumption**: `sceJpeg` decodes tiles faster than the CPU. `symphonia` decodes Vorbis. The art benchmark
  also times the Vita's hardware audio decoder `SceAudiodec` on install-converted audio, with the re-encode's quality
  loss. Its codec list holds AT9, MP3, AAC and CELP, with no Vorbis (VitaSDK `psp2/audiodec.h`). Movie reads go through
  sceAvPlayer's file-replacement callbacks into the same chunked queue. **Assumption**: those callbacks keep up with
  playback. Hardware session 1 tests it.

### 2.3 Script interpreter and natives

- **The VM** runs `exec.dat` as is: 107 functions, 43 natives, opcodes per the corrected operand table
  [R: [splice "VM facts"](../research/splice.md#vm-facts)] [R: [pc-data "exec.dat"](../research/pc-data.md#execdat)].
  Natives bind by the script's own names
  [R: [script-natives Q2](../research/script-natives.md#q2-how-libmalieso-resolves-a-native)].
- **Natives that matter.** 16 natives have call sites in `data4`'s script. There `FrameLayer_SendMessage` (27,523
  sites) and `tag` (26,514) carry almost all behaviour [R: [script-natives Q1](../research/script-natives.md#q1-natives-called-by-the-18-script)].
  `qj_flag` starts as identity, the exact Android behaviour. PC QuickJump replay is a later feature decision
  [R: [script-natives Q4](../research/script-natives.md#q4-qj_flag-in-malie_fabulaexe)].
- **Waits are yields.** `System_Await`, `<wait>`, `<layerwait>`, voice waits and key waits make the VM return a wait
  condition. The frame step resumes the VM when the condition holds. **Assumption**: on the PC, voice waits and
  `getbgmtime` follow the audio clock. The lessons hold it from a static read, unverified at runtime
  [L: [Sound](../research/vita-port-lessons.md#sound)]. Marie logs each track's sample position as an input (§3.5)
  either way, so the design holds whichever clock the PC uses. The reference traces settle which clock Marie matches.
- **A step budget.** The VM runs until it yields or spends a per-frame instruction budget. **Assumption**: one frame's
  script work is far below 33 ms on the Vita. The Android VM is 32 KB of code. The profiler reports VM time per frame
  from hardware session 1.

### 2.4 Where the Squirrel title script fits

Squirrel is the scripting language the PC engine embeds for its title screen
[L: [The original engine's behaviour](../research/vita-port-lessons.md#the-original-engines-behaviour)]. Each Dies irae
edition has one live Squirrel script, `screen/title/title.nut`. `data4` ships its own, which overrides `data3`'s in the
merged index. `data4` also ships `screen/title.new` and `screen/title.old`, whose scripts are template leftovers that no
edition loads [R: [title-variants](../research/title-variants.md)]. `data3`'s script runs past 445 lines (its line 445
raises an error), and its API has 22 names (**measured (not in repo)**). Android replaced it with native code
[R: [route-select](../research/route-select.md)].

The `title` crate is Dies irae's title screen as native Rust, ported from `title.nut`, as light's own port team did. It
covers both editions' scripts (`data3`: seven buttons, `data4`: six
[R: [feature-gaps "Which title screens exist"](../research/feature-gaps.md#which-title-screens-exist)]), and the profile
picks which one runs. There is no title trait and no Squirrel interpreter, because one implementation needs neither. An
interpreter comes only when a later title needs Squirrel.

### 2.5 Scene and layer model

- **One layer tree** holds story layers (bg, chara, event, message window), screens loaded from SVG, and movies. The
  SVG dialect is the one in [R: [system-screens](../research/system-screens.md#the-svg-dialect)]:
  `image`/`use`/`g` with `transform` and `opacity`, `ui:button` states, `ui:scrollbar`, `ui:include`, `ui:custom` text
  areas, listboxes, `feBlend` screen and multiply filters, and `<animate>` on opacity. Quirks are spec. `use` ignores
  `x`/`y`. A page can repeat an id, and which entry the PC's hash table returns is not known
  [R: [system-screens "Elements"](../research/system-screens.md#elements)]. Marie takes the first entry in document order
  until the reference traces settle it (§7). A missing `#id` draws nothing
  [L: [The original engine's behaviour](../research/vita-port-lessons.md#the-original-engines-behaviour)].
- **Tweens are pure functions of frame time** (start, duration, easing, from, to). A tween starts on its first shown
  frame (§3.3).
- **Text** has two drawers, both fed by the core's UTF-16 decode (ruby `07 01`, italics `07 0F/10`)
  [R: [english-text](../research/english-text.md)].
  - **The story's own** (`scene::story`, `scene::page`): the page, the speaker's name and the backlog, made for the Vita's
    display, not copied from the PC. Bundled Literata and Literata Italic at 24 px (`FontSize` 20), light-hinted, with
    unrounded advances and the font's kerning, lines 35 px apart. Twelve symbols come from the player's AnticCezanne. A
    glyph stands at a quarter pixel across and a whole pixel down, and is drawn one texel to a pixel with its shadow
    baked beside it.
  - A page that does not fit its frame's box splits into screens (`engine::screens`): the script stands while the reader
    turns them, and the page stays one page to skip, auto, the read marks, the backlog and the saves.
  - **Baking.** The glyphs plain English draws bake once at boot, while the worker decodes the first frame's files. The rest
    bake two a frame ahead of the pages the lookahead finds. A glyph still missing on the frame that draws it bakes on that
    frame, so a letter is never absent. A full sheet starts over on a second texture.
  - **The screens' labels** (`scene::text::Labels`): AnticCezanne Pro M as the PC draws it. The PC lays out in a 25 px font,
    `(int)(FontSize 20 × 1.25)`, with advances `(horiAdvance + 63) >> 6` and no kerning, and draws bitmaps at
    `ceil(20 × 1.25 × back-buffer pixels per unit)` ppem (`0x62df4c`): 25 at 1280×720, 19 at 960×540. `glyph` matches
    the PC's captured bitmaps byte for byte at both sizes.
- **Effects and transitions**: blur, break, ef, hana, run, overlap, layers, chip, shake
  [L: [The original engine's behaviour](../research/vita-port-lessons.md#the-original-engines-behaviour)]. The overlap
  transition reads one capture target kept alive for the whole run, not one per change. In one old boot, 134 of 137
  framebuffers were per-change captures [L: [GPU](../research/vita-port-lessons.md#gpu-gxm-and-the-display)].
- **The draw list** is what crosses into the renderer. It holds ordered passes, each into the display or a capture
  slot. Each pass is a list of quads: texture handle, source rect, four destination corners, colour factor, blend mode
  and program. The original needs texture, colour, Gaussian blur and YUV programs, with alpha, additive and multiply
  blends. The PC data adds screen blend (`feBlend mode='screen'`)
  [R: [system-screens](../research/system-screens.md#the-svg-dialect)] and the mask transition. Every draw sets its full
  state, so no state leaks between draws. Leaked state caused the old port's black frames
  [L: [GPU](../research/vita-port-lessons.md#gpu-gxm-and-the-display)].
- **Logical space.** The profile gives the layout space. The scene scales it to the 960x544 display in the draw list,
  with no intermediate 1280x720 target. **Assumption**: PC screens lay out in 1024x576 units
  [R: [system-screens "Canvas"](../research/system-screens.md#canvas)] and scale by 0.9375 to 960x540 with 2 px bars.
  Two cases break the rule and need their own handling: some `data3` screens are a 960x540 design (for example
  `menu/layout.svg`), and the 18+ `title/title.svg` opens its scale wrapper and never closes it. How the PC uses its
  1024x600 `malie.ini` size and the 640x360 root is untraced
  [R: [system-screens "Canvas"](../research/system-screens.md#canvas)]. Build step 4 (§5) settles it against the
  reference, once the engine draws real screens.

### 2.6 Renderer and audio backends

- **GXM** (Vita) uses one 960x544 colour surface pair in CDRAM, with no depth or stencil
  [L: [GPU](../research/vita-port-lessons.md#gpu-gxm-and-the-display)]. A per-frame vertex ring never writes what the
  last frames read. The programs above are compiled on the host with open-shacccg, an
  open-source (MIT) reimplementation of Sony's shader compiler, and shipped as GXP, the Vita's compiled shader format.
  A shader open-shacccg rejects is compiled once with libshacccg (Sony's compiler) on a Vita instead. open-shacccg
  rejects some constructs, for example a constructed position with z = 0.5 (**measured (not in repo)**). So each shader
  is checked when added. **Assumption**: open-shacccg's GXP runs correctly on hardware. Hardware session 1 checks it. Movies draw through a `YVU420P2_CSC1` texture pointed at the decoder frame, one frame
  taken per draw, with at least 4 buffers [L: [Movies](../research/vita-port-lessons.md#movies)].
- **wgpu** (desktop) draws the same draw list. The development desktop reaches its GPU through Dozen (Vulkan over
  D3D12) under WSL. The instance uses `Backends::VULKAN | GL` with `InstanceFlags::ALLOW_UNDERLYING_NONCOMPLIANT_ADAPTER`
  set in code, because wgpu skips Dozen otherwise. It requests a `HighPerformance` adapter and logs the adapter, backend
  and driver at start. The engine refuses to start on a `DeviceType::Cpu` adapter, with no override. On Dozen the
  renderer matched a CPU float reference within 1 per channel, while llvmpipe missed it on 1,562 px
  (**measured (not in repo)**). Harness logs tolerate Dozen's "not a conformant Vulkan implementation" stderr line.
- **Desktop movies** use `vp8-decoder` and `matroska-demuxer` for video, and `symphonia` for the movie's Vorbis track.
  One engine clock drives both: frame n shows at n/30 s. A fallback decoder comes only when one is needed, and then it
  is libvpx in-process.
- **Audio** has one mixer output, the `audio` crate, with four channels and linear volume `v/100`
  [L: [Sound](../research/vita-port-lessons.md#sound)]. The channels are BGM, voice, SE (sound effects) and system
  voice. That split is Marie's design: one channel per sound kind the script and screens address. The original ran
  six sound threads into one output [L: [Sound](../research/vita-port-lessons.md#sound)]. The platform pushes decoded
  PCM into each channel's queue and keeps the BGM queue ahead from a chunked stream; the mixer runs at the files'
  44.1 kHz and does not resample.
  It publishes each channel's sample position and counts underruns. The mixer clamps, because some sound effects peak about 0.18 over full
  scale (**measured (not in repo)**). Movie audio comes from `sceAvPlayerGetAudioData` into its own 1,024-sample port
  [L: [Movies](../research/vita-port-lessons.md#movies)].

## 3. Threads and timing on the Vita

### 3.1 Threads

**Assumption**: the app gets three cores, and the fourth is the system's. The art benchmark creates threads with each
affinity mask. Lower priority numbers run first, and the scheduler is strict. VitaSDK pthreads start at 159. The old port's audio feed ran dry with 2 x 128-frame grains at
priority 160. Priority 150 with 512-frame grains gave 23 ms of slack, so Marie's mixer uses 512-frame grains at a
priority above every worker [L: [Sound](../research/vita-port-lessons.md#sound)]
[L: [Threads, priorities and locks](../research/vita-port-lessons.md#threads-priorities-and-locks)].

| Thread | Core | Priority (lower first) | Does | Never does |
|---|---|---|---|---|
| Audio mixer | 2 | highest of ours (proposed 64) | mixes tracks into 512-frame grains, `sceAudioOutOutput` | decode, allocate, lock with a waiter below it |
| Movie audio | 2 | just below mixer | `sceAvPlayerGetAudioData` into its port. Joined before `sceAvPlayerStop` [L: [Movies](../research/vita-port-lessons.md#movies)] | — |
| Frame | 0 | above all workers (proposed 96) | input, VM, scene, draw list, GXM submit, drain completions | read a file, decode, wait on a load (outside compare mode) |
| Audio decode | 1 | above I/O (proposed 120) | keeps BGM and voice rings ahead | — |
| I/O | 1 | proposed 140 | one queue of positioned reads of at most one chunk. After each chunk, picks the earliest need-by time | decode, read more than one chunk at once |
| Decode workers (2) | 1, 2 | lowest (proposed 160) | decrypt, decode PNG/WebP straight into texture memory | touch GXM state |
| sceAvPlayer internals | system | system | — | — |

The proposed numbers are placeholders ordered by deadline. Vita3K ignores priorities, so only hardware session 1 can
check them [L: [Threads](../research/vita-port-lessons.md#threads-priorities-and-locks)]. Every wait re-checks its
predicate, because wakes can be spurious. A screen's pending loads are cancelled or completed before the screen is
freed [L: [Threads](../research/vita-port-lessons.md#threads-priorities-and-locks)]. One I/O thread is deliberate. The
card is the bottleneck [L: [Card and file I/O](../research/vita-port-lessons.md#card-and-file-io)], and one queue orders
reads by need-by time instead of interleaving seeks. Chunking makes the order hold: a tile waits at most one chunk
behind music. The art benchmark tests one reader against two.

### 3.2 How loads stay off the frame thread

The frame thread only enqueues requests and drains completions. A layer whose texture is not ready is a **late layer**.
The trace counts it with its frame, path and ms late. Outside compare mode nothing blocks the frame thread on the card.
So the old engine's frozen frames of 355 ms-1.1 s
[L: [The engine clock](../research/vita-port-lessons.md#the-engine-clock-fades-and-timing)] cannot happen. Lateness
becomes a counted, visible defect.

### 3.3 The clock, and why fades never skip

- **Frame time is display time.** At 30 fps a frame flips every second vblank. The frame step evaluates the scene at
  `t` = the vblank at which this frame will be shown. It reads `t` from the display callback's counter, not from a wall
  clock mid-frame. In compare mode `t` is the frame number times 1000/30 ms (§3.5).
- **An animation starts on its first shown frame**, so its first frame shows its opening value. The old pops came from
  starting on the request frame and then losing frames to tile loads
  [L: [The engine clock "Fades that pop"](../research/vita-port-lessons.md#the-engine-clock-fades-and-timing)].
- **No clock cap.** When a frame misses its flip, the next frame shows the animation where it should be at that wall
  time. One frame is dropped, and the fade is not cut. The profiler counts each miss as a frame over 33.3 ms, with p50
  and p99 per scene type
  [L: [The engine clock "A useful profiler split"](../research/vita-port-lessons.md#the-engine-clock-fades-and-timing)].
  **60 fps** is the same model with a flip every vblank. It is enabled where the profiler shows headroom.
- **`System_SetFrameRate` is a frame-rate request.** The Android engine changes `Game_fps` from one scenario tag
  [R: [controls "Frame pacing"](../research/controls.md#frame-pacing)]. `data4`'s script calls no native of that name,
  and none of its 26,514 constant tag strings names `fps` or a frame rate (**measured (not in repo)**). If a tag turns
  out to request a rate, Marie treats it as a request inside the 30/60 model: 30 or 60 selects that flip rate, and any
  other value is an open item (§7). Tweens are time-based, so a rate change never changes a duration.
- **Scripted durations are exact.** A tag's declared `time=` sets the duration. The comparison checks declared values
  exactly and shown durations within one frame (§4).

### 3.4 How a scene change hides its loading

1. **Prefetch during reading.** A static pass in `vm` over `VM_CODE` (the script bytecode) and the string table builds
   the prefetch index at boot, on both platforms. **Assumption**: the pass fits the boot budget. The art benchmark
   times it on hardware. It lists,
   per message, what the script names before the next message. That covers tag strings, VM_DATA constants pushed
   before `tag` calls [R: [script-natives Q1](../research/script-natives.md#q1-natives-called-by-the-18-script),
   [splice "VM facts"](../research/splice.md#vm-facts)], and voice file names. Voice names sit in message text as
   `07 08 name 00`, with 27,325 voice starts [R: [english-text](../research/english-text.md)]. While the player reads
   message N, the I/O queue loads what message N+1 needs, voice included. At a choice or a flag branch, every possible
   next message's needs are loaded.
   Prefetch has **two tiers, sized by budget**. Read-ahead keeps compressed file bytes in a RAM budget as far ahead as
   it allows, nearest first, every branch within the budget. Decode-ahead turns only the next message or two into
   textures. The art benchmark sets both budgets: card speed sets how far reads must run ahead, and decode ms per
   picture sets how early decoding starts. In `data3` all 31,317 `tag` sites push a constant just before the call
   (**measured (not in repo)**). For the 3 multi-argument sites only the last argument was checked. In `data4` all 26,514
   `tag` sites push a constant string (**measured (not in repo)**).
2. **Transitions start ready.** When the script starts a scene change, the old frame is captured into the capture slot
   in one draw. The new layers are requested if not already resident. The transition's start time is set when the new
   layers' chosen DZI level is resident. The old screen stays live meanwhile. A music change at the same moment does not
   delay this, because only its first chunks are urgent (§2.2).
3. **A late start is a logged defect, with a target of zero.** The scoreboard budget is "fades play in full; a late
   start is a logged defect, target zero" ([scoreboard](scoreboard.md)). When step 2 waits, the trace marks a late
   start with its duration. The delayed start is the only fallback, because it keeps the fade whole. Marie never holds
   frames to draw coarse tiles, and here no coarse picture is drawn. The fix for a recorded late start is better
   prefetch.
4. **Budget.** The art benchmark checks the scoreboard's scene-change budget
   ([scoreboard](scoreboard.md)). A full-screen change is one CG at the chosen level plus sprites. It must read and
   decode within the shortest common transition: 250 ms. That is the 5th percentile of the 4,065 non-zero `time=`
   values on `data4`'s `<cg>` tags (minimum 10 ms, median 1,000 ms). Another 916 `<cg>` tags are cuts with time 0, and
   only prefetch hides their loads (**measured (not in repo)**). **Assumption**: a `time=` value with no unit is in
   milliseconds, like the values marked `ms` (only 3 non-zero `<cg>` values lack a unit, so the 5th percentile holds either way). The benchmark times it alone and with the largest BGM
   (16,826,898 B) queued first. Skip mode draws about 15 fps with transitions 1-12 frames apart
   [R: [controls "Frame pacing"](../research/controls.md#frame-pacing);
   L: [GPU](../research/vita-port-lessons.md#gpu-gxm-and-the-display)], so skip prefetches deeper.

### 3.5 Inputs, the input log and compare mode

Per frame, the inputs are `t`, input events, load completions (request id, result) and each track's sample position.
`engine` writes them, one line per frame, to an **input log** beside the trace. Nothing else enters the core. So a log
replays to the same draw lists and trace on any platform, a hardware session's included. Two inputs depend on the
platform. One save load took a 99 ms load frame in Vita3K and 3-4.6 s of black on hardware
[L: [Card and file I/O](../research/vita-port-lessons.md#card-and-file-io)]. So a load-gated transition starts on
different frames per build. **Compare mode**, a switch in both platforms, fixes those two inputs:

- **Loads finish on a fixed frame.** A request made in frame N completes before frame N+1's step, however long it takes.
- **The audio clock is the frame clock.** A track's position advances 1,600 samples (48 kHz at 30 fps) per frame since
  it started. A voice wait ends on the frame where that position passes the voice's decoded length. Nothing reads a
  device position.
- **`t` is the frame number times 1000/30 ms**, not the vblank counter.

How desktop and Vita3K line up under compare mode:

- **Frames.** Both run the same save and input log, so frame N gets identical inputs and an identical draw list on both.
  The `frame` event carries a draw-list hash. `frame-compare` checks the hashes, then the pixels. Equal hashes with
  different pixels is a renderer difference. Different hashes is a core bug.
- **Traces.** Compare-mode traces from two platforms match exactly, `t` and `f` included. Against the PC reference,
  compare-mode shown durations hold no load lateness. So §4.3 step 4 checks script timing alone. Lateness is measured
  in normal mode, from `late` events on hardware. Headless `cargo test` runs in compare mode, so voice waits end.

**Test** (after build step 4 in §5): play one overlap transition as is, and again with 50 ms injected per read. Compare
mode must not differ.

## 4. The behaviour trace

### 4.1 Who writes it

- **The reference** is `malie_fabula.exe` from the official 18+ patch, PE timestamp 2017-12-26
  [R: [pc-data "The two PC exes"](../research/pc-data.md#the-two-pc-exes)]. A developer on the Windows host starts it,
  launched from WSL, with a proxy `version.dll`. The proxy turns on the engine's own debug log and hooks `tag` and the
  native dispatcher. It hooks VM opcode `0x2D` for script-function calls (`_ms_message`, `MALIE_*`). It scales
  `timeGetTime`, and it boots a scene from a save given as argv. This exe has no `.bind` section (the
  SteamStub DRM wrapper) and no `steam_api.dll` import, and it runs `data4`'s script only. The Steam release's
  `malie.exe` (PE timestamp 2025-01-03) carries a `.bind` section and imports `steam_api.dll`
  [R: [pc-data "The two PC exes"](../research/pc-data.md#the-two-pc-exes)], so it is wrapped and needs the Steam client.
  `malie_fabula.exe` starts only when the Amantes amentes global save has `g_ex`
  [R: [pc-data "Route-clear gate"](../research/pc-data.md#route-clear-gate)], so the setup writes a prepared save. Hook
  addresses are found in this exe by their string anchors. Revisit the choice when `data3` needs a behaviour this exe
  cannot show, or when the Steam `malie.exe` proves to behave differently.
- **Its scope** covers Dies irae ~Acta est Fabula~ (`data4` mounted over `data1`-`data3`), the reference edition and the
  scoreboard's first section. Amantes amentes (`data1`-`data3` alone) needs a reference run of the Steam exe and comes
  later.
- **The recorder crate** is Rust on `i686-pc-windows-gnu` with the MinGW linker. It uses inline hooks with `detour`
  0.11.1, a hand-written IAT patcher on `windows-sys`, and exports forwarded from a `.def` file. A one-run smoke test in
  a stub 32-bit exe comes before the game. The recorder also captures the PC's rendered glyphs: the
  FreeType output per glyph, or the glyph atlas texture (§6).
- **Marie** emits the same events at the same semantic points. `vm` emits every script-function call (opcode `0x2D`)
  and the `label` and `msg` anchors. `natives` emits the `tag` native's input string and every native call. `engine`
  adds events only Marie knows: frames and late loads.

Both traces are written at the script's calls into the engine. So they compare without matching the original's
internals. Comparisons are behavioural.

### 4.2 Format

The trace is JSON Lines, one event per line. A hand-rolled writer writes it on both sides, so neither the engine nor the
DLL takes a dependency for it. The header line names the producer, inputs and mode. Every other line is one event.

```
{"v":1,"producer":"marie|pc-ref","mode":"normal|compare","title":"dies-irae","edition":"data4","exec_sha":"a2f352d3…","build":"<git or exe sha>","start":"label:<name>|save:<file>"}
{"seq":812,"t":51233,"rt":12808,"f":1537,"k":"tag","name":"effect","attrs":{"time":"500","type":"overlap"}}
```

Fields:

- `seq` is a per-trace counter.
- `t` is engine time in ms, unscaled. On the PC it is the scaled `timeGetTime` divided back by the scale factor. In Marie
  it is frame time (§3.3).
- `rt` is real host ms, PC only, for audit.
- `f` is Marie's frame number, absent on the PC.
- `k` is the kind.

Anchor kinds: `label` (name), `msg` (string-table index and the FNV-1a 64 hash of the UTF-16 text, with no text per the
spoiler rule), `choice` (option count, picked index), `screen` (open or close, SVG path), `save` and `load` (slot).

Other kinds: `tag` (name, and attributes: paths, ids, declared `time=`), `native` (name, and arguments as ints or VM_DATA
offsets), `call` (script function name, such as `MALIE_SOUND`), `wait` (begin or end, kind: time, key, voice or layer,
declared ms), `sound` (track, op, path, volume), `flag` (name, value) and `input` (injected key or touch). Marie alone
writes `frame` (draw-list hash, draws, late layers, CPU ms per stage) and `late` (path, ms late).

**Assumption**: the PC hooks reach every kind above except `frame` and `late`. `wait` end times on the PC need the
`System_*` native returns, which the dispatcher hook sees. The recorder's first slice proves it.

### 4.3 Alignment and diff

1. Split both traces at anchors (`label`, `msg`, `choice`, `screen`, `save`, `load`).
2. Align the anchor sequences with a Myers diff. An unmatched anchor is a divergence. The diff reports it with its
   `seq` and stops there, because everything after a control-flow split is noise.
3. Inside each matched segment, compare the ordered `tag`, `call`, `native`, `sound` and `flag` streams exactly, after
   normalising path case and attribute order.
4. Timing: declared durations must be equal. Shown durations must agree within one Marie frame, 33.3 ms, with Marie's
   trace taken in compare mode (§3.5). A shown duration is a `wait` begin to end, or the `t` between anchors under auto
   mode. Voice waits are excluded on the PC when its clock is scaled, since DirectSound plays at real speed.
5. Output: the first divergence with five events of context on each side, and per-kind match counts. The counts fill
   the scoreboard's cells.

Traces carry labels, ids, paths and hashes only, per the spoiler rule in [CLAUDE.md](../CLAUDE.md). Debug output with
script text stays out of every report
[L: [The original engine's behaviour](../research/vita-port-lessons.md#the-original-engines-behaviour)].

### 4.4 Frames: desktop against Vita3K

- Both builds render the **same draw list** for frame N. In build step 3 (§5) that is the hand-built draw list. Later it is
  the engine's own output for one save and input log in compare mode (§3.5), checked by the draw-list hash first.
- The desktop reads its render target back to PPM. On the Vita side the eboot does it: `platform-vita`, in compare
  mode, reads its own colour surface after `sceGxmFinish` at a requested frame and writes a PPM under `ux0:data`. The
  same eboot does this under Vita3K and on hardware. `tools frame-compare` passes at a maximum difference of 1 per
  channel outside a 1 px band around quad edges. It reports the differing pixel count. A first GXM triangle slice met
  this bar (**measured (not in repo)**).
- Vita3K proves pixels, bytes, uploads and draws, not time ([lessons intro](../research/vita-port-lessons.md)). Its
  OpenGL surface cache can show stale colours
  [L: [Vita3K quirks](../research/vita-port-lessons.md#vita3k-quirks)]. So a mismatch is checked against its Vulkan
  backend before it counts as our bug.

## 5. Build order, riskiest first

| Order | Step | Builds | Proves | Kills the design if |
|---|---|---|---|---|
| 1 | Art benchmark, hardware session 1 | `format` (LIBP, CFI, DZI), `codec` (PNG, WebP, Vorbis), `res` v0 (chunked queue), `platform-vita` v0 (sceIo pread, threads with affinity, GXM textured quads), `art-bench` | Card MB/s (the unverified 2.9) per chunk size. Ms per tile for read, decode and draw, per candidate format, hardware JPEG included. Rust against C decoders. `symphonia` against `SceAudiodec`. open-shacccg GXP on hardware. Level-1 sufficiency. One full-screen change against the shortest transition, alone and behind the largest BGM. Cores available. Priority behaviour. sceAvPlayer video-only and with audio, via file-replacement callbacks: the install-time converter adds a silent track only if the Vita rejects video-only. The prefetch pass's boot time | no candidate format reads and decodes a full change within the shortest common transition (250 ms, §3.4). Then the read-ahead tier must cover every change, and the design question becomes how far ahead reads must run and their RAM cost |
| 2 | Recorder | recorder crate (`detour`, smoke test first, glyph capture), `trace` writer, the `tools` trace reader | The PC route works, the trace kinds are reachable and the PC's glyphs are captured | the hooks cannot see waits or tags. Then the trace shrinks to what the debug log gives |
| 3 | Draw-list replay, hardware session 2 | `gfx`, `render-wgpu`, GXM renderer behind `gfx::Renderer`, `scene` v0 (layers, tweens, overlap transition), a `tools` command that builds the draw list of one real scene change (real pictures by path and a real transition), `tools frame-compare` | The draw list carries a real scene change. Both renderers agree. GXM meets 33.3 ms for it on hardware | GXM cannot draw a real change in budget. Then the draw list design changes before anything is built on it |
| 4 | Interpreter, in parallel with screens | `vm`, `natives`, thin `engine` with input log and compare mode, headless desktop runs, `trace diff` | Labels, messages, tags and waits match the reference for whole scenes. The §3.5 test passes. The logical space (§2.5) matches the reference's frames | — |
| 5 | Screens | `scene` SVG model and widgets, `title` | Title, menu, config and save/load match traces and frames | — |
| 6 | Text, sound, saves, movies, in the order the traces show | glyph atlas, mixer and rings, `saves`, sceAvPlayer path | Each scoreboard row moves. Hardware session 3 runs at the title screen plus one full chapter | — |
| 7 | Playthrough, hardware session 4 | — | A full playthrough at a locked 30 fps with no game-breaking bug: no crash, hang, soft-lock, lost or corrupt save, wrong branch, or missing text or voice. One full sweep against the reference before release | — |

The art benchmark uses product crates, but only the parts it needs: no VM and no scene. Build step 3 replays a hand-built
draw list of one real scene change on both renderers, not the engine. Each proof stays small. The riskiest unknown, Vita throughput, comes before the largest body
of work.

## 6. Dependencies

Decided: **the glyph rasteriser.** Stock FreeType loads each outline: `FT_LOAD_NO_HINTING`, CFF stem darkening on at
FreeType's default parameters. `glyph::raster`, a safe-Rust port of FreeType 2.7.1's 32-bit smooth rasteriser,
renders it. The PC renders with FreeType 2.7.x's rasteriser, and four rounding and flattening changes since 2.8 move
stock FreeType's own render by up to 30/255. Outlines are byte-identical from 2.7.1 to 2.15.0. The pairing matches all
65 glyphs of the PC capture byte for byte: box, advance and every coverage byte, on the desktop and in Vita3K
(`art-bench` `glyphs` step, `art-bench/tests/pc_glyphs.rs`). `glyph/tests/synthetic.rs` pins the rasteriser to 2.7.1's
bytes without game data. `swash` and a patched FreeType were the alternatives: `swash` matches only modern FreeType's
rounding, and a patch to `ftgrays.c` needs a private FreeType build on both platforms and a rebase per upgrade. On a
FreeType upgrade, hash both fonts' outlines: a change there is the one way the pixels can move.

| Part | Dependency | Why |
|---|---|---|
| desktop platform | `winit`, `cpal`, `gilrs` | window, audio out and pads on the desktop |
| desktop renderer | `wgpu` | one renderer over Vulkan (Dozen) or GL |
| `codec` | `png` 0.18.1, `image-webp` 0.2.5 | pure-Rust PNG and WebP. The art benchmark times C libpng/libwebp as the speed bar. C replaces Rust in `platform-vita` only if Rust is slower |
| `codec` | `symphonia` 0.6.1 (MPL-2.0) | Ogg Vorbis decode. Tremor replaces it in `platform-vita` only if the art benchmark shows it misses budget |
| desktop movies | `vp8-decoder` 0.1.3, `matroska-demuxer` 0.8.2 | WebM VP8 video in-process, on the engine's clock |
| `glyph` | `freetype-sys` 0.23.0 (MIT; FreeType under the FTL) | glyph loading and stem darkening. The desktop compiles its bundled FreeType 2.13.2. The Vita links VitaSDK's stock FreeType 2.14.3 through the SDK's pkg-config files (`.cargo/config.toml`), so no FreeType is built for the Vita. Credit: "Portions of this software are copyright © The FreeType Project (www.freetype.org). All rights reserved." |
| `tools` | `serde_json` | the trace reader, aligner and differ. `trace` and its writer stay dependency-free |
| `install`, later `res` | `lz4_flex` 0.11 (MIT) | LZ4 blocks of the picture packs: pure Rust, decodes at memory speed |
| `install` | `texpresso` 2.0.2, `sha2` 0.10 | BC1/BC3 encode of the picture packs, and the install manifest's SHA-256s |
| `converter` | `rfd` 0.17 | the folder windows, on Windows and Linux |
| `converter` | `flate2` 1.1, `png` 0.18, `crc32fast` 1.5, all in the lock file before | unpacking its own FFmpeg, the home screen's PNGs, and the zip they are added to |
| build | FFmpeg n9.0.2 and x264 b35605a (GPL-2.0 or later) | the `ffmpeg` and `ffprobe` programs inside a release's converter, built by `tools/build-encoder.sh` with only the parts `install` uses |
| `install` | `rustix` 1.1 (Unix) | a disk's free bytes, which std does not give |
| `platform-vita` | `vitasdk-sys` 0.3.3 | Vita SDK bindings. Our own bindgen covers only what it lacks |
| build | open-shacccg (MIT, **measured (not in repo)**) | compiles the GXM shaders to GXP on the host |
| recorder | `detour` 0.11.1, `windows-sys`, MinGW i686 | inline hooks, the IAT patcher and the 32-bit Windows target |
| art benchmark only | VitaSDK `libwebp` package | the C speed bar for WebP |
| later | `camellia` (RustCrypto) | the cipher of pre-CFI titles. Not needed until one is ported |

## 7. Assumptions in one place

Storage and loading:

| Assumption | Settled by |
|---|---|
| Card read speed (2.9 MB/s unverified) and index read at boot under 2 s | art benchmark |
| A card read in flight cannot be pre-empted, so chunk size bounds an urgent read's wait | art benchmark: an urgent tile queued behind a long read |
| 64 KiB reads reach near full card speed. A full change fits 250 ms behind the largest BGM | art benchmark, hardware session 1 |
| A `time=` value with no unit is in milliseconds, like the values marked `ms` | reference traces of tags with unit-less times |
| The prefetch pass over the script fits the boot budget | art benchmark, timed on hardware |
| DZI level 1 suffices for pictures on the Vita | art benchmark against real layouts |
| Tag arguments are VM_DATA constants: holds for `data3` and `data4` (**measured (not in repo)**), other titles unchecked | `tools` sweep per title |
| Every voice a message plays is named by `07 08` in its text | `tools` sweep: voices found against voice files |

Vita platform:

| Assumption | Settled by |
|---|---|
| Every Vita model gives the PCH-1000 memory pools (365 MiB user RAM with `ATTRIBUTE2=12`, 112 MiB CDRAM, 26 MiB phycont) | a hardware session on a second model |
| Three cores for the app. The proposed thread priorities avoid starvation | art benchmark, hardware session 1 |
| `sceJpeg` decodes tiles faster than the CPU decoders | art benchmark |
| `SceAudiodec` (AAC or MP3) decodes install-converted audio within budget, at an acceptable quality loss | art benchmark |
| SceAvPlayer plays no VP8, so movies need H.264 | hardware session 1, one VP8 file |
| SceAvPlayer plays a video-only MP4. If not, the converter adds a silent track | hardware session 1 |
| sceAvPlayer file-replacement reads keep up through the chunked queue | hardware session 1 |
| open-shacccg's GXP runs correctly on hardware | hardware session 1 |
| One frame's VM work is small | frame profiler, hardware sessions 1-2 |

Reference behaviour:

| Assumption | Settled by |
|---|---|
| PC voice waits and `getbgmtime` follow the audio clock (static, unverified at runtime) | reference traces: wait ends against `timeGetTime` |
| The PC draws every transition mask from its file | reference traces of mask transitions |
| A repeated SVG id resolves to its first entry in document order | reference frames of the pages with repeats |
| 1024x576 logical layout scaled to 960x540, with the 960x540 screens and the unclosed `title.svg` wrapper handled apart | build step 4 against the reference |
| No tag requests a frame rate other than 30 or 60. Any other value becomes an open item | reference `tag` traces |
| PC hooks reach every trace kind | recorder first slice |
| Compare mode removes every platform difference from the draw list | the §3.5 test |
| `glyph` matches the PC's glyphs beyond the 65 captured, and on hardware as in Vita3K | a wider recorder capture (other sizes, italics, ruby); a hardware run of the art-bench `glyphs` step |
