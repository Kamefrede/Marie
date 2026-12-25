# Session 4: the full playthrough, when the release is ready

An unattended session comes first: `tools/hw-session.sh stage` and `run MARIE0001` play scripted runs on the release and read the numbers
below (run book: `~/.cache/marie/evidence/session-4-prep/runbook.md`). What it cannot settle is the owner's. The owner plays the release build on a retail Vita, and the build writes down what
it measures. This sheet lists what that playthrough settles by itself, with the number that passes. What it lists has only been
measured in Vita3K, on the desktop, or on paper.

The Vita's earlier sessions: hw1 (2026-12-18/19, `art-bench`), the prototype and the midpoint session (2026-12-20, `vita-app`).

## What the playthrough measures

| What | Row | Read from | Passes when |
|---|---|---|---|
| Pace | 98 | `grains.txt` in the run folder, `frame-pace/scripts/pace.py` | after the first second: 29.97-30.03 frames a second of process time, 2.85-2.89 grains a frame, 0 drawn frames more than one frame late outside loads |
| Frame cost | 17, 55, 82 | `frames.csv` | no frame on show for more than two vblanks (`flipped_vcount`), which counts the GPU's time too: a crossfade on a full scene, filtered pictures, the edged page and choice, and a screen open over the story among them |
| Picture changes | 55, 74 | `frames.csv`, late starts in `trace.jsonl` | 0 late starts |
| Texture memory | 104, 179 | last row of `memory.csv`: `tex_failed`, `tex_main_refused`, `tex_waits`, the `tex_*_peak` columns; the least `user`, `cdram` and `phycont`; `log.txt` | `tex_failed` 0 and no `no memory left for a texture` line; `tex_main_peak` at most 201,326,592; `user` and `cdram` never under 33,554,432. Vita3K refused main memory 12 times in a long skip for want of addresses, and CDRAM took them (mem-1): only a Vita can say whether its kernel refuses as often |
| Smoothing of shrunken pictures | 74 | one screenshot of the title at rest, `tools frame-compare` against the desktop's frame | within 2 of 255: the GPU blends the tiles' second level. Vita3K's GL backend never does (row 102: up to 59 off at edges), so only a Vita can say |
| Sharpness in 4:3 | A24 | a screenshot of a still, detailed picture in 4:3, `tools frame-compare` against the desktop's frame | within 2 of 255: the GPU takes the -3/8 level bias. Vita3K ignores levels, so only a Vita can say |
| Exact pictures | 101, 102 | `frames.csv`, resident bytes | the app's own fallback never runs, or runs only where the frame would pass 33.3 ms |
| Opening a screen | 5, 42, 51 | `frames.csv` from the button press | its 21-44 packs are in before its fade starts; Load/Save (2.69 MB, 38 packs) is the largest, predicted at 254 ms of reading; `packs.dat` is open already, where a file for each pack took 12 ms each to open |
| Mixer | 46, 77 | `underruns.csv` | 0 underruns, with a track fading under a new one, a voice and four effects at once |
| Movies | 60, 98 | `movies.csv`, `frame-pace-14/scripts/movie_frames.py` and `loop.py` | file time leads the clock by 0-34 ms after the first second; a movie played once holds its last packet; `mv_11` loops every 6,033 ms, one frame either way; a second take waits on the GPU a handful of times a movie, not once a frame |
| First draw of new pictures | 55 | `frames.csv` `submit_gpu_wait_us` on the frame after a load and after Save's open | under 33.3 ms; Vita3K waits 78 ms and 89 ms there (vita-checks-5 v2, frames 355 and 418), likely its host's first use of the textures |
| The system keyboard | 51 | the comment field's keyboard over our frame, `frames.csv` under it, the slot after Confirm | our frame shows under it, no frame passes 33.3 ms, the slot shows the text; Vita3K draws none of ours (`sceCommonDialogUpdate` unimplemented) |
| A first open against a second | 5, 51 | `frames.csv` at the title's Load, Config and Extra and the menu, each opened twice | both under 33.3 ms; Vita3K takes 32 to 96 ms on the title's first opens and 5 to 10 on the second, with neither the parse nor the pictures the cause (vita-checks-11), likely its translation of code run for the first time |
| A missing save folder | 51 | `tty.txt` on a first boot | no `saves` error: Vita3K answers ENOTDIR, which ours reads as no slots since 0b8e88eb |
| Frames of our own work | 98 | `frames.csv`: `step_us`, `typeset_us`, `upload_us`, `apply_us` beside `commands`, `layouts`, `letters`, `baked` | under 33.3 ms on: the opening film's start (227 in the bench), the film to the first page (475), each film after another under a skip (1108, 1525, 1554), a page of many letters (979). `baked` stays under 7. `memory.csv` `heap_arena` stays under the heap's size |
| Suspend | 98 | `frames.csv`, `tty.txt` | below |
| The PS button in a movie and in the story | 60, 98 | press it, wait 10 s, come back; `frames.csv`, `tty.txt` | the movie or the page goes on where it stood, its sound with it, no error; nothing has ever run this, Vita3K included |
| A system overlay | 98 | the volume bar, a notification or the battery warning over a page with a running fade | the game goes on under it, no frame passes 33.3 ms, no input leaks through |
| The start check | R10 | `tty.txt`, `install check` | a few ms: two sizes and two reads of 1 KiB, no message, the title follows |
| The copy to the card | R8 | a clock | the time of 4.8 GB in three files, for the README |

Scripts are in `~/.cache/marie/evidence/`.

A player's run reads `ux0:data/marie/dies-irae/` and writes no `out/` files. For the numbers above, the run needs the file `bench`
in `ux0:data/marie-bench/`, and the data in that folder too (step 6 below).

## Steps

The PC's side is ready when `marie-converter` has written `data/` and `Dies irae.vpk` (README.md). Steps 2 to 7 are on the Vita, in
VitaShell.

1. On the PC, check that the folder is whole: run the converter again. It says every file was already there.
2. Keep old saves. If `ux0:data/marie/saves` exists, move it to `ux0:data/marie/dies-irae/saves`. A save of another format version
   does not load ([saves.md](saves.md)), so an old one may show no slot.
3. Free the space: delete what earlier builds left in `ux0:data/marie/`, that is `data1.dat` to `data4.dat`, `install/`, `game.dat`,
   `manifest.sha256` and `log.txt`. In `dies-irae/`, delete `data/` and `install-checked.txt`, and leave the rest. Do the same in `ux0:data/marie-bench/`, except `out/` and `prev/`.
4. Copy the PC's `data` folder and `Dies irae.vpk` to the top of `ux0:` over USB. Time the copy: it is row R8's number.
5. Install the VPK. Delete the old `lang-check` bubble. Look at the new bubble and its LiveArea page, which no emulator run has shown.
6. For the first chapter, measured: move `game.dat`, `packs.dat` and `manifest.sha256` from `ux0:data/marie/dies-irae/` into
   `ux0:data/marie-bench/`, and add there an empty file `bench` and a `frames.txt` that holds a large number,
   such as 100000. Without `frames.txt` the run ends after 3,000 frames. Pull `out/` afterwards.
7. For the rest, as a player: move the three back and delete `bench`. The first start checks the folder and shows the title.
   `log.txt` must not exist at the end.

## The one step only the owner can do: a suspend

vita-agent cannot suspend a Vita. On a text page with music: press the power button, wait about a minute, press it again, play on.

- Passes when the music goes on where it stopped, every read after the resume succeeds, and no drawn frame is more than one frame
  late after the resume's first second.
- The step of `at_us` across the sleep says whether the process clock counts a sleep. Either answer passes.
- `sceIoPread` failing after the resume means open files do not survive a suspend: every read must then reopen its file once.

## Before the session

- Everything on the Vita is out of date: the archives, the install folder, the saves' place and both VPKs. Steps 2 to 5 replace them.
- `tools/hw-session.sh check` lists what is on the Vita. `stage`, `install` and `run` each start a job and return at once: wait until
  `status` says it ended before the next.
- `tools/hw-session.sh poweroff` ends the session once no app runs.
- When a number above fails, `tools/art-bench-plan.sh new` writes the `art-bench` steps that take it apart (crossfades, filters,
  picture formats, the mixer).
