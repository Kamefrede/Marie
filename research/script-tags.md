# Script tags, attributes, messages and natives against what marie reads

Source: `data4`'s `exec.dat` (r18). Tools and raw output: `~/.cache/marie/evidence/script-survey/` (`scripts/survey`,
`survey-raw.txt`, `survey-values.txt`; `scripts/xrefs.py`, `xrefs.txt`; `scripts/survey/src/bin/calls.rs`, `calls.txt`).
Counts are distinct tag strings carrying the attribute (exec.dat stores each string once), not call counts.

"PC" is where `malie_fabula.exe` holds the attribute's UTF-16 name and the `.text` instructions that carry its address
(`xrefs.txt`). "absent" means the exe holds no such string, so the PC cannot read the attribute. An xref proves a read,
not what the value does, unless the column says so.

## Differences, by what a player would notice

| # | Tag attribute | Strings | PC | Marie | Player sees or hears | Row |
|---|---|---|---|---|---|---|
| 1 | `layerclear time` (0.5, 300ms, 500ms) | 3 | `0x65bac0`, leave through `0x658900` | fixed (script-fixes-2): the layer leaves through a slot over `time`, as a `<charclear>` character does | none now | 83 |
| 2 | `layer rotate` (180, 540, ...) | 34 | `0x658168`, `0x658343`, `0x65ac35` | counted, not drawn | a picture that should spin or stand rotated | 13 |
| 3 | `layercamera` off centre (zoom, position, rotate, opacity, accel, src) | 101 | dispatch `0x6591f3`; `zoom` `0x6578aa` | counted, not drawn | camera zooms and pans missing | 12 |
| 4 | `sound fade-time` with an `s` suffix (`1s`, `2s`, `3s`) | 8 of 27 | `0x626503` through `0x655dd0`, the seconds reader `<wait>` uses | fixed (script-fixes): read through the same seconds reader | none now | 84 |
| 5 | `cg wipe` (`circle1`, `circle2`, `shade`) | 3 | `0x64e66a`, inside the `<cg>` time reader `0x64e610` | silently ignored | an even fade where the PC wipes | 85 |
| 6 | `layer char-src` | 10 | `0x659dd5`, `0x659f14` (layer handler) | counted, layer drawn without it | a character drawn as a story layer is missing | 86 |
| 7 | `layer mask-src` | 3 | `0x659519`, `0x659827`, `0x659b23` | counted, the layer fades evenly | an even fade where the PC masks | 86 |
| 8 | `layer accel=1` | 48 of 221 `accel` (173 are `-1`) | `0x6577b9`, `0x65d9ca` | fixed (script-fixes-2): easeInSine, the transition the accel reader `0x6577b0` maps 1 to (id 0x1f in the name table `0x51cbf0`) | none now | 87 |
| 9 | `se loop=true` | 1 | `0x6264e5` in the play call `0x6264c0` the `<se>` handler uses | silently ignored | an effect plays once where the PC loops it | 88 |
| 10 | `layerwait id` / `parent` | 6 / 1 | `0x65a115`, `0x65a18e` (dispatch `0x6591a5`) | ignored: waits for every running tween | the script resumes later than the PC | 89 |
| 11 | `scene caption` | 13 | `0x64cef4`, then `0x648730`, which opens `scene.dat` (`0x76891c`) | whole tag counted, not taken | unknown: `scene.dat` suggests the Extra scene list | 90 |
| 12 | tag `imgblk` | 1 | dispatch `0x64bdfb` | counted, not taken | unknown | 13 |
| 13 | `char src`, `char position` | 1 | `0x65e55b`, `0x65e16c` | the tag is counted ("char without na or ex") | one character not shown | 91 |
| 14 | `cg time`, `layer time` without a unit (`0.5`, `1`, `100`) | 3, 160 | `0x64e63e`, `0x659a43`: the seconds reader `0x655dd0` | fixed (script-fixes): read as seconds; was ms, so `0.5` read as 0 | none now | 84 |
| 15 | `sound loop=true` | 3 | `0x6264e5` | counted | none: marie loops every track as the PC (row 44) | - |

Same on both sides: `layer` misspellings `acel` 2, `canter` 1, `oapcity` 1, `opacoty` 1, `opacty` 1, `scle` 1, and `sound
fadetime` 1 are absent from the exe, so the PC ignores them; marie counts them and ignores them too.

## Read the same way (attribute, strings)

- `cg`: `src` 1814, `mask` 1747, `time` 1799, `msg-hide` 70.
- `char`: `na`, `ex`, `dr`, `pl`, `tm` 1143 each. `tm` (script-fixes-2 `dis-char-tm.txt`, `0x65eb31`): the PC takes `atoi` of it and divides by 1000.0 (`0x718c38`), so whole ms, as marie's `tag::millis` reads it; the script's forms are bare 0, 300, 350, 1500. Without `tm` the PC reads `time` in seconds, 0.5 s by default (`0x64e610`); no `<char>` string with `na` lacks `tm`.
- `charclear`: `na` 10. `ef`: `src` 3. `shake`: `src` 5. `wait`: `time` 28. `sestop`: `time` 1.
- `layer`: `id` 2523, `src` 1176, `position` 1762, `center` 456, `scale` 1229, `opacity` 1766, `time` 1386, `parent` 3,
  `accel=-1`.
- `layerclear`: `id` 34, `parent` 1.
- `se`: `src` 206, `volume` 4. `sound`: `src` 16, `volume` 33, `fade-time` 19 of 27 (bare numbers).
- `message`: `color` 2. `msgframe`: `src` 2, `visibility` 1.

## Natives (static call sites)

`calls.txt`: linear decode from each script function and label; 2 starts hit an opcode the decoder does not know.

| Native | Sites | Marie |
|---|---|---|
| `FrameLayer_SendMessage` | 27,520 | taken by code, see below |
| `tag` | 26,514 | taken |
| `out_debug` | 506 | counted (debug output, nothing a player sees) |
| `qj_flag` | 71 | taken |
| `System_TakeScreen` | 29 | counted: row 14 |
| `System_GetResult` | 23 | taken |
| `System_GetScreen` | 9 | taken |
| `System_Await` | 9 | counted |
| `System_ChangeScreen` | 8 | counted |
| `MalieSystem_OpenDialog` | 4 | taken |
| `toaddr` | 4 | counted |
| `FrameLayer_GetItem`, `FrameLayer_SetVisible` | 3, 3 | counted |
| `DayOfWeek`, `sscanf` | 2, 2 | counted |
| `getbgmtime` | 1 | counted |

## Message codes

Not settled. 27,507 of 27,520 `FrameLayer_SendMessage` sites push their code from a computed value, so a static count
needs the value the code comes from (a variable or a helper's argument). Marie takes 106, 115-117, 140-142, 157, 172,
173, 190, 191, 220-224, 240 and 1000 and counts any other. The per-code list needs either a run of the whole script
with every unknown counted, or a decoder that follows the helpers' arguments.
