# `<layer>` and `<char>`: what the PC does, and what Marie draws

Read from the `title-start` reference trace (`evidence/title-start/recorder/run-1-trace.jsonl`, skip mode), which has
1,228 `<char>` tag events (614 from the script, 614 logged) and their engine-side expansions. The numbers below are
the output of `chars.py` (kept at `~/.cache/marie/evidence/proto-3/chars.py`, SHA-256 `8d4f5bd0…e7e3eab0`; output
`chars.txt`, SHA-256 `0c1db1ce…b1edf0`).

## `<char na dr ex pl tm>`

- The PC expands each `<char>` into two `<layer parent='chara'>` tags: one setting `position` and `center`, then one
  with `type='char'`, `char-src='<na> <ex> <dr>'`, `opacity='1'` and `time` = `tm` in seconds.
- The picture is `picture/chara/<na>/<dr>/<ex>.svg`: the same 800x600 wrapper as story pictures, one `<image>` of the
  sibling `.dzi` under `scale(0.5)`.
- `pl` maps to page x: `c` 400, `l` 200, `r` 600 (counts 79, 30, 29); the y is always 600 and the centre is
  `400 600`. An empty `pl` keeps the place (476 of 614). An empty `dr` keeps the dress: all 475 such expansions
  name a dress.
- The script does not wait for `tm`: from the tag to the next script call or native, 614 tags, median 14.9 ms wall,
  p90 51.1, max 61.3 (the clock runs ×4, so `tm='350'` is 87.5 ms wall).

## Script `<layer>`

- 218 of 230 expansions carry no `parent`; 12 use `parent='cutin'`. Attributes seen in the prologue: `id`, `src`,
  `position`, `center`, `scale`, `opacity`, `time`, `rotate`.

## What Marie does (slice 3)

- `<char>` draws the character's picture at its place, fading the new picture in over `tm` above the previous ones,
  which go when the fade ends. The script carries on.
- `<layer>` keeps a story layer per `id`, drawn between the `<cg>` picture and the characters, in `id` order. Page
  point `center` is drawn at `position`, scaled by `scale` about it; `position`, `scale` and `opacity` tween over
  `time`. A new layer's centre and position default to `0,0`. `rotate` is counted, not drawn.
- `<cg>` clears the characters, as its `layerclear parent='chara'` expansion does; story layers stay.
- `<layerwait>` holds the script until every running layer and character tween ends (architecture §2.3). This trace
  runs in skip mode, where 54 `<layerwait>` block 0.0-0.2 ms, so normal-pace blocking is still unmeasured.

## Not settled

- Draw order among characters (the expansion's third `position` value: `c` 0, `l` 2, `r` 4) and among `cutin` layers.
- Whether the old expression fades out or stays under the new one.
- Whether `<charclear>` fades.
