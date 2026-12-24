# System screens: the PC SVG dialect and the DZI format

The PC system screens are SVG files under `data/screen/` in `data3.dat` and `data4.dat`. They lay out pictures stored as DZI tile sets. This note records the markup dialect those files use and the DZI file format. The Android `libmalie.so` (APK v1.0.6) reads the same dialect, so its parser fills in what each attribute means. No story text was read into this report.

## The SVG dialect

### Canvas

- **Screens.** Every PC screen SVG declares a `640px×360px` root and wraps its content in `<g transform='scale(0.8)'>` over 1280×720 art. That scale gives 1024×576 units, the width of the engine's 1024×600 logical screen. How the engine uses the declared 640×360 root was not traced. Some `data3` screens are a different 960×540 design, for example `menu/layout.svg`. The 18+ `title/title.svg` opens its scale wrapper and never closes it.
- **Namespaces.** The root declares `xmlns:m=''` and `xmlns:ui=''`, so the `ui:` and `m:` prefixes carry no namespace URI.
- **The engine's space.** The APK's own SVGs, from the same authoring tool, declare `1280px×720px` with no scale. The Android dialogs size themselves in that space: `MalieSystem_getDialogRoot(0x500, 0x2d0)` gives 1280×720, and the file dialog's `SetRect(0, 0, 0x4f6, 0x2d0)` gives 1270×720.
- **Picture wrappers.** A picture's `.svg` draws its DZI at `scale(0.5)` (`research/pc-data.md`, "Images"). A `data1` event CG declares a 400×300 root and places the 1600×906 image at y 144.

### Elements

- **Pictures.** `<image id x y width height xlink:href='./name.png' opacity>`. The href names a `.png`, and the engine resolves it to the `.dzi` of the same name. The APK's own title uses the same convention.
- **Reuse.** Pictures sit in `<defs>`, and `<use id xlink:href='#picture'/>` draws them. No `use` tag in the `data1`–`data4` SVGs (picture and screen) has `x`, `y`, `width` or `height`. A `use` is placed by its `transform` alone, and the engine ignores a `use`'s `x` and `y`.
- **Groups.** `<g id transform opacity>`. The engine reads a group's `opacity`.
- **Filters.** Each file defines `Add` (`feBlend mode='screen'`) and often `Multiply` (`feBlend mode='multiply'`), both with `in2='BackgroundImage'`. A picture names one with `filter='url(#Add)'`. Highlight glows use `Add`.
- **Animation.** The engine accepts `<animate>` inside an `<image>` to animate its opacity.
- **Movies.** `<m:movie x y width height loop type>` places a movie layer. `type='mask'` makes it an alpha movie (`research/libmalie.md`, "Movie playback").
- **Repeated ids.** A page often repeats an id. For example, `screen_window_n` in the config game page is both a top-level `<image>` and a `<g>` that uses `#screen_window_n`. The 18+ game page has 48 such repeats, text 33 and sound 6. The engine's id table is a hash, so which entry wins decides what a `use` draws.

### UI tags

| Tag | Use in the PC data (`data3` and `data4` screens) | Attributes |
|---|---|---|
| `ui:button` | 368 tags: buttons (`*_btn`), checkboxes (`*_chk`) and radio options (`*_opt`) | `on`, `off`, `on_focus`, `off_focus`, `on_over`, `off_over`, `on_focusover`, `off_focusover`, `off_out`, `off_focusout`, `tabstop`, plus `x y width height`. Each state names a group or picture by `#id`. A plain button uses the `off*` states, a checkbox both sets. |
| `ui:scrollbar` | 25 tags, every PC slider: the config volumes and speeds (`*_vol`), the backlog's `slider_sb` | `min`, `max`, `page`, `bar`, `slider-normal`, `slider-focus`, `slider-over`, `tabstop` |
| `ui:include` | 40 tags: the config pages (`game`, `text`, `sound`, `voice`, `backlog`, `file`) inside `config/config.svg`, with an empty `href`, the tabs of `extra/extra.svg`, and the `as/` screens | `href` |
| `ui:custom` | 18 tags, text areas the engine fills: `config/backlog.svg`'s `log`, `message` and `name`, the same three in the `data3` `menu/layout.svg`, the message frames' `message` and `name`, `config/sound.svg`'s `moviepreview` and `extra/cg.svg`'s `page` | `id x y width height` |
| `ui:listbox` / `ui:item` | 8 / 61 tags: `config/file.svg`, `extra/movie.svg`, `story/story.svg` and the `as/` screens | |
| `ui:richtext` | 17 tags: the message boxes, `select/select.svg` and the `as/` items | |
| `ui:textedit` | 2 tags, in `messagebox/mb_input.svg` | |
| `m:script` | 5 tags, in the title screens: `<m:script xlink:href='title.nut'/>` loads the Squirrel title script | `xlink:href` |
| `ui:tslider`, `ui:tbutton`, `ui:scrollview` | none in the PC data. The Android engine's slider, radio button and scroll view | `ui:tslider`: `min`, `max`, `page`, `bar`, `align`, `inverse`, `normal`, `over`, `tabstop` |

- **Knobs.** A PC slider names its knob states as loose `use` elements beside it, centred on 0,0, for example `<use id='bgm_knob_normal' xlink:href='#knob'/>`. Those `use` elements draw at the screen's top-left corner unless a slider takes them out of the page.
- **Include lookups.** In the Android engine an id inside an included page is reached only as `page#id`. A plain id search covers only the host document.
- **Unknown tags.** The Android builder (ELF `0x100700`–`0x100a20`) does not know `ui:custom`, and the Android engine has no Squirrel interpreter for `m:script`. An unknown tag still lands in the id table, so a lookup finds it and reads its bounds, but it draws nothing.
- **Disabled look.** `ui:button` has no disabled state: the parser reads only the `on*` and `off*` states. The engine shows a disabled button by fading the group around it to half opacity.

### Id conventions

- Buttons end in `_btn`, checkboxes in `_chk`, radio options in `_opt` and sliders in `_vol`.
- Picture states end in `_n` (normal), `_o` (over, usually drawn with `Add`), `_f` (focus) and `_c` (checked or active).
- Page and track buttons are `pageprev_btn`/`pagenext_btn` and `prev_btn`/`next_btn`.

## The choice screen

The PC draws a script choice (frame-layer messages 115-117) from `data4`'s `screen/select/select.svg`. Read statically from `malie_fabula.exe`, which builds the choice page at `0x571140` (called from `0x571510`). Read from code unless marked **assumed**.

- **Template.** `select.svg` is one option, not the page: a `749px×58px` root, `scale(0.8)` over two 936×72 DZIs, `normal` and `focus`, both at x 0, y 8. One `ui:button` (`button`, x 2, y 10, 931×69, `tabstop`) names four groups: `button_normal`, `button_over`, `button_focus` and `button_focusover`.
- **Text.** Two `ui:richtext` defs carry the option text: `text` (white) and `text_focus` (red), both at x 2, y 10, 931×69, font size 24, black edge. The normal and over groups use `text`, the focus groups `text_focus`. The engine fills `select%d#text` and `select%d#text_focus` with the option's string. The text's alignment inside the 931×69 box is **assumed** centred both ways. Read: the richtext attribute reader `0x6760f0` parses `align` through `0x675af0` (`left` 1, `center` 3, `right` 2, `top` 4, `bottom` 5, `horizontal` 6, `vertical` 7, anything else 0) into `+0x1C`, and `valign` into `+0x20`; `select.svg` gives neither, so both read 0, and the save screen's builder strings spell out `align='left'` and `valign='top'` where they want them. How layout treats 0 was not traced.
- **States.** `button_focus` blinks `focus` (opacity 1, 0, 1 over 1 s, spline ease, repeating). `button_over` fades `focus` in over 0.5 s and grows the option to 1.01x about its centre (467.5, 44.5) over 0.13 s. `button_focusover` holds `focus` at 1 and the 1.01x scale. Each group also uses `#frame`, which `select.svg` does not define: it draws nothing.
- **Page.** The engine writes an SVG: `<svg width='W' height='H'>` with the screen size from `0x517320`, then one `<ui:include id='select<i+1>' transform='translate(x,y)' xlink:href='./select/select.svg?opacity=<o>'/>` per option. The step is the template's `width` and `height` attributes, 749 and 58 (`0x636fc0`).
- **Place.** For horizontal text, `x = (W - 749) / 2` and `y_i = max(0, 400 - n·58) + i·58`, truncated to integers, for `n` options: the stack ends at y 400. Vertical text (a setting whose string starts with `@`) lays the options in columns from the right instead. An option may carry its own `translate` string (`0x652170`), which replaces the computed place. With W = 1024 (**assumed**: the logical width, per the screens' 1024×576 units) a two-option choice sits at x 137, y 284 and 342.
- **Opacity.** `?opacity=` carries a 0–100 setting (`0x88bfd0`, clamped by its setter `0x6295a0`) over 100: the `SYSTEM` config's `MessageOpacity`, which `0x62ada5` reads with default 80 (`push 0x50`) and hands to the setter; a `window` attribute path (`0x62a807`) sets it too. It does not reach a choice: shown options draw at alpha 1 (choice-opacity run 2, `choice_screen.rs`). It is not what the chapter sweep's 7 query-string missing pictures carry (`?id=` and `?color=`).
- **Text edge.** `edge_color` is drawn as offset copies of the glyph's own bitmap, not a stroked outline or a shader. Per glyph, the RichString draw loop `0x62e030` calls `0x62eb80`, which hands the glyph rect, the fill colour and the edge colour to `0x513c20` with a mode (flags `& 0xF`, 0-3). `0x513c20` emits one textured quad per copy, each the rect moved by a constant (floats at `0x7a31a8` 1.0, `0x7a31f8` 2.0; doubles at `0x71d420` 0.25, `0x71d428` 1.75), in this order: (0, 1), (0.25, 0.25), (0.25, 1.75) for modes 0 and 1; (2, 1), (1.75, 0.25), (1.75, 1.75) for modes 0 and 3; (1, 0) and (1, 2) always; all in the edge colour; then the fill at (1, 1). So the fill sits one unit right and down of its rect inside a one-unit ring of eight edge copies, and the next glyph's edge overdraws this glyph's fill. Texture coordinates are the slot's texel edges plus 0.5 (`0x7a31d0`) over the texture size. The unit is the rect's, before the world matrix: **assumed** one 1280×720 back-buffer pixel, 0.75 display pixels on the Vita; which mode the option text gets was not traced (**assumed** 0, every copy). `scene::text::edged` draws it this way.
- **Hidden options.** Whether `n` counts options the script hides was not traced; hidden options are not shown (`research/playthrough.md`).

## System sounds

The PC plays its screen sounds through one function, `malie_fabula.exe` `0x6262a0(index)`. Read from the exe and `data3`'s `system/malie.ini`, with events from the PC traces (choice-10 `se-events-choice4.txt`, from choice-4 run 1; window-fade-11 run 1 opened none).

- **Names.** The index picks a key of the ini's `[SYSTEMSE]` section (table `0x7bd35c`): 0 `OK`, 1 `CANCEL`, 2 `FOCUS`, 3 `MOUSEOVER`, 4 `SETFOCUS`, 5 `ERROR`, 6 `CHECK`, 7 `PAGE`, 8 `START`, 9 `LOGO`, 10 `TITLE`, 11 `MENUOK`. `0x639fd0` reads the key's path from the ini. The ini names eight files, `.\data\system\se\<name>.ogg` for `ok`, `cancel`, `focus`, `mouseover`, `error`, `check`, `page` and `start`. `SETFOCUS`, `LOGO`, `TITLE` and `MENUOK` have no entry, so they play nothing.
- **Script tag.** `<systemse src='<name>'>` (handler `0x64d0b0`) maps the same lower-case names to the index and calls `0x6262a0`.
- **Playback.** Each call loads the file again (`0x535cb0`), plays it once at volume 100 in sound kind 3 (`0x64aab0(res, 3, 0, 0)`), and drops its reference. Nothing stops another sound first, so a second system sound does not cut the first, and none cuts a story SE. Kind 3 is the `SystemSE` volume, default 40 (`[SOUNDDEFAULTVOLUME]`; BGM 45, Voice 90, SE 70).
- **Mute counter.** `0x6261f0(1)` and `0x6261f0(0)` raise and lower a counter `0x88bba4`; while it is above 0, `0x6262a0` plays nothing. Its callers (10, from `0x5094fa` and the `0x53bf95`-`0x53d804` input code) were not traced.
- **Callers.** 171 calls to `0x6262a0` (choice-10 `dis.txt`, not kept); the screen behind each was not traced. Indices pushed: 0, 1, 2, 3, 5, 6, and a computed one at `0x53db3c` (`esi != 3`, so 0 or 1).

- **System voices.** `0x6264a0(name)` passes a name to `0x6262a0`; an argument of 12 or more is a name, looked up in
  `.\data\system\systemvoice.csv` (`0x625f00`). Channel 9 carries them: `0x626f30(ms)` stops it over `ms`
  (`0x627850(9, ms)`). The exe names 15 at its 18 `0x6264a0` sites: `qsave`, `qload`, `auto`, `skip`, `movie`, `cg`,
  `music`, `scene`, `save`, `change`, `title1`, `title2`, `end`, `load`, `jump` (`0x765d90` is `title1`, `0x765d0c`
  `title2`). The menu's Title outside a replay stops channel 9 over 500 ms and names `title1` before its box
  (`0x61f4c6`-`0x61f4d5`); its Yes does the same with `title2` (`0x61fbd9`-`0x61fbe8`), then the fade `0x61e3c0`. In a
  replay it plays system SE 0 instead (`0x61f4df`). `0x64d439` and `0x64d477` stop channel 9 at once; `0x64e5c0` stops
  it over 500 ms (called from `0x626f50`, which fades channels 7, 0 and 1 over 300 ms). Our r18 data's
  `systemvoice.csv` (179 bytes, 26 rows) has a key column only: no row names a file, so every system voice, these
  15 included, plays nothing (vita-checks-6, a scratch read of data4). Ours plays none, which matches. By name,
  `0x6262a0` plays `skip` (`0x71b7b8`) once in sound kind 2 (`0x64aab0(res, 2, 0, 0)`, `0x62632a`) and any other
  through the story voice's path `0x626e80` (its character's channel, `0x627170` and `0x629350`, volume 1.0). A PC
  run with the registry's `SystemVoice` 1 (leftovers-20 i7, read with status 0) made no buffer for `logo` or `title`.
  The boot log's `systemvoice : 0` stays 0 with the option at 1: it is not the option's value.

| Event (PC trace) | Sound | Opened after the input |
|---|---|---|
| Title: the script's `newgame_btn.focus()` when the title's tweens end | focus | no input; 8.17 s |
| Title: the mouse onto a button | mouseover | before the click's log |
| Title: a click on New Game | ok | 21.5 ms |
| Title: Return with New Game focused (9.67 s) | none | the game did not start either; the later click started it |
| Title: Return to `ImageWnd` with New Game focused (system-se-3 boot 1) | ok | 6 ms (key down ~8.588 s, play 8.594 s, frame 963); the music's 300 ms fade and the story's start follow, as on a click. The row above posted its Return to `APP` |
| Title: Load, Config or End by a click (boot 2), or Load, Config, Extra or End by Return (boots 3-5); a click on Extra not traced | none | mouseover still plays as the pointer enters the button |
| Choice: Down or Up moves the focus (6 keys) | focus | 35-105 ms after the press |
| Choice: the mouse onto an option | mouseover | 70.3 ms |
| Choice: a click on an option | ok | 75.8 ms |
| Choice opens | `.\system\se\clock.ogg`, `timeout.ogg` (format `0x72216c`, from `0x570fb3`) | open failed, no file: silent |
| Page advance or pause by click (every click in both runs) | none | |

- **Not seen in a trace.** `cancel`, `check`, `error`, `page` and `start`. Read as the dialogs' and config's (`check` a checkbox, `cancel` a Back or No, `error` a refused action, `page` the extra screens' page buttons, `start` unknown); **assumed**, the screens behind those callers were not traced then. The screens are built since, their sounds matched by runs (rows 41, 42, 51, 54).

## The message window

`<msgframe src=name>` names a frame file, `data4`'s `screen/messageframe/<name>.svg`; the chapter scripts name `novel` and `normal`. Read from the data unless marked **assumed** or **unread**.

- **Files.** Both SVGs are the screen dialect: a `640px×360px` root, `scale(0.8)` over 1280×720 art, one group `hideframe`.
- **`novel`.** Base picture `novel_base` at x 156, y 16, 968×708. `ui:custom` `message` at 203, 58, 868×609: message 173's text container [203, 58, 1069, 665] sits inside it. No `name` box.
- **`normal`.** Base picture `normal_base` at x 156, y 428, 968×296. `ui:custom` `message` at 203, 485, 868×160 and `name` at 203, 444, 290×27: the name plate box for message 172's speaker. `normal_base0` (1920×279) is in the folder but no SVG names it.
- **Close button.** Both define `close_o` (`Add` filter) and a `close_btn` button whose states use `#close_n`, which neither file defines: the normal state draws nothing. `hide_o.dzi` is named by no SVG.
- **Default frame.** `normal` before any `<msgframe src>`. The engine's `clear` handler `0x64e250` (tag `<clear>`, dispatched at `0x64c1c1`) runs `<soundstop>`, five `<layerclear>`s and `<msgframe src='normal' visibility='hidden'>` (string `0x769510`, run at `0x64e296`); the PC runs it once at engine start, before the title (tall-pc-2 run 1, seq 1956-1964: the layerclears, then `normal.svg` opened). A label jump that sends no `<msgframe src>` shows `normal` (`normal_base` on every window show); the prologue sends `<msgframe src='novel'>` before its first page. `0x64e250` has one caller, the tag dispatch at `0x64c1d4`; the exe holds no `<clear` literal. The same five `<layerclear>`s then `chapter : ` run again after every load (load-click run 2: 11 runs, each right after the save's `flag load` lines and `MalieSystem_Another_readStreamIO`; load-resume run 1: 2 loads) and on the return to the title after a scenario end (title-start run 1 seq 70623, after the `flag save` lines, before `System_GetResult` returns 1). Marie runs the clear's `<msgframe>` at engine start, and on the return to the title the clear's `<soundstop>` (`0x627710` hands `0x6269d0` 0 ms: music channel 0 stops at once, track `0x88bbb4` zeroed), its layer clears (all but `back`, known difference 69) and `<msgframe>`; a load needs no extra step because the save's standing commands always carry a `<msgframe src>` (the engine start's at least). The `0x7c0450` and `0x7c0570` references are `{name, 0x6e19a0/0x6e19e0, 1, ...}` binding records, not the tag (unread).
- **Opacity.** `MessageOpacity` (70 as data4's `malie.ini` ships it) fades the frame art, not the text and not a choice (drawlist-4 run 1: the frame draws at 0.7; `message_window.rs`).
- **Text colour.** `<message color>` (`0x64c9d0`): `user` sets the player's own colour flag `[0x8912c4]`, any other value is parsed by `0x65f050` into `[0x7bd634]`. The chapters use `white` and `red`, **assumed** SVG keyword values; the player's default colour is white in the PC's page records (`glyph_colours` `ffffffff/ff000000`, gaps-3 run `r_3v2_3_x2`).
- **Button hover tween.** `malie_fabula.exe` `0x651010` registers the frame's commands (`hideframe` = 5, the rest 0x3ea–0x44e) on handler `0x650290`. For event 0 it runs the command (`0x6217a0`). For event 5 it calls `0x61e290(5)`, then `0x6473b0(element, 0.5)`; for event 6 it calls `0x646f30(element, 0.5)`. Both build an animation of `time` 0.5, `alpha` 1 (`0x6473b0`) or 0 (`0x646f30`), `transition` `easeOutCubic`. This reads as a button's `_o` overlay fading in on hover and out on leave, not the window's show/hide. **Unread**: the meaning of events 5/6, `0x61e290`, and `time`'s unit.
- **Settled since.** The window shows and hides over 300 ms (`0x661df0`, `message_window::FADE`; window_wait.rs, speaker.rs), and a shake does not move it (pictures-1). The list as first written: when the window shows and hides around pages, cg changes and the title; its show tween (the Android port's load took ~270 ms on it, `research/vita-port-lessons.md`); whether a shake moves it; how the name plate's text is aligned and sized. A recorder must log, per frame: the `hideframe` group's opacity and the frame name in use, the name box text and its glyph rects, and `[0x7bd634]`/`[0x8912c4]` with the RGB of the first glyph quad after a `<message color>`.

## The DZI format

A `.dzi` is a CRLF text file:

```
DZI
<width>,<height>
<levels>
<cols>,<rows>                 level 0, full size
<row 0: cols tile names, comma-separated>
…
<cols>,<rows>                 level 1, half size
…
```

- **Levels.** Three: full, half and quarter. Tiles are 256×256.
- **Tile names.** A name is `<picture>\<level>\<NN>`, with backslashes and no extension, relative to the `tex/` folder beside the `.dzi`. The file is `tex/<picture>/<level>/<NN>.png` or `.webp`.
- **Tile formats.** Screen tiles are PNG. Picture tiles are WebP. The only WebP screen tiles are the 22 under `screen/messageframe/tex/` (`research/pc-data.md`, "Images"). The Android engine probes each tile's `.webp` first and falls back to the `.png`.
- **Repeated tiles.** A tile repeated in the grid is stored once, and its name appears in several slots. `select/focus.dzi` lists level 0 as `00,01,01,03`, so slot 2 reuses tile `01`, and `focus/0/02` is not a file. `menu/bg`, `extra/cg_base` and `title.old/*` do the same.
- **Empty tiles.** An empty name marks a fully transparent tile, with no file. `config/backlog_base`, `shortcut_base`, `sound_base`, `game_base`, `text_base` and the `extra/*_base` sets use it.
- **Totals.** A scan of the `.dzi` grids under `screen/` counted 4,181 tile names. It counted names in the grids, not files. The archives hold 3,252 PNG and 22 WebP tiles under `data3`'s `screen/**/tex/`, and 4,083 PNG and 22 WebP under `data4`'s. The scan found no grid larger than its level.
- **Case.** `config/back.dzi` names `Back/0/00`, while the files sit under `tex/back/`. The PC reads paths case-insensitively. Only `config/layout.svg` references `Back.png`.
