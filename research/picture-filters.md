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
- `col <colour> <amount>`: 177 in 15 colour names. darkslategray 20 (47), darkblue 20 (28) / 25 (1) / 30 (9), orange 20 (14),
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
