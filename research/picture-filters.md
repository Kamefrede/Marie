# Picture filters

The PC draws some pictures through a filter. This file holds what `data4`'s exec asks for and, once read, the PC's rule per filter.
Script: `~/.cache/marie/evidence/picture-filters/scripts/scan` (reads `exec.dat`); output `scan-2.txt`, `calls.txt`, `args.txt` beside it.

## How the script sets a filter

Two script functions, each a single native call (disassembly in `scan-2.txt`):

| Function | id | Body |
|---|---|---|
| `MALIE_CGFILTER(s)` | 61 | `FrameLayer_SendMessage` with message 190 (`100 + 90`), the string `s` and the frame layer in variable 1188 |
| `MALIE_CHARFILTER(s)` | 62 | the same with message 191 (`100 + 91`) |

No other code pushes message 190 or 191, and no string in the exec names a filter outside these calls (`filter=` appears nowhere).
`s` is always a literal. `""` clears; every other value is `<kind> <args>`. A filter is a state on the frame layer, not a property of
one picture: a call sets it and a later `""` clears it, with pictures shown in between (chapter 1's `r_1_1_a` sets a character colour
and the next clear is in `r_1_1_b`). Whether a set filter also applies to pictures already on screen is read from the exe (open).

## Inventory

375 calls in all. Kinds per function (calls):

| Function | `inv` | `col` | `blur` | clear `""` |
|---|---|---|---|---|
| `MALIE_CGFILTER` | 8 | 36 | 29 | 33 |
| `MALIE_CHARFILTER` | 3 | 141 | 0 | 125 |

Values (calls, both functions):

- `inv 100` 11.
- `col <colour> <amount>`: 177 in 13 colour names (15 was a miscount; `args.txt` and the list below name 13). darkslategray 20 (47), darkblue 20 (28) / 25 (1) / 30 (9), orange 20 (14),
  darkred 15 (2) / 20 (13), white 10, 20, 30, 40, 50 (7 each) / 60 (1), darkturquoise 20 (7), black 60 (1) / 70 (4) / 80 (2) / 90 (1),
  red 20 (2), gray 85 (1) / 90 (2), firebrick 15 (2) / 20 (2), navy 20 (1), gold 10 (1), crimson 30 (1). The colour names are CSS/SVG
  names.
- `blur <n>`: 29, n in 1, 2, 3, 4, 5, 6, 8, 10, 15. Only on the CG filter.

The `col white 10` to `50` runs come as ramps of five calls inside one label (a fade by steps), as do the `blur 1` to `5` runs.

Labels: the CG filter is called in 31 labels, the character filter in 167. Per label counts are in `scan-2.txt`.

### Prologue and chapter 1

The prologue (`r_0*`) calls neither. Chapter 1 (`r_1*`):

| Label | Calls |
|---|---|
| `r_1_1_a` | char `col orange 20` |
| `r_1_1_b` | char `""`; then twice: CG `inv 100`, char `inv 100`, CG `""`, char `""` |
| `r_1_1_h1` | char `col darkslategray 20` |
| `r_1_1_i` | char `col darkslategray 20` |
| `r_1_1_j` | char `""` |

choice-4's PC trace (`pc/run-1-trace.jsonl`) shows the `inv 100` pair in `r_1_1_b` as picture names with the suffix `@inv 100` on one
background and three character pictures: the CG filter reaches the background.

## The PC's parser (partial, static reading)

The filter string is parsed by one function in `malie_fabula.exe` around `0x50ab40` (disassembly:
`~/.cache/marie/evidence/picture-filters/dis-parse.txt`). Its format strings sit together in `.rdata` at `0x71d0a8`..`0x71d178`:
`col %s %d`, `%1x%1x%1x`, `%2x%2x%2x`, `blur %f`, `inv`, `noise %d`, `size %d %d`, `font`, `colorkey`, `mask`, `trim %d %d %d %d`, and
the error `DIB fiter error '%s'`. The tries run in that order; the first that matches builds the result.

- `col %s %d`: colour name (or hex, by the `%1x`/`%2x` formats) and amount, amount defaults to 100 (`0x50abec`). Rule not read yet.
- `blur %f`: one float, handed to `0x50af90`. Rule not read yet.
- `inv`: the amount after the keyword is read with `0x719660`, default 100, then scaled to `amount * 255 / 100` (integer, `0x50ac98`)
  and handed to `0x50b4f0`. `0x50b4f0` clones the source DIB (`0x61c740`) and runs `0x61bf40` over the whole clone with that weight.
  So the PC bakes a filter into a new bitmap at load. The per-pixel maths of `0x61bf40` is not read yet.

The error string names a DIB (a device-independent bitmap, the CPU-side picture): the filter runs on the CPU before the texture upload.
The `name@filter` texture name in the trace matches that: a filtered picture is a separate resident picture.

## The PC's rule for inv and col (static reading, picture-filters-2)

Model: `~/.cache/marie/evidence/picture-filters-2/scripts/model.py` (reads the exe's colour table and builds col's table);
`model-out.txt`, `knee-out.txt` beside it; disassembly in `dis-*.txt` there.

Both run once on the CPU over the cloned 32-bit DIB (bytes B, G, R, A) when a picture named `name@filter` loads. Both leave the alpha
byte untouched and read colour bytes as they are stored, with no premultiply or unpremultiply step: the colour is filtered as stored.
Both use one weight `w = trunc(amount * 255 / 100)` (`inv 100`: 255, `col x 20`: 51, `col x 15`: 38) and one rounding:
`div255(t) = trunc(t / 255)` toward zero (the `0x80808081` multiply). A weight of 0 leaves the picture as it is.

- **inv** (`0x61bf40` dispatches on bit depth; 32 bits: `0x61b130`). Per channel `c` of R, G, B:
  `c' = c + div255((255 - 2c) * w)`. At `inv 100`, `c' = 255 - c` exactly.
- **col** (`0x50b020` -> `0x61beb0`; 32 bits: `0x61afb0`). The colour is a name looked up case-insensitively in a 143-entry
  CSS colour table at `0x7be140` (`0x6999b0`; an unknown name gives black) or `#rgb` / `#rrggbb`. Per pixel:
  - luminance `y = trunc(0.114478 B + 0.586611 G + 0.298912 R)` (doubles at `0x7656f8`);
  - a 256-entry table `T[y]` built once per colour (`0x583a80`, `0x61cb40`): the colour goes to HLS (Foley-van Dam, `0x69c8f0`),
    stored as bytes `H' = trunc(H * 255 / 360)`, `L' = trunc(L * 255)`, `S' = trunc(S * 255)`; for `L' < 128` the lightness runs
    `0 .. 2L'`, else `2L' - 255 .. 255`; entry `y` takes lightness `lo + trunc(y * (hi - lo) / 255)` and turns back to RGB with `H'`,
    `S'` (`0x69c780`), each channel `trunc(v * 255)`;
  - per channel `c' = c + div255((T[y].c - c) * w)`.
  So col is a colourise: the picture's luminance re-tinted through the colour, mixed in by the amount. `white` and `black` give a
  constant table (a mix towards white or black); `gray` gives a grey ramp.

The `#rgb` form keeps each digit as 0..15 (it ORs the digit with itself shifted by 8, then keeps the low byte), so `#fff` is nearly
black. data4 never uses the hex forms.

### Fit as a per-texel map in the shader

- inv is affine in each channel. On a premultiplied texel `(p, a)` it is `p' = p (1 - 2w/255) + w a`, linear in `(p, a)`, so applying it
  after bilinear sampling equals the PC's baking before it, apart from the truncation (at most 1 per channel).
- col's table is piecewise linear in `y`, with a bend where the lightness crosses one half and per hue sector. `knee-out.txt`: for 9
  of the 13 colours, the worst gap between `T` at a midpoint and the mean of `T` at two points 32 apart is 9 to 16; for
  `white`, `black`, `gray` and `navy` it is 0 to 1. Scaled by the weight (51 at `col x 20`) that is at most about 3 of 255 where a
  bilinear footprint straddles the bend; elsewhere filtering after sampling is equal up to rounding. A 256x1 table texture per colour
  (or the two linear pieces as uniforms) fits the shader; no second copy of a picture is needed.

### When a set takes effect (PC trace, choice-4 run 1)

A set refilters pictures already on screen: after `MALIE_CGFILTER("inv 100")` (seq 395,648) the background on screen reloads as
`bg_13a.dzi@inv 100` (new textures at frame 3,839, drawn at 3,840) with no `<cg>` between.
`MALIE_CHARFILTER` (seq 396,112) does the same for the character on screen (drawn at 3,842) before the next `<char>`, which then loads
already filtered. The clear (seq 397,304) reloads the background unfiltered (frames 3,867-3,868). The switch is a cut, on set and clear
alike (picture-filters-4 `switch-out.txt`: background plain at 3840, filtered from 3841; character plain at 3842, filtered from 3843;
plain again from 3869 and 3870; one draw a frame, no OL3D). Whether a `<cg>` or a load ends a filter is not read yet: the message 190/191 handler is still open. The picture loader
(`0x52e8b0`) splits the name at its last `@`, loads the plain picture (`0x52ea20`) and filters it (`0x50ab50`).

## Blur on the Vita: a baked copy per pair in the packs (picture-filters-7)

The count (`~/.cache/marie/evidence/picture-filters-7/scan.txt`, `pairs.txt`; script `scripts/blurscan`, which walks the code in
order and pairs each `blur <n>` set with the `<cg>` names until the next clear and with the last `<cg>` before it):

- 29 `blur` sets in 13 labels, all on `MALIE_CGFILTER`, amounts 1, 2, 3, 4, 5, 6, 8, 10, 15.
- 28 distinct (picture, amount) pairs over 10 pictures, `black` left out. 22 of them are sets on a picture already shown
  (the ramps of four or five steps in ka_9_h04, ma_10_m_10b, ma_13_13_g, ma_13_13_l1, re_12_12_b and re_12_12_e); 6 come by a
  `<cg>` under the filter.
- "Already shown" is the last `<cg>` in code order before the set: right inside one label, unverified where a label starts under
  a `black` (re_10_10_l's `blur 1` shows no picture of its own).

The cost of blurring at load (`blurtime.txt`, `scripts/blurtime`, host, busy, best of 7): `codec::blur` over 960x544 takes 25.6 ms
at `blur 1`, 69.6 ms at 4, 253 ms at 15; over 1280x720 46 to 459 ms. The Vita expands a tile about 10 to 29 times slower than this
host (vita-port-lessons.md, "What one tile costs": 154 µs host against 1.5-4.5 ms), so one 960x544 blur is about 0.26-0.74 s at
`blur 1` and 2.5-7.3 s at `blur 15` on a worker (estimate). A ramp sets four or five amounts back to back on a shown picture and the
PC cuts to each at once: the lookahead would need every step resident before the first set, 4-5 blurs, seconds of a core. That misses
the budget.

Taken: `tools vita-install` stores a blurred copy per pair as its own pack, blurred from the assembled level 0 by `codec::blur` before
the encode, so the Vita loads it like any picture. Size estimate: a BC1 picture with its second level is about 0.6 MiB before LZ4 at
1280x720, so 28 pairs are about 17 MiB on the card (estimate; no pack was built in this slice). The desktop blurs at load.
