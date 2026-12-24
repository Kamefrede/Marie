# The PC's screens and ours: Load, Save, Config, Extra, backlog, dialogs, skip and auto

All of them are built now (rows 41, 42, 51, 54 and the Extra rows); a line below that says unread is about the exe's
internals unless the gaps-3 report lists it as a gap.

Survey screens-1 (rows 5, 41, 42, 51). It covers what each screen does on the PC, one design for all of them, and the build order.
Facts come from `data4`'s `screen/**/*.svg`, `system/malie.ini` and the UTF-16 strings of `malie_fabula.exe`. Offsets marked
`exe+0x…` are **file offsets** of those strings, not code addresses: the code that uses each string is **unread** unless an address is
given. Android addresses (`libmalie.so`, plain ELF virtual addresses) come from `research/controls.md` and `research/settings-toggle.md`.
Counts and ids only. No game text. Evidence: `~/.cache/marie/evidence/screens-1/` (`inv-data4.txt`, `exe-strings16.txt`,
`budget.txt`, `scripts/`).

## What opens what

| Screen | SVG (`data4`) | Opened by (PC) | Opened by (Android) |
|---|---|---|---|
| Menu | `menu/menu.svg` (10 buttons + full-screen `close_btn`) | Esc/Backspace/`X`/Num0 per `shortcut_base`; right click opens Config instead (`malie.ini [SHORTCUT] MouseRButtonClick=GameConfig`) | `0x2134`: Left, Apps, flick down |
| Load | `file/file.svg`, `load_chk` set | title `openDialog("load")`, `L`, menu `load_btn` | `0x404` |
| Save | `file/file.svg`, `save_chk` set | `S`, menu `save_btn` | `0x405` |
| Config | `config/config.svg` + 4 pages | title `openDialog("config")`, `C`, menu `config_btn` | menu returns `0x406` |
| Extra | `extra/extra.svg` + 4 tabs | title `openDialog("extra")` (needs `g_ex`) | `kcsMenu_open` area, `0xe3844` |
| Backlog | `config/backlog.svg` | `B`, PageUp, wheel **unread**, menu `backlog_btn` | `0x3ea`: `B`, PageUp, Up, flick up |
| Yes/no | `messagebox/mb_yesno.svg`, `mb_yes.svg`, `mb_input.svg` | title `openDialog("end")`, overwrite, quick load, title return (**assumed**, callers unread) | `FrameLayer_MessageBox` `0xa5868` |

Script messages 102, 103, 109 and 210 (the brief's list): **unread** here. No screen string sits near them; tracing
`FrameLayer_SendMessage`'s switch in the exe for these four is the first job of the slice that needs them.

## Menu (`menu/menu.svg`)

| Fact | Value | Source |
|---|---|---|
| Buttons | `save load qsave qload auto voice skip backlog config title` `_btn`, all `tabstop`, in one row at y 0, height 77 | `inv-data4.txt` |
| Exe ids | also `skip_chk`, `auto_chk`, `end_btn`: skip and auto show as checkboxes in the exe's build | `exe+0x31f460`-`0x31f4d4` |
| Close | `close_btn` 0,77 1280×643: a click anywhere below the bar closes | `menu.svg` |
| Class | `ADV_FRAME`, `menu_base` | `exe+0x31f504` |
| Fade | **unread**. The `0.5 s` `overlap` effects with masks `center1`/`center2` sit beside the award screen's strings (`exe+0x31f320`) | |

## Load and Save (`file/file.svg`)

| Fact | Value | Source |
|---|---|---|
| Mode | one SVG, two modes: `save_chk`/`load_chk` tabs (x 349 and 647, y 0), `save_text`/`load_text` headers | `file.svg`; `exe+0x3180dc` |
| Pages | `page_01`…`page_08_opt` (24×24 at y 671, step 50) + `page_quick_opt` + `page_auto_opt` (214×47 at y 673): 10 pages | `file.svg`; `exe+0x317ca0`-`0x317d80` |
| Paging | `pageprev_btn`/`pagenext_btn` (42×62 at x 25 and 1214, y 380), `back_btn` 944,673 | `file.svg` |
| Slot template | 5 placeholder `rect`s, no fill: `item_base` 124,171 510×153, `item_thumbnl` 143,190 197×111, `item_num` 355,186, `item_date` 355,217, `item_comment` 355,243; `new` badge 136,180 40×16; `cursor`/`hit` 124,172 508×148 (`Add`) | `file.svg` lines 14-39 |
| Slot builder | class `FILELIST` copies the template per slot (`%s_%d`, `item create %d`), fills `No. %03d`, `DATE`, the comment, and the thumbnail (`insertThumbnl %d %d`). Slots per page (`itemMax: %d`) and their step: **unread** | `exe+0x317ed4`-`0x318130` |
| Date | `%04d/%02d/%02d %02d:%02d:%02d` | `exe+0x31c6c4` |
| Comment | `SaveCommentLength` from `[SYSTEM]`; `mb_input` asks for it when `savecomment` is on (config game tab) | `exe+0x31814c`, `0x31819c` |
| Confirm | `mb_yesno` (overwrite or load, **assumed**) | `exe+0x3181d8` |
| Fades | `overlap` effect, `mask='center1'` and `center2`, `time='0.5'`, `type='system'`: open and close | `exe+0x318238`, `0x3182d8` |
| Files | `save\global.dat`, `read.dat`, `appendread.dat`, `global.dat`; slot files' names **unread** | `exe+0x31fb6c`, `0x3657a8`-`0x3657f4` |
| Sounds | **unread** per action; `[SYSTEMSE]` has `ok cancel focus mouseover error check page start` | `malie.ini` |

## Config (`config/config.svg`)

| Fact | Value | Source |
|---|---|---|
| Tabs | `tab_{game,text,sound,voice}_opt` 286×68 at y 0; `close_btn` 944,673 | `inv-data4.txt` |
| Pages | 6 `ui:include` with empty `href` (`game text sound voice backlog file`); the exe fills them | `config.svg`; `research/settings-toggle.md` |
| Items | game, text, sound, voice rows in `research/settings-toggle.md`; ids reached as `page#id` (`game#skip_readonly_opt`, `text#readcolor_yes_opt`) | `exe+0x322d7c`-`0x323658` |
| Sliders | `ui:scrollbar` `*_vol`: `min max page bar slider-*` | `research/system-screens.md` |
| Keys inside | two Escapes only moved the focus (title-flow, system-se-3) | `research/title-flow.md` |
| Persists | Android: `system.dat` chunk `CON5` at close. PC: `[SOUNDDEFAULTVOLUME]` gives defaults; the PC's store **unread** | `settings-toggle.md` |

## Extra (`extra/extra.svg`)

| Fact | Value | Source |
|---|---|---|
| Tabs | `tab_{cg,movie,scene,music}_opt` 288×73; 4 `ui:include` | `inv-data4.txt` |
| CG | `extra/cg.svg`; thumbnails built as `<image … xlink:href='/data/picture/event/thumbnl/%s.png'/>`; locked shows `./cg_none.png`; `%3d%%` complete | `exe+0x3187e8`, `0x318b5c`, `0x318b90` |
| Movie | `extra/movie.svg` `ui:listbox`; unlock rule in `research/feature-gaps.md` | |
| Scene | `SCENEMODE`, `story.csv`, pages built as `<ui:button id='p%d_btn' …>` | `exe+0x318bf0`, `0x3189e8` |
| Music | `IMUSICLIST`, `play_chk pause_chk stop_btn sound_vol`, `title_%02d_opt` | `exe+0x318cf6`-`0x318e48` |
| Music under it | `[SYSTEMBGM] CGMODE=58 SCENEMODE=58`; the title's track fades 300 ms on open | `malie.ini`; `title-flow.md` |
| Fades | `overlap`, masks `center1`/`center2`, 0.5 s (no `type='system'`) | `exe+0x318c08`, `0x318c70` |

## Extra, read for the build (extra-1, static read of `malie_fabula.exe`, `data4` and kept PC save trees)

Evidence: `~/.cache/marie/evidence/extra-1/` (`svg-inventory.txt`, `csv-shapes.txt`, `fn-strings.txt`, `dis-cgmode.txt`,
`cgmode-files.txt`, `scripts/`). Addresses are VAs; `.rdata` strings sit at file offset + `0x401000`. Ids and counts only.

### The host and its four tabs

| Fact | Value | Source |
|---|---|---|
| Host | `extra/extra.svg` (640×360 root): `tab_{cg,movie,scene,music}_opt` 288×73 at x 49/347/645/943, y 0, each with `on*` looks; `close_btn` 941,672 290×48; 4 empty `ui:include` (`movie scene music cg`) | `svg-inventory.txt` |
| Opened by | `openDialog` (`0x620350`) takes `extra`, `extra2`, `cg`, `movie`, `scene`, `scenerestore` | `fn-strings.txt` |
| Page builders | CG `0x5684f0` (`#cg_text`, `thumbnl_%02d`, `diff_%02d`, `percent`, `slider_sb`), movie `0x56d0d0` (`movie_%02d_opt`), scene `0x4f5e30` (`scene_%02d_opt`, `comment`), music `0x4f9040` (`title_%02d_opt`, `t%02d`, `play_chk pause_chk stop_btn sound_vol prev_btn next_btn`) | `fn-strings.txt` |
| CG tab | `extra/cg.svg` holds only `page` (`ui:custom` 449,671 384×24) and `pageprev_btn`/`pagenext_btn` 25/1214,380 42×62; the tiles are built by the exe from `<image … thumbnl/%s.png>`, locked ones show `./cg_none.png`; the number of tiles a page is **unread** | `svg-inventory.txt`; `exe+0x3187e8` |
| Movie tab | `extra/movie.svg` (960×540 root): `ui:listbox list` 568,170 1282×717, `column 3 row 3 align horizontal`, 9 `ui:item` 382×217 on a 450×250 pitch; `page_01_opt`, `page_02_opt` 97×97 | `svg-inventory.txt` |
| Scene tab | `story/story.svg`: `ui:listbox list` 50,86 1181×564, 5 `ui:item` 225×564 on a 239 pitch; `back_btn` 941,672 | `svg-inventory.txt` |
| Music tab | `extra/music.svg`: 6 buttons (`prev stop play_chk next` 182×50 at y 650, page arrows), 95 `<image>`; the track rows are built (`title_%02d_opt`) | `svg-inventory.txt` |

### The lists (`data4` `data/extra/`, shapes only)

| File | Rows | Columns | Loaded by |
|---|---|---|---|
| `cg.csv` | 213 | a constant category word, then 1 to 10 picture variants (69 rows of 1 … 1 of 10): 566 variants | `0x648420` (called at `0x61f595`) |
| `movie.csv` | 58 | one movie id | `0x66ef90` |
| `scene.csv` | 14 | a constant word, an id, two picture ids, an order number (1-13, one repeated) | `0x6484c0` (called at `0x61f58b`) |
| `music.csv` | 1 | 40 track numbers: 1-30, then 51, 52, 54, 53, 31, 55-59 | `0x6483a0` (called at `0x61f59a`) |

`story.csv` (`0x4f2460`, with a `route` column) is not in `data4`'s `extra/`: where it is read from is **unread**.

### What unlocks an entry, and where the PC keeps it

| Fact | Value | Source |
|---|---|---|
| One table for CGs and movies | `save\cgmode.dat` beside `global.dat`: `u32` SaveDataCode, `u32` count, then per entry `u32` (byte length \| `0x80000000`), the UTF-16 name with its NUL, `u32` seen. It lists **every** entry, seen or not: 624 = 566 variants + 58 movies | `cgmode-files.txt` (4 kept trees parse to the byte); `0x67f060`, `0x67f150` |
| The code | differs per save tree (4 values in 4 trees), checked at load (`SaveDataCode Error`) | `cgmode-files.txt`; `0x67f060` |
| Mark | `0x647d40(name)`: only while `*0x61e910() == 0`; when the name is newly set (`0x67efe0`), the whole file is rewritten at once (`0x67f150`, `wb`) | `dis-cgmode.txt` |
| Who marks | the `<cg>` tag's `src` (`0x659db0`); a layer's `src` (`0x51d6f0`, after `0x649d50` finds the picture); the movie tag's `src` (`0x64ca30`); the bg and movie handlers via `0x61fcc0` | `fn-strings.txt` |
| A movie seen by the title | `openDialog("title")` calls `0x571eb0`, which marks `mv_101`. All 4 kept trees hold exactly one seen entry, `mv_101`. Android's rule (`research/feature-gaps.md`: `mv_101` stays locked) is not the PC's | `dis-cgmode.txt`; `cgmode-files.txt` |
| Seen test | `0x647ed0(name)`: true when the debug flag `0x88f3e8` is set, else the table's bit | `dis-cgmode.txt` |
| Debug unlock | a tag attribute `extra-debug='true'` (`0x505290`) sets `0x88f3e8`: every entry shows. No script use is **read** | `fn-strings.txt` |
| CG percent | `0x647cc0`: seen × 100 / total, floored, over every variant of every row; 1 when at least one is seen and the floor is 0 | `dis-cgmode.txt` |
| Scenes | `scene.dat` (`SCEN`/`ENTR`), appended by `<scene caption>` (row 90); the scene tab's test against it is **unread** | `0x648730` |
| Music | none of the three music builders (`0x4f9040`, `0x4f9a90`, `0x4f8bb0`) calls the seen test; a track lock, if any, is **unread** | `fn-strings.txt` |
| The Extra button | `g_ex` in `global.dat` (`research/extra-cgs.md`) | |

**Ours:** two more sections in `system.msy` (`crates/saves/src/system.rs`, which already keeps unknown sections): `seen`, the
names marked (CG variants and movies, one set as the PC's), and `scenes`, the captions or `scene.csv` rows seen. Only seen names
are stored; the lists come from the csv files. Written with the system file's other writes, not per mark.

### A PC run with everything unlocked: not started

A run needs three things first: `g_ex` in the global save (`tools global-save` has only `--g-pro`), a `cgmode.dat` with every
seen word 1 under the tree's own code (the format above makes this a copy with the words flipped), and a `scene.dat` with every
caption (format in row 90, the captions are game text and must stay out of git).

### The build, one hour a slice, riskiest first

| # | Slice | Reuses |
|---|---|---|
| 1 | The PC run above: tools for `g_ex`, `cgmode.dat` and `scene.dat`; each tab opened, its draw list, the fades, a CG opened and closed, a track played | the recorder, `tools global-save` |
| 2 | `seen` and `scenes` in `system.msy`, marks from `<cg>`, layer `src`, movies and the title; the percent | `saves::system` |
| 3 | `extra.svg` host with its four tabs and `ui:include` | Config's frame (`config_screen.rs`) |
| 4 | CG tab: tiles, `cg_none`, pages, `percent`; a CG opened full screen and its variants stepped | `file_screen.rs`'s grid and pages |
| 5 | Movie tab: the 3×3 `ui:listbox`, two pages, a movie played | the grid; the movie player |
| 6 | Scene tab: the 5-column list and a replay from its label, back to Extra | the grid; the title's New Game path |
| 7 | Music tab: rows, play/pause/stop, prev/next, volume | the backlog's scroll; Config's slider |

### Extra on the PC, read from a run's draw list (extra-3)

Evidence: `~/.cache/marie/evidence/extra-3/` (`settled-cg-p1.txt`, `settled-all.txt`, `per-input.txt`, `scripts/settled.py`),
read from extra-2's run (`extra-2/extra/run-1-trace.jsonl`: every CG variant and movie marked seen, no `scene.dat`). Places
are the draws' own quads in the 1280×720 frame, as x, y, w, h. A list is the last whole frame before the next input.

**Each click hit its tab.** After each tab click the current tab draws its `tab_*_c` picture and the others `tab_*_n`: movie
at 47.5 s, scene 54.5 s, music 61.5 s, CG 68.5 s; after `close` only the title's 10 draws are left (75 s). The page arrows
each loaded a new set of 20 thumbnails (`per-input.txt`).

| Fact | Value | Source |
|---|---|---|
| Open | the Return on `extra` logs `openDialog: extra`; the title's track stops (`sound stop`, `ds_stop` 0.3 s after) and **no track starts** in Extra; a mask fade of 0.5 s through `center1` (`mask_tick time 0.5`), no sound on the press; the CG tab shows first | `per-input.txt`; `mask_tick` at 26.03 s |
| Under it | the title's 8 draws stay, then a full-screen dark quad (0,-96 1024×768 before its window's scale), then `extra/frame` 1280×720 | `settled-cg-p1.txt` 2-11 |
| Tabs | `tab_cg` 48,0 292×72; `tab_movie` 348,0 286×69 (`_c` 348,-4 288×76); `tab_scene` 644,0 288×72; `tab_music` 940,0 292×72. `_c` current, `_n` the rest, `_o` hover drawn over at alpha 0xa6 | `settled-all.txt` |
| Tab change | a plain crossfade of 0.3 s, no mask: `<effect class='overlap' time='0.3'>` (`0x722f58`), and no mask file opens; the new page loads inside it (its pictures open in the same frames); no sound on the click, only `mouseover.ogg` (kind 3) on the hover | `mask_tick time 0.3` at 41.6, 48.5, 56.0, 62.4 s |
| Close | `close_n` 940,672 292×48; the click plays `cancel.ogg`, a 0.5 s mask fade through `center2`, then the title's track again (kind 0) | 69.24-69.77 s |
| Focus | `cursor` 200×116 over the first tile (124,168) with its alpha moving (0xa0, 0xf8, 0xfb seen): a pulse | `settled-all.txt` |

**CG tab.** Header `cg_text01` 0,96 1228×48, footer `cg_text02` 0,656 324×52. 20 tiles a page, 5 columns × 4 rows, tile
origins x 125/334/543/752/961 (pitch 209), y 171/294/417/540 (pitch 123), drawn bottom-right first; each tile is a 200×116
frame and its thumbnail 197×111 (`picture/event/thumbnl/<id>_a.png`, the row's first variant), and `diff_1` dots 12×16 drawn
between the tiles (1 to 6 at a time on page 1; which tile owns them, and where they land, is **unread**). The page counter is a row of `p_off`/`p_on` dots 24×28 (12 drawn: one
`p_on`), the percent is `num_*` digits 24×28 at 256,672 (`100` with all seen). Arrows `pageprev_n` 24,380 and `pagenext_n`
1212,380, 44×64. 146 draws a page. A page step loads the next 20 thumbnails (also read once from `extra/Thumbnail/<id>_a.png`).

**Movie tab.** The same page as the CG tab (`cg.svg` is opened again; header `movie_text01`, footer `movie_text02`): 20 tiles
in the same grid, thumbnails `thumbnl/mv_<id>.png`, no variant dots, 4 page dots, percent `100`. 68 draws.

**Scene tab** (no `scene.dat`: all locked). Header `scene_text01`, footer `scene_text02`; 14 tile frames 200×116 in the same
grid (5, 5, 4), **no picture in them**, the cursor on the first, the percent `0`, no page dots and no arrows. 34 draws.

**Music tab.** `music_frame` 0,96 1228×48; 40 track names `title_01`-`title_40` (pictures, each its own size, about 44 high),
three columns at x 84/464/844, rows from y 160 on a 48 pitch, 10 a column; `title_31`-`40` sit in column one's places (a second
page). A bar `cursor` 368×20 at 84,184 under the first row. Buttons 188×56 at y 648: `prev` 48, `stop` 244, `play` 440, `next`
636; page arrows as on CG. No track plays on open. 65 draws.

Not seen in this run: an unlocked scene tile, a CG opened, a movie played, a track played, the volume, the locked CG and movie
looks. Three more runs (extra-3, `unlocked-2`, `music`, `locked`) saw all but the unlocked scene tile and the volume:

**A CG opened** (run `unlocked-2`, `unlocked-2-logs.txt`, `settled-unlocked-2.txt`). A click on an unlocked tile plays
`se/ok.ogg` (kind 3), logs no `openDialog`, and shows the row's first variant (`picture/event/<id>_a`, its `.svg` wrapping a
`.dzi` and a `.tf` with `translate(0 54)`) through a 0.5 s mask fade. Extra is not drawn while it shows: the title's draws, a
full-screen quad 1024×600, then the picture (1600×1200 local). A click steps to the next variant (`_b`), again `ok.ogg` and a
0.5 s mask fade. A click inside the open fade is dropped (run `unlocked-1`: a second click 0.6 s after the first did
nothing). A right click closes it: `se/cancel.ogg`, `App_EndModal 2`, a 0.5 s mask fade, then the focus is back on
`CGLIST` and the CG tab is drawn as before (147 draws). Stepping past the last variant is **not seen**.

**A movie played.** A click on an unlocked movie tile plays `ok.ogg`, focuses `pltMoviePlayer`, opens
`picture/event/mv_<id>.webm` (`player.svg` is looked for and not found), starts its sound and fades in over 0.5 s; while it
plays the frame is the title's draws and one `MOVIE3D` draw. It ended 5.75 s after its `beginTime` (`App_EndModal 1`, its
sound stopped, a 0.5 s mask fade back to the movie tab, focus `MOVIELIST`); a pointer move 0.54 s before that end leaves
open whether the movie ran out or the move ended it. **A right click on the movie tab closes Extra** (`cancel.ogg`,
`App_EndModal 2`) and the title's track starts again (kind 0).

**The grid, read in `exe.dis` (extra-7).** One tile builder serves both tabs: `0x56b930` names a tile `t%02d`, takes its
name from `0x56c4e0`, which returns the movie id (`0x66eff0`) while `0x7b045c` is set and else `0x647f70(row, 0)`, the row's
**first** variant: a row whose only seen variant is a later one still shows the `_a` thumbnail. A row unlocks when any of its
variants is seen: `0x647f10(row)` is `0x648010(row) > 0`, the count of the row's seen variants (`0x647ed0` each). A tile's
place is `0x56c550(i)`: x 125 + 209·(i mod 5) + 1280·(i div 20), y 171 + 123·((i mod 20) div 5), 197×111, so the pages sit
side by side 1280 apart. The page dots: 12 for 213 CG rows (11 pages of 20) and 4 for 58 movies (3 pages), one more than
the pages in both; the builder's cause (`page_base`, `p%d_off`, `p%d_on` around `0x569250`) is **unread**, as is which
tile owns the `diff_1` dots (`diff_%02d`, `diff2_%02d_*` in `0x5684f0`; `0x569180` picks a variant by `idiv` over the
row's count). Helper: `extra-7/scripts/str.py` prints the exe's string at a VA.

**Locked looks** (run `locked`, a fresh save tree `saves-e3l` on the same Wine tree: only what the exe marks itself,
`settled-locked.txt`). CG tab: the 20 tile frames with **no picture in them** (no `cg_none` is drawn), 12 page dots, the
percent `0`, 54 draws. A click on a locked tile plays `se/error.ogg` and opens nothing. Movie tab: 20 empty frames, 4 dots,
the percent `1` (one movie of 58 seen, the title's own), 46 draws; a locked movie tile also plays `error.ogg`.

**A track played** (run `music`, `music-logs.txt`, `settled-music.txt`). A click on a row focuses `MUSICLIST` and plays
its track at once (`bgm/<nn>.ogg`, kind 0, volume 45, no fade-in, `playtime = 2000` logged); no click sound. While it plays
the `play` button draws `play_c`. A click on `play` while playing pauses (`se/check.ogg`, `pasue_time` logged): the volume
ramps 45 to 0 in 0.29 s, a step a frame, then the sound stops. `play` again resumes from that point (`check.ogg`, the
logged `playtime` the pause time plus 2000) ramping 8 to 45 in 0.25 s. `next` fades the track out the same 0.29 s, then
starts the next row's track at once. `stop` fades out in 0.3 s and stops. No volume slider is drawn on this page; the
volume is **not seen**. On a locked scene tab a click on a frame plays `error.ogg`. `close` plays `cancel.ogg`,
`App_EndModal 2`, and the title's track starts again.

**The pause's place, read in `exe.dis` (vita-checks-8).** The music tab's pause (`0x4f9770`, state 2) stores
`0x535850(track)` at `0x7c25b4`, logs it as `pasue_time`, then fades the track out over 300 ms (`0x64a9f0(h, 0x12c)`).
The resume (state 3, `0x4f97cb`) passes that stored value to `0x4f98e0(.., 0x7c25b4, 300)`, which plays the track with it
as `0x64aab0`'s third argument. `0x64aab0(h, ch, a3, a4)` is `0x64a970(h, ch, a3, 100, 0, a4)`, and `0x64a970` hands `a3`
to `0x64aad0`, a seek: `a3 / 1000.0 * rate`, then `0x535950` (`0x696a30`). `0x535850` is the matching tell:
`0x696d70(stream) * 1000.0 / rate` (the double at `0x719e90` is 1000.0; the rate is the stream info's word at +8, read by
`0x696910`). `playtime` is the same tell (`0x4f99e0`). So the pause value is a time in the tell's unit, and the seek uses
the same unit: after a resume the tell reads the pause value plus 1999 (extra-3: 12074, then 14073), as a fresh open
reads 0 plus 2000. The PC therefore plays on from its tell at the pause click, the fade's start, as ours does
(`Audio::MusicMark`). Not read: what the tell counts (`0x6981d0` -> `0x697eb0`). The 2000 right after an open says it
runs ahead of what is heard. 12074 after 3.0 s of play is 4.0 times the seconds, 82562 after 22.6 s is 3.65 times:
a hypothesis, untested, is a tell in bytes of 16-bit stereo divided by the rate, which makes the 2000 a 0.5 s read-ahead.
Whether the PC's first sample after a resume is the heard place or up to that read-ahead past it needs a capture.

**The CG viewer, read in `exe.dis` (extra-11).** The grid's pick (`0x568d20`): a row with no seen variant plays sound 5
(`error`); else sound 0 (`ok`), then `0x66fcf0(row, start, parent)`, where `start` is the row's entry of the vector
`0x849d30`. That entry is the tile's chosen variant: `0x569180` sets each to -1 and then `0x5691d0` moves it to the next
seen one, so it starts on the first seen variant; tile commands `0x19a + i` (`0x56ac10`, the previous seen variant) and
`0x1fe + i` (`0x5691d0`, the next) move it (`0x568246`-`0x5682a6`; no PC run has pressed them, their buttons are unread).
`0x66fcf0` adds each seen variant (`0x647ed0`, empty names skipped) by code `0x259` and sets the index `0x891f0c` to
`start`'s place among them: **the viewer opens on the tile's variant**. Then, between a transition's begin and end
(`0x51b6a0`, `0x51b890`), it loads the picture at once (`0x66f3a0`): the PC's 0.34 s from the click to the `lrp` sweep
is that load (one 1280x960 decode), not a rule; ours loads ahead and sweeps at once. The second `ok` within 3 ms of the
first is not in this path (the step's `ok` is `0x66f4fb`); one sound is heard. Its handler `0x66f5b0` takes code 11 as the
step (`0x66f4a0`: dropped while `0x891f4c` is set, index + 1, `ok`, load); **past the last seen variant the step posts code
10**, and codes 10 and 2 (the right click, `WM_RBUTTONUP` as code 2) both close with sound 1 (`cancel`, `0x66f5e0`):
nothing wraps. **A drag pans the picture**: `0x66fec0` keeps the press point, `0x66ff20` moves the offset (`0x891f2c`,
`0x891f30`) by the pointer's travel and clamps it to 0 .. the picture's size less the view's, truncated into `0x891f20`,
`0x891f24`, which the draw (`0x66fa40`) uses. How that offset meets the drawn y of -76.8 is **unread**, as are the
wheel and keys (no other codes reach `0x66f5b0`'s switch: 2, 10, 11, `0x259`, `0x25b` the next load ahead, `0x25c`).

**The grid's leftovers (extra-11).** A click that moves the focus (extra-3 locked, frames 840 to 851,
`evidence/extra-11/locked-cursor-836-860.txt`): the focus's cursor rises `expo` from its alpha at the click to 0xfe over
500 ms, then falls on as the pulse does from its peak (0xed and 0xe5 at 0.24 and 0.30 s past it, the sine's own values).
The later jumps (0x7f at 42.88 s) follow a 1.7 s gap in the frames and are not this rule. `cg.csv` has no empty variant
before a later one and no repeated variant (`tools extra-lists`, `evidence/extra-11/extra-lists.txt`): the two `diff_1`
ours drew more on page 2 (extra-10) were tiles of the lower rows the PC had not drawn yet; on the tiles both drew, the dots
match one for one. The PC draws a tile's thumbnail and dots as its file loads; ours asks the neighbours' thumbnails ahead,
so its page is whole at the slide's start: kept, a load is not a rule.

**The music tab on the PC (extra-13, one run on `saves-e13m`, a copy of extra-2's unlocked tree).** Evidence:
`~/.cache/marie/evidence/extra-13/` (`music/run-1-trace.jsonl`, `music-events.txt` and `music-condensed.txt` by
`scripts/events.py`, the plan `scripts/plan-music.txt`). Times are the trace's seconds.
- `play` with nothing played (33.79) starts the focused row (row 1) at once, no click sound.
- `prev` on row 1 playing (41.79) fades it 0.29 s and starts row 40; `next` on row 40 playing (58.82) starts row 1:
  both wrap, both silent.
- With the track stopped, `prev` (47.79) and `next` (64.82) play `focus.ogg`, log `cursor : <row> / <n>` and start
  nothing: they move the focus only.
- The page arrows (52.80, 69.82) play no sound and log nothing; their look is in the draw list, not read yet.
- A track's end (row 21 from 72.93): no loop. At its end the focus moves to the next row (`cursor : 21 / 0`, `focus.ogg`)
  and row 22 starts at once, then row 23 after row 22. Tracks play with the sound call's last argument 0, the title's
  track with 1 (191.86): that argument is the loop. Under Wine's `type null` sound device a track ended about 3.6 times
  early (18.8 s of 67.2 s, 37.0 of 133.7). Runs from leftovers-21 play at real time (pc-reference-hooks.md); a track's
  end under the music room is not measured again.
- Another tab (150.83) leaves the track playing; a CG's open (156.84, the `ok` click) stops it at once, no fade, and
  the CG's close does not start it again. A movie's close (181.90) starts the last played track again from its place
  (`a3` 82562 ms) with a 300 ms rise (`a5`); whether that is the movie player's own rule is **unread**.
- Close (191.83) starts the title's track, looping.

**The scene tab and its replay, read in `exe.dis` (extra-13, static).** Evidence: `~/.cache/marie/evidence/extra-13/`
(`extra-lists.txt`). `scene.csv`'s 14 rows: a first field the same in every row, the label to replay, an `hNN` id (13
distinct, two rows share one), the tile's picture (`event/<id>_a`), and a number 1 to 13 (two rows share 8) that is the
caption: run A's record for row 1's label holds the caption `1` (`tools extra-lists`, ids only).
- **`scene.dat`'s record.** An `ENTR` record (`0x648730`) is `ENTR`, a u32 byte count, the caption as a length-prefixed
  UTF-16 string (`0x699000`: u32 byte length | `0x80000000`, then the bytes), then `0x628660`'s write: a second such
  string (`0x61fb30`) and a record by `0x627aa0` (unread); run A's one record is 4,430 bytes. Run B (below) shows the
  Extra scene tab never opens `scene.dat`: the tab's lock is not this file.
- **The pick** (`0x4f62b0`, called from the scene list's handler `0x4f5d60`, `SCENEMODE`; Extra's code calls that
  handler `0x4f5bc0` at `0x57b4e1`): only while `*0x61e910() == 0`; hides the dialog (`0x621b50(d, 0)`), `0x627130`,
  `0x4f94d0`, then `0x648610(index)`: field 1 of row `index` of `scene.csv`'s table `0x88f3fc` (`0x698400`, filled by
  the csv's loader `0x6484c0`), the label, is looked up (`0x6811a0`) and the script jumps to it (`0x683dc0` at state +
  `0x28`); the replay flag `0x88f3f4` is set and the script variable `s_scene` set to 1 (`0x6486c0`, `0x63b140`), then
  `0x627130` and `0x648930` start it. When the label is not found: sound 5 (`error`), an `mb_yes` box (message
  `0x719ba0`), the list again. A replay is a label start, as Android's `ExtraStory_play`.
- **Inside a replay** (`0x6486f0` read at 10 sites): the menu's Title (`0x61fbd0`) skips its 500 ms fade and the jump to
  `title2`; its confirm (`0x61f4bd`) asks with the second message of `0x7bd2d8`, not the first. When the title dialog
  opens with the flag set (`0x571f91`) it clears the flag and `s_scene` (`0x648700`), runs
  `<effect class='overlap' mask='center1' time='1.0'>`, and calls title.nut's `restoreScene` in place of `showLogo` or
  `showTitle`: a replay's end goes back through the title to the scene list (`openDialog` takes `scenerestore`). Four
  more sites (`0x61ebb9`, `0x6202a6`, `0x64ed29`, `0x64f379`) refuse something while replaying: which features is
  **unread**, as is whether a tile's index is its csv row or its order number.

**The scene tab on the PC (extra-13, runs A, B, C; no draw list).** Evidence: `~/.cache/marie/evidence/extra-13/`
(`scene-a/`, `scene-b/`, `scene-c/` traces; `scene-b-events.txt`; plans `scripts/plan-scene-a.txt`, `plan-scene-b.txt`).
- Run A (`LABEL=r_3v2_h01`, a new tree `saves-e13s`): the label's `<scene caption>` ran 0.5 s after its start and wrote
  `scene.dat` with one record, caption `1`; the run also wrote `read.dat`.
- Run B (`saves-e13r`: extra-2's unlocked tree plus run A's `scene.dat` only): tile 1's click plays `error.ogg`, and
  `scene.dat` is never opened. The lock is not `scene.dat`.
- Run C (the same tree plus run A's `read.dat`): tile 1's click plays `ok.ogg` (34.88 s) and 1.1 s later the row's
  label starts (`[MALIE_LABEL]`). In the replay `scene.dat` is opened again at its start (the caption, already held).
  At the label's end its track stops, `openDialog: title` (42.78), title.nut's `restoreScene` (42.83),
  `openDialog: extra2` (42.84), the focus on `SCENELIST` (43.74): back on the scene tab. Written in the replay: `read.dat`
  and `global.dat` at its end (42.74); not written: `cgmode.dat`, any save slot or auto save. **A tile unlocks when its
  label is read** (`read.dat`), most likely; which test, and the replay's menu, backlog, skip and auto, are **unread**.

## Backlog (`config/backlog.svg`)

| Fact | Value | Source |
|---|---|---|
| Elements | `bl_close_btn` 916,40 225×45; `ui:custom` `log` 1026×573, `name` 118,98 157×573, `message` 275,98 869×573; `slider_sb` 1159,98 14×573 (0-100, page 10, not a tabstop) | `inv-data4.txt` |
| Entries | one a page, filed whole at its `_ms_clear` (reader-1), ring of 32; a save holds them and a load gives them back, a label's start empties them | "The backlog's record" |
| Voice replay per entry, read colour | replay by entry read and run (backlog-14: click, Return, keys, marks); read colour unread | "The backlog's voice replay and marks, run" |

## Dialogs (`messagebox/`)

| SVG | Elements | Keys |
|---|---|---|
| `mb_yesno` | `yes_btn` 325,295 and `no_btn` 647,295, 310×69; `ui:richtext message` 325,102 632×176 | Android: `Y` yes, `N` no, plus focus/OK/cancel |
| `mb_yes` | `yes_btn` 486,295; `message` 632×176 | |
| `mb_input` | yes/no; `ui:textedit edit` 330,231 622×42; `message` 632×116 | |

The exe loads `messagebox\%s.svg` (`exe+0x31f788`) under class `MESSAGEBOX`. Where each prompt's text comes from: **unread**.

## Skip and auto

| Mode | What changes | From | To | Source |
|---|---|---|---|---|
| Skip | pages pass without a key; draws at about 15 fps with "skip speed high" | `F8`, Right, R, flick right, menu `skip_chk`; PC also Ctrl held (Shift+Ctrl unread text) | any key, a choice, an unread page when "read only" (stays on, see `controls.md`), touch cancel | `controls.md` |
| Auto | the page advances after its voice or a text-length wait (`autospeed`, `autovoice`) | `A`, Start, flick left, 1 s hold, menu `auto_chk` | a key, `0x3f2` (Circle), skip | `controls.md`; `exe+0x31abd0`-`0x31b1f8` |
| Read marks | per-label high-water mark (`RELA`); `read.dat` on the PC | | | `feature-gaps.md`; `exe+0x3657a8` |

The auto wait's formula: "Auto's wait" (screens-12). The skip's per-page work: **unread**.

## Unread, in the order the build needs it

1. Settled: the story's clock runs under a screen ("What moves under the menu").
2. Settled: `FILELIST`'s 6 slots a page, 48 slots (screens-8, files-5..20, row 51).
3. Settled per screen by the runs that drew each (screens-6..15, dialog-10..22, backlog-1..14).
4. Messages 102, 103, 109, 210: still unread in the exe; each screen's look and sounds were matched by runs instead.
5. Settled: the backlog's entries (backlog-1..14) and the auto wait ("Auto's wait", screens-12).

## The PC with a screen open (screens-2, two Wine runs at clock 1)

Evidence: `~/.cache/marie/evidence/screens-2/` (`report.md`, `run-a.out`, `run-b.out`, `accel-text.txt`, `scripts/`).
Settled since by screens-5 ("What moves under the menu"): the menu opens at a page wait only, and tweens and sounds run on under it.

| Fact | Value | Source |
|---|---|---|
| Text screen accelerators | 26 entries at `0x7aff90`: Escape, Backspace, `X`, Num0 -> `0x3f2`; `B`, PageUp -> `0x3ea`; `L` `0x404`, `S` `0x405`, `C` `0x406`; `A` `0x41b`, `M` `0x41c`, `T`/`E` `0x409`, `V` `0x41a`; F8 `0x3fe`, F9 `0x3fc`, F10 `0x3fb`; `H`/Space `0x3ec`; Return/`Z`/PageDown `0x3f1`; arrows `0x1f40`/`0x1f41` | `accel-text.txt` |
| Escape in the story | 12 presses reached the window (over a masked `<cg>`, while typing, at a page wait): no `screen\menu` SVG loaded, no draw class beyond the story's | run a, `input` and `log` events |
| Escape at a page wait | ends the wait: `_ms_page` 35.660 s, Escape 35.666 s, `_ms_clear` 36.004 s, the plan's click only at 36.063 s | run a |
| A `<cg>` change under Escape | runs on: `mask_tick` 0 -> 1 over 1 s of clock (F1037-F1190); no screen was open, so this says nothing about a modal | run a |
| Pointer at the top bar | (512, 20) during a change: no menu loaded | run b, 21.50 s |
| Quick load (`WM_COMMAND` 40039) with no quick save | no `screen\messagebox` SVG loaded | run b, 24.18 and 26.39 s |

**What it changes in the design:** the shortcut image's "Escape opens the menu" is not what this build's text screen does
when sent a key (it maps Escape to `0x3f2`, which ends a page wait). Marie's Circle/Escape mapping must not be copied from
the image; it waits for a read of the text screen's handler for `0x3f2` and `0x404`-`0x406` (next slice, first).

## The design: one dialog, driven by the SVG

**One type, `Dialog`, for every screen above, the title and the choice.** It holds a parsed SVG, its included pages, a focus, an
over, each element's state and the frame it entered it, and an open/close fade. It answers three calls: `input(event) ->
Option<Command>`, `draw(frame) -> layers + labels`, and `closed() -> bool`. A screen's own code is only its commands: what Save does
with slot 7, what a config option writes. Every SVG fact the PC reads (state groups, hit boxes, `tabstop` order, sliders, includes)
comes from the file, never from constants in Rust.

| Part | Rule | From |
|---|---|---|
| States | `ui:button` picks `on`/`off` × normal/over/focus/focusover; a `*_chk` or `*_opt` holds `on`; disabled fades the group to 0.5 | `system-screens.md` |
| Hit boxes | the button's rect through the screen's transforms; one mapping from the display to 1024×576 page units for touch and mouse | `title_screen.rs`'s `SCALE`/`TOP` |
| Focus | document order of `tabstop='true'` elements; arrows and Tab move it, Cross/Return is OK (command 1), Circle/Esc is cancel (command 2) | `controls.md`, `Frame3DLayer_DefDialogKeyProc` |
| Sliders | `ui:scrollbar`: `min max page`, knob `use`s; Left/Right step `page` on the focused one | `system-screens.md` |
| Includes | `ui:include` with the page the screen names (the PC leaves the `href` empty); ids reached as `page#id` | `settings-toggle.md` |
| Templates | an element copied N times at computed places: the choice's options, the save slots (`item_*` rects), the gallery tiles, the backlog lines | `choice_screen.rs`, `FILELIST` |
| Sounds | `ok`/`cancel`/`focus`/`mouseover`/`check`/`page` by event, kind 3 | `system-screens.md` |
| Fades | open/close `overlap` with `center1`/`center2`, 0.5 s, for the screens whose strings say so | `exe+0x318238` |

**Of the two existing screens, keep:** the title's PC-step timing (`pc_step`, `pc_steps`), the entrance tweens, the `Pictures` trait and
resident-layer pattern, and the choice's template stacking and per-element entered-frame states. **Rebuild:** `crates/title`'s
hard-coded `Rect`s and both files' copies of `SCALE`, `TOP` and `ART_SCALE`; they become the `Dialog`'s reading of the SVG. The choice
and the title become two `Dialog`s with their own commands, so their tests move unchanged under the new type.

**Where a screen sits in the step.** A `Dialog` is a modal layer on top of the story's draw list. It opens in the story only while the
script waits for the reader's key at a page's end; any other press is dropped. While one is open the script does not step and the
reader's keys go to the dialog. Everything else keeps its clock, as the PC's tweens and sounds do (screens-5).

**Drawing.** The same layers and labels as today, at 960×544 by the title's mapping, on wgpu and on the Vita. Touch uses the hit boxes;
the pad uses focus; both reach the same commands.

**Persistence.** Config and read marks and gallery unlocks: one system file of our own, written at the config's close, at every save
and at exit, as Android's `system.dat`. Slots: the `saves` crate's `Save` plus a header (date, a label id for the title, the comment,
a thumbnail), one file per slot, 8 pages + quick + auto. The thumbnail: a 197×111-unit capture of the frame before the menu opened.

**Pictures: exact, not compressed.** Every picture under `data/screen/` is packed as RGBA8, the PC's own texels. BC3 leaves 1.83 %
of the screens' translucent values off by 10 or more (148 pictures, max 99; the five worst at 11.4-13.2 %, on Extra and Config).
They go through `engine::Pictures` and its eviction like any picture, with no free of their own on close.

| Open | Files | RGBA8 pack, LZ4 | Read at 10.6 MB/s | BC pack, for comparison |
|---|---|---|---|---|
| Menu | 21 | 0.14 MB | 13 ms | 9 ms |
| Yes/no | 5 | 0.38 MB | 36 ms | 15 ms |
| Load/Save | 38 | 2.69 MB | 254 ms | 73 ms |
| Config, game page | 37 | 1.97 MB | 185 ms | 59 ms |
| Backlog | 6 | 0.18 MB | 17 ms | 14 ms |
| Extra, CG tab | 44 | 2.64 MB | 249 ms | 63 ms |

The table counts level 0 alone. The installed packs also hold the box level the PC blends in, 10.1 MB for these 151 pictures against
8.0, so every read is about 1.26 times the table's: Load/Save about 320 ms (dialog-1, `formats.out`).

Predicted from the card's measured read rate; the cost of opening each file (an estimated 3-4 ms) comes on top and is not
measured. So a screen's pictures are asked for at the button press, and load under the 0.5 s fade that closes the screen before it.
Source: `~/.cache/marie/evidence/screens-challenger/` (`opens.out`, `compare.csv`).

**Vita memory** (spike, `budget.txt`, level 0 RGBA8): title 4.8 MiB, choice 0.5, menu 0.5, Load/Save 8.1, yes/no 1.3, backlog 3.1,
Config with all four pages 18.1, Extra with all four tabs 13.8. A dialog loads its host SVG and only the page on show. The heaviest
frame up to 686,504 ms holds 24.4 MiB of the 192 MiB budget (row 74), so a screen fits beside it; eviction makes room by dropping pictures
nothing on show draws.

## The build order

| # | Slice (30 min each) | Needs from the PC |
|---|---|---|
| 1 | PC recorder run: menu open over a running change, a wait and a movie; does the recorder see the dialog's draws? | Wine run, menu by Esc |
| 2 | `Dialog` from `select.svg`: the choice moves onto it, tests unchanged | none |
| 3 | The title moves onto it; `crates/title`'s rects go | none |
| 4 | `ui:scrollbar`, `ui:include`, `rect` templates in `format::screen` | none |
| 5 | Yes/no dialog (`mb_yesno`): smallest whole screen, needed by Save, Load and End | prompt source (unread 4) |
| 6 | Menu, opening from the reader keys; skip and auto toggles from it | sounds per button |
| 7-8 | Save and Load: slot template, pages, thumbnail, slot files | `FILELIST` slots per page and step |
| 9-10 | Config: four pages, sliders, the system file | PC store of config |
| 11 | Backlog | entries and voice replay |
| 12-13 | Extra | gallery tables |

Yes/no comes before the menu because Save, Load and the title's End all need it, and it is the whole `Dialog` in its smallest form.

## Who opens a screen in the story (screens-3, static read of `malie_fabula.exe`)

Evidence: `~/.cache/marie/evidence/screens-3/` (`report.md`, `switch-53c892.txt`, `scripts/`). Addresses are VAs.

| Fact | Value | Source |
|---|---|---|
| Text screen's command callback | `GAME_SCREEN` (class name `0x720770`) registers `0x53c810`; it switches on ids `0x3e9`-`0x44e` (32 handled) | `0x53d4de`, `0x53c892` |
| `0x404` / `0x405` / `0x406` | openDialog `load` / `save` / `config` (`0x620350`); each needs notify word 0 (a button or menu, not an accelerator's 1: **unproven** that the callback gets the raw HIWORD), a gate and bit `0x10000000` of the screen's `+0x20`; each leaves auto first (`0x61e100`) | `0x53cac5`, `0x53ca7d`, `0x53cb44` |
| Gates | load `0x64ebc0`, save `0x64ec00`, config `0x64ebb0`; all need `0x64eb80` (three global flags, meanings unread) | `0x64eb80`-`0x64ec20` |
| `0x3f2` and `IDCANCEL` | `0x53c5f0`, first match wins: a lock flag set: nothing; skip on: sound 6, leave skip; a timed wait running (`0x7e5708`): end it; auto on: sound 6, leave auto; else sound 6 and openDialog `menu` | `0x53c5f0`, `0x53d510` |
| Menu buttons | store the text-screen command to run on close in `0x84a1f4`: save `0x405`, load `0x404`, config `0x406`, qsave `0x3fc`, qload `0x3fb`, auto `0x41b`, voice `0x41a`, skip `0x3ec`?, backlog `0x3ea`, title `0x409` | `0x578870` |
| Message window buttons | `save_btn 0x405`, `load_btn 0x404`, `config_btn 0x406`, `qsave_btn 0x3fc`, `qload_btn 0x3fb`, `auto_chk 0x41b`, `voice_btn 0x41a`, `prevselect_btn 0x44c` | `0x651010` |

**What it changes in the design:** Escape (Circle on the Vita) is "cancel the mode": it leaves skip, then a timed wait,
then auto, and only with none of them running opens the menu. screens-2's Escape ended a page wait 6 ms after it began, which
fits the timed-wait case: **unproven**, since what sets `0x7e5708` is not traced to a script wait. Load, Save and Config open from the menu's buttons (run after the menu closes) and from the message window's own buttons.

**Posting the commands does not reach it (screens-3 run 1).** `GAME_SCREEN` is the engine's own screen object, not a Win32
window (the recorder found no window, `ok:false`). `WM_COMMAND 0x404` posted to `APP` opened nothing: `APP`'s handler
(`0x50008e` -> `0x4ffa60`) takes only its menu ids (`0x9c55`-`0x9c8d`, 40039 among them), `0x3f3`, `0x3fb`, `0x413`, `0x51d`,
`0x9c41` and two id ranges, and drops `0x404`. The ways left were Escape at a page
wait with no skip, auto or timed wait running, or a click on the message window's `load_btn`/`config_btn`. How the text
screen's accelerators reach `0x53c810`, and with which notify word, is unread.

## When a screen may not open, and the window's buttons (screens-4, static read)

Evidence: `~/.cache/marie/evidence/screens-4/report.md`. Addresses are VAs of `malie_fabula.exe`.

| Fact | Value | Source |
|---|---|---|
| The story's message window has no screen buttons | `messageframe/normal.svg` and `novel.svg`, in data3 and data4 alike, name one button: `close_btn`. `0x651010` binds `save_btn`, `load_btn`, `config_btn` and the rest only when a window's SVG has them, so in this game no window click opens Load, Save or Config | the four SVGs' `id`s |
| `0x88f978`: script menu lock | set by `0x64ec30` (logs `i MalieSystem_Menu_disable`), cleared by `0x64ec50` (`i MalieSystem_Menu_enable`); both then run `0x506e60`. Load, Save and Config refuse while it is set | `0x64ec3d`, `0x64ec5d`, `0x64ecb0` |
| `0x88f9a0`: skip to the next choice running | set by `0x64f620` when it starts (after `0x64f560` and `0x651fd0` say no), cleared by `0x64f820`, which logs `stop : gotoNextSelect : %d` with the run's length in ms (`0x718510` time minus `0x88f9a4`) | `0x64f64b`, `0x64f82a` |
| `0x7e4b60`: busy flag | set on entry to `0x5062f0` (which returns at once when it is already set; its only caller `0x53e27c`), cleared at its end. What `0x5062f0` does: **unread** | `0x5062f9`, `0x506337` |
| `0x7bd348`: save allowed | written only by `0x61ff20` from its argument; callers pass 1 (`0x61e451`, `0x64e40e`), 0 (`0x64e3ae`) or a script argument (`0x64b6e9`); read by `0x61ebe0`, which the save gate `0x64ec00` uses. Which native `0x64b6e9` serves: **unread** | `0x61ff26`, `0x61ebe0` |

So Load and Config stay closed while the script has the menu disabled, while skip-to-next-choice runs, and while `0x5062f0`
runs; Save also needs the save-allowed flag.

**The right click opens the menu (screens-4 run 1, r_6_6_i, clock 1).** A right click 1.6 s into a page wait, its text
whole, no skip or auto, logged `openDialog: menu` 21 ms later, not Config, though malie.ini binds `MouseRButtonClick=GameConfig`.
The menu opens with one sound, then a second sound and a 300 ms sine tween; it closes with a sound and a 300 ms expo
fade from 1 to 0, ending in `App_EndModal 10014`. Escape posted to `APP` did not close it; a left click did, and that
click did not turn the page. Under the 8.8 s menu the script made no call and the music kept playing. That says
nothing about the story's clock: a page wait never ends by itself. What moves under the menu is screens-5's, below.

## What moves under the menu (screens-5, four Wine runs at clock 1, r_6_6_i)

Evidence: `~/.cache/marie/evidence/screens-5/` (`report.md`, `run-<name>-lines.jsonl`, `scripts/plan-*.txt`). Times are the
trace's ms from start; each run is its own clock.

**The menu opens only at a page wait.** Right clicks inside a 1 s `MALIE_WAIT`, inside the window's 300 ms fade-in and inside a
typing page opened nothing: no `openDialog` line in any of the three runs. Five right clicks 154-444 ms into a page wait all
opened it. So a timed wait and a typing page never run under the menu: they cannot meet it.

| Case | Result | Before | Under | After | Run |
|---|---|---|---|---|---|
| `MALIE_WAIT` 1000 ms | NO MENU (refused) | call 24533.1 (seq 27088) | rclick 24936.0 (27299): nothing logged | `wait_end` 25504.6 (27689): `now` 22507, `end` 22506, on time | wait |
| Typing page | NO MENU (refused) | `_ms_message` 25415.9, `_ms_out` 25677.7 | rclick 25820.3 (27929) at window fade 0.63: fade and typing go on, 113 glyphs by 28962.9 | `_ms_page` 29098.1 | type |
| Sound start | NO MENU (refused) | `MALIE_SOUND` 25328.2, `ds_play` id 6 25588.1 | rclick 25734.7 (26837) | left click 28735.7 shows 24 glyphs at once (28754.8) | sound |
| Tween, 1000 ms (target `0x1dd91a0`, built when a voice stops; owner unread) | RUNS ON | built 47307.5, ticks `now` 1-93 to 47400.6 | `openDialog` 47400.7; next tick 47638.4 at `now` 330, then 758 at 48066.2: its clock is real time, no ticks for 238 ms while the menu read its pictures | reaches 1006 at 48313.9, menu still open | page, hold 3 |
| Voice stream (ds id 20) | RUNS ON (silent tail) | `ds_play` 66247.3; peak 0 from 66848.9 | `openDialog` 67221.2; `ds_unlock` and `ds_stop` 67247.2, 1000 ms after play | | page, hold 5 |
| Story tween built under the menu | RUNS ON | voice 20 stops 67247.2 | 1000 ms tween built at 67464.5, menu open | `EndModal 10014` 70550.3 | page, hold 5 |

An audible voice under the menu is **untested**: voice 20's sound had ended (peak 0) before the menu opened. The engine tweens
share one tween clock (`tween_tick` `base`), and the menu's own 300 ms opening tween is built on it (start 93, end 393 at 47634.9).

What the right click's gate is: `ImageWnd`'s dispatcher sends `WM_RBUTTONUP` (`0x205`) to the focus widget as `0x6217a0(widget, 2)`
at `0x62c49a`, past a bit `0x2` test at `0x62c482` whose source is unread. Which state turns the menu down outside a page wait: **unread**.

**So the story's clock runs under a screen:** the menu meets no timed wait and no typing, and what does run under it (engine tweens
and the sound lane) keeps real time. A page wait holds by itself (screens-4). A script `<layer>` tween, a movie and an audible voice under
it are untested; marie runs them on by the same clock.

## The yes/no box from the title's End (screens-6, one Wine run, draw list on)

Evidence: `~/.cache/marie/evidence/screens-6/` (`report.md`, `yesno-key.txt`, `yesno-windows.txt`, `scripts/plan-yesno.txt`,
`scripts/windows.py`). Times are the trace's ms; frame numbers are draw-list frames. The box opened three times (End clicked at
21289, 30293, 34295); the third ended the program, so a click on Yes was not needed.

| Element | Place (SVG px, `scale(0.8)` to 1024×576) | States | Sound | Command |
|---|---|---|---|---|
| `frame` | image 280,52 724×344, opacity 1, no filter | none | | |
| `yes_btn` | 325,295 310×69; pictures `yes_n` 324,292 312×72, `yes_o` same box | normal `yes_n`; over `yes_o` 0 -> 1 in 0.2 s, frozen; focus `yes_o` opacity 1;0;1 over 1 s, repeating; both `yes_o` uses draw with `filter=url(#Add)` | over: `mouseover.ogg` | `App_EndModal 6` (IDYES) with `ok.ogg` |
| `no_btn` | 647,295 310×69; `no_n` 644,292 316×72, `no_o` | the same four states from `no_*` | over: `mouseover.ogg` | `App_EndModal 7` (IDNO) with `cancel.ogg` |
| `message` | `ui:richtext` 325,102 632×176, font size 24, edge black | text set by the exe (`RichString_Format` twice per open) | | |
| behind | nothing added: no dim, no capture. The title keeps drawing, its own pulse goes on (frames 1743-1745) | | | |

| Event | What the PC does | Trace |
|---|---|---|
| Open (End click) | `openDialog: end` 11 ms after the click; SVG and 5 pictures read (`frame`, `yes_n`, `yes_o`, `no_n`, `no_o`) plus `systemvoice.csv`; `setFocus 3 SVGButton`; no sound of its own (the click's) | 21300.2, seq 38707 |
| Open fade | one 500 ms tween, curve `0x63f590`, built after the reads (175 ms after `openDialog` the first time, 73 ms the second); every box window shares its alpha: `1 - (1 - t/500)^3` (ease-out cubic) fits frames 1726-1742 to 0.003 with start `now` 18559-18560 | 21475.9; frames 1726-1742 |
| Focus at open | Yes (Return at once answered 6) | 36215.9 |
| Right / Left / Tab | move the focus between the two buttons, Tab wraps; each move plays a kind-3 sound: to No the log names `focus.ogg`, to Yes the log names no file (ids 8, 10: **unproven** which file) | 25704.6, 26318.7, 26899.4, 27507.5 |
| Pointer enters a button | `mouseover.ogg` (kind 3), focus does not follow the pointer (Right after hovering No still went Yes -> No) | 23194.9, 24200.2 |
| Pointer leaves | `OUT`, no sound | 25238.0 |
| Escape | `cancel.ogg`, `App_EndModal 7`: the same as No | 28208.4 |
| Click on No | `cancel.ogg`, `App_EndModal 7`, 30 ms after the click | 32323.1 |
| Return on Yes | `ok.ogg`, `App_EndModal 6`; for End this then logs `begin fade out 500`, stops the title music at 37034 and ends with `App_EndModal 0` | 36215.9-37230.0 |
| Close fade | one 500 ms tween, curve `0x63f860` (the menu's expo), built on the answer's frame; alpha fits `2^(-10 t/500)` from frame 1946 to 1953 (start `now` 25293), the tail runs about 10 ms early of that | frames 1946-1961 |

**The prompt.** No file besides the SVG, its pictures and `systemvoice.csv` opens with the box, so the prompt string comes from the exe
or the caller (`title.nut`'s `openDialog("end")`); where exactly is **unread**. The exe's UTF-16 strings name three box SVGs: `mb_yesno`
(`exe+0x3181d8`, beside `FILELIST`'s strings), `mb_input` (`0x31819c`), `mb_yes` (`0x3184fc`); `systemvoice` (`0x31abe4`) and its
`sound#systemvoice_yes_opt`/`_no_opt` (`0x323930`, `0x323964`) say a box can speak its prompt when that option is on. The full list of
prompts: **unread**.

## The menu (screens-7, one Wine run, r_6_6_i, clock 1, draw list on): partial

Evidence: `~/.cache/marie/evidence/screens-7/` (`report.md`, `menu-events.txt`, `menu-key.txt`, `scripts/plan-menu.txt`).
Times are the trace's ms. A key's `input` event is logged at its release (100 ms hold), so the press is 100 ms before it.
The trace (75 MB) is deleted; the draw list was not read, so the fade's alpha per frame is **unread**.

| Event | What the PC does | Trace |
|---|---|---|
| Open (right click at a page wait) | `openDialog: menu` 70 ms after the click, `check.ogg` (kind 3) at once, then `menu.svg` and `frame` + ten `*_o` pictures read (~250 ms), 11 buttons bound to `0x578870`, then one 300 ms tween, curve `0x640080`, then `GETFOCUS` and `focus.ogg` | 27793.2-28049.7 |
| Focus at open | `setFocus 10000 SVGButton` after a `Button3D` focus 0; which button holds it: **unread** (the draw list says) | 28049.7 |
| Hover | `OVER`/`OUT` logged, **no sound** (unlike the yes/no box's `mouseover.ogg`) | 29341.6-30093.9 |
| Right, Left, Tab | each moves the focus (`focus : <widget>`) and plays `focus.ogg` (kind 3), ~70 ms after the press | 31198.5, 31785.1, 32376.6, 32930.0 |
| Escape (sent to `ImageWnd`) | closes: `check.ogg`, `hideFrame`, a 300 ms tween curve `0x63f860`, `App_EndModal 2` 355 ms later | 33542.3-33901.2 |
| Click on qsave | `check.ogg`, `hideFrame`, the same 300 ms close, `App_EndModal 10014` (the code a left click on empty space gave in screens-4); no save file logged: **unproven** whether qsave ran | 43940.4-44370.8 |
| Click on backlog | no sound, `hideFrame`, 300 ms close, `App_EndModal 1002` (`0x3ea`), then `openDialog: backlog` 242 ms later; the backlog reads `config\tab_*` pictures (it is a Config page) | 50228.0-50830.4 |

Sounds on this menu: `check.ogg` opens and closes it, `focus.ogg` moves the focus, the backlog button closes it silently.
A left click with no menu open, at 35428.9, turned the page, so the plan's voice click (38929.5) met no menu: voice, skip and
auto clicks are **untested**, as are Return on the menu and Escape inside the backlog (sent, results unread).

## The menu, drawn (screens-8, two Wine runs, r_6_6_i, clock 1, draw list on)

Evidence: `~/.cache/marie/evidence/screens-8/` (`report.md`, `menu-key2.txt`, `menu-frames-1.txt`, `scripts/plan-menu*.txt`,
`scripts/menu-frames.py`). Times are the trace's ms; frame numbers are draw-list frames of run 1. Each test sat on its own page
wait (`on-call _ms_page from <n> max <n>`, a plan option added for this: `recorder/proxy/src/input.rs`).

| Fact | Value | Trace (run 1) |
|---|---|---|
| Open fade | **none**: the menu's first drawn frame has alpha 1. The 300 ms opening tween (curve `0x640080`) eases `sine` from `b` 1 by `c` 0, a constant 1 | `tween_ease` 29233.3, frame 2167 |
| Close fade | all menu windows share one alpha, `expo` `b` 1 `c` -1 over 300 ms (curve `0x63f860`): 0.9548 at `t` 2, 0.0170 at `t` 174, i.e. `2^(-10 t/300)`. The menu is gone on the first frame after `App_EndModal` (frame 2183, tween `now` 413) | 30566.1-31073.9, frames 2181-2183 |
| What it draws | exactly 2 picture quads over the story: the bar `frame.png` (1282×79 at 0,0, ×0.8) and the focused button's `_o` picture. The 11 `Button3D` windows draw nothing in their normal state (no `_n` picture is ever read): the bar art carries the labels | `dl_frame` frames 2166 (3 `dpup`) -> 2167-2182 (5) -> 2183 (3) |
| Places | `ui:button`s in one row, y 0, height 77 (SVG px; logical = ×0.8): save 171+65, load 244+77, qsave 329+92, qload 425+102, auto 533+81, voice 619+89, skip 714+62, backlog 782+126, config 915+111, title 1031+76; `close_btn` 0,77 1280×643 | `menu.svg` |
| Focus at open | `save`: its `save_o` (rect 176,36 to 232,56) is the second quad from frame 2167 | frame 2167 |
| Focus pulse | `save_f` = `save_o` with opacity `1;0;1` over 1 s, repeating, linear: alpha = `|2·((now - s0) mod 1000)/1000 - 1|` fits frames 2168-2180 to 0.002 with `s0` 305 ms before the first drawn frame (the SVG's build); that first frame (2167) draws it at 1, off the fit by 0.61. Under the close fade the pulse multiplies by the fade (0.27 × 0.9548 = 0.2578) | frames 2167-2182 |
| Under it | the story's 3 picture quads and 113 text quads draw on every frame, unchanged; no story window is logged as changed, so the message window and its text neither fade nor move. The wait mark's own animation: **unread** | frames 2163-2184 |
| Escape | `check.ogg` and `hideFrame` 6 ms after the key press, `App_EndModal 2` 422 ms after it | 30555-30977.5 |

**Quick save, run 1 (qsave clicked at 46474.6).** No `check.ogg`: the click closes the menu (`hideFrame`, 300 ms expo),
`App_EndModal 1020`, then `ok.ogg` (kind 3) 16 ms later, then the save:

| Step | Trace |
|---|---|
| `ScenarioProcessor_SaveReadLabel`; `read.dat` (23,888 B) and `global.dat` (1,312 B) rewritten in `appdata/light/<title>/save/` | 46847.1-46848.2 |
| a 1280×1024 `X8R8G8B8` texture is made through `0x661575` <- `0x638cf1` <- `0x6385fe` (the save path): the capture, after the menu is gone, so the picture holds no menu | 46814.6, frame 2479 |
| `Quick Save 1.DFXSave`, 120,529 B, in `documents/My Games/light/<title>/save/`; it starts with `RGMH`, version 1 | 46865.9 |
| a notice box opens: `mb_yes.svg` with `systemvoice.csv`, one button, `setFocus 3`, a 500 ms open tween curve `0x63f590` (the yes/no box's) | 46891.8-46994.3 |
| the box takes a left click anywhere: `ok.ogg`, `App_EndModal 6`; hovering its button plays `mouseover.ogg` | 48893.0-49011.0 |

screens-7's qsave click (`App_EndModal 10014`, no file) met `close_btn`: run 1's voice click did the same (10014, no `OVER` before
it), while the qsave click logged `OVER` first and saved. A click lands on a button only once the pointer's move has registered;
run 2 moved the pointer there 300 ms before each click.

**Run 2 (one Wine run; trace times are its own).**

| Test | What the PC does | Trace (run 2) |
|---|---|---|
| voice: pointer moved to 531,30 (px 663,36), clicked 400 ms later | the move logs no `OVER`; the click closes the menu as `close_btn` does: `check.ogg`, `hideFrame`, `App_EndModal 10014`. Twice now (run 1 too): why the voice button takes no pointer here is **unread** | 29879.6-30668.6 |
| config: pointer moved to 776,30, clicked | `OVER` 46 ms after the move; the click: `ok.ogg` (no `check.ogg`), `hideFrame`, 300 ms close, `App_EndModal 1030`, then `openDialog: config` on the modal loop's end, 150 ms later | 41199.7-42341.3 |
| config's load under Wine | `config.svg` read at 42346, `game.svg` at 48307, `setFocus 5028` at 61768: 19.4 s from `openDialog` to focus. An Escape (44300) and a click (46300) sent while it loaded did nothing logged; the screen stayed open to the run's end | 42341.3-61768.6 |

**Run 3 (one Wine run).** It held two facts before its page waits ran together:

| Test | What the PC does | Trace (run 3) |
|---|---|---|
| backlog: pointer moved to 676,30, clicked | `OVER` on the move, then no sound, `hideFrame`, `App_EndModal 1002`, as in screens-7; but **no** `openDialog: backlog` followed, and the page turned by itself 3.2 s later (`FrameLayer_SendMessage` 222 then 224). Why the backlog opened in screens-7 and not here: **unread** | 29711.3-33760.9 |
| Escape pressed while the menu reads its pictures | kept: the menu finishes building (`setFocus 10000`), then closes at once with `check.ogg`, `App_EndModal 2` | 35712-36343.2 |

That self-turned page shifted every later page wait, so run 3's title, voice-by-keys and Return tests met no menu.

Button sounds so far: a button that runs an action (qsave, config) plays `ok.ogg` after the close starts; closing without one
(Escape, `close_btn`) plays `check.ogg`; backlog plays nothing (screens-7).

## A save from the menu (screens-8 run 4, one Wine run, r_6_6_i, clock 1, draw list on): partial

Evidence: `~/.cache/marie/evidence/screens-8/` (`saveload-key.txt`, `scripts/plan-saveload.txt`). Times are run 4's trace ms.
The load half did not run: the plan's right click to leave the Save screen closed it (`App_EndModal 0`), so the next right
click and the Load click met no menu and turned the page.

| Step | What the PC does | Trace |
|---|---|---|
| Return on the menu's first focus | it is Save: `ok.ogg`, `hideFrame`, 300 ms close, `App_EndModal 1029`, `openDialog: save` 78 ms after the modal loop ends | 29411.1-29883.7 |
| The Save screen builds | `file.svg`; `itemMax: 48`; `item create 0`-`5`: **6 slots a page, 48 slots** (8 pages); `setFocus 0 FILELIST` 923 ms after `openDialog`. A 1280×1024 `X8R8G8B8` render target (pool 0, from `0x53762b`) is made as it opens; a 300 ms tween curve `0x63f860` and a 1000 ms tween curve `0x63f190` start; a pair of 1000 ms `0x63f190` tweens then restarts every ~2 s while the screen is open (a pulse; which window: **unread**) | 29885.1-30832.4 |
| Pointer onto slot 1 (px 378,246) | `hit 0` | 57380.9 |
| Click on the empty slot 1 | `o click 0`; **no yes/no box**: `mb_input.svg` opens (the comment box: a `TextEdit3D`, `setFocus 6 SVGUITEXTEDIT`, 500 ms open tween curve `0x63f590`) | 57864.0-57982.3 |
| Escape in the comment box | `cancel.ogg`, `App_EndModal 7`, a 500 ms close tween curve `0x63f860`; **the save still runs**, with no comment | 65359-65387.3 |
| The save | `setFocus 0 FILELIST`; a 1280×1024 `X8R8G8B8` system-memory texture via `0x661575` <- `0x638cf1` (the capture, 665 ms after the box's answer: the box has faded); `read.dat` 23,888 B and `global.dat` 1,312 B rewritten; `Save 1.DFXSave`, 119,354 B, in `documents/My Games/light/<title>/save/`; slot 0 rebuilt (`item create 0`, `insertThumbnl 0 0`) | 65927.3-66239.8 |
| Right click on the Save screen | closes it: `App_EndModal 0`, no sound logged; the same 1280×1024 render target is made again and a 1000 ms tween curve `0x63f860` starts | 75460.7-75546.9 |

Slot files: `Save <n>.DFXSave` and `Quick Save <n>.DFXSave` (screens-8 run 1), both starting `RGMH` version 1. The thumbnail's
stored size and format inside the file: **unread** (the capture is the full 1280×1024 back buffer copy).

## The comment box, read whole (saves-3)

Evidence: `~/.cache/marie/evidence/saves-3/` (`pc/run.sh`, `pc/plan6.txt`: save slot 1 with 4 typed letters and OK, then
over it: the overwrite's Yes, 70 letters, Return; `pc/placed-box1.txt` from `extra-3/scripts/placed.py`), and files-8's
`exe.dis`. Page units are the PC's 1280x720.

- **Who opens it.** The Save pick `0x4efd90`: a filled slot asks `mb_yesno` first and stops on No (7); then `0x4ef9a0`.
  `0x4ef9a0` copies the slot file's comment into its buffer `0x88c3ec` (`0x638860` reads the head's UTF-16 at byte 6184,
  an empty slot giving none). With `InputComment` off (`0x6296d0`) it returns 6 at once: no box. Otherwise it reads
  `[SYSTEM] SaveCommentLength` (default 20; data4's `malie.ini` has no such key), holds it to at most 20, and opens
  `0x53d8c0(parent, "mb_input", prompt 0x719180, buffer, length + 1)`. The save runs on any answer but 0.
- **The answer** (`0x53d8c0`). The field starts with the buffer's text: **a second save's box shows the slot's old
  comment.** On 6 (OK, or Return in the field: run 1, 37.67 s) the field's length is read; at 21 or more it opens an `mb_yes`
  notice (prompt `0x720800` formatted with 20) and runs the box again; under 21 it copies the field out. On 7 (No,
  Escape) nothing is copied: **the save keeps the start text**, the slot's own comment.
- **A long comment.** The field takes all 70 letters (no limit while typing); the limit bites at OK, as above.
- **The field.** `ui:textedit` `edit` 330,231 622x42, `fontsize` 39, white with a black edge, over the `white` rect
  325,226 632x52. Its glyphs (`WINDOW` draws) start at x 330; 4 letters end by x 419.
- **The caret.** One `WINDOW` quad 2x41 at the field's top (y 231), 2 px right of the last glyph's box (x 330 empty, 423
  after 4 letters), white. It blinks about 0.5 s on, 0.5 s off from the open (frames 2 to 18 per state at Wine's 10 to 20
  fps, so within about 0.1 s); typing does not visibly restart it.
  The exe (vita-checks-6): `0x52cb30` sets the caret's on flag (`+0x44`) to `(now - start) % (2 x blink) < blink`, with
  `blink` from `GetCaretBlinkTime` (import slot `0x7184cc`), and redraws through `0x52cc80` on a change. `0x52cc80`, when
  on, sets the canvas's mode (`+0x8`, `0x52b740`) to 6, fills the rect with `0xffffffff` (`0x52b600`, a type-2 command),
  and restores the mode. The fill's draw `0x52bf90` sends mode 6 to `0x62dac0`, which sets D3D9 `SRCBLEND` 10
  (`INVDESTCOLOR`) and `DESTBLEND` 1 (`ZERO`) around a white quad (`0x62d940`), then restores 5 and 6. So the caret
  inverts the field: black on its white. Ours the same since vita-checks-6 (`gfx::Blend::Invert`). The recorder's draw
  record shows vertex colour `0xffffffff`; its texture column is stale there.
- **The slide.** Open `0x63f590` 500 ms, close `0x63f860` 500 ms, the box and field sinking 12.5 px x (1 - alpha) (frames
  240 to 245: 0.7, 6.0, 9.3, 11.1, 11.8 px at alphas 241, 132, 65, 29, 14), as the yes/no box.
- **Sounds.** `mouseover.ogg` on a button's hover (also at open, when the pointer already lies on one), `ok.ogg` on OK and
  on Return, `cancel.ogg` on Escape (screens-8). No sound of its own at open.

## Where a box's prompt comes from (screens-8, static read of `malie_fabula.exe`)

Evidence: `~/.cache/marie/evidence/screens-8/exe.dis` (`objdump -d`; deleted at the end, remade by the command). Addresses are
VAs; `.rdata` maps VA `0x718000` to file offset `0x317000`, so the strings screens-6 gave as `exe+0x3181d8` etc. are **file
offsets**: `mb_yesno` is VA `0x7191d8`, `mb_yes` `0x7194fc`, `mb_input` `0x71919c`.

- **The box call.** `0x53d6d0(owner, svg name, prompt)` opens a box and returns its `App_EndModal` code (callers test 6 or 7).
  21 calls in the exe; `0x53d7c0` and `0x53d8c0` are siblings (1 and 2 of the 24 sites that push a box SVG name).
- **The prompt is a UTF-16 literal in the exe**, passed through `0x4fe840`: it hashes the string (`0x4fe880`), looks it up in
  the table at `[0x7c2fc4]` (`0x698370`), and returns the literal itself when the table has no entry. So the prompt is the
  exe's own string unless a translation table replaces it. What fills `[0x7c2fc4]`: **unread**.
- **Count.** 24 sites push a box SVG: `mb_yesno` 13, `mb_yes` 9, `mb_input` 2. 18 of them push a constant prompt (16
  distinct literals, all non-ASCII, 4 to 43 UTF-16 units); the rest build it at run time (one formats a slot number through
  `0x7191b0` before the load box at `0x4efe06`). Two literals are ASCII keys (`end1` at `0x765dac`, `jump` at `0x769930`),
  so some prompts are looked up by key.

| Site | Box | Prompt literal (VA) |
|---|---|---|
| `0x4efa08`, `0x57e71c` | `mb_input` | `0x719180` |
| `0x4efe06` | `mb_yesno` | formatted (slot number, `0x7191b0`) |
| `0x4f08ad`, `0x4f1d83` | `mb_yes` | `0x7194d8` |
| `0x4f62ef` | `mb_yes` | `0x719ba0` |
| `0x53baf3` | `mb_yesno` | `0x720268` (no `0x4fe840`); answer 6 goes on |
| `0x53d348` | `mb_yes` | `0x720710` (in `0x53d2e0`; the quick save's capture ran from `0x53d510`, a different function) |
| `0x565b0f`, `0x571a6d` | `mb_yes` | `0x721a28`, `0x7225f0` |
| `0x5829ee`, `0x61f3e0` | `mb_yesno` | `0x725500`, `0x765dac` (`end1`) |
| `0x628138`, `0x64ef94` | `mb_yes` | `0x7665e4`, `0x7698a8` |
| `0x64ef5c`-`0x64f50c` (6 sites) | `mb_yesno` | `0x76988c`, `0x7698d0`, `0x769900`, `0x7699a8`, `0x76996c`, `0x76993c` |
| `0x53d9ef`, `0x57e7f2`, `0x61f50e`, `0x64ce77` | both | from a register: **unread** |

**The table is `data/system/translation.csv`** (data4, Shift-JIS, 40 rows: the Japanese key, the English text). `0x4fe880` drops every CR,
LF, tab and space from the string before the lookup, and the rows' keys are stored so.

**The title's End** is `0x61f380`: its prompt is string 3 of the exe's string-table resource (`LoadStringW`, `0x509400`; 15 UTF-16 units, one a
line break). Without the break it is row 14's key, and row 14's English is, letter for letter, the 33 characters the PC typeset in
screens-6's box (`text_page` 3). `end1`, pushed beside it, goes to `0x6264a0`: the system voice's name, not the prompt.
marie needs no exe for it: the row's key has FNV-1a 64 `0x240566da0f304e86` over its Shift-JIS bytes. The other prompts are literals or
resources whose keys are found the same way.

Which site the quick save notice and the menu's buttons reach: **unread**.

**The Save screen's overwrite.** In the `FILELIST` handler, a pick of a slot with a file (`0x627c30`) looks the literal at `0x7191b0` up in
translation.csv (`0x4fe840` at `0x4efdea`), prints the slot's number, from 1, into the result (`0x4efdfa`), and asks with `mb_yesno`
(`0x4efe06`); 7 leaves the slot alone. The row is 2: its key holds spaces, which `0x4fe880` drops on both sides, so its FNV-1a 64 without
them is `0xa5547ef2d4a867d1`, and its English marks the number `%d`, unpadded. Read statically; not seen on a PC run.

## The Save screen, drawn (screens-8 run 4's draw list, read in screens-9)

Evidence: `~/.cache/marie/evidence/screens-9/` (`save-frames.txt`, `save-alpha.txt`, `f2140.txt`, `scripts/cut.py`,
`frames.py`, `pulse.py`, `frame-draws.py`). Times are run 4's trace ms; frames are its draw-list frames. The 278 MB trace
is deleted. Places are SVG px (`scale(0.8)`) unless marked logical.

| Element | Place | State and look | Trace |
|---|---|---|---|
| base | `Sprite3D` with no picture, rect 0,-96 1024×672 (logical), drawn first | opaque under everything | frame 2140, window `0x9789f30` |
| `frame` | 0,0 1280×720 | full screen, alpha 1 | `0xb6c2ef8` |
| `save_text` | 0,96 1224×48 | the header, alpha 1 | `0xd645978` |
| slot base `save_0` | 512×156 picture per slot | same picture for empty and filled slots | `0x1d5d588` … |
| `cursor` (focus) | 124,172 to 632,320 (slot 1's box) | blend `INVDESTCOLOR`, `ONE` (the SVG's `Add` = screen); pulses, see below | `0xb6cffb8` |
| `pagenext_n` / `pageprev_n` | 1212,380 44×64 / 24,380 44×64 | normal pictures; `_o` read but not drawn without a hover | `0xb6dab78`, `0xb6eb0e0` |
| tabs | `save_c` 348,0 286×69 (this mode), `load_n` 644,0 288×72 | `_c` = chosen, `_n` = other mode | `0xb7010b0`, `0xbf227d0` |
| page row | 8 pictures at y 668, 28×28, x 488, 540, 588, 640, 688, 740, 788, 840: `page_01`, then `off_dot` and `page_01_n` alternating | the page row's content per picture: **unread** | `0xc3eea98` … `0xd5ab230` |
| `back_n` | 940,672 292×48 | normal | `0xd5b0490` |

**Slots.** 6 a page, 2 columns × 3 rows. Slot origins (logical): x 99.2 and 516.8, y 136.8, 268, 399.2. That is a step of
417.6 × 131.2 logical, 522 × 164 px, from 124,171 px. Frame 2132, windows `0x1d5d588`-`0xd645618`.

| Slot | Draws | Trace |
|---|---|---|
| empty | `save_0` and one `RICHTEXT3D` of 4 glyph quads (frame 2140: 6 slots, 24 text quads) | frames 2133-2851 |
| filled (slot 1 after the save) | `save_0`, the thumbnail (a picture named `Save 1.DFXSave`, at slot +19,+19, 197×111), the `new` badge (slot +12,+9, 40×16), and 20 text quads (frame total 40 = 20 + 5 × 4) | frame 2852 on, windows `0x1d5d978`, `0x1d5da08` |

| Motion | Value | Trace |
|---|---|---|
| Open fade | a mask effect, `time` 0.5 s. Under Wine the build took one 1.1 s frame (2132), so `progress` went 0 then 1: no in-between frame was drawn. From frame 2133 the story draws nothing (113 quads → 24) | `mask_tick` 30832.4, 31004.8 |
| Close fade (right click) | the same mask effect, 0.5 s, `progress` linear in time: 0.478 at 239 ms, 0.836 at 418 ms. The story draws again from the first close frame (113 quads + 5 sprites), the screen's sprites drop from frame 3033 | frames 3025-3033, 75550-76170 |
| Focus pulse | the cursor's alpha runs 0.5 → 1 → 0.5, each half one 1000 ms tween of curve `0x63f190`, eased sine in-out: `0.5 + 0.5·(1 - cos(π t/1000))/2` fits frame 2133 (t 172, 0.536) and 2140 (t 439, 0.7024). The "two pulses" the build logs every 2 s are these two halves of one pulse | frames 2132-2171 |
| Hover | a second cursor window `0xb6d0048` at the same box, `expo` 0 → 1 over 300 ms (0.4888 at t 29, 0.9308 at frame 2715), drawn over the focus pulse; it fades out expo when the screen closes (0.0574, 0.0086) | `tween_ease` 57409; frames 2713-2721, 3023-3024 |
| Comment box close | alpha `expo` 1 → 0 and the box slides down 10 logical px with it (`at` y 0.27 → 9.997) | frames 2836-2849 |

**Sounds.** Hovering slot 1 (57358.7) plays nothing. The only sound on the screen in this run is the comment box's Escape
(`cancel.ogg`, 65386.9). The right click that closes the screen plays none. Sounds on key focus moves and the page buttons:
**untested**.

## A load from the menu, the slot file's head, and skip (screens-10, Wine runs at clock 1, draw list on)

Evidence: `~/.cache/marie/evidence/screens-10/` (`report.md`, `load-events.txt`, `load-after.txt`, `skip-events.txt`,
`scripts/plan-*.txt`, `scripts/pages.py`). One test a run. The load run used the save tree of a save run (Return on the menu =
Save, slot 1, Escape in the comment box), so it loaded that run's `Save 1.DFXSave`. Times are each run's trace ms.

**A load (load run).** The plan's Return 13 s after the page wait landed after the load and turned the restored page; the
facts below end before it.

| Step | What the PC does | Trace (load run) |
|---|---|---|
| Click on the menu's Load (pointer moved 400 ms before) | **no sound**; `hideFrame`, the 300 ms expo close (curve `0x63f860`), `App_EndModal 1028`, `openDialog: load` on the modal loop's end | 27887.1-28256.9 |
| The Load screen builds | `setFocus 0 FILELIST` 952 ms after `openDialog`; the same 1000 ms `0x63f190` pulse pairs as the Save screen, every ~2 s | 28256.9-29255.1 |
| Pointer onto slot 1 | the hover tween, 300 ms `0x63f860`, as on the Save screen | 34496.9 |
| Click on the filled slot 1 | **no yes/no box and no sound**: a 500 ms `0x63f860` tween and `begin fade out 500` 17 ms after the click; `App_EndModal 0` 555 ms after it | 34988.1-35543.1 |
| `loadgame` | 656 ms after the click: the file is read, `GlobalLoad(1):8264`, then the flags, then the VM state (`read 'SPST' 8272, 2974`) | 35643.7-35684.2 |
| What the screen shows | from the load's first frame (2083) to frame 2158: **nothing but the clear** (0 quads, one `dpup`); an object `0x414c630` fades its elements 4 and 5 out (alpha 0.22/0.32 at 35687.9 to 0.014/0.020 at 35808.1) | frames 2083-2158 |
| The story stands again | frame 2159 draws picture, window and text together (31 quads): **1,189 ms after the slot click**. No music or voice starts on the load itself: the saved page had none playing; the first music (`bgm/25`, `ds_play` at 39055.2) follows the next page's turn | 36177.5 |

So the PC's load from a slot is: click, 500 ms fade out, a black gap while the file loads (under Wine ~530 ms), then the
whole page at once, with no fade in seen in the draw list. The order "music, picture, window, text" could not be told apart
on this page (no music; picture, window and text share frame 2159). The `begin fade out` alpha per frame: **unread**.

**The slot file (static, `Save 1.DFXSave` of the save run, 116,624 B).** Little-endian.

| Offset | Length | Holds |
|---|---|---|
| 0x0000 | 4 | `RGMH` |
| 0x0004 | 4 | version, 1 |
| 0x0008 | 4 | offset of the state block, 8232 (`0x2028`): the head is fixed size |
| 0x000c | 4 | the state block's length, 5938 |
| 0x0010 | 4 | 0 (purpose **unread**; the comment was empty) |
| 0x0014 | 4 | the thumbnail's length, 102,454 |
| 0x0024 | 60 | the game's title, UTF-16, NUL-ended; zeros after it |
| 0x0828 | 14 | the slot's label, UTF-16 `Save 1` with its NUL (no comment was typed: whether a comment goes here or beside it is **unread**) |
| 0x2028 | 5938 | the state: `ROU1`, version 4, `MALIESYSTEM`, an `SPST` block of 2974 B (the VM's, per the load's log) |
| 0x3b5a | 102,454 | the thumbnail: a whole Windows **BMP**, 54 B header, **213×160, 24-bit**, bottom-up, rows padded to 640 B |

8232 + 5938 + 102,454 = 116,624: nothing follows. **No date in the file**: no SYSTEMTIME year, Unix time or FILETIME near the
run's clock in the first 14,170 B. The Save and Load screens look up each slot with `FindFirstFileW` (107 `Save <n>`, 24
`Quick Save <n>`, 18 `Auto Save <n>` lookups in the save run), whose result carries the file's write time, so the slot's date
is most likely the file's own time (static address: **unread**). The thumbnail is 213×160 stored and drawn 197×111 px in the
slot (screens-9). `Auto Save <n>.DFXSave` is a third slot kind.

**Skip from the menu (skip run, fresh save tree, so every page unread).**

| Step | What the PC does | Trace (skip run) |
|---|---|---|
| Pointer onto skip (596,30 logical) | `OVER` at once | 28101.2 |
| Click | **no sound**; `hideFrame`, the 300 ms expo close, `App_EndModal 1022`, then `systemvoice.csv` opened | 28499.5-28886.2 |
| The next 29 s | **nothing moves**: no page turn, no `text_page`, every frame 31 quads to the run's end (58001) | frames to 58001 |

With the default config, skip on an unread page does nothing: it does not even turn the page it starts on. Skip over read
pages (its time a page, fades, movies, voices) needs a save tree with read marks: **not run**.

Menu codes so far: save 1029, load 1028, qsave 1020, skip 1022, backlog 1002, config 1030, Escape 2, `close_btn` 10014.
Button sounds: load and skip play none (as backlog), against `ok.ogg` for qsave, config and save.

## The load's fade, auto from the menu, and the title from the menu (screens-11, screens-10's kept traces)

Evidence: `~/.cache/marie/evidence/screens-10/` (`load-fade.txt` from `scripts/menu-frames.py load/trace.jsonl 34980 35720`,
`auto-pages.txt`, `auto-calls.txt`; the auto and title runs' plans are `scripts/plan-auto.txt`, `plan-title.txt`). Times are each
run's trace ms; `now` is the draw list's frame clock. The traces were deleted once read.

**The load's 500 ms fade out (load run).** `begin fade out 500` is a full-screen black quad: window `0x414cfd8`, `Sprite3D`,
picture none, colour `0xff000000`, rect 0,0 2048×2048, group 0, identity matrix. It is the **last draw of every frame**
(draw order 109 of 109 on frame 2079), so it covers the whole Load screen, hovered slot included. Its alpha is **linear over
500 ms** of the frame clock from the click's frame (2074, `now` 32614):

| Frame | `now` | alpha | (now - 32614) / 500 |
|---|---|---|---|
| 2074 | 32614 | not drawn | 0 |
| 2075 | 32682 | 0.134 | 0.136 |
| 2076 | 32766 | 0.302 | 0.304 |
| 2077 | 32808 | 0.386 | 0.388 |
| 2078 | 32856 | 0.482 | 0.484 |
| 2079 | 32962 | 0.696 | 0.696 |
| 2080 | 33054 | 0.878 | 0.880 |
| 2081 | 33108 | 0.986 | 0.988 |
| 2082 | 33217 | 1.000 | (clamped) |

`App_EndModal 0` logs on frame 2081, the load runs after frame 2082, and frames 2083-2158 draw nothing (screens-10). The
slot's own hover tween keeps running under the black (alpha 0.63 -> 0.50 -> 0.58, frames 2074-2082).

**Auto from the menu (auto run, 458,30 logical).**

| Step | What the PC does | Trace (auto run) |
|---|---|---|
| Click | **no sound**; `setFocus 0 Button3D`, `hideFrame`, the 300 ms expo close (`0x63f860`), `App_EndModal 1051` | 27810.7-28143.4 |
| At once | `systemvoice.csv` opened, then the script goes on from the page wait without a click: `_ms_clear` 60 ms after the modal ends | 28172.4-28203.8 |
| Each segment | revealed as usual, then turned by itself: no input in the run after the click | 30512.6-58243.2 |

The wait per segment, from the trace's `text_range` (letters = the range's length) and `text_fade` (the reveal reaching 1).
The prologue has **no voice**, so the voice's end is not measured.

| Range | Letters | Reveal (range to fade 1) | Fade 1 to next `_ms_out` | `_ms_pause` to next `_ms_out` | Range start to next range |
|---|---|---|---|---|---|
| 0-145 | 145 | 3740 | 5010 | 4822 | 8750 |
| 145-216 | 71 | 1800 | 4339 | 3415 | 6139 |
| 216-305 | 89 | 2356 | 5033 | 4091 | 7389 |
| 305-363 | 58 | 1551 | 3900 | 3536 | 5451 |

Only the range start to the next range grows with the letters, and not linearly (52.9, 62.5 and 24.3 ms a letter between
pairs). Wine's 50-160 ms frames blur each figure by up to one frame; the formula needs the exe's auto wait (`exe+0x31abd0`-
`0x31b1f8`, `autospeed`): **unread**. What turns auto off: **not run** (no input after the click). The mark: no window object
is drawn after the click that was not drawn before the menu (first-seen windows from 26000 ms), so the PC shows **no auto
mark** in the draw list (checked by window object, not by pixels).

**Title from the menu (title run, 855,30 logical).**

| Step | What the PC does | Trace (title run) |
|---|---|---|
| Click | `ok.ogg` (kind 3), `hideFrame`, the 300 ms expo close, `App_EndModal 1033` | 27132.6-27458.2 |
| The box | `mb_yesno.svg` with `systemvoice.csv`, 19 ms after the modal loop ends; two `text_page`s typeset (7 and 43 letters) and the 500 ms `0x63f590` open fade, as End's box | 27476.7-27576.5 |
| The prompt | 43 letters: of `data/system/translation.csv`'s 40 rows only **row 12** has an English text of 43 characters (line breaks dropped, spaces kept, the count that matched End's row 14 at 33); its key's FNV-1a 64 over Shift-JIS with CR, LF, tab and space dropped is `0x6ae428f99475eedc`. Matched by length only: the exe site that pushes it is **unread** | 27575.7 |

The run clicked nothing on the box, so the fades to the title and the music after Yes are **not run**.

## The backlog from the menu (screens-11, one Wine run, clock 1, draw list on): partial

Evidence: `~/.cache/marie/evidence/screens-11/` (`backlog-events.txt`, `scripts/plan-backlog.txt`). Eight segment waits
clicked (two pages: the first, then 7 segments into the second), then the menu at the ninth wait and its backlog button
(676,30 logical, pointer moved 400 ms before). Times are the trace's ms. Input-plan syntax learned: "only the nth event" is
`from n max n`; `from n max 1` never fires.

| Step | What the PC does | Trace |
|---|---|---|
| Click on backlog | **no sound**; `setFocus 0 Button3D`, `hideFrame`, the 300 ms expo close (`0x63f860`), `App_EndModal 1002` | 79106.2-79231.0 |
| The modal ends | `openDialog: backlog` 337 ms after `App_EndModal`; `systemvoice.csv`, then **`config/config.svg` first** (its frame, close and four tab pictures), then `config/backlog.svg` (`backlog_base1`, `backlog_base2`, `backlog_caption`, `bl_close_n`/`_o`, `knob_bl`) | 79567.4-95761.1 |
| Entries laid out | `BacklogLayer_UpdateLog 9ms` logs one line per entry, `<index> : <height>`: `0 : 64`, `1 : 335`. **One entry a page**, not a line: entry 0 is the first page (31 letters, box 869×64, text block 345×37), entry 1 the current page (541 letters, box 869×335, block 863×333: the whole page's block, as the story laid it out) | 96841.3-98505.5 |
| Each entry | `insertLog <n> : <n>`, a `RichString_Format`, and a tween on curve `0x63f590` with start = end (no visible fade: 0 and 7 ms) | 97775.2-98066.7 |
| Ready | `setFocus 4007 MalieSystem_Backlog` (dialog id 4007), **19.8 s after the click** under Wine with the draw list on: the screen's pictures load one at a time, 300-500 ms apart | 98895.7 |

Entries stack in a 867×600 container (`text_place` container), each entry's text placed at 0,0 of its own box. Whether the
current page's entry shows its unrevealed segments: the entry was typeset with all 541 letters; what it draws is **unread**
(the trace ends 0.1 s after focus).

The plan's Up, Up, Up, Down and Escape (82806-91808) all landed **before** the screen was ready and changed nothing visible
in the log. So scrolling by keys, wheel and bar, the voice buttons, how it closes and its sounds are **not measured**: the
next run must wait for `setFocus 4007 MalieSystem_Backlog` (an `on-log` trigger) before its keys. The recorder has no wheel
input.

## Skip over read pages, from the menu and by Ctrl (screens-11, Wine runs at clock 1)

Evidence: `~/.cache/marie/evidence/screens-11/` (`scripts/plan-read.txt`, `plan-skip.txt`, `plan-ctrl.txt`). The read marks
came from a read run on a fresh save tree: 18 segment waits and the page waits clicked, then two quick saves (`WM_COMMAND`
40040). That tree then held `appdata/.../save/read.dat` (absent after a run with no quick save) and `Quick Save 1`/`2`. The
skip run (menu skip at the first page wait, pointer moved 400 ms before) and the Ctrl run (Ctrl held 40 s real from the first
page wait) each ran on a copy of it. Times are each run's trace ms.

| Fact | Skip from the menu | Ctrl held |
|---|---|---|
| Start | click 29417.7, `App_EndModal 1022` 347 ms later, the next page's music and picture at once | Ctrl down about 27447; the page turns 20 ms later (music open 27467.7) |
| Pages passed | 5 (541, 696, 420, 459 and 291 letters), 20 segment turns | the same 5 pages, 20 turns |
| A segment's text | **shown whole at once**: its `text_fade` reaches 1 within 1 ms of `text_range` (every segment of the 20) | the same |
| Time a segment (`_ms_out` to `_ms_out`) | 36-1608 ms, sum 15,056 ms for 20 (mean 753) | 33-1630 ms, sum 14,712 ms (mean 736) |
| Where it stops | at the **first unread segment** (page 291's 0-51): `_ms_out` 45093.4, then nothing to the trace's end (98812): no reveal, no page wait call, no further turn | at the same segment (`_ms_out` 42628.0), **although Ctrl was still held** for 25 s more |
| Sounds | none of its own; the pages' music plays | the same |

The two columns match turn for turn (each pair of segment times within 40 ms), so the per-segment time is the script's own
work under Wine, not a skip rate: the draw list ran at a median 214 ms a frame in the skip run (75 frames in 15 s). A Windows
run is needed for the real pace. In this stretch: no transition besides the first page's (its mask ended at 30291, before the
first turn), no voice, no movie, no timed wait; so skip's effect on fades, movies, voices, waits and effects is **not
measured** here. The mark skip shows: **unread** (the draw list was off in the Ctrl run, and the skip run's windows were not
read). With the default config, both skip and Ctrl stop on unread text, and skip on an unread page does nothing at all
(screens-10).

## Config from the menu, opening only (screens-11, one Wine run, clock 1, draw list off): partial

Evidence: `~/.cache/marie/evidence/screens-11/scripts/plan-config.txt` (menu at the first page wait, config at 776,30 logical,
pointer moved 400 ms before; nothing after). Times are the trace's ms.

| Step | What the PC does | Trace |
|---|---|---|
| Click on config | `ok.ogg`, `App_EndModal 1030` 344 ms after the click | 29075.7-29419.7 |
| Build | `openDialog: config` 27 ms later; `config/config.svg` opened twice | 29447.0-29456.4 |
| Ready | `setFocus 5028 SVGButton`, 5.9 s after `openDialog` under Wine | 35395.6 |
| Settings file | the exe names `maliecfg.ini` in the save tree's `appdata/light/<title>/` at start, but the Config items live in the registry, `HKEY_CURRENT_USER\Software\light\<title>` (script-fixes-33, "Config's items, keys and defaults"); `maliecfg.ini` carries only `[DIRECT3D]` and `FPS` | 434.3 |

Each page's elements, places, defaults and sounds, and which change applies at once: **not measured**. The backlog's second
run (keys gated on `setFocus 4007`) never opened the backlog: its menu click at the ninth segment wait met no menu (inputs at
the right times, no `openDialog: backlog`), cause unread.

## Auto's wait (screens-12, static read of `malie_fabula.exe`)

Evidence: `~/.cache/marie/evidence/screens-12/` (`auto-fit.txt` from `scripts/auto-fit.py`; `scripts/dis.sh`, `scripts/callers.py`).
Addresses are VAs. The strings screens-1 named (`exe+0x31abd0` `autospeed`, `0x31b1f8` `autovoice`) are only the Config page's
item names (`0x629dd6`, `0x629d64`: name to getter; `0x62a5b1`, `0x62a633`: name to setter).

| Fact | Value | Source |
|---|---|---|
| Speed | global `0x88bfcc`, clamped to 0-100 by its setter; loaded from key `AutoSpeed`, **default 50** when the key is absent | `0x629220`; `0x62b189` |
| `autovoice` item | global `0x88c010`, key `IsAutoMSG`, default 1; its part in auto's wait: none in the code below (its users `0x53c94b`, `0x5065c0`, `0x61e0ef` and others: **unread**) | `0x6291c0`; `0x62b12c` |
| Auto on | global `0x875984`; set by `0x61e0b0`, cleared by `0x61e100` (both then call `0x662600`) | `0x61e0b0`, `0x61e100` |
| Armed | at each page wait (`0x61f0f0` -> `0x61f100` -> `0x61e130`, from the script native at `0x64b632`): when auto is on, the start time is stored (`0x875978` = clock `0x6492d0`) and the wait (`0x87582c`) set | `0x61e130` |
| Wait with a voice | when sound slot 9 is playing at the arm (slot 9 is every voice: `0x629350` returns `(character << 16) | 9`), the wait is 0: the page turns on the first tick the voice slot is silent, **no extra delay** | `0x61e139`, `0x61e097`, `0x626bb0` |
| Wait without a voice | **`15 * letters + 10 * (3 * (100 - speed) + 100)` ms** from the arm; at speed 50 that is `15 * letters + 2500`. `letters` is the current segment's length: the text buffer `0x88fa68`'s length up to segment `0x88fa04` minus its length up to the one before (`0x69abe0`) | `0x6291d0`, `0x652670` |
| The turn | each tick, `0x61e060`: elapsed >= wait, or wait 0 and slot 9 silent -> `0x61f330` (the page's advance, also the click's); skip on (`0x5096f0`) turns at once | `0x61e060`, `0x65fd30` |
| Tick rate | once a frame: the frame update `0x53e06c` calls `0x6206e0` -> `0x65fd00` -> `0x61e060`; no timer. "Silent" is slot 9's sound object reporting not playing (`0x626bb0` -> `0x5358f0` -> `0x6969a0`), so auto turns on the first frame after that object stops, with no wait of its own. leftovers-21 r2 (real-time device, `r_5_5_i`, auto on at the second pause over an 8,634 ms voice): six voices, four outlasting their text, each buffer stopped 70-198 ms after its file's length and auto turned 32-279 ms after the stop, at 5-15 Wine frames a second: the first frames after the stop, as ours (`turn_auto`) | `0x53e06c`, `0x6206e0`, `0x626bb0` |
| Turned off by | `0x61e100`, 15 callers: the text screen's `0x3f2` (Escape, sound 6) and the Load, Save and Config commands (screens-3), `APP` at `0x4ffc93`, and `0x61e3d3`, `0x628693`, `0x64d866`: **unread** | callers of `0x61e100` |

Against screens-11's four segments without a voice (speed 50, measured from `_ms_pause` to the next `_ms_out`):

| Letters | Formula | Measured | Error |
|---|---|---|---|
| 145 | 4675 | 4822 | +147 |
| 71 | 3565 | 3415 | -150 |
| 89 | 3835 | 4091 | +256 |
| 58 | 3370 | 3536 | +166 |

All four are within two Wine frames (300 ms). Measured from the reveal's end instead, the errors are +335 to +1198: the
clock starts at the page wait, not at the reveal's end. The -150 says the trace's `_ms_pause` line lags the arm by a frame or so
under Wine; a Windows run would tighten this. The Config slider `autospeed_vol` (0-100, page 10) is the speed.

On the clock the exe reads (main-42, `bin/auto.py`): `0x61e130` stores `[0x88f6a0]` at the page wait and `0x61e060` compares it once a
frame, and the recorder's `dl_frame` carries it as `clock`. All 28 unvoiced waits of gaps-1's runs at speeds 0, 50 and 100 last the
formula or longer, never shorter. 23 turn on the first frame past it and the other 5 one frame later.

| Speed | Waits | Past the formula, ms | Same 7 pages against speed 50 | Formula |
|---|---|---|---|---|
| 0 | 8 | 13-166 | +1,566 | +1,500 |
| 50 | 10 | 2-66 | | |
| 100 | 10 | 5-122 | -1,479 | -1,500 |

gaps-1's 1,600-1,617 ms counted from the last glyph, so it held the frames between the reveal's end and the page wait too.

## Config's items, keys and defaults (screens-13, static read of `malie_fabula.exe` and the `data4` SVGs)

Evidence: `~/.cache/marie/evidence/screens-13/` (`load.dis` = `0x62ace0`-`0x62b1b0`, the loader; `getitem.dis` = `0x629c00`-`0x62a000`,
item name to getter; `acc.dis` = the getters and setters `0x629180`-`0x629c00`; `getters.dis` = the file readers). Places are page-SVG px
(every page wraps its content in `scale(0.8)`); a page's base image sits at 0,100.

How the loader reads (`0x62ace0`, logs `Config: load`): every key is looked up in the config store `0x913e60` (`0x699fe0`). A bool key
(`0x62b700`) is true when its value equals `TRUE`, else the default; an int key (`0x62b790`) is `_wtoi` of its value, else the default; a
colour key (`0x62b750`) is parsed by `0x65f050`. Some defaults come from `malie.ini [SYSTEM]` first (`0x639fb0` int, `0x639fd0` string)
and fall back to a constant. A key absent from the store takes the default, so the "new player" column is what a fresh install runs on,
given `malie.ini` as shipped. The store is the registry, not a file: its lookup `0x699fe0` opens `HKEY_CURRENT_USER`
(`push 0x80000001`, `0x699fe9`) under the key `Software\light\<title>`, where a Wine run's `user.reg` also holds the exe's `InstallDir`
and `SaveDataCode`; values are strings, so `SkipMode` = `all` and `SkipSpeedHigh` = `TRUE` go in as `REG_SZ` (script-fixes-33).
`maliecfg.ini` (path set by `0x50a8f0`) holds only the profile keys read through `0x50a6a0`-`0x50a6e0`: `[DIRECT3D]` and `FPS`.
The saver: `i saveConfig` at `0x766928`, **unread**.

**Game page (`game.svg`)**, eight two-value options, each a pair of `ui:button`s 238×55:

| Item (ids `<item>_<value>_opt`) | Values, x | y | Global | Key | New player | Ours (test); PC run |
|---|---|---|---|---|---|---|
| `screen` | `window` 101, `full` 352 | 221 | `0x506b70` (setter) | `FullScreen` bool | 0 (window); forced 1 when `0x53eab0` is true (unread) | makes no sense: one screen size. Its row carries the extra branch's switch, `g_hint` (scoreboard A7) |
| `cheffect` | `normal` 101, `high` 352 | 341 | `0x88bf58` | `CharaEffectSkip` bool | 0 | `<char>`'s and `<charclear>`'s times go to 0 (image_block.rs `effect_skip_takes_the_time_from_its_kind_of_change`, `chara_effect_skip_takes_a_charclears_time`); on in config-2 `skip`, whose timed `<char>`s (350 ms) `tags.py` does not measure. Measured (main-43 `charfade.py`, sprite draws of `r_1_1_i`): on, none of 8 replacing `<char>`s of 350 ms draws the old sprite with the new; off, 7 of 7 draw both over 268-316 ms: yest compared |
| `cgeffect` | `normal` 101, `high` 352 | 461 | `0x88bf5c` | `CGEffectSkip` bool | 0 | `<cg>`, `<layer>`, `<layerclear>` and a block's crossfade at once (image_block.rs `cg_effect_skip_runs_a_timed_picture_change_at_once`); config-2 `def`, `skip`: 972, 457, 977, 493 ms to 0. `<ef>` (`0x64c920`) and `<shake>` (`0x64d070`) keep their times: neither handler asks for it (config-3), ours alike |
| `mweffect` | `normal` 101, `high` 352 | 581 | `0x88bfe8` | `EnableShowAnimation` bool | 1 | the window shows and hides at once when off (backlog.rs `show_animation_off_hides_and_shows_the_window_at_once`); config-2: fades of 231-355 ms to 0 |
| `aspect` | `16_9` 696, `4_3` 947 | 221 | read at `0x517450` | `AspectRatio` string, `16:9` (`0x71d474`) or `4:3`; the page binds `game#aspect_16_9_opt` and `_4_3_opt` at `0x57c9ac`, `0x57c9c1` | `16:9` most likely (the string beside the read; not traced) | the owner chose 16:9 for the Vita (2026-12-18); there the row is greyed and takes no focus and no tap |
| `voicecut` | `yes` 696, `no` 947 | 341 | `0x88bf50` | `VoiceCut` bool | 1 (yes) | a click fades the voice over 300 ms, or with it off leaves it (audio.rs `with_voice_cut_off_the_click_leaves_the_voice_playing`); config-3 `read` (on): 3 clicked voices fade over 300 ms; `rest` (off), same clicks: none fades |
| `savecomment` | `yes` 696, `no` 947 | 461 | `0x88bf54` | `InputComment` bool | 1 (yes) | the comment box (saves-3; menu.rs `the_comment_box_saves_its_text_and_escape_keeps_the_slots_own`); config-3 `rest` (off): a click on slot 1 saves with no box |
| `autosave` | `yes` 696, `no` 947 | 581 | `0x5095b0`/`0x509cd0` | `AutoSave` bool | 1 (yes) | a save at each shown choice, none when off (save.rs `a_shown_choice_takes_one_auto_save_into_the_next_auto_slot`); on: leftovers-6 runs; off: config-3 `choice`: message 117 shown 7 s, no auto save file |

**Text page (`text.svg`)**: three sliders (`ui:scrollbar` 493×36, knob `bar` 29) and five options:

| Item | Kind, place | Range, step (`page`) | Global | Key | New player | Ours (test); PC run |
|---|---|---|---|---|---|---|
| `textspeed_vol` | slider 100,229 | 1-9, 1 | `0x88bfc8` | `MessageSpeed` int | 5 | the reveal's step (scene `a_segment_lasts_the_pcs_truncated_slots_at_each_speed`); gaps-1 at 1, 5 and 8 equal (rows 95, 130) |
| `autospeed_vol` | slider 100,349 | 0-100, 10 | `0x88bfcc` | `AutoSpeed` int | 50 | auto's page wait (menu.rs `auto_turns_the_page_once_its_wait_from_the_page_wait_has_run`); gaps-1 at 0, 50, 100: every wait the formula's, to the frame ("Auto's wait", main-42) |
| `window_vol` | slider 100,469 | 0-100, 10 | `0x88bfd0` | `MessageOpacity` int | `malie.ini` `MessageOpacity` (70 as shipped), else 80 | built (dialog-21): the message window's frame art (plate, name plate, frame) takes it over 100 at the next draw by `0x6201c0` (getter `0x629550`); the page text and the choice's options do not (choice-opacity: options at alpha 1); config-3 `rest` at 30: the art rests at 0.3 |
| `openface` | option `yes` 101, `no` 352, y 581 | | `0x88bfe4` | `OpenFace` bool | `malie.ini` `OpenFace` (`TRUE`) gives 1 | the black edge of the window's text (below); read_marks.rs `open_face_off_takes_the_edge`, scene `a_picture_takes_the_message_colour`; config-3 `read` |
| `autovoice` | option `yes` 696, `no` 947, y 221 | | `0x88c010` | `IsAutoMSG` bool | 1 | off, auto leaves a voiced page's window down (backlog.rs `autovoice_off_under_auto_keeps_a_voiced_pages_window_down`); gaps-1 `av-on`, `av-off` (row 128) |
| `skip` | option `readonly` 696, `all` 862, `auto` 1027, y 341, 158 wide | | `0x88bfec` | `SkipMode` string: `all` 1, `auto` 2, else 0 | 0 (`readonly`) | `all` built (dialog-21): skip passes unread text; `0x629720` returns `SkipMode != 1`, read at `0x506782` for a menu check; what `auto` does (dialog-23): at each `_ms_out` (`0x61f0d0` calls `0x620130`), when `SkipMode` is 2 and the text has just turned from unread to read (`0x61ec30` true now, false at the last call, kept in `0x875830`), it posts `WM_COMMAND 40041`, the jump to the next choice: reaching read text skips on to the next choice. Built, with its question (read_marks.rs `skip_mode_*`); PC runs: `auto` reader-8, reader-11, `all` dialog-26 |
| `skspeed` | option `normal` 696, `high` 947, y 461 | | `0x88c01c` | `SkipSpeedHigh` bool | 0 (normal) | getter `0x629700`, read by the frame loop at `0x53e2a0` and `0x53e2e7`: when it is 0 the loop calls `0x53eaa0` (unread; most likely the frame's present or its wait), when 1 it skips that call, so high skip runs frames without it. Built (skip_high.rs `high_skip_turns_eight_pages_a_frame_and_normal_one`); PC: 239 pages in 78 s off, 7.6 s on (dialog-23) |
| `readcolor` | option `yes` 696, `no` 947, y 581 | | `0x88bfd4` | `EnableReadColor` bool | 0 (no) | read text in `#ae1dac` (below); read_marks.rs `read_text_takes_configs_read_colour`; config-3 `read` |

**Read colour and open face (config-3).** "Open face" is outlined type, not a character's face. `0x6513b0` sets the message window's text:
fill `0x65fc60` (`[0x891298]` when `EnableReadColor` is on and `0x61ec30`, the segment is read, else the script's colour) by `0x62e950`,
edge (text `+0x9c`) by `0x62e6b0`: `0xff000000`, or 0 with `OpenFace` off. `[0x891298]` is `malie.ini [SYSTEM] ReadColor`, `red` when
missing (`0x61de7f`); data4's and Steam's files both say `#ae1dac`. The readers of both flags that build text are all message windows
(`0x6513b0`, `0x522cd0`, `0x523910`, `0x572a60`, `0x5741b0`). PC run `read` (both changed, `r_1_1_e`; quick save at page 3, quick load at 8):
the pages' glyphs are `ffffff` at first and `ae1dac` from the load on, edge 0 throughout, the speaker's name alike; the notices and the
backlog stay `ffffff` with edge `ff000000`. A choice's options: `ffffff` with edge `ff000000` under both (run `choice`, `r_1_1_b`, message 117).

**Sound page (`sound.svg`)**: seven sliders 0-100, step 10, knob `bar` 36, five test buttons and one option. Each channel is a key in the
store's `Sound` section (`0x676e40` enumerates it with `0x676f70`), a value `<mute>,<volume>` (`%s,%d`, main-42): `0x676f70` takes the number after the
comma as the volume and the text before it, `True` or `False`, as the mute flag. The value names are `0x7bd69c`'s: `BGM`, `SE`, `Voice`,
`SystemSE`, `MusicRoom`, `Movie`, `BGV`, `Env`. With `BGM` and `Voice` at 30 the PC hands
DirectSound -1960, at 0 -10000 (20 sounds each, main-42): ours' `pc_gain`. Defaults: data4's `malie.ini [SOUNDDEFAULTVOLUME]`, the values row 47 measured on the running exe
(data3's file, the other game's, differs).

| Item | Place | New player (`malie.ini`) | Test button |
|---|---|---|---|
| `master_vol` | 100,229 | 100 (row 47's cfg 8) | none |
| `bgm_vol` | 100,349 | `BGM=45` | none |
| `voice_vol` | 100,469 | `Voice=90` | `playvoice_chk` 530,518 (`[CONFIG] VoiceTest`) |
| `env_vol` | 100,589 | `Env=70` | `playenv_chk` 530,638 (`EnvTest`) |
| `se_vol` | 693,229 | `SE=70` | `playse_chk` 1123,278 (`SeTest`) |
| `systemse_vol` | 693,349 | `SystemSE=40` | `playsystemse_chk` 1123,398 (`SystemSeTest`) |
| `movie_vol` | 693,469 | `Movie=80` | `playmovie_chk` 1123,518; preview `ui:custom moviepreview` 851,331 192×109 |
| `fadebgm` | option `no` 697, `yes` 948, y 581, 236×52 | `FadeBGM` bool, 0 (no); global `0x88c008` | |

Built: the sliders set the mixer's lanes (`engine::config::volumes`; menu.rs `a_volume_slider_changes_what_plays_now_and_stands_after_a_restart`,
`the_movie_slider_sets_the_gain_a_movie_opens_at`), the test buttons (row 54). The PC's levels are compared at the defaults only (row 47,
main-12). `fadebgm`: the music dips by half under a voice (backlog.rs `fade_bgm_dips_the_music_under_a_voice`; config-2 `skip`: 45 to 22-23).
The option `SystemVoice` has no file to play (leftovers-20). The voice boxes on the PC: reader-12 `mute`.

**Voice page (`voice.svg`)**: 27 checkboxes `chara01_chk`-`chara27_chk`, 121×151, three rows of nine at y 171, 333, 495, x 50 + about
132.3 per column. data4's `malie.ini [CONFIG]` names 22 characters, `CHARA01`-`CHARA22`, the last the others, so five boxes have no
character: what the PC does with them is **unread**. `[SOUNDDEFAULTVOLUME] CHARA01=` and on give a per-character default. Store key and value: **unread**. Built: yes, the boxes and their store (`engine::config`'s voice boxes, row 54; dialog-21).

**`config.svg`**: tabs `tab_game_opt` 51, `tab_text_opt` 348, `tab_sound_opt` 645, `tab_voice_opt` 942, all y 0, 286×68, written as
`[option] tab:<page>:true`; `close_btn` 944,673 284×47. There is **no default button and no back button** in `config.svg` or any page:
the only button besides the tabs is `close_btn`. The command each sends: **unread** (Config's handler is not traced). The
`systemvoice` item (`SystemVoice`, global `0x88c00c`, clamped to 0..count-2 of `0x625e30`) has no element on these four pages.

**Makes no sense on a Vita** (the owner decides): `screen` (window or full: the Vita has one screen mode); `aspect` (the Vita panel is
16:9 and fixed); `savecomment`'s typing (needs an on-screen keyboard, the Vita's IME, or a fixed
comment). No font-smoothing or mouse item exists in this Config.

## The system sounds by number

`0x6262a0(n)` plays the nth name of the exe's table (file offset `0x3bbf5c`), each a key of `malie.ini`'s `[SYSTEMSE]`: 0 `OK`, 1 `CANCEL`, 2 `FOCUS`,
3 `MOUSEOVER`, 4 `SETFOCUS`, 5 `ERROR`, 6 `CHECK`, 7 `PAGE`, 8 `START`, 9 `LOGO`. The menu's open is sound 6 by the read and `check.ogg` in the
trace (screens-7). So Escape turns auto and skip off with `check`, an option of Config plays `check`, its close plays `cancel`.

## Config's handler (screens-14, static read of `malie_fabula.exe`): partial

Evidence: `~/.cache/marie/evidence/screens-14/` (`bind.dis`, `bind2.dis` = `0x57c000`-`0x57d400`, element to command id;
`handler.dis` = `0x57d400`-`0x57e400`, the page items' handler; `cb.dis` = `0x57f310`-`0x57f400`, the tab frame's callback;
`gcv.dis`). Addresses are VAs. Each element is bound by `0x582620(dialog, "<page>#<id>", command, 0x57f310)`.

| Fact | Value | Source |
|---|---|---|
| `cheffect` | `normal` = command `0x13bc`, `high` = `0x13bd`; the handler stores `command == 0x13bd`, so **`high` is 1** (`CharaEffectSkip` TRUE); the old ids `charaeffect_*_opt` share the commands | `0x57ca2a`-`0x57ca44`, `0x57db92`-`0x57db9c` |
| `cgeffect` | `normal` = `0x13be`, `high` = `0x13bf`; **`high` is 1** (`CGEffectSkip` TRUE) | `0x57ca54`-`0x57ca6e`, `0x57dbd2`-`0x57dbdc` |
| What each switches off | the globals are read only through `0x6294e0` (ch) and `0x6294d0` (cg); readers besides the Config page: ch `0x61e3aa`, `0x65bb0d`; cg `0x545ac3`, `0x546653`, `0x546a24`, `0x61e398`, `0x65bb1a`: **unread** | `callers.py 6294d0 6294e0` |
| An option click | plays system sound 6 (`0x6262a0(6)`), stores the value at once, then updates the pair's selected state (`0x57e261`): **a game option takes effect on the click**, not on close | `0x57db89`-`0x57dbbc` |
| Tabs | `tab#tab_game_opt` 0x32, `tab_text_opt` 0x33, `tab_sound_opt` 0x34, `tab_voice_opt` 0x35 (also bound: save 0x36, load 0x37, shortcut 0x38, backlog 0x39, key 0x3a, absent from data4's `config.svg`) | `0x57fd55`-`0x57fdf2` |
| A tab click | on the page already shown (`0x84a240` = page index): nothing; else `0x5828a0(page)` switches; on failure sound 5; on success `0x57d2d0`: an `<effect class='overlap' time='0.3'>` (a 300 ms crossfade) between the pages | `0x57f34b`-`0x57f3a4`, `0x57d2df` |
| `close_btn` | command `0x13af` (shared with `tab#exit_btn`), as is `0x13b7`: plays system sound 1, `0x57fbb0`, then `0x53def0(1)` (the close, most likely: **unread**) | `0x57fe17`, `0x57f7b5`-`0x57f7d3` |
| Voice page | (dialog-21: wrong, see "A voice's character"; `g_cv` gates how a box draws) the per-character state is a script global `g_cv%02d` (`0x723514`), read at `0x580421`-`0x580440` with values 1 and 2 tested (`0x58044d`, `0x580452`); what 1 and 2 mean, and the five boxes without a character: **unread** | `gcv.dis` |
| Saver | `i saveConfig` (`0x766928`) is referenced only at `0x62b1d4`: **unread** | `callers.py 766928` |

Not read in this slice: the Sound key's `True` flag; which of the slider commands apply at once.

## Config drawn (dialog-19, one Wine run, r_6_6_i, clock 1, draw list on)

Evidence: `~/.cache/marie/evidence/dialog-19/` (`config-draws.txt` = one settled frame per page, every Direct3D draw: order, class,
vertex box before the transform, uv box, tfactor alpha, picture, transform id; `config-knobs.txt` = the knobs' transforms; `scripts/`
holds the plan, the run and the two readers). The trace is deleted. Config's pictures are `dl_draw`s (`Sprite3D`), not sprite quads.

| Fact | Value | Source |
|---|---|---|
| First page | the PC opens on the game page: `game.svg` read 2.2 s after `config.svg`; no tab clicked | `openDialog: config` 31066 ms, `game.svg` 33234 ms |
| Order | black (1024x768 logical from y -96), `frame`, `close_n`, the four tabs, then the page's base and its items in file order; on the sound page each knob draws before its row's test button | frames 3743, 4392, 5647, 9879 |
| Game page at a fresh install | on: `screen_window`, `cheffect_normal`, `cgeffect_normal`, `mweffect_normal`, `aspect_16_9`, `voicecut_yes`, `savecomment_yes`, `autosave_yes` (by the `_c` pictures; the `cgeffect` and `mweffect` rows draw the `cheffect` pictures, the `autosave` row the `savecomment` ones) | frame 3743 |
| Voice page | 22 boxes drawn, `chara01_c` to `chara22_c`, all on; `chara23_chk`-`chara27_chk` not drawn | frame 9879 |
| Knobs | centred at `x + bar/2 + floor(along x (width - bar))`, `y + height/2` in SVG px: 10 of 10 (text: 346.5, 346.5, 438.5; sound: 575, 323, 529, 437, 1030, 893, 1076) | `config-knobs.txt` |
| Test buttons | `playvoice_n` at 528,516 68x44 and 528,636; `playse_n` at 1120,276, 1120,396, 1120,516: the SVG's places (530,518 etc.) less the picture's 2 px border. The SVG's place is the PC's | frame 5647 |
| Drag | a drag from the master knob's centre to its middle moved nothing (knob still at 575): how the PC takes a drag is **unread** | frames 5647, 6178 |

## How the PC's slider takes the mouse (dialog-20, static read of `ScrollBar3D`)

`ScrollBar3D` registers at `0x66b490` (name `0x76b5f4`); its mouse callback `0x66a890` switches on the event kind (table
`0x66a91c`): 0 move `0x66aa70`, 1 down `0x66a940`, 2 up `0x66aa10`, 5 `0x66a8ed`, 6 wheel `0x66acc0`. The bar's state
is at `[window+0x1c]`: value `+0x8`, part under the pointer `+0x1c` (-1 none), flags `+0x10` (2 dragging, 4 repeating).

| Fact | Value | Source |
|---|---|---|
| Hover first | only a move sets the part under the pointer (`0x66a550`, the hit test, at `0x66ac52`); a down acts on that stored part, never hit-tests itself | `0x66ac4d`-`0x66ac8c`, `0x66a973` |
| Down on the knob (part 1) | starts a drag: flag 2, the pointer and its offset from the knob kept (`0x891a2c`, `0x891a28`), the value at the down kept (`0x891a24`), the pointer captured (`0x621ab0`) | `0x66a99d`-`0x66a9fd` |
| Move while dragging | value = from the pointer less the kept offset, over the travel (width less knob); a move back to the down's exact place gives the kept value; a change notifies 4 with the value | `0x66aa8b`-`0x66ac3d` |
| Up | ends the repeat and the capture, clears the drag, notifies 5 with the value | `0x66aa10` |
| Down on the track or an arrow (parts 2-5) | a step, not a jump: notifies 0-3 (`0x66a490`; by Win32's scroll codes, 2/3 a line, 4/5 a page), then repeats it every 500 ms while held, captured (`0x66a520`) | `0x66a986`, `0x66a490`, `0x66a520` |
| Wheel | a line step: up part 2 or 3, down 3 or 2, by the bar's flag 4 | `0x66acc0` |
| Why dialog-19's drag moved nothing | **open**. Not a missing hover: the recorder's `drag` posts a move at the press point just before the down, then a move per step (`recorder/proxy/src/input.rs` `drag`). Untested: whether the engine's dispatcher sees posted moves before the down, and whether the capture (`0x621ab0`) routes the posted moves back to the bar. A player's real drag is the standard path; no PC run was made | dialog-19 `scripts/plan.txt` line 12 |

## A voice's character, and its box on the voice page (dialog-21, static read of `malie_fabula.exe`)

Evidence: `~/.cache/marie/evidence/files-8/exe.dis` (the whole exe's disassembly). The character comes from the **voice file's name**,
not from a script global.

| Fact | Value | Source |
|---|---|---|
| The voice's play | `0x626e80(name, volume)`: `0x627170` takes the character code from the name, `0x629350` turns it into a sound key, and `0x6277d0` plays the file under that key | `0x626ead`-`0x626ef4` |
| The code | `0x627170`: when the name starts `v_`, the letters after it up to the first non-letter (`_isctype` 0x103) | `0x62717f`-`0x6271d8` |
| The character | `0x629280` searches a table of 36-byte characters (`0x88bf68`-`0x88bf6c`), each a list of 24-byte names, for the code by `0x6a0a4c` (a wide string compare); a code found nowhere takes the entry named `others` (`0x76683c`), which is `malie.ini [CONFIG]`'s last `CHARA` value. The key is `index << 16 | 9` | `0x629350`-`0x62937a` |
| The character's state | `0x6293e0(index)` reads the store at `0x88bf60` under that key (`0x676e20`): the `Sound` section's `<volume>,<flag>` flag, by its use on the voice page (`0x58045e`-`0x5804ef`) | `0x6293e0` |
| `g_cv<nn>` | read only by the voice page (`0x580421`), values 1 and 2 branch to two ways of drawing box `nn`: it gates how the box shows, not whether the voice sounds | `0x58044d`-`0x58046e` |
| `malie.ini [CONFIG] CHARA<nn>` | one value each, a two-letter code, the last `others` (shapes only; values not copied) | a Wine run's `malie.ini` (27 entries in that copy; data4's is said to name 22, unchecked here) |

A box off at play (dialog-22): `0x6277d0(key, ...)` stops the slot's last voice over 300 ms (`0x627850`), opens the file and hands the key to the
mixer (`0x64a970`). The mixer's tick (`0x64a7d0`) sets the buffer to `play volume * f(key) / 100`, with `f` the callback `0x626ac0`
(set at `0x53e7b0`): `f` is 0 when the key's mute flag (`0x629790`, the `Sound` entry's flag) is set, else `0x629770(key)` (the
character's own volume: data4's `[SOUNDDEFAULTVOLUME]` holds `CHARA01`-`CHARA16` at 100, and `0x629ae0` gives the other 6 its default, 80) times cfg 2 (the voice slider) / 100 times cfg 8 (the master) / 100.
So a box turned off plays its voice **silent, not stopped**: the voice still sounds, auto still waits for it, and a voice sounding now goes
quiet at the next tick. The voice page draws a box on when the flag is clear (`0x580463`). The same tick answers row 47: the master
multiplies every lane linearly, and a slider's move reaches a playing buffer at its next tick. Ours: `engine::config::volumes` with the
voice's character; the platforms read `data/system/malie.ini`'s `[CONFIG] CHARA<nn>` at boot (the Vita's pack already carries the file
for the system sounds). Test: audio.rs `a_character_whose_box_is_off_plays_silent_and_the_voice_sounding_now_goes_quiet`.

## Config's guesses settled (dialog-22, static read of `malie_fabula.exe`)

Evidence: `~/.cache/marie/evidence/files-8/exe.dis`; strings and jump tables read from the exe's bytes by VA.

| Fact | Value | Source |
|---|---|---|
| The master | the mixer's callback `0x626ac0` multiplies every lane's kind volume by cfg 8 / 100: linear | `0x626ac6`-`0x626adf`, `0x626ba3` |
| A slider's move on a playing buffer | at once: the mixer's tick `0x64a7d0` asks the callback each time it sets a buffer's volume (`call *0x88f6e4`, set at `0x53e7b0`) | `0x64a851`-`0x64a875` |
| A line or a page | the bar's notify `0x66a490` maps part 2 to code 1, 3 to 0, 4 to 3, 5 to 2 (table `0x66a504`); `SVGScrollBar`'s handler `0x679b10` (table `0x679c94`) does 0: +1, 1: -1, 2: + `page`, 3: - `page`. Arrow parts step a line (1), the track a page | `0x66a490`, `0x679b49`-`0x679c07` |
| After a change | the handler notifies its owner 9 and fires `onChange`; after a page step or a drag's end (codes 2, 3, 5) it notifies 5 and fires `onDragEnd` | `0x679b67`-`0x679be0` |
| The arrow keys (dialog-23) | the bar's key handler: on a horizontal bar Left notifies code 1 (a line back) and Right code 0 (a line on), or 3 and 2 (a page) when the bar's style has bit 0x8; a vertical bar passes Left and Right on to the default handler (`0x62c020`) and takes Up and Down instead, a line each. The Config sliders' style bits are **unread**, so whether a key steps a line or a page there is open; ours steps by the slider's step | `0x66a74a`-`0x66a7c7`, `0x66a7c8`-`0x66a817` |
| The repeat | a held track or arrow steps again 500 ms after the down, then every 100 ms, only while the pointer is still over the part it went down on | `0x66a52a`, `0x66ad31`-`0x66ad77` |
| A voice box's sound | the click flips the character's flag (`0x629450`), then plays sound 6, `check` | `0x57d42e`-`0x57d538` |
| The speaker buttons | `playvoice_chk` 0x13d8, `playse_chk` 0x13d9, `playsystemse_chk` 0x13da, `playenv_chk` 0x13dd, `playbgv_chk` 0x13df, `playmovie_chk` 0x13e0 (`_btn` aliases share them); handler `0x580040` (table `0x5802fc`). Voice: `malie.ini [CONFIG] VoiceTest` (a file name) played under the voice kind's key 2; SE: `SeTest` (int, default 1; data4's `malie.ini` 189) by `0x626050`, which plays `data\se\%02d.ogg` (below 100) or `%d.ogg` (`0x626be0`, `0x627320`; dialog-24); system SE: sound 0, `ok`; env: `EnvTest` (int, default 1) by `0x625ff0`; BGV: `BGVTest`; movie: a `<m:movie id='preview' ... xlink:href='preview.webm' loop='false'>` in `moviepreview`. No click sound of its own besides the test | `0x580082`-`0x580261` |
| A second press | `0x581410(id)`: when a test is on (`0x84a258`, the button's id) and still plays (`0x582aa0`: the movie's player for `playmovie_chk`, else `0x5358f0` on the sound's handle `0x84a25c`), it stops it with `0x581ab0`: the sound fades over 300 ms (`0x64a9f0(handle, 0x12c)`) and is released, the movie is stopped, and the button goes off (`0x637910(id, 0)`). The handler then ends when the press was on that same button: **a second press stops the test**. A press on another button stops the first and starts its own, the button set on (`0x637910(id, 1)`). The dialog's tick (`0x57fa5e` calls `0x581580`) turns the button off once its test ended; Config's close stops it (`0x582276`). The system SE test leaves no handle, so its button never shows on | `0x581410`-`0x58143a`, `0x581ab0`-`0x581b26`, `0x582aa0`-`0x582ad3`, `0x581580`-`0x5815a1`, `0x58006e`-`0x58007c`, `0x580151`-`0x580173` |
| The sound page's ids | sliders `voice_vol` 0x138d (cfg 2), `master_vol` 0x1390 (cfg 8), `bgm_vol` 0x138b (cfg 0), `se_vol` 0x138f (cfg 1), `systemse_vol` 0x13bb (cfg 3), `movie_vol` 0x13db (cfg 5), `env_vol` 0x13dc (cfg 7), `bgv_vol` 0x13de (cfg 6) | `0x58033c`-`0x5803d5`, bind `0x581c7e`-`0x581e04` |

Still unread: the test's volume beyond its lane (the voice test plays at play volume 100 under key 2: voice slider times master, no character), the Config sliders' style bits (a key steps a line or a page), and whether a slider's move plays a sound (no `0x6262a0` call sits in `0x679b10`; the owner's handling of notify 9 is not traced).

**Config's hover (reader-13 `hover` run, `evidence/reader-13/hover-table.txt`, `scripts/mkhover.py`, `hovtab.py`).** Wine,
LABEL `r_1_1_e`, Config from the menu; one move onto each kind, then off onto empty space, 0.6-0.9 s apart.
`mouseover.ogg` 5-50 ms after the arrival on: each tab (the lit game tab too, and again on a second arrival), `close_btn`,
the game page's four options (`screen_window` on, `screen_full`, `aspect_16_9` on, `aspect_4_3`), the system SE and
movie speakers, `fadebgm_no`, the voice page's box 02 (box 01 too, but 1 s late, at the next click's move). None on the
voice and env speakers (reader-12's inert pair). The SE speaker gave none this time 4 s after the sound tab's click
(reader-12's run had one). The text page's three `skip` options and a slider's track end gave none in the 6 s after its
tab's click: not explained (each page's first seconds after a tab click took no hover in this run; the voice page woke
only after 4 s). A tab click that turns the page played `page.ogg` 11-77 ms after it (4 of 4), then `mouseover.ogg`
80-400 ms later with the pointer still on the tab; a click on the lit tab played nothing. So the static read "a switch
is silent" above is wrong: the `page` sound comes from outside `0x57f34b`.

| Screen | PC on a button's hover | Source | Ours |
|---|---|---|---|
| Config | `mouseover` per arrival, as above; sliders on the knob only | this run; row 54 | the same (reader-13); the late `mouseover` after a tab click not built |
| Menu | none | screens-4, 29341.6 | none |
| Save, Load | none on a slot | screens-9, 57358.7 | none |
| Extra | `mouseover` on a button | extra-3 | the same |
| Yes/no box | `mouseover` | 23194.9 | the same |
| Comment box | `mouseover` on a button, also at open when the pointer already lies on one | screens-8 | the same (reader-14) |
| Backlog | `mouseover` on the close button and the knob | backlog-10 | the same |

**The movie speaker (reader-13 `hover` run, `evidence/reader-13/movie-picture.txt`).** Its click opens
`data\screen\config\preview.webm` (the page's own preview, not `BGVTest`): a stereo 44.1 kHz buffer starts 50 ms after
the click at -193 (the `Movie` lane's 80), rewritten every frame, and a `MOVIE3D` draw (YUV pixel shader, after the
page's pictures, before the last two) shows its picture on exactly the frames the sound plays. Its rect is not in the
trace (the draw's world transform is the 0.8 scale alone): the layout's `ui:custom moviepreview` 851,331 192x109 is
assumed. The speaker's own look changes while it plays (one texture of the page swapped). It stops at once, no fade
(the volume stays -193 to the `Stop`): at a second press (15 ms after it), at a tab change (65 ms), at Config's close
(323 ms, the close's own fade). It ran 7.3 s unstopped at its longest; the layout's `loop='false'` says it plays once, its end unread.
**The movie speaker, read (reader-14, `files-8/exe.dis`).** The handler (`0x580040`, case `0x13e0`, `0x580098`) finds
`sound#moviepreview` (`0x6371f0`, string `0x723364`), takes its rect (`0x6361b0`: x0, y0, x1, y1), and formats
`<m:movie id='preview' x='%f' y='%f' width='%f' height='%f' xlink:href='preview.webm' loop='false'>` (`0x723390`) with
x0, y0, x1-x0, y1-y0. That element joins `moviepreview`'s own parent (`0x623b90` on `[ebx+4]`), so the picture lies
exactly on the layout's `moviepreview` rect, 851,331 192x109 under the page's 0.8 scale, if `0x6361b0` gives the element's
local bounds (its body not read). The handle goes to `0x84a228` and `0x637910(..., id, 1)` turns the button on; the stop
(`0x581ab0`) removes and frees the movie, clears `0x84a228` and turns the button off (`0x637910(..., 0)`). Its own end:
the frame update `0x57fa40` calls `0x581580`, which runs that same stop once `0x582aa0` says the test no longer plays
(for `0x13e0` it asks the movie's player, `0x670730`). So at its end the picture goes and the button goes off, as at a
second press. A press on a speaker first stops the test playing (`0x581410`), and a press on the same button ends there.

`playbgv_chk`: not among the sound page's five test buttons in data4's `sound.svg` (table above), so not drawn; its handler case (ebx 6, `BGVTest`) is dead in this game.

## The backlog, drawn and driven (screens-15, screens-14's kept backlog run, r_6_6_i, clock 1, draw list on)

Evidence: `~/.cache/marie/evidence/screens-15/` (`bl-events.txt`, `bl-windows.txt`: the trace's events from 52,000 ms without the per-quad
records). The trace (326 MB) is deleted. Four segment waits were clicked, then the menu at the fifth and its backlog button. Times are the
trace's ms. `at` is a window's world place in logical px (1024×576); rects are SVG px (`scale(0.8)`). Wine drew a frame every 180-330 ms here.

| Element (draw order) | Window | Place | Source |
|---|---|---|---|
| Black under all | `Sprite3D`, no picture, `0xff000000` | rect 0,-96 to 1024,672 logical | `dl_window` f2505 |
| `config/frame` | `Sprite3D` | 0,0 1280×720 | f2505, `dl_picture` `frame.dzi` |
| Black sheet | `Sprite3D`, no picture, `0xff000000`, alpha 1 | 0,0 1280×720 | f2505 |
| Panel (`backlog_base1`, by size and load order) | `Sprite3D` | 76,16 to 1204,704 | f2505 |
| Bar track (`backlog_base2`, same) | `Sprite3D` | 1156,96 to 1176,672 | f2505 |
| Caption (`backlog_caption`, same) | `Sprite3D` | 112,48 to 256,76 | f2505 |
| Close (`bl_close_n`) | `Sprite3D` + `Button3D` | 916,40 to 1141,85 | f2505 |
| Entries | `MalieSystem_Backlog` at 94.4,78.4 logical; per entry a `Sprite3D` of size 0 at x 180 (no picture: `line.png` fails to load, record 0) and a `RICHTEXT3D` | see the next table | f2505, 54444.8 |
| Knob (`knob_bl`) | `Sprite3D` at 932.8,88.8 logical, rect ±10 × ±24; `ScrollBar3D` | the bar's top | f2505 |

| Entry | Height (SVG px) | Name | Message at (logical) | Letters |
|---|---|---|---|---|
| 0 | 101 | none | 220,78.4 | 113 |
| 1 | 175 | none | 220,159.2 | 233 |
| 2 | 64 | `RICHTEXT3D` at 94.4,299.2 (11 letters) | 220,299.2 | 3 |
| 3 (the current one) | 150 | none | 220,350.4 | 244 |

Entries stack with no gap: each starts at the previous one's y plus its height × 0.8. Names sit in the `name` column (x 94.4 = 118 × 0.8),
messages in the `message` column (x 220 = 275 × 0.8). The current segment's entry is drawn whole: all 244 of its records revealed at the
first frame (`text_reveal` 54864.0). The four entries fill 490 of the 573 px view, so nothing can scroll.

| Input (release ms) | What moved | Sound | Trace |
|---|---|---|---|
| Open | the backlog's windows appear under a 300 ms `EFFECT_overlap` crossfade (effect `time` 0.3, start 54644, done 55149) | none | `mask_tick` 54670-55149 |
| Up 56727, Up 58726, Down 60726, PageUp 62729 | nothing: every quad and every world transform is the same from frame 2508 to 2563 | none | quad and transform signatures, 55473-72900 |
| Drag 1000,520 to 1000,150 logical (66540) | nothing: x 1000 is right of the bar (927.2-938.4), so it missed | none | the same |
| Click 60,300 logical (68732) | nothing: left of the name column, no hit | none | the same |
| Escape (press 72630) | `cancel.ogg` (kind 3) 80 ms after the press, the story's message window re-typeset, `App_EndModal 1`, `setFocus NULL`, then a 300 ms `EFFECT_overlap` crossfade back to the story (start 72710, done 73172) | `cancel.ogg` | 72710.6-73172.5 |

A builder can take: open and close are both 300 ms crossfades (the `overlap` effect, linear `progress`), Escape closes with `cancel.ogg`, and an
entry is one segment, drawn whole. Still **not measured**: scrolling by key, page key, wheel and knob (the next run needs more entries than the
view holds: about 10 segments), the voice buttons (no picture was drawn for them here), and the close button's click. Between inputs the exe
logs six "identifier not found" lines (`hp0`, `sp0`, `na0`, `sa0`, `sb0`, `am`) about once a second: a template lookup, harmless here.

## The page under a screen's sweep (sweep-window-1, screens-15's and backlog-1's kept traces, no new run)

| Question | The PC | Evidence |
|---|---|---|
| The open: what the sweep takes away | the `EFFECT$` texture, a copy of the whole back buffer the last frame presented (1280×1024, as the save's capture), so the story's message window, name and page text go away whole, under the same crossfade or mask as the pictures | `EFFECT$` made on the sweep's first frame (backlog-1 frame 3189, screens-15 frame 2505); the capture's size, "The Save screen" above |
| The open: what lies under it | only the screen's windows: frame 3189 draws the backlog's windows (group `0x6`) and one `Sprite3D` in group `0x0`, then `EFFECT_overlap`; no `RICHTEXT3D` of the page and no message frame live under the sweep | `sweep-window-1/backlog1-sweeps.txt` |
| The close: what comes in | the story with its window and text whole from the first frame: Escape re-typesets the story's message window before `App_EndModal`, then the 300 ms crossfade starts over it | "The backlog, drawn and driven", Escape row (screens-15, 72710.6-73172.5) |
| The close: the old picture | the screen as the last frame showed it, in the capture | as the open |

A builder can take: one rule for every screen that sweeps. The old picture is the last frame as shown, the new one the story as it stands,
message window, name and page text included on whichever side the story is, all under the one mask or alpha. **Not measured**: the
message window's own alpha on the close's first frame (the traces list no window draws there); taken as whole, since its text was set before.

## The title from the menu, Yes clicked (screens-15, one Wine run, r_6_6_i, clock 1, draw list on)

Evidence: `~/.cache/marie/evidence/screens-15/` (`title-events.txt`, `scripts/plan-title.txt`, `scripts/run.sh`). The menu opened at the first
page wait, its title button (855,30 logical) was clicked, then Yes (384,263 logical, the centre of `yes_btn`). Times are the trace's ms;
an effect's start is its `mask_tick` `start` turned into trace ms (offset -48,096,642). The trace (90 MB) is deleted.

| Step | What the PC does | Trace |
|---|---|---|
| Title button | `ok.ogg`, the menu's 300 ms expo close, `App_EndModal 1033`, then `mb_yesno` opens with focus on Yes | 29340.1-29913.9 |
| Pointer onto Yes | `mouseover.ogg` | 30825.9 |
| Click on Yes | `ok.ogg` and `App_EndModal 6` 110 ms after the click; the box's 500 ms expo close (`0x63f860`) starts on the same frame | 31417.9-31420.3 |
| Music out | `sestop` with 500 ms: the story's music volume falls **linearly** from 100 to 0 over 500 ms (`sound_tick` `play` 1 point per 5 ms), from 31961; the buffer stops at 32463 | 31961.2-32463.5 |
| Wipe to black | a 0.5 s masked effect (`mask/center2.png`), started with the music fade (31959), done 32464; the layers are cleared and `bg` becomes `black` | 31959-32464, 32029.5-32030.8 |
| Read state saved | `ScenarioProcessor_SaveReadLabel`, then the global flags written | 32470.9-32486.3 |
| Message window out | 300 ms `sine` (`0x640080`) on the window frame (`frame_alpha` elements 4 and 5), then `msgframe_show 0` under a 0.5 s effect | 32498.0-33306.5 |
| Black hold | a 1 s effect on the empty screen | 33323-34326.5 |
| Title opens | `openDialog: title`, `setFocus 0 pltTitle`, its pictures read; it comes in under a 1 s masked effect (`mask/center1.png`) | 34339.3-35345.3 |
| Title music | `bgm/14.ogg` starts 14 ms after that effect ends | 35359.2 |
| Takes input | `title.nut onComplete` at 43743.0, then `focus.ogg` and `setFocus 10101 SVGButton` | 43743.0-43754.9 |

From the click on Yes to a title that takes input: **12.4 s** under Wine (31309.9 to 43743.0); to the first title frame: 3.0 s; to the title
music: 4.0 s. The title's own opening runs 9.4 s from `openDialog` to `onComplete` here, against 15.6 s at boot in the same run (1719.5 to
17366.9); why they differ is **unread** (the boot one includes first loads, most likely). Which of the 9.4 s is a fixed animation and
which is Wine's slowness: **unread** (the title's `.nut` timeline holds it).

## The auto save at a choice, and Load's page turn (files-15, one Wine run, r_1_1_b, clock 1, draw list on)

Skip set to all text in the run's registry (`SkipMode` `all`, `SkipSpeedHigh` `TRUE`), Ctrl held 12 s: the skip stopped at the
choice by itself (message 117 at 29353 ms; a 60 s proof run before it: 28755 ms). Fresh save tree. Evidence:
`files-15/run1-events.txt`, `turn-next-diff.txt`, `turn-next-shift.txt`, `tab-shift.txt`.

| Question | Seen |
|---|---|
| Which auto file, and when | `Auto Save 1.DFXSave`, written 418 ms after message 117 (29771 ms), with `read.dat` and `global.dat` just before; read back at once (29790). The proof run: the same file 462 ms after its message 117 |
| A second one | none: not when the menu opened at the choice (39460), not on the pick of option 0 (59484), not to the run's end (120 s). One file in the tree |
| Its thumbnail | **unread**: the prev arrow's click (37,342) was never taken in this run, so the auto page never showed |
| Next arrow (49458) | the new page slides in from the right, opaque, no old page beside it: one 500 ms tween (target 0x7e84058, curve 0x63f860, the curve of the 300 ms `expo` hover), x offset 64 px at 215 ms and 6 px at 376 ms in the 1280-wide grab: expo out from 1280 px (1280 x 2^(-10 t/500) gives 65 and 7) |
| The 300 ms `expo` tween | the hover cursor's (target 0x7695a90, at each menu open and pick), not the page's: files-13's "one 300 ms tween on a page turn" was that |
| Save tab (51982) | no slide and no 500 ms tween: the Save page shows on the next frame, and on the page Load showed (`Save 7`-`12` opened at 52083), not page 1 |
| The menu's second Load (69006) | opens on page 2, the page last shown |
| What else moves on next (files-17, from files-15's grabs 1982-1985) | the page dots turn on the turn's first frame (7.6 of 255 from 1982 to 1983, 0.00 after): no slide, no fade; the top bar and the prev arrow stay (0.00); the next arrow's box changes on the slide's two frames only (11.2), where the entering page crosses it; the slot area moves on each of the three frames (30.0, 22.9, 13.4). The pointer sat on next, so no slot cursor showed: whether the cursor slides is still unread (`files-17/turn-next-regions.txt`) |

## Load's and Save's arrows, a second run (files-17 run 1, r_1_1_b, clock 1, save tree f17, `GRAB=clicks:30`)

| Question | Seen |
|---|---|
| Prev's side (Load, page 3 to 2, 49542 ms) | from the left: shift -152, -29, -6, 0 px at 140, 250, 364, 425 ms (1280-wide grab), the mirror of next (`files-17/turn-prev-shift.txt`) |
| A click inside a slide (next at 46540, next again at 46695) | taken: page 3's six files are read at 46778 and a new pair of tweens starts at 46792; the page lands on 3 (`files-17/run1-events.txt`) |
| Save's next on page 8 (59551) | does nothing: no file read, no tween (the dot 8 at 57553 read files 43-48) |
| Save's tab, then the Load tab (52054, 62078) | each keeps the page shown (page 2, then page 8) |
| Save's prev on page 1 (files-18 run 4, 81572 ms) | does nothing: its hover shows, no file is read |
| Load closed on page 2 and opened again from the menu (run 4, 74249) | page 2: it makes page 1's six slots, then page 2's 44 ms later, before the first frame shown. The first Load of a process opens on page 1 |
| The auto page (run 4, 87574) | slots 54 to 59; the auto save's thumbnail is the frame of the CHOICE, its options drawn (`files-18/keep/frame-2087.ppm`), the file written 418 ms after message 117 |
| A load of the auto save (run 4, 89805) | the 500 ms black, then the same choice again; message 117 is not sent again and no second auto save comes: the file is only read, up to the pick 1.3 s later |

## The backlog's scroll (backlog-2, backlog-1's run, r_1_1_e, 12 entries, clock 1, draw list on)

Evidence: `~/.cache/marie/evidence/backlog-2/` (`windows.txt`: windows, logs and inputs; `frames.txt`: quads a frame; `cut.txt`:
text quads in world px by `read.py`; `plan-backlog.txt`). The view is 78.4 to 536.8 logical (`log` 98+573 SVG × 0.8). Times are trace ms.

| Fact | Value | Source |
|---|---|---|
| Where it opens | **at the bottom**: the last entry's text ends at 536.8, the view's bottom; the top entry drawn (6 of 0-11, backlog-7; 5 is built but draws nothing) starts at 72.0, 6.4 px above the view, its first glyph at 81.6. Knob centre 932.8,526.4 | f3189-3190, `cut.txt` |
| Entries built | only those in view: `insertLog 0:5` to `6:11` at the open (7 records), `0:5` down to `0:0` when it moved to the top; one record each, a `RichString_Format`, a tween with start = end | 81490-82315, 96838-96857 |
| Which entries (backlog-7, static) | `BacklogLayer_UpdateLog` (`0x673270`): view = (0, s, W, s + H), s the scroll (`0x8af70c`); first frees each built entry that does not meet the view (`IntersectRect`); with none built, builds the one `0x673700(s)` finds, a binary search that ends on the entry **above** the one holding s; then builds upward while an entry's bottom > s and downward while its top < s + H, strict both. `insertLog <place> : <index>` is `0x674000`. So the PC builds one entry above the view at the open (5) and frees it on the next update (`0:5` again at the top), but draws only the entries that meet the view: f3189 has six entries' `RICHTEXT3D` (6 to 11), none above 72.0 | `0x673270`-`0x673518`, `0x673700`, `0x6740c0`; `backlog-7/updatelog-fn.txt` |
| Entry heights | r_1_1_e's 12, SVG px, from the entry tops in f3189 and f3219 (a `Sprite3D` at top + 10 each): 64 64 138 64 64 64 64 101 101 64 175 76; scroll at the open 466 = 1039 - 573. Ours draws the same entries at the same tops at the open and the top (`backlog_screen.rs` test `the_entries_drawn_are_the_pcs_at_the_open_and_at_the_top`) | `windows.txt` |
| Up, Up, Down, PageUp, PageDown | **nothing**: no transform and no quad changed, frames 3190-3218 | `frames.txt` |
| Knob drag 933,518 to 933,300 | nothing, as in dialog-19 (the recorder's drag) | f3214-3218 |
| Track click at 933,90 (above the knob) | the list **jumps** to the top in one frame, no tween: entry 0 at 78.4, knob at 932.8,88.8; `mouseover.ogg` (kind 3) at the click | f3219, 96864 |
| Track click at 933,520 (below the knob) | back to the bottom, the open's exact places (f3235 = f3190's transforms), but 3.3 s late: on the frame of the next input's pointer move | 98472, 101789 |
| A page | one track step goes end to end here. Hypothesis, not settled: the bar's value counts entries (0 to 5 here), its page 10 > 5, so one page clamps to an end; the bottom aligns the last entry's end, every other value an entry's top | inferred |
| The cut | none: at the top the last drawn entry (5) runs to 556.8, 20 px below the view, onto the panel (ends 563.2); no scissor, mask or clip is in the trace. At the bottom the top entry's box starts 6.4 px above the view, its glyphs inside | `cut.txt` |
| Close button click (822,50) | **did not close**: `OVER`, `mouseover.ogg`, then `OUT` 2 s later; no `App_EndModal`. Same cause as the drag, likely (posted inputs and the hover-first rule) | 101474-103877 |
| Voices | entries 0 to 2 carry `v_rn2114`-`2116` (logged as each is built): backlog-1's "no voiced segment" was wrong | 96844-96857 |

Not measured: the wheel (the recorder has none), a real knob drag, a click on close, what Up and Down do on the Vita's pad
(the PC ignores the keys). Ours, by choice until a run says otherwise: the pad's Up and Down step one entry, L and R a page.

## The backlog's record (backlog-1, static read of `malie_fabula.exe`)

Evidence: `~/.cache/marie/evidence/backlog-1/` (`load-reach.txt`, `scripts/reach.py`).

| Fact | Value | Source |
|---|---|---|
| Filing | `0x652530` builds a 0x78-byte record: name buffer `0x88fa10`, text `0x88fa68` (or a formatted copy), `0x890a68`, `0x890c70`, three ints from `0x88f9f8`, `0x4fde10()`, then 20 values of `0x509b60(i)`; it inserts it into the log at `0x88f9f0` and empties the three buffers | `0x652530`-`0x652663` |
| Cap | a ring of 32 (`0x20`): the 33rd entry frees the oldest; an entry whose text is empty is not inserted | `0x653040` |
| Cleared | `0x652850` frees all 32 (`0x6530d0`); called from the label start's reset `0x61ea00` and from `0x53ea12` (shutdown path) | `0x61ea9d`, `0x53ea12` |
| Across a load | kept: none of the 1,179 functions `0x638610` reaches by direct calls clears or refills the ring (indirect calls not followed) | `load-reach.txt` |

Not read: what `0x890a68` and `0x890c70` hold (the voice is the likely one), and what the 20 `0x509b60` values are.

## The backlog's voices, close and load (backlog-10, backlog-9's run4, r_1_1_e, 12 entries, clock 1, draw list on)

Evidence: `~/.cache/marie/evidence/backlog-10/` (`pc-open.jsonl`, `pc-top.jsonl`, `pc-close-hover.jsonl`, `pc-reopen.jsonl`: PC
frames f3112, f3130, f3259, f4232; `frames-index.txt`: frame, trace ms, quads; `entries.txt` and `scripts/entries.py`: draw
signatures f3114-f3262). Events: `backlog-9/ev4.txt`. Times are trace ms; pointer places are `ImageWnd` px, which are logical px
(the track click at 933,90 hit the track, 925-941). The host was slow (open to focus 8.3 s): no pacing comes from this run.

| Input (ms) | What happened | Sound | Source |
|---|---|---|---|
| Menu's Backlog click 77,613 | `insertLog 0:5` to `6:11` from 84,127; focus `setFocus 4007 MalieSystem_Backlog` 85,954 | none | ev4 |
| Move and click on the track above the knob 933,90 (91,563) | the top at once (f3114), as backlog-2 | kind 3 at 91,636 (73 ms), volume 40 | ev4, f3114 |
| Clicks 190,92 at 97,559 and 100,560; 400,145 at 106,563; 190,196 at 112,562; 400,196 at 118,569 | **nothing**: f3136 to f3252 draw the same records (one signature), no `>>>> voice`, no `open` of a voice file | none | `entries.txt`, ev4 |
| Move to the close button 822,50 (120,465) | `OVER` 120,478; the button's look changes (f3253) | kind 3 at 120,482 | ev4 |
| Click on close (122,065) | `App_EndModal 1` 122,218, the story back | kind 3 at 122,205 | ev4 |
| Quick save 129,966 (menu command 40040), three waits, quick load 143,093 (40039), Yes 147,197 | `loadgame` 148,330; the log is rebuilt (`>>>> voice` 2114-2118 at 149,110, `insertLog 0:5` to `6:11` at 149,140) | | ev4 |
| Backlog again 162,196 | `insertLog 0:5` to `6:11` at 162,684, the same rows as the first opening | none | ev4 |

What the draws say:

- **No replay by entry** (overturned by backlog-14: these clicks fell outside the items, see "The backlog's voice replay and marks, run"). At the top (f3130) an entry draws only its text: a name `RICHTEXT3D` (entries 0, 1, 3 and 6 of the seven in
  view, x 95.2) and its message `RICHTEXT3D` (x 220.8). The frame's only sprites are the screen's own (black, frame, sheet, panel,
  track, caption, close, knob twice). A voiced entry (0 to 2 carry `v_rn2114`-`2116`) draws nothing an unvoiced one lacks, and
  nothing changed while the pointer stood on an entry or clicked it.
- **Where the five clicks fell** (entry rows at the top: 0 at 78.4-129.6, 1 at 129.6-180.8, 2 at 180.8-291.2; message boxes
  from the glyphs: 0 to x 256.8, 1 to x 364.0, 2 to x 904.8 and y 192.8-271.2): 190,92 (twice) beside entry 0's text, between
  its name and its message; 400,145 right of entry 1's message; 190,196 left of entry 2's message; 400,196 **on** entry 2's
  message. One click on the text, four beside it: none did anything.
- **The close button**: the hover sounds and changes the button, the click sounds and closes.
- **The log across a load**: the PC's open frame (f3112) and the reopen after the load (f4232) draw the same 633 quads, place,
  size, fill and edge equal (0 differ). The three waits' entries are gone and the restored segment is there once: the load
  gives the log back as it was at the save. This overturns "The backlog's record"'s "kept across a load" (that read followed
  direct calls only).
- **Stored, not rebuilt** (backlog-11): backlog-9's `Quick Save 1.DFXSave` (125,868 bytes) holds the UTF-16 voice names of
  all seven voiced entries in the log, in log order, at offsets 13,358 to 20,002 (two each), and the save point's segment
  at 21,074; the three waits' voices after it are absent. So the PC's slot carries its log's entries, and a load from the
  title after a restart gets them back too. The `>>>> voice` and `insertLog` lines at the load are the restored entries
  formatted for the screen, as at each opening. Ours: the slot holds up to 32 entries (`saves::VERSION` 19; 21 with the voices); a full log of
  one-message entries adds 736 bytes (18 an entry and 5 a voice since `saves::VERSION` 25 dropped the filed records; `crates/engine/tests/backlog.rs` `a_full_log_adds_its_entries_to_a_slot`).

## The backlog's voice replay, marks and quick jump: the exe (backlog-14, static read of `malie_fabula.exe`)

Source: `files-8/exe.dis`. Window units are the backlog window's own (its transform: 0.8 plus 94.4,78.4 on the 1024x576
logical screen, 1:1 with 1280x720 px less 118,98).

- **Spans.** Building an entry (`0x674390`-`0x674512`) asks the entry's laid-out text (`0x652e30`) for a count of ranges
  (`0x69ab50`), kept at the entry's +0x50. For each range `0x69aa80` returns its start and end characters; a non-empty one is laid
  out (`0x652980`) and gets one rect a line (16 bytes, `0x673830`), the rect list going into the entry's list at +0x54. The run
  (next section) finds these items on voiced entries: a click on one plays that entry's voice.
- **Hit test** `0x673d20(window, entry, point)`: the point must fall in the entry's row (its y and height in the row list
  `0x8af704`), then in one of an item's rects (`0x511c70`) or in the box between two rects of the same item. It returns the item,
  else -1.
- **The two icons.** `0x675570` and `0x675500` test the point (`PtInRect`, `0x718390`) against each entry's rect at +0x28 (voice)
  and +0x40 (quick jump); `0x675350` tests only when `0x621480(window)` says so. Neither `config/backlog.svg` (data3, data4) names
  an icon: its ids are `knob_bl_*` and `bl_close_*` only. The `i hitVoice` and `i hitQJump` lines go through `0x4b7830`, and no run
  logged any line of that form.
- **Keys** (`0x674790`, a switch on the virtual key): Left and Right only for vertical text; PageUp and PageDown scroll; Up and
  Down select the previous or next voiced item (`0x673b60`, then `0x674e60`, which scrolls it into view) and otherwise scroll
  (`0x676530`); the rest go to the default handler `0x62c020`. Command 0x4a (`0x57cdf0`) asks the quick jump's yes or no
  (`0x5829e0`) as 0x6f does; it is a command id, not the key J.
- **Why the earlier clicks missed.** The plans placed points on a 1024x576 screen, but the proxy's `ImageWnd` points are 1024x600
  (`recorder/proxy/src/input.rs`): y maps to 720 by x1.2. run1's `input_state` cursor: logical 400,375 lands at 820,652 on the
  1920x1080 screen and 500,495 at 945,796 (x 1.25x+320, y 1.2y+202). In window units, x = 1.25x - 118 and y = 1.2y - 98. So
  backlog-10's 400,196 fell at window y 137, above entry 2's text, and the brief's 500,495 at window y 496, the gap above the last
  entry's first line (509). Nothing was wrong with the window or the message: the points were off.
- **The last entry's 2 px.** The open draws the last entry's mark at window y 509 and 546; the End key draws it at 511 and 548
  (run1 f284 against f376), and run2's reopen without a load draws it at 511 and 548 too. So the reopen's 2 px (f4232) is the
  scroll the first open picks, not a load or a different `UpdateLog` height: End and every later open sit at the scroll's end, the
  first open 2 px short of it. Read in leftovers-4: End (`0x57d0a0`) puts the end's value in `0x84a254`, selects the last item
  (`0x6731d0` -> `0x674e60`), which scrolls the list by the item's rect (below the view: its last line's bottom less the
  view's height, `0x674f8b`-`0x674f9b`; above: its top) and notifies (`0x676530` with 1 -> `0x57cea2`), writing the new
  scroll over `0x84a254`; then the bar (`0x57d270`, `SIF_POS`) and the list (`0x57d250`) take `0x84a254`. The first open
  gets no notice and keeps the end. The bar's value is px; its knob's travel is cut to whole px (547 x 464 / 466 = 544,
  the PC's knob top 631 against the end's 634). Ours does all of it: 0 differences at the open, the top and the reopen
  (`evidence/leftovers-4/backlog/diff-*.txt`).

## The backlog's voice replay and marks, run (backlog-14, r_1_1_e, two Wine runs, clock 1, draw list on)

Evidence: `~/.cache/marie/evidence/backlog-14/`. Both runs boot-load backlog-9 run4's quick save (`scripts/qs.DFXSave`, the 13th
wait) and open the backlog from the menu (`scripts/plan.txt`, `plan2.txt`, `run.sh`). Events: `ev1.txt`, `ev2.txt`
(`scripts/ev.py`); marks per frame: `marks1.txt`, `marks2.txt` (`scripts/marks.py`: the backlog window's untextured `dpup` draws,
box in window units); the marks' draw records of the frames named below: `marks-frames-run1.jsonl`, `marks-frames-run2.jsonl`.
Pointer places are `ImageWnd` points on the 1024x600 screen (window units: x 1.25x-118, y 1.2y-98). Times are trace ms.

| Input (ms) | What happened | Sound | Source |
|---|---|---|---|
| Open (run1 focus 15,792) | pink mark on the last entry's two lines, 854x25 at 157,509 and 90x25 at 157,546 (f284) | none | marks1 |
| Move 500,495 (18,796), click (20,896) | nothing: window y 496 is the gap above the last entry's text | none | ev1, marks1 |
| Move 400,375 (22,797) | yellow mark on item 10's four lines, window y 334 to 470 (f304) | none | marks1 |
| Click there (24,896), again (26,399) | `hit = 10` each; the pink mark moves to item 10 (f311); no voice file opened, no sound | none | ev1, marks1 |
| Move 400,254 (28,798), then 400,196 (30,799) | yellow moves to item 8 (two lines, y 169 and 206, f321), then off: y 137 holds no item (f327) | none | marks1 |
| Return (32,959) | nothing: the selected item 10 has no voice to play (its click played none either) | none | ev1 |
| Up (34,940), Down (36,901) | pink moves to the voiced item above (one line, y 270, f340), then back to item 10 (f345) | none | marks1 |
| PageUp (38,901), PageDown (40,904) | the same as Up and Down here (f352, f358) | none | marks1 |
| Home (42,904) | the view rebuilds at the top (`insertLog 0:5` to `0:0`), pink on the first item, y 12 (f366) | none | ev1, marks1 |
| End (44,905) | back to the end, pink on the last item at y 511 and 548, 2 px below the open (f376) | none | ev1, marks1 |
| J (46,906) | nothing | none | ev1 |
| Click item 8 (run1 50,827; run2 19,391) | `hit = 8`, its voice (`v_ka` id 0118) opens and plays at once; pink moves to item 8 | the voice | ev1, ev2 |
| Second click while it plays (run2 20,089) | the same voice stops (`ds_stop`) and starts again from its start, same buffer | the voice | ev2 |
| A click after it ended (22,349) | plays it again, a new buffer | the voice | ev2 |
| Right click while it plays (22,993) | the backlog closes (`App_EndModal 1`); the replayed voice is not stopped by the close. Its stop 1,128 ms after the close's sound, 1,800 ms after its own start, was the 3.7-times-fast device of runs before leftovers-21, not the PC's; when a replay ends is not measured again | kind 3, volume 40 | ev2 |
| Reopen without a load (run2 focus 30,531), click 500,516 | the last entry's mark at y 511 and 548; `hit = 11`, its voice (`v_rn` id 2118) plays | the voice | ev2, marks2 |
| `WM_COMMAND` 74 (0x4a) and 111 (0x6f) to `ImageWnd` (37,536 and 45,535) | nothing: no yes or no box | none | ev2 |

The replayed voice goes through the same path as the story's: kind 9 for one speaker's voice and kind 65545 (0x10009) for the
other's, logical volume 90 (`set_volume` -40), as the story's voices on this save. What the 0x10000 bit selects (the character's box)
is unread. Item 10 (four lines) is hit, selected and marked but plays nothing: which of its entry's ranges is voiceless is unread.

**Quick jump: not reached.** Neither J, the commands 0x4a and 0x6f posted to the main window, nor any click opened its yes or no. The
exe reaches 0x6f only through the quick jump icon's hit and 0x4a only through `0x57cdf0`, whose sender is unread; this game's
`config/backlog.svg` names no icon. So what a quick jump restores and what the log holds after it are not measured.

What the PC's backlog does with its voices (backlog-14), in short:

- A voiced entry's text is a click target per voice range, line by line. The pointer over one draws a half-alpha yellow bar
  (`0x80ffff00`) behind each of its lines; the selected one a half-alpha pink bar (`0x80ffa5b5`). At the open the last item is
  selected. Both marks show only while the backlog is open; neither sounds.
- A click selects the item, scrolls it into view and plays its voice at once, at the voice's own kind and volume. A second click
  restarts it. Closing the backlog does not stop it (leftovers-2).
- Up and Down (and here PageUp and PageDown) move the selection between voiced items; Home and End go to the first and last.
  Return sends the replay command 0x64 (exe, `0x6747da`; run1's Return fell on the voiceless item 10). No key sounds.
- The earlier "no replay by entry" was wrong: its clicks fell outside the items (the 1024x576 against 1024x600 slip above).

## The Story screen (`story/story.svg`, aa-2)

Read in `malie_fabula.exe` (`dcsStory`, `0x4f19f0`-`0x4f3dfd`); no run.

- **Open and close:** `openDialog("story")` calls `0x4f24c0`: a 0.5 s `center1` mask in, `center2` out. It asks for the `title` track (`0x4f250b`), and `0x626250` does nothing while that track plays, so the music goes on.
- **Rows:** a row is open when its `story.csv` flag is set (`0x4f23a0`). A locked row's picture has alpha 0 (`0x4f2259`) and its item is disabled (`0x649070`, the scene tab's call too). The first open row takes the focus (`0x4f2370`).
- **Glow (`other<nn>_o`):** focus 0.25 s easeOutSine to 1, then 0.5 and back, 0.5 s each, easeInOutSine; focus lost 0.25 s; pointer in 0.25 s, out 0.5 s.
- **Sounds:** move `focus`, pointer in `mouseover`, back `cancel`, locked `error`, open `ok`. No confirm box.
- **The pick (`0x6481e0`)** jumps to the label and sets no replay flag, unlike a scene's `0x648610`. Saves, loads and the menu's Title therefore work as in the main story.
- **The list's keys (`0x66e160`, static, aa-3):** an arrow steps by `0x66e680` again and again while the row it lands on has its disabled bit (`0x66ed20`, bit 0), then moves the focus there (`0x66e670`): the arrows skip locked rows. With no open row left the focus stays.
- **The list's pointer (`0x66e483`-`0x66e4a2`, static):** the row under it takes the focus only without the disabled bit, and the list's row loop (`0x66e020`) passes over disabled rows.
- **The list's ends (static, aa-4):** Left and Right wrap. The list's maker (`0x648cc0`) reads `align`, 6 for `horizontal` (`0x675b8b`), and stores 0 in the list's flags for 6, else 1 (`0x648d2d`-`0x648d39`, `0x677f60`). Without bit 0, Left and Right step modulo the count (`0x66e760`, `0x66e772`). Ours wraps.
- **No PC run:** the Steam `malie.exe` (section `.bind`) ends at `SteamAPI_Init` without a Steam client, exit 53 in Wine.
