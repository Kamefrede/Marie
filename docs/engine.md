# How Marie is built

Marie runs the game's own script and draws it anew. The core is the same on the Vita and on the desktop. It does no I/O, starts no threads and reads
no clock: a platform gives it the time, the input and the loaded pictures, and takes back a draw list and sound commands.

## Crates

| Crate | Job |
|---|---|
| `format` | parses the game's files and Marie's own, and splices the Steam version's script into the 18+ patch's |
| `codec` | decodes PNG, WebP and Vorbis, cuts pictures into tiles |
| `res` | the merged archives and the queue of reads |
| `vm` | runs the script's bytecode |
| `natives` | the script's built-in functions (natives), as commands and waits |
| `scene` | layers, moves, transitions and text, as a draw list |
| `engine` | the frame step, the screens, skip, auto and backlog (the pages read) |
| `title` | the title screen |
| `saves` | the bytes of saves and the system file |
| `audio` | the mixer |
| `glyph` | glyphs through FreeType |
| `gfx` | the draw list and the renderer's interface |
| `texture-memory` | which of the Vita's memories a texture takes |
| `trace` | the record of what a run did |
| `platform-vita`, `vita-app` | the Vita's system calls, and the app |
| `render-wgpu`, `platform-desktop` | the desktop's renderer, and the program `marie` |
| `install`, `converter` | the conversion, and the program a player runs |
| `tools`, `test-script`, `desktop`, `art-bench` | checks, made-up scripts for tests, renderer probes, Vita benchmarks |

Only `platform-vita` and `glyph` may hold unsafe code.

## A frame

1. The platform collects every pad and touch sample since the last frame and hands them to the engine.
2. Finished loads go in.
3. The VM runs until the script waits or its budget for the frame is spent. Natives give commands, and the commands change the scene.
4. The scene gives a draw list for the frame's time. Each quad names its texture, corners, colour, shader and blend.
5. The renderer draws the list, with GXM, Sony's graphics library, on the Vita and wgpu on the desktop.
6. The sound commands go to the audio thread.

The same script, input and times give the same draw list on both platforms.

## The clock

A story frame lasts two of the Vita's screen refreshes (vblanks), so the story runs at 29.97 frames a second. An early frame waits for its vblank. When the screen is past a
frame, the frame is stepped and not drawn, so a late frame never makes a fade longer. A suspend does not count as time.

## Threads on the Vita

A lower number runs first.

| Thread | Core | Priority |
|---|---|---|
| mixer | 2 | 64 |
| frame | 0 | 96 |
| audio decode | 1 | 120 |
| reads | 1 | 140 |
| picture loads | 2 | 160 |
| saves and log | 1 | 170 |
| uncompressed pictures | 2, 1 and 0 | 190 |

The frame thread never reads the card. A movie adds a thread for its sound, and the Vita's player adds its own.

## Loading

The converter writes `game.dat`, with the game's files and the spliced script, and `packs.dat`, with the pictures and movies in the Vita's formats.
`manifest.sha256` lists both. At start Marie checks each file's size and last 1,024 bytes against it.

A story picture is stored as tiles in BC1 or BC3, which the GPU reads compressed, with a half-size level, packed with LZ4. The screens' pictures are RGBA8.

While the player reads, the engine looks two pages ahead and asks for the pictures the script will show. A picture that is still late holds its transition
back, with the old screen in view. The uncompressed pictures are decoded last. Each replaces its compressed one only out of view.

## Memory

Pictures take up to 192 MiB of main memory, then video memory. Past that, the pictures longest unused go first, never one on screen. Movies have blocks of
their own, taken at boot. The heap is 80 MiB. A texture is freed once the GPU has finished the last frame that drew it.

## Sound and movies

The mixer runs at 44.1 kHz in blocks of 512 samples. Music, effects and voices are streamed from the card and decoded a packet at a time. The screens' sounds are decoded at boot.

The converter turns movies into H.264, which the Vita's own player decodes. The Vita plays one at a time. A movie's sound is stretched to the story's clock, and
its pictures follow the sound. A silent movie of two seconds or less is stored as pictures and needs no player.

## Saves

Each slot is a file: `MRSH`, a version, a checksum, what the save screen shows, then the save: `MRSV`, a version, and the
state of the VM, the page, the backlog and the commands that rebuild the screen. `system.msy` holds settings, read marks, past choices and the gallery.

A write goes to a new file, and the old one stays until the new one is whole. A damaged system file is replaced by the one before it.

- A change of a save's bytes raises `saves::VERSION`. A released version keeps a loader and its stored file in `crates/saves/tests/`.
- A save names its script by a hash and does not load in another. A change to `format::splice` or to `data4`'s script makes every save unusable.
- A new section of `system.msy` needs no new version: a build that does not know a section writes it back unchanged.

## Differences from the PC

Made for the Vita:

- The story text is Literata at 24 pixels, with a true italic. A page too long for its box splits into screens and stays one page to skip, backlog and saves.
- The screen is 960x540 with two black rows above and below.
- The game runs 0.1 % slower than on the PC.
- The buttons and gestures are the Vita's. R ends a movie where the PC wants Shift and Ctrl.
- In 4:3 the menus stay at full size.
- A fast skip never waits for a picture: the last whole scene stays until the next one is complete.
- A movie that is skipped never opens.
- A failed save, a damaged save and a damaged system file each show a notice.
- PC saves do not load.

Added:

- The extra stories of the Steam version, Amantes amentes, with their Story button and their pictures in Extra.
- A few extra scenes, behind a switch in the settings.
- Route selection on New Game, once a route is unlocked.
- The Amantes amentes title screen, once unlocked.
- A switch for the 18+ scenes.
- Options picked before in another colour, with the setting for read text.
- A second opening movie and pictures missing from the PC's gallery.
- Marks for the page wait, auto and skip.
