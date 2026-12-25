# The Vita session: what is left to check by hand, and what a later build repeats

Session 4 played 11 scripted runs of the release on a retail Vita on 2026-12-25. Their numbers are in the
[scoreboard](scoreboard.md). This sheet holds what those runs could not settle. "Row" is the scoreboard's row.

## The owner's list

Install first (last section), then play as a player: no `bench` file. Note what differs from "right".

| Do | Right when | Row |
|---|---|---|
| Look at the bubble and its LiveArea page | the D of the logo on its sky; the page shows the title's frame | A11 |
| Try each button and each flick at a page, a flick at a choice, the three-finger hide, R tapped and held | each does what README.md says | 40, A14 to A16 |
| Read a page in the short box, one in the tall box, one with italics | the letters are sharp and easy to read | A1, A22 |
| Press R during the opening film | the film ends there and the script goes on | 7 |
| Open Save, write a comment with the system keyboard | the slot shows the comment and the right thumbnail | 51 |
| Turn Config's tabs, play the movie preview | picture and sound agree | 54 |
| On a page with music, press the power button, wait a minute, wake the Vita | the music goes on where it stopped, and so does the page | 98, 137, 138 |
| The same in a film with speech | picture and sound agree. Row 196 comes first: a film's start is out of step without a suspend | 98, 139 |
| Press the PS button on a page and in a film, wait 10 s, come back | both go on where they stood | 98, 137 |
| Hold Cross, press the PS button, come back, let go of Cross | the page does not turn | 136 |
| Raise the volume bar while a fade runs | the fade goes on under it, and no press reaches the game | 98 |
| Leave auto running past the standby time, then leave a page alone | only the page lets the Vita sleep | 135 |
| Time the copy of the `data` folder over USB | a number for README.md | R8 |
| At the end, look for `ux0:data/marie/dies-irae/log.txt` | the file does not exist | R11, R15 |

## One run still to make: screenshots

No screenshot has been compared yet. One run takes them all: a Vita screenshot of each scene, and `tools frame-compare` against the
desktop's frame of it. Right is within 2 of 255.

- The title at rest: the GPU blends the second level of shrunken pictures (74).
- A still, detailed picture once its exact copy is in (101, 102), and the same one in 4:3 (A24).
- A frame of `mv_09` (10), the prologue's mask sweep, frames 676-685 (16), and `re_10_10_d`'s shade (85).

## The runs a later build repeats

The 11 runs are in `~/.cache/marie/evidence/session-4-prep/three-files/runs/`. The [run book](#the-tools) says how to play them.
`read-run.py` writes PASS or FAIL beside each limit into `numbers.txt`.

| Limit | Read from | Session 4 |
|---|---|---|
| 29.97 to 30.03 frames a second, 2.85 to 2.89 grains a frame | `frames.csv`, `grains.bin` | held in all 11 |
| Own work under 33.3 ms a frame | `slow.py` over `frames.csv` | two frames over, both in 09-long-skip (193) |
| No frame on show for more than two vblanks | `frames.csv`, `flipped_vcount` | broken in 6 runs (193) |
| A film's picture within 0.2 s of the story's clock | `movies.csv`, `video_ms` against `clock_us`; `read-run.py` does not check it | broken at each film's start (196) |
| 0 underruns | `underruns.csv` | one of 7 ms in 09-long-skip (197) |
| 0 late starts | `trace.jsonl` | 99 in 07-skip-normal, one each in 08-auto and 09-long-skip (198) |
| `tex_failed` 0, `tex_main_peak` at most 201,326,592 | `memory.csv` | held in all 11 |
| At least 33,554,432 bytes free of main memory and of CDRAM | `memory.csv`, `user` and `cdram` | CDRAM went under in 09-long-skip and 10-story-films (Vita budgets, Memory) |
| Heap at most 70 MiB of its 80 | `memory.csv`, `heap_arena` | 50.1 at the most |
| At most 6 glyphs baked a frame | `frames.csv`, `baked` | 3 at the most |

`read-run.py` counts typesetting twice in "our own work". It reported FAIL for runs 01, 04 and 06, where `slow.py` finds none.

No run has yet loaded a save under a looping film (9), or let `mv_11` loop (98).

### The tools

- Run book: `~/.cache/marie/evidence/session-4-prep/three-files/runbook.md`.
- `tools/hw-session.sh check` lists what is on the Vita. `stage`, `install` and `run` each start a job and return at once: wait until
  `status` says it ended before the next. `poweroff` ends the session once no app runs.
- A measured run reads `ux0:data/marie-bench/` and needs the data and an empty file `bench` there. A player's run reads
  `ux0:data/marie/dies-irae/` and writes no `out/`.
- When a number fails, `tools/art-bench-plan.sh new` writes the `art-bench` steps that take it apart.

## Install as a player

1. On the PC, run `marie-converter` again. It says every file was already there.
2. If `ux0:data/marie/saves` exists, move it to `ux0:data/marie/dies-irae/saves`. A save of another format version does not load
   ([saves.md](saves.md)).
3. Copy the PC's `data` folder and `Dies irae.vpk` to the top of `ux0:` over USB, as README.md says, and time it.
4. Install the VPK in VitaShell and start the game. The first start checks the folder and shows the title.
