# In-game settings: how an on/off item reaches the script

The engine already has an on/off setting whose value lands in a script global flag: the **Hint** option, stored as `g_hint`. Only the option in the config dialog is Android-only: the PC script `data3` reads `g_hint` too. The 18+ script declares `g_hint` but never reads it.

All facts come from the extracted SVGs, the `exec.dat` structure and a static read of `libmalie.so`. No story text was read into this report.

## Short answers

- **How the 18+ data builds its settings screen:** with SVG only. `screen/config/config.svg` holds four tab buttons and six `ui:include` slots, one per tab page (`game.svg`, `text.svg`, `sound.svg`, `voice.svg`, `backlog`, `file`). There is no Squirrel in `screen/config/`. Each on/off item is a pair of `ui:button`s named `<item>_<value>_opt`, with `_n`/`_c`/`_o` images for the off, checked and hover states. Item labels are baked into the tab's base image (checked for `game_base`).
- **How a setting reaches the script:** two ways. Most settings live in the engine's config and reach script code only through `Malie_GetConfig(n)`, a script wrapper around `FrameLayer_SendMessage(malie, 100, 300, n)`. One setting, `hint`, is different. The engine stores it as the script global flag `g_hint`, so the script reads it with a plain variable load.
- **Where the Android engine persists it:** in `savedata/system.dat`. That file holds the config struct (chunk `CON5`) and every global scenario variable (chunk `GLVL`), so `g_hint` travels with `g_ex`. The engine rewrites `system.dat` when the config dialog closes, on every save and on exit. A separate `global.dat` writer exists (`MalieSystem_SaveGlobalValue`), but no internal caller was found.
- **What the Android dialog expects:** `kcsConfig_createDialog` binds fixed ids such as `hint_yes_btn`/`hint_no_btn` to fixed command numbers. It does not know the PC's `*_opt` ids. The PC config SVGs therefore need an id rewrite to work at all.

## Inputs

| File | Path inside the archive |
|---|---|
| `data3.dat` | `data/screen/config/*`, `data/system/exec.dat` |
| `data4.dat` (r18 patch) | the same paths |
| Android v1.0.6 `lib/armeabi-v7a/libmalie.so` | SHA-256 `abe830a2…3809354`, as in `research/libmalie.md` |

Addresses in `libmalie.so` below are plain ELF virtual addresses, as in `research/libmalie.md`.

## The 18+ settings screen

`data4` ships 383 non-tile files under `screen/config/`, against 333 in `data3`. The ten SVGs are `backlog`, `config`, `file`, `game`, `key`, `layout`, `shortcut`, `sound`, `text` and `voice`. `data4` changes only `game.svg`, `sound.svg`, `text.svg` and `voice.svg`.

**Layout.** `config.svg` (640×360 logical) draws the frame, the tab buttons `tab_{game,text,sound,voice}_opt`, `close_btn`, and `<ui:include id='game' xlink:href=''/>` for each page. Every page SVG wraps its content in `scale(0.8)` and draws a base image at `x=0 y=100`. On that base sit rows of 240×60 option buttons at `y = 220, 340, 460, 580`, in two columns at `x ≈ 100/352` and `x ≈ 696/944`.

**One on/off item** in `game.svg` has this shape:

```
<image id='<item>_yes_n' … xlink:href='./<art>_yes_n.png'/>   (in the top <defs>: _n, _c, _o per value)
<!-- [option] <item>:yes:true -->
<g id='<item>_yes'>
  <defs> <g id='<item>_yes_n'/> <g id='<item>_yes_o'/> <g id='<item>_yes_c'/> … _ov, _fc animations … </defs>
  <g id='<item>_yes_check_normal'>…</g> … 8 state groups (check/uncheck × normal/over/focus/focusover)
  <ui:button id='<item>_yes_opt' tabstop='true' x=… y=… width=… height=… on=… off=… on_focus=… …/>
</g>
… the same for <item>_no …
```

**Rows per tab in `data4`:**

| Tab | Left column | Right column |
|---|---|---|
| Game | `screen`, `cheffect`, `cgeffect`, `mweffect` | `aspect` 16:9/4:3, `voicecut`, `savecomment`, `autosave` |
| Text | sliders, then `openface` | `autovoice`, `skip` (3 values), `skspeed`, `readcolor` |
| Sound | volume sliders | play-test checkboxes, `fadebgm` |
| Voice | 27 per-character checkboxes (`chara01_chk`…) | |

No tab has a free row. `data4` filled the game tab's last free slot when it added `aspect` and moved `fadebgm` to the sound tab.

**Art reuse is already the convention.** `autosave_yes_n`/`_c`/`_o` and `autosave_no_*` point at `./savecomment_yes_*.png` and `./savecomment_no_*.png`. `cgeffect` and `mweffect` reuse the `cheffect` buttons the same way. Those generic buttons are the Yes/No pills in the screen's style. `data4` also carries `hvoice_yes`/`hvoice_no` ON/OFF art that no SVG or `.nut` under `screen/` references. It is blue and gold, so it does not match this screen.

**Labels are not separate images.** The row label, for example the one for `screen`, is drawn into `game_base` (1228×464, a DZI with 3 levels). A new item therefore needs that label redrawn in the base tiles. A new button image is not enough. `game_base`'s tiles are 256×256 RGBA PNG. The Window Mode label sits at about `x 50–300, y 75–105` in base pixels: level-0 tiles `00` and `01`, plus tile `00` at levels 1 and 2. The lower DZI levels are the premultiplied 2×2 and 4×4 means of the full-size pixels (RMSE under 0.1% against a box downscale). The labels lean one pixel right per four rows. Neither font in `data/font/` (AnticCezanne Pro, TsukuGo Pro) draws them.

## How a setting reaches script code

**Script side.** The function table is identical in `data3` and `data4` (107 entries). It has no config or flag-reading native. `Malie_GetConfig` (id 38, code `0x47`) is a script function:

```
Malie_GetConfig(n):  FrameLayer_SendMessage(malie, 100, 300, n)   ; returns the engine's answer
```

The script calls it once, as `Malie_GetConfig(1)` inside `MALIE_CHAR`. The meaning of message 300 on Android was not traced. Nothing here needs it.

Global flags are variables of class 3 in the variable table, read with `push <addr>; 0x06` and written with `0x07`. In `data4`, `g_hint` is at address `0x38`. In `data3` it is at `0x48`.

**`g_hint` usage:**

| Script | Loads | Stores |
|---|---|---|
| `data3` | 45, at the common-route and `re` route choice scenes (`r_1_1_b`, `r_2_2_d`, `r_4_4_f`, `re_8_8_d`, `re_10_re_10c`, …) | 1, in `a0_honpen` |
| `data4` | 0 | 0 |

So in Amantes amentes, `g_hint` switches the choice hints. The 18+ script still declares the variable but never touches it.

**Engine side.** `libmalie.so` treats `hint` as a config key backed by a flag:

| Function | Address | Behaviour |
|---|---|---|
| `MalieSystem_Config_Game_setHint(v)` | `0x8d464` | `MalieSystem_SetFlagInt("g_hint", v)` |
| `MalieSystem_Config_Game_isHint()` | `0x8d47c` | `MalieSystem_GetFlagInt("g_hint")` |
| `MalieSystem_Config_setValue("hint", v)` / `getValue("hint")` | `0x8d490` / `0x8da90` | dispatch to the two functions above |
| `MalieSystem_SetFlagInt(name, v)` | `0x856a8` | `*MalieSystem_GetFlag(name) = v`, which writes the scenario's variable memory by name |

`MalieSystem_Config_initGame` defaults only `cheffect`, `cgeffect`, `mweffect`, `voicecut` (on) and `fadebgm` (off). It never sets `hint`, so `g_hint` starts at 0. Every other config key is a field of the engine's config struct. Of the keys traced here, only `hint` goes through a script flag.

## Where the value persists

`saveSystem` (`0xa3e6c`) builds `system.dat` in memory as tagged chunks, then writes it out:

| Chunk tag | Writer | Contents |
|---|---|---|
| `CON5` | `MalieSystem_Config_writeStreamIO` | the config struct: `cheffect`, `skip`, volumes and so on |
| `GLVL` | `MalieSystem_GlobalValue_writeStreamIO` → `ProcessorMemory_writeStreamIO(mem, io, 1)` | every class-3 variable, including `g_hint` and `g_ex` |
| `RELA` | `MalieSystem_ReadLabel_writeStreamIO` | read-text state |
| `CGMD` | `MalieSystem_CGMode_writeStreamIO` | gallery unlocks |
| `SKUI` | `MalieSystem_SKU_writeStreamIO` | purchase state |

Its callers are `kcsConfig_open` (call site `0xe71da`, after the dialog's modal loop ends), `saveGame` and `MalieSystem_End`. Closing the settings screen therefore persists the toggle at once.

`MalieSystem_SaveGlobalValue` (`0x9979c`) and `MalieSystem_LoadGlobalValue` also exist. They write and read `global.dat` through `ScenarioProcessor_SaveGlobalValue`. No internal caller was found, only the export. Per `research/libmalie.md`, both files live in `<cwd>/savedata/`.

## What the Android config dialog expects

`kcsConfig_createDialog` (`0xe6800`) loads `config\config.svg` through `MalieSystem_GetScreenPath`. It then binds fixed element ids to command numbers with `SVGLayer2_SetUI`. The click handler `FUN_000f7240` turns a command into a `Config_setValue` call.

| Ids | Command | Effect |
|---|---|---|
| `hint_yes_btn` / `hint_no_btn` | `0x291e` / `0x291f` | `setValue("hint", cmd == 0x291e)` → `g_hint` |
| `cheffect_*_btn`, `cgeffect_*_btn`, `mweffect_*_btn` | `0x2918`–`0x291d` | effect quality |
| `voicecut_*`, `readcolor_*`, `fadebgm_*`, `automsg_*`, `openface_*`, `bktouch_*`, `skspeed_*`, `skip_{readonly,all,auto}_btn` | `0x2904`–`0x2917` | other on/off items |
| `*_vol` | `0x2774`–`0x2779`, `0x2913`–`0x2915` | sliders |
| `tab_{game,text,sound,voice}_btn`, `tab_prev_btn`, `tab_next_btn`, `back_btn`, `close_btn`, `init_btn` | `0x2968`–`0x2978` | navigation and defaults |
| `game`, `text`, `sound`, `voice` | `0x296d`–`0x2970` | the four pages, shown and hidden by `SVGLayer2_SetUIShow` |

On open, the dialog reads each value and preselects one button per pair with `SVGLayer2_SetUIOption(no_id, yes_id, current)`.

The mismatch with the PC data is structural:

- **Suffix.** The PC SVGs use `*_opt` and `*_chk` ids. Android looks for `*_btn`. Unmatched ids are simply never bound.
- **Items.** The PC game tab has `screen`, `aspect`, `savecomment` and `autosave`, which Android never binds. Android binds `hint`, `automsg` and `bktouch`, which the PC SVGs never draw.
- **Pages.** The PC `config.svg` leaves every `ui:include` href empty and relies on the PC engine to fill it. On Android, `ui:include` (`FUN_0010fb08`) loads whatever `xlink:href` names, so the hrefs must name `game.svg` and the other pages.
- **Parser.** The Android SVG parser knows `ui:button`, `ui:include`, `tabstop`, `on_focus` and `off_focus`. The PC markup parses, so only the ids and hrefs differ, not the layout.

## The `re_13_13_q` → `re_13_13_d` seam

Amantes amentes branches to `re_13_2` at the end of `re_13_13_q`. In `data4`:

- **Closing wait.** The last 11 bytes before `re_13_13_d`, at `0x227e29`–`0x227e33`, are `push 4000; callid MALIE_WAIT; pop` (`0D A00F0000`, `2D 33000000`, `0E`). No jump targets `0x227e2e` or `re_13_13_d` (`0x227e34`). `MALIE_WAIT` has function id `0x33` in both scripts.
- **Gate.** Amantes amentes (`data3`) enters `re_13_2` only while `ru_flug == 0 && makina == 2` (`research/splice.md`). `data4` has no `makina`. `data4` still sets `ru_flug` at `re_8_8_f`, only while `rusaruka == 1`. Any gate on `re_13_2` in the spliced script, `g_hint` included, is a splice decision. These notes do not settle it.
- **Persistence.** `g_hint` survives a restart through `system.dat`.
