# Next hardware session: the sheet

The art-bench steps `tools/art-bench-plan.sh` writes, what each asks, what passes, and how long it runs, in the order that
settles most if the session is cut short. Then what a play segment needs and what must be rebuilt for it. The midpoint session's
sheet (`~/.cache/marie/evidence/midpoint-gate-3/session.md`) is the model; its VPKs, saves and install folder are out of date.

Sessions so far: hw1 (2026-12-18/19) ran the plan's first 75 steps, draw-probe to audio, in 6.5 min (hw1 job
20261219-010418, armed 01:04:24, done 01:10:57). The prototype session and the midpoint session (2026-12-20) ran vita-app and
plan-art/plan-inflate. Every step below marked "new" has never run on a Vita.

## Run order: what settles most first

The plan runs as one ARTB00001 run (`tools/hw-session.sh run ARTB00001 900`; the steps' estimates add to about 9 min, close to hw1's 6.5 min for steps 10-15 plus 3 min of new ones), and `tools/art-bench-plan.sh` writes the steps in
this order. When the session is cut short, the steps already run keep their results. A crash ends the run, so steps likely to
crash go last.

| # | Step | Row | Question | Pass mark | Frames | Est. |
|---|---|---|---|---|---|---|
| 1 | `draw-probe` | - | Does each GXM draw variant draw? | every variant `ok` | - | 5 s |
| 2 | `mips trilinear 1\|2\|4 120 bc1\|bc3\|rgba8` and `frame frame-20214.txt trilinear bc1\|bc3\|rgba8 120` (12 steps), new | 102 | Can the GPU draw the PC's exact texels (swizzled RGBA8, two levels, trilinear) at the heaviest frame? `frame-20214.txt` is chapter 1's frame 20,214 (24.4 MiB resident, 64 picture tile quads, 2.45 screens; the repo's `crates/art-bench/data/frame-20214.txt`, pushed below) | rgba8 `frame` `gpu_p99_ms` + the text page's cost <= 33.3 ms; each format's `frame-STEP.ppm` equal to bc1's (Vita3K: 0 values off in all 6 pairs) | 1,440 | 60 s |
| 3 | `exact r18-patch bg_13a\|01_a frame-20214.txt BGM 150` (2 steps), new | 102 | Can the Vita decode a picture's exact texels in the background (libwebp on cores 1-2, cut into RGBA8 tiles as each tile's sources land) while drawing frame 20,214 in RGBA8 at 30 fps with music playing? | `beside_p99_ms` under 50 ms (no frame held for a third vblank) and `beside_vblanks` = 2 x `beside_frames`; 0 `underruns`, 0 `late_grains`; `last_tile_ms` is how long a swap to exact texels takes. A step that draws 30 s beside its job fails | 300 + until the job ends | 15 s |
| 4 | `crossfade 1\|3 still\|fading 120` (4 steps), new | 17 | What does a character crossfade cost the GPU on a full scene? | 3 fading `gpu_p99_ms` + the text page's cost <= 33.3 ms; the fade's cost = fading - still | 480 | 20 s |
| 5 | `picture plain\|inv\|col 120` (3 steps), new | 82 | What does a filtered picture cost? | each filter's `gpu_p99_ms` <= plain's + 1 ms | 360 | 15 s |
| 6 | `mips levels 1 30`, new | 74 | Does the sampler read level 1 where design B's pack stores it? | `frame-STEP.ppm` green near 188, no other colour | 30 | 3 s |
| 7 | `mips bilinear\|trilinear\|taps 1\|2\|4 120` (9 steps), new | 74 | What does design B (trilinear) or C (taps) cost per layer? | 4-layer `gpu_p99_ms` <= 33.3 ms and <= 1 ms per layer over bilinear; lower 4-layer p50 wins | 1,080 | 45 s |
| 8 | `bc1 2`, new | 74 | Which BC1 rounding does the Vita's GPU use? | one of install::level's four decoders matches every texel, else the Vita's rule is read from the texels that differ | 2 | 2 s |
| 9 | `grain r18-patch BGM music\|full 2000` (2 steps), new | 46, 77 | CPU ms of one 512-frame mixer grain (11.6 ms of sound) with its decoding: one music lane; a track fading under a new one, a voice and four one-shots | `total_mean_ms` <= 2.9 ms (a quarter of the grain) and `mix_p99_ms` <= 1.16 ms (a tenth); 0 underruns | 4,000 grains | 15 s |
| 10 | `read data4.dat 64K\|256K\|1M` (3 steps) | - | Card read rate per chunk size (hw1: 10.7-10.9 MB/s) | records, no pass mark | - | 10 s |
| 11 | `thread MASK 160` (6 steps) | - | Which cores a thread lands on | records, no pass mark | 960 | 35 s |
| 12 | `jpeg-probe` | - | sceJpeg memory placements | records which placements decode | - | 2 s |
| 13 | `scene ...` (56 steps) | - | Picture-change cost per decoder, alone and behind music | records; hw1 settled the decoder (BC) | - | 4 min |
| 14 | `movie ...` (3 steps) | 60 | SceAvPlayer with AAC, silent AAC, video only | each plays to its end without a crash | - | 35 s |
| 15 | `audio ...` (3 steps) | - | Decoder speed: sceAudiodec AAC, MP3, symphonia | records x realtime | - | 20 s |

Steps 10-15 repeat hw1 on today's code. They guard against regressions and settle nothing new: `tools/art-bench-plan.sh new` leaves
them out, and the session below runs that plan.
Steps 2-9 (about 3 min of steps, 4 min with install and launch; Vita3K ran them in 141 s, exact-pictures-4) are the session's reason to run art-bench at all.

Durations: frames at 30 fps plus about 1 s setup per step; step 13's from hw1's total less the other steps. Vita3K ran
steps 4-5 in 18 s (vita-checks-2 keep/v3k-fade.log).

## Art-bench: files and commands

Steps 1-9 read three files from `ux0:data/marie-bench/`; steps 10-15 also need hw1's `tools bench-prep` folders there.

| File | Bytes | SHA-256 | From |
|---|---|---|---|
| `plan.txt` | varies | uploaded and checked by `stage` | `tools/art-bench-plan.sh new` |
| `frame-20214.txt` | 5,022 | `ab121b55369edf9ebd0807eed7172ae6ea33e0312be75cadf8b65f29959116a7` | `crates/art-bench/data/` |
| `data4.dat` | 1,126,522,880 | `16a001365e7ae6d98bc30838ef3727ac4da600aa5ec5f573c8475ef8a7d92c63` | the 18+ patch; on the Vita since hw1 |
| `art-bench.vpk` | varies by build | its first 12 hex digits name the uploaded file (`install`) | `tools/art-bench-package.sh` |

`data4.dat` is not staged: `check` must list it with 1,126,522,880 B, the size the PC's ledger (`~/.cache/marie/hw-state/`) has for it. The
ledger holds no hash for it, so staging it would download it once to hash it, at the measured 0.3 MB/s about an hour. When it is missing or
its size differs, copy it with VitaShell's FTP open (1.3-2.0 MB/s):
`curl -sS --ftp-pasv -T ~/.cache/marie/game/r18/data4.dat "ftp://VITA_IP:1337/ux0:/data/marie-bench/data4.dat"`.

From the repo, with `VITA_AGENT_CONFIG_DIR` set and vita-agent running on the Vita (`check` starts the PC's side):

```sh
export MARIE_HW_EVIDENCE=~/.cache/marie/evidence/hw4   # jobs and pulled results; the default is hw1's folder
s=$MARIE_HW_EVIDENCE/art
mkdir -p "$s"
tools/art-bench-plan.sh new > "$s/plan.txt"
cp crates/art-bench/data/frame-20214.txt "$s/"
PROFILE=release tools/art-bench-package.sh
tools/hw-session.sh check           # data4.dat listed with 1,126,522,880 B
tools/hw-session.sh stage "$s"      # a job: follow it with status
tools/hw-session.sh install out/art-bench.vpk
tools/hw-session.sh run ARTB00001 600
tools/hw-session.sh status
tools/hw-session.sh poweroff        # once the run ended and its out/ is pulled
```

`stage`, `install` and `run` each start a job and return at once: wait until `status` says it ended before the next.

## A play segment: what is gone or stale

Checked on 2026-12-22 against main 7733ef76:

| Need | State | Rebuild |
|---|---|---|
| data1-4.dat on the Vita | on the Vita since the midpoint session (`ux0:data/marie-bench/`), unless deleted since | `tools/hw-session.sh check` lists them with sizes; re-copy over VitaShell FTP only if a size differs |
| data1-4.dat links on the PC | present: `evidence/midpoint-prep-2/device/common/` (4.6 GB of links into the game folder) | none |
| install folder (packs, movies) | GONE: `midpoint-gate-3/device/` has no `packs` link and `midpoint-prep-2/device/` no `install/`; `midpoint-hw/stage` deleted | `tools/device-folder.sh GAME_DIR RUNS_DIR OUT_DIR` (needs `cargo build --release -p tools`); rebuild after design B (row 74) lands, which changes the packs |
| saves (`load.dat`) | STALE: every run's `load.dat` and `midpoint-gate-3/saves/*.sav` is save version 5; crates/saves reads only today's `VERSION` (14) | the chained segment script `midpoint-gate-3/saves/chain.sh` (`seg.sh K`, then `mid.sh` for mid saves) with `M=` pointed at today's release `marie`; then `midpoint-gate-3/device-runs.sh` copies them into the runs |
| `global.dat` for the title run | GONE: neither `device/runs/01-title-play` nor `midpoint-hw/runs/01-title-scripted` holds one | a desktop `marie` boot to the title writes it; copy into the run folder |
| title run inputs | present: `midpoint-hw/runs/01-title-scripted` (inputs.txt, play.txt, frames.txt) | none |
| VPKs | STALE: built from 11335df | `PROFILE=release tools/vita-package.sh --vpk` (vita-app), `tools/art-bench-package.sh` (art-bench) |
| art-bench inputs (`tools bench-prep` pictures/, audio/, movies/) | on the Vita since hw1, unless deleted | `tools/hw-session.sh check` lists the bench folder |

Saves first: a version-5 `load.dat` fails to load (`save version 5, this build reads 14`), so no segment past the first runs
until the chain is remade. Segment 1 and the title run start from a first boot and need no save.

## A play segment: pace check (row 98)

Run any play segment with `grains.txt` in its folder, then `python3 -I evidence/frame-pace/scripts/pace.py <run>/out`. The pass mark,
after its first second: process time 30.00 fps (29.97-30.03), 2.871 grains a frame (2.85-2.89, the sound card's own clock), and 0
drawn frames more than one frame late outside loads. Before the fix the Vita drew 6,170 frames within 167 s (hw-proto-run1).

## A play segment: movie check (row 98), new

Any segment that plays a movie writes `out/movies.csv`: per frame and playing movie, the clock, the packet count it asks for, the
shown count, the taken frame's timestamp, the takes and the GPU wait before a second take. Take `FIRST_MS` from `tty.txt`'s
`marie: movie <name> first frame ... at FIRST_MS ms`, then run `python3 -I evidence/frame-pace-14/scripts/movie_frames.py <run>/out
FIRST_MS`, and for `mv_11` (it loops) `python3 -I evidence/frame-pace-14/scripts/loop.py <run>/out FIRST_MS`. The pass mark:

- lead (file time minus clock) 0 to 34 ms on every take after the first second; Vita3K gave +34 on 120 of 120 `mv_03` takes
  from a late save, +17 at first boot on `mv_01e`;
- a movie played once holds its last packet (`mv_03`: file 5,967 ms) and ends `end ok`;
- `mv_11`'s rounds 6,033 ms, one frame either way (Vita3K, one run alone: 6,033-6,100), no frame without video at a seam
  (`evidence/frame-pace-14/scripts/seam.py <run>/out`);
- GPU waits before an empty second take (rows with `takes` 1 and `gpu_wait_us` above 0): a handful per movie, not one a frame;
  read the median `gpu_wait_us` of the two-take frames, the hardware cost Vita3K cannot give.

## A play segment: suspend and resume (row 98), new

vita-agent cannot suspend the Vita (its `system poweroff` is a full power-off, `screen off` does not suspend), so this one step is
the owner's. In a play segment with music, on a text page: press the power button once, wait about 60 s by a clock, press it again,
and let the segment run on to its end. Note the wait. vita-agent's Wi-Fi drops through the sleep; `serve` reconnects.

- The clock across the sleep: in `out/frames.csv`, the `at_us` step between the frame before and the frame after the resume. About
  the wait: the process clock counts a sleep. Under 1 s: it does not. Either way passes; it settles which.
- Passes: the run ends `end ok` (every archive read after the resume succeeded: data1.dat for the music, data4.dat, the packs);
  the music goes on where it stopped; `pace.py` reports 0 drawn frames more than one frame late after the resume's first second
  (before the fix a counted sleep stepped every slept frame at once). `tty.txt`, if it caught it, shows `power: kinds 0x...` and
  `marie: resumed before frame N`.
- A failed read after the resume (`end fatal ... sceIoPread returned ...`) means open files do not survive a suspend: every read must
  then reopen its file once and go on.
