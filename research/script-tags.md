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
| 2 | `layer rotate` (180, 540, ...) | 34 | `0x658168`, `0x658343`, `0x65ac35` | fixed (layer-camera-4): turns clockwise about `center` by degrees, tweened with the others | none now (sign not yet checked on a PC run) | 13 |
| 3 | `layercamera` off centre (zoom, position, rotate, opacity, accel, src) | 101 | dispatch `0x6591f3`; `zoom` `0x6578aa` | drawn: zoom, position (layer-camera-2), rotate (layer-camera-4, counter-clockwise by degrees); `opacity`, `src` dropped as the PC drops them | curve of accel 1, 2 unfitted | 12 |
| 4 | `sound fade-time` with an `s` suffix (`1s`, `2s`, `3s`) | 8 of 27 | `0x626503` through `0x655dd0`, the seconds reader `<wait>` uses | fixed (script-fixes): read through the same seconds reader | none now | 84 |
| 5 | `cg wipe` (`circle1`, `circle2`, `shade`) | 3 | `0x64e66a` in the transition builder `0x64e650` | `circle1`/`circle2`: an even fade, as the PC's plain wipe (`0x5218f0` -> vtable `0x71f374`); `shade` (125 calls): an even fade | `shade` (`EFFECT_shade`, `0x545bb0`): built since (row 85, scene/tests/shade.rs) | 85 |
| 6 | `layer char-src` | 10 | `0x659dd5`, `0x659f14` (layer handler), `0x6594f0` | fixed (script-fixes-21): the character's picture, as `<char>` shows it, on the story layer; the dress kept as the record's | none now | 86 |
| 7 | `layer mask-src` | 3 | `0x659519`, `0x659827`, `0x659b23`: `wipe-src='mask?src=%s'` (`0x65958b`, `0x659b95`) | counted; a story layer's picture swaps at once | a mask wipe over `time` (100-300 ms) where marie swaps, built since as the PC (row 86, script-fixes-34) | 86 |
| 8 | `layer accel=1` | 48 of 221 `accel` (173 are `-1`) | `0x6577b9`, `0x65d9ca` | fixed (script-fixes-2): easeInSine, the transition the accel reader `0x6577b0` maps 1 to (id 0x1f in the name table `0x51cbf0`) | none now | 87 |
| 9 | `se loop=true` | 1 | `0x6264e5` in the play call `0x6264c0` the `<se>` handler uses | silently ignored | an effect plays once where the PC loops it | 88 |
| 10 | `layerwait id` / `parent` | 6 / 1 | `0x65a160` (dispatch `0x6591a5`): finds `id` in `parent`'s container (`0x658a30`), none: no wait; else sleeps to that layer's last tween end (`0x65b920`) | fixed (script-fixes-22): waits for that story layer alone, not at all when none has the id | none now | 89 |
| 11 | `scene caption` | 13 | `0x64cef4`, then `0x648730`: appends the caption to `scene.dat` in the save folder (`SCEN`/`ENTR`) | counted, not taken | none in the story; the Extra scene list's record not kept | 90 |
| 12 | tag `imgblk` | 1 | dispatch `0x64bdfb` -> `0x64c980`: `<imgblk>` sets the block flag `0x875848` (`0x61ff40(1)`, read by `0x61e9d0`) and builds a transition by `0x64e650` (after `<layerwait parent='chara'>`): no `wipe` gives `<effect class='overlap' mask='' time=''>`; `</imgblk>` clears the flag and runs it (`0x51b890`, message `0x465`). All 182 carry no attribute (pictures-2 sweep) and hold `<char>` and `<cg>` changes, in 38 blocks a `<charclear>`, in one a `<layerclear>` with a `<layer>`, and never a key wait (`tools script-sweep`, "imgblk contents") | taken (pictures-3) | the blank `time` keeps the overlap's 1.0 s default: `0x5469d0` reads it through `0x64e610("time", 1.0)`, which keeps the default when `0x698e70` finds the value blank; the run (`0x546b30`) ends at once under the skip test `0x5096f0`; `0x51b890` waits for it as `<cg>` does. Ours holds the capture from the block's open to its end. Under the block flag (`0x61e9d0`) the reader of every character and layer `time`, `0x65bac0`, returns 0 and a `<cg>` builds no transition of its own (`0x64c3dd`, `0x64c4c2`) | 13 |
| 13 | `char src`, `char position` | 1 | `0x65e55b` (split as `char-src`, `0x649660`), `0x65e16c` (page point, skips the slot) | fixed (script-fixes-22): the character at page x, no slot clear, no wait | none now | 91 |
| 14 | `cg time`, `layer time` without a unit (`0.5`, `1`, `100`) | 3, 160 | `0x64e63e`, `0x659a43`: the seconds reader `0x655dd0` | fixed (script-fixes): read as seconds; was ms, so `0.5` read as 0 | none now | 84 |
| 15 | `sound loop=true` | 3 | `0x6264e5` | read past (script-fixes-22): the play call's default, every track loops | none: marie loops every track as the PC (row 44) | - |
| 16 | `cg msg-hide` (`false` 69, `flase` 1) | 70 | `0x64c3c8`: the reader `0x64e5d0` takes only `true` (`_wcsicmp`) as true, a blank value as the default true | fixed (layer-camera-20): was a hide unless `0`, so all 70 hid the window | none now (was a 300 ms hide and a late change) | 99 |

Same on both sides: `layer` misspellings `acel` 2, `canter` 1, `oapcity` 1, `opacoty` 1, `opacty` 1, `scle` 1, and `sound
fadetime` 1 are absent from the exe, so the PC ignores them; marie counts the `layer` ones and ignores them too, and
reads past `sound fadetime` without counting (script-fixes-22).

## Read the same way (attribute, strings)

- `cg`: `src` 1814, `mask` 1747, `time` 1799.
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

## Message codes, natives and tags marie does not take, from a run of the whole script

`tools script-sweep <data-dir> <out.txt>` runs marie's own natives (`crates/natives`) headless over `data4`'s `exec.dat`.
Output: `~/.cache/marie/evidence/script-fixes-3/sweep.txt`. Two walks, both taking every enabled option at each choice
and ending every wait at once:

- **Label walk**: every one of the 514 named labels as a start, every global at 0, until the code enters another
  named label. "Calls" and "labels" below come from it. 6 starts stop on a VM error (5 stack, 1 opcode), all in system
  labels (`CLEAR_BATTLE`, `Waitress_Map`, `system@destroy`, `scene_mode@begin`, `special_mode@begin`,
  `another_mode@exit`).
- **Play walk**: from `maliescenario` with `f` 0 (Prologue) and 1 (New Game), variables kept as the script sets them,
  back to New Game after each scenario end (up to 8). A label entered again with the same variable memory ends that
  branch; one entered with more than 64 distinct memories is cut (404 cuts; 8 and 512 gave 264 and 480 labels, so 64
  is near the limit). It reaches 479 of 514 labels. The 35 it does not reach: the title and system screens (`main*`,
  `system*`, the Extra modes, `CLEAR_BATTLE`, `Waitress_Map`) and 16 story labels (`r_3v2*` 4, `r_ru*` 6, `ma_7_ma_7e`,
  `ma_7_ma_7f2`, `re_8_8_n`, `re_10_10_n1`, `re_10_10_o`, `ka_11_h05`, `re_13_13_ed`), which need branches other than
  choices (flags set outside a choice) or the Extra menu. "In play" is the count of a gap's labels the play walk reached:
  a lower bound of what a player reaches.

The meaning column is a hypothesis from the arguments the sweep saw (`a3`, `a4`) and research/script-natives.md's
switch read (`0x64af30`) unless marked.

| Gap | Calls | Labels | In play | Arguments seen | Player sees or hears | Row |
|---|---|---|---|---|---|---|
| messages 230, 231, 232 | 420 each | 253 | 249 | 230 `'novel'`, 231 `'enable'` `'true'`/`'false'`, 232 none | none: they build `<novel enable>` and run it through the tag switch; the PC keeps the bit and saves it, but its getter masks it off for every reader (script-fixes-4, static). marie takes them (sweep: 0) | 92 |
| `<layercamera>` off centre | 185 | 60 | 60 | - | camera zooms and pans missing (layer-camera-2 builds it) | 12 |
| `<imgblk>`, `</imgblk>` | 182 each | 75 | 74 | none | yes: the `<char>` and `<cg>` changes inside show as one 1.0 s `overlap` crossfade, as on the PC (gap 12; pictures-3) | 13 |
| messages 143, 182 | 79 each | 57 | 55 | 143 `a3` 42-400; 182 `a3` 1 | none: a numbered effect on the `<se>` channel and its loop word, built (row 93, `MESSAGE_EFFECT`) | 93 |
| `<layer rotate>` | 54 | 30 | 30 | - | taken since layer-camera-4 | 13 |
| message 190 (blur only) | 29 | 13 | 12 | filter `blur…` | a picture drawn sharp where the PC blurs it | 82 |
| `<scene>` | 13 | 13 | 9 | - | none: it marks the scene seen for the Extra list, built (row 90, `extra::mark_scene`) | 90 |
| `<layer char-src>` | 10 | 4 | 3 | - | taken since script-fixes-21 | 86 |
| messages 158-162 | 6 each | 4 | 4 | 158 a two-letter character id, 159 and 160 1-3, 161 500-2000 (ms), 162 none | none: a character slides to its slot, built (row 94, `chara_slide.rs`) | 94 |
| messages 104, 105 | 4, 2 | 2, 1 | 2, 1 | 104 `a3` 0/1, 105 `a3` 0/15 | none: 104 sets the text speed, 105 the font size, built (row 95) | 95 |
| `<sound loop>` | 4 | 4 | 4 | - | none: marie loops every track as the PC (row 44); read past since script-fixes-22 (sweep: 0) | - |
| `<layer mask-src>` | 3 | 3 | 3 | - | an even fade where the PC masks | 86 |
| `<layer accel=0>` | 2 | 2 | 2 | - | none: the PC's curve reader (`0x6577b0`, a jump table on accel+4) sends 0 where it sends no accel, to its default; marie reads both as 0 since pictures-2 | - |
| `shake shakeloop`, `shake stop` | 2 each | 2 | 2 | - | a screen shake that should keep going: `0x55cfd0` ends the running shake at every `<shake>` (`0x55d021`) and returns there for `stop`; `shakeloop` calls `0x5605c0(amp, time, 1, 1)` without a wait; `hshake` (`0x5605c0(amp, time, 0, 0)`) does not wait, marie the same since pictures-2. Measured (pictures-4, PC `r_6_6_i`, `shake_y.py`): a loop runs the one-shot's three tweens period after period, the next three built on the first update past each end (502 ms for T = 500); the stage view's y on 250 PC frames is marie's within 0.126 px; after the `stop` the next frame is still. `0x55cfd0`'s five callers: the tag, a native, the scene reset `0x657c50` (empty `src`), `0x6599d0`, and the `shake-src` key setter `0x65ad66` (read also at `0x659e09`, `0x65d9e8`; whether a save writes it is unread). No `<cg>` or skip path ends it | 13 |
| `char pl=ro` | 1 | 1 | 1 | - | taken since pictures-2: the PC finds `pl` case-blind among 15 slots (`0x65e3f0`, names `0x7bd5f0`), `ro` at x 1200, off the page (`0x65e48f`); marie reads `lo` -400 and `ro` 1200 | 91 |
| misspelt attributes (`acel`, `canter`, `oapcity`, `opacoty`, `opacty`, `scle`; `sound fadetime` read past since script-fixes-22) | 1-2 each | 1 each | all | - | none: the PC ignores them too | - |
| message 250 | 495 | 495 | 478 | `a4` the label's own name; PC stores and looks it up (`0x6202e0`) | none on the spot; likely the scene record the Extra menu or a jump reads | 96 |
| `out_debug` | 998 | 503 | 478 | - | none (debug output) | - |
| system screens: messages 102, 103, 108, 109, 210, 500, 32768-32772; natives `System_TakeScreen` 10, `System_ChangeScreen` 5, `System_Await` 3, `FrameLayer_GetItem` 3, `FrameLayer_SetVisible` 3, `toaddr` 2 | 1-11 each | 1-5 | 0 | 500 sent with `a3` 0-5 from `main`; 32768+ with a screen handle | title, save/load and Extra screens; none in a story label | 14, 97 |

Not counted by the natives, so not in the sweep: attributes marie reads past without counting (`cg wipe`, `se loop`); the static table above has them.
