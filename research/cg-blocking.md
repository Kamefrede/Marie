# `<cg>` blocks the script until its transition ends

Settled from the PC reference traces with `block.py` (kept at `~/.cache/marie/evidence/proto-2/block.py`, SHA-256
`384041dd…70d1b2`). For each native `tag`, it measures the wall time from the tag to the script's next call or native.
The reference runs with `timeGetTime` scaled ×4, so a `time` of N ms is N/4 ms of wall time.

## Normal pace (recorder 14 run 1, output SHA-256 `70edf1e0…a102334`)

| Tag | Count | Declared, wall | Script blocked, wall |
|---|---|---|---|
| `cg` | 10 | 125-250 ms | 144-384 ms, every one at least its declared time |
| `layer` with `time` | 3 | 75-250 ms | 0.1 ms |
| `layer` without `time` | 2 | — | 51-53 ms (picture load) |

- The script is blocked inside the `<cg>` tag call: no script call or native runs until the transition is over.
- `<cg>` expands, inside the engine, to `layerwait parent='chara'`, `layerclear parent='chara'`, `layercamera`,
  `layerclear parent='back' id='bgh'` and `layer parent='back' id='bg' … time='0'`, all logged right after the tag.
- The overshoot past the declared time (19-135 ms wall) includes the picture load, done on the script's thread:
  the block measured from the last tile read is still at least the declared time in 10 of 10.
- A `layer` tag with a `time` starts its tween and returns at once.

## Skip mode (step 4 anchors run 1, output SHA-256 `747463d5…`)

`cg` blocks at most 125 ms wall whatever its `time`, and the 8 explicit `layerwait` tags block 0.0-0.1 ms. Skip
shortens or skips transitions. No normal-pace trace yet has an explicit `layerwait` after a timed `layer`, so its
blocking at normal pace is the research reading (`script-natives.md`), not measured.

## What Marie does

`natives` returns `Wait::Transition` from `<cg>`. The frame step resumes the script on the first frame at or after the
change's transition end, or on the next frame when the change could not be made.
