# The screens marie does not have: Load, Save, Config, Extra, backlog, dialogs, skip and auto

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

## Backlog (`config/backlog.svg`)

| Fact | Value | Source |
|---|---|---|
| Elements | `bl_close_btn` 916,40 225×45; `ui:custom` `log` 1026×573, `name` 118,98 157×573, `message` 275,98 869×573; `slider_sb` 1159,98 14×573 (0-100, page 10, not a tabstop) | `inv-data4.txt` |
| Entries, voice replay per entry, read colour | **unread** |  |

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

The auto wait's formula and the skip's per-page work: **unread**.

## Unread, in the order the build needs it

1. Whether the story's clock runs under a modal screen on the PC (tweens, movies, a running `MALIE_WAIT`). Android's dialogs run a
   nested `App_MessageLoop`, so tweens keep running and the script is blocked (`controls.md`). A PC recorder run with the menu
   open over a running change settles it.
2. `FILELIST`'s slots per page and step; the slot files' names and the thumbnail's size and format.
3. Which system sound each screen action plays.
4. Messages 102, 103, 109, 210.
5. The backlog's entries and the auto wait.
