# Feature gaps against a fan "Complete Edition" mod

The mod is the "Complete Edition" mod posted by MinuteRegular716 on r/visualnovels.

A PC fan mod lists four features the original engine may lack. One already works, one is an engine gap, and two would be new design.

All facts come from structure, counts, offsets and hashes. No story text, choice text or CG content was read into this report.

## Short answers

| Gap | Status |
|---|---|
| Read marks across sessions | **works** in the original engine |
| Choice memory | **missing in the engine**, PC and Android alike |
| Openings after the prologue and the route endings | the prologue already plays one. Two more openings sit unused |
| Title screen by routes cleared | no PC title switches. Four title layouts exist |
| Uncensored copies of 18+ CGs | **none exist** in the game files |

## Inputs

| File | SHA-256 |
|---|---|
| `data3.dat` → `data/system/exec.dat` | `1887acb482a0793460e972a78b0501ae16c69298ecae1d72df8df51f9b021a1e` |
| `data4.dat` (r18 patch) → `data/system/exec.dat` | `a2f352d393e6164ae10d6b6518d4b35375e4936aa90f5d41e8f478ef7808b0e9` |

Addresses below are ELF virtual addresses in the Android `libmalie.so`.

## 1. Read marks and choice memory

### Read marks: kept, and proven across a restart

- **Store.** `saveSystem` (`0xa3e6c`) writes `savedata/system.dat` as five chunks: `CON5`, `GLVL`, `RELA`, `CGMD`, `SKUI`. `readSystem` (`0xa37cc`) reads the same five at boot.
- **Format.** `RELA` is a `u32` count, then per label its name (engine `String`) and a `u32` page count (`ScenarioProcessor_ReadLabel_writeStreamIO`, `0xcc6b4`). The load side looks each name up in the label table and drops names it cannot find.
- **Model.** The mark is a per-label high-water mark, not a per-message bit. `MalieSystem_IncReadPage` (`0x90880`) raises the label's count when the reader passes its furthest page. `MalieSystem_IsReadLabel` (`0x90908`) is true while the current page sits below that count. Skip in "read only" mode asks it.
- **PC.** `read.dat` is a `u32` count, then per label its UTF-16 name (`u32` byte length, top bit set) and its `u32` count. Message 250 (`0x6202e0`) counts a page for the label left, stores the new name (`0x875ba0`) and sets the page index (`0x875b9c`) to 0. `_ms_clear` (`0x61f1a0`) and a timed wait passed without skip (`0x50ef80`) count one (`0x61e9e0`). A page is read while its index is below the label's count (`0x61ec30`). A slot keeps the name and the index (`0x61eca0`).
- **Limit.** A label whose pages differ by branch shares one count, so a page on an untaken branch can count as read. This is engine design, the same on PC.
- **Persistence.** A restart keeps the marks: after three pages read and a reboot, skip in "read only" mode passes those three pages and stops at the first unread one.

### Choice memory: absent from both engines

- **Android.** `MalieSystem_Select_Add` (`0x9a62c`) stores an option's id, text and two tag parameters, nothing else. `MalieSystem_Select_writeStreamIO` (`0x9a83c`) saves only the open choice into a slot save, so a load can resume at it. `MalieSystem_Select_Leave` (`0x9a75c`) hands the pick to the script as `result` and to the four-deep "previous choice" list (`gotoPrevSelect_push`, `0x92b84`), which lives in memory only. No `system.dat` chunk holds past picks.
- **PC.** The PC `malie.exe` has the same select classes and no store of past picks among its strings.
- **Art.** `screen/select/select.svg` draws two states, `text` and `text_focus`, in `data3` and `data4`. No "already chosen" state exists to show.
- **Cause.** The engine never had the feature. The fan mod must add it itself.

The label and the option id are stable for a fixed `exec.dat`, so a store keyed on them needs no versioning while the script is fixed.

## 2. Openings after the prologue and after each route ending

### What the data holds

Long movies (over 60 s), from `ffprobe` on the archive entries:

| Movie | Archives | Length | Played by the 18+ script |
|---|---|---|---|
| `mv_01e` | `data1`, `data4` | 276 s | `r_0_1_pro`, its first instruction |
| `mv_01` | `data1` | 276 s | no. Byte-identical to `mv_01e` (`41a6a044…`). `data3`'s prologue plays it |
| `mv_201` | `data4` | 108 s | `r_0_1_pro`, its last movie, after `g_pro = 1` |
| `mv_101` | `data4` | 99 s | **never**. Listed in `data4`'s `extra/movie.csv`, so only the movie gallery shows it |
| `mv_301` | `data1` | 122 s | **never**. `data3`'s prologue plays it where `data4` plays `mv_201` |
| `op800` | `data1` | 122 s | never, by either script or gallery. Same size as `mv_301`, 16 bytes differ |
| `ed_1b`, `ed_2b`, `ed_3`, `ed_4` | `data4` | 130 s | the four route endings (below) |
| `ed_1c`, `ed_2c`, `ed_3b`, `ed_4b` | `data1` | 127 s | `data3`'s route endings. `ed_4b` plays at `re_13_2_tr5` and at `re_13_13_f`; only `data3` has both labels |
| `ed_5a`, `ed_6a`, `ed_7a` | `data1` | 149 s | `data3`'s extras: `ma_ed_b`, `re_ed_d`, `re_ed_c` |

Every other movie is under 10 s, apart from the chapter title cards `title*`.

Ending sites in the 18+ script: `ma_13_13_z3` plays `ed_1b`, `ka_13_13_x` plays `ed_2b`, `ke_13_ke_13t` plays `ed_3`, and `re_13_13_f` plays `ed_4`. Each label ends with `MALIE_END` a few instructions later, which returns to the title.

### What the fan feature would need

The prologue already ends on an opening, `mv_201`. A distinct opening after each route ending needs four movies. The game files hold four distinct long openings: `mv_01e`, `mv_201`, `mv_101` and `mv_301`. Two of them already play in the prologue. No file says which opening belongs after which ending, so the order is a design call, not a fact in the data.

- **The prologue opening call.** `push0; pstr 'mv_201'; callid MALIE_MOVIE` sits at `r_0_1_pro+0x3e09` and is 9 bytes long.
- **Flags a variant could test.** `g_ex` is set at `ka_13_13_x`, `ke_13_ke_13u` and `ma_13_13_ed`. `g_ma` only at `ma_13_13_ed`. No flag tells a `ka` clear from a `ke` clear.

## 3. Title screen variants

### Which title screens exist

| Folder | Archive | Layout | Buttons in `title.nut` | Art |
|---|---|---|---|---|
| `screen/title` | `data3` | 640×360 | `prologue newgame load config extra end story` | own `frame`, logo, `light` |
| `screen/title` | `data4` | 640×360 | same without `story` | own `frame`, logo (756×340), `light`, `flame`, `_c`/`_d` button states |
| `screen/title.new` | `data4` | 960×540 | adds `as` and `award` | `base`, a 1020×232 logo |
| `screen/title.old` | `data4` | 960×540 | adds `as`, `award` and two trial buttons | `base`, `campus`, `cover`, trial warnings |

The `data3` and `data4` titles share only `copyright`. Their `frame`, logo and `light` tiles differ.

### Could the title change with routes cleared

No PC title does. The four `title.nut` files read only `g_ex` (Extra button), `g_pro` (prologue seen) and `g_after` (an `after` button no list contains). None reads `g_ma`, `g_ru` or a route flag. So any variant is new design, not a restored feature.

On Android the title is native: `kcsTitle_open` (`0xee774`) loads `title\title.svg` through `MalieSystem_GetScreenPath` (`0x911b8`). It has no flag switch either. `title.new` and `title.old` carry `as`, `award` and trial buttons that `kcsTitle` never binds, in a 960×540 layout.

## 4. Uncensored copies of mosaicked 18+ CGs

**None.** No 18+ CG has a second copy anywhere in the game files.

- **Ids.** `data4` holds 63 `picture/event/h*.dzi`, 60 of them 18+ CGs (`h01_a`…`h204_c`, `h05_c_mask`). `data1` holds 6 `h*` ids, `data2`, `data3` and the Android `data.dat` none.
  - `hako`, `hand`, `hougeki1` are the same picture, reframed from 4:3 to 16:9 (mean difference 0.9–2.4 of 255). They are not 18+ CGs.
  - `h18_a`, `h21_a`, `h21_b` are different pictures under the same id (mean difference 37–66 of 255, over 70% of cells). The ids collide; the pictures do not.
- **Mosaics.** A grid detector found no block-mosaic grid of 12 px or more in any of the 63 `data4` pictures, and it found synthetic 12–24 px mosaics in a control. A manual spot check of one picture at half scale saw none either. Whether finer censoring exists is unverified, but it changes nothing: there is no second source to restore from.

So the fan mod's uncensored CGs, if it has them, come from outside the game files.

## Side findings

- **Two dead long movies.** `mv_01` (69,064,664 B, 69.1 MB) duplicates `mv_01e` byte for byte, and `op800` (17,662,522 B, 17.7 MB) duplicates `mv_301` apart from 16 bytes. Only `data3`'s prologue plays `mv_01`, and no script or gallery plays `op800`. `data1` holds both as WebM.
- **`mv_101` and `mv_301`.** `mv_101` plays only from `data4`'s movie gallery, and `mv_301` plays nowhere in `data4`. A gallery movie tile draws `picture/event/thumbnl/<name>.png` (an unnamed function at `0xe3cdc`, after `kcsMenu_open` at `0xe3844`, names the tile after the `movie.csv` row). `data1` holds `mv_301.png`.
- **A gallery movie unlocks only when a scene plays it.** `MalieSystem_MovieMode_Init` (`0x98714`) adds each `movie.csv` name to the CG gallery's seen table (`MalieSystem_CGMode_Entry`). `MalieSystem_MovieMode_IsCheck` (`0x9867c`) asks that table. The only marker for a movie is the scene's movie tag, which calls `MalieSystem_CGMode_EntryCheck` at `0xa0e90`, before it calls `SVG_CreateFromMovie` at `0xa0ecc` (call sites; the function starts at `0xf214c`). No script native reaches `EntryCheck` (`research/script-natives.md`, Q2). So `mv_101`, which no 18+ instruction plays, stays locked in `data4`'s own gallery. `MalieSystem_MovieMode_Init` runs at boot from `MalieSystem_OpenCG`, not when the gallery opens. `kcsCG_open` (`0xe5630`) calls `kcsCG_create` before any tile asks `IsCheck`. `EntryCheck` marks only while `*MalieSystem_GetScenarioProcessor() == 0`, which holds at the title. A mark reaches `system.dat` at the next `saveSystem` (config close, `saveGame`, `MalieSystem_End`).
