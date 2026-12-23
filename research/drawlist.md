# Draw list: one record format for the PC and for marie

Goal: prove visual fidelity with numbers. Both engines write the same draw list per presented frame; a diff tool
aligns frames by engine time and compares quad by quad. Four parts build on this spec: (1) the PC's full draw list,
(2) texture naming, (3) marie's list in the same format at any engine time, (4) a chapter-scale diff.

## What the PC draws (measured, drawlist-1)

The recorder (`MARIE_RECORDER_DRAWLIST=1`, `recorder/proxy/src/drawlist.rs`) hooks every `IDirect3DDevice9` draw
call: `DrawPrimitive`, `DrawIndexedPrimitive`, `DrawPrimitiveUP`, `DrawIndexedPrimitiveUP`, plus `Clear` and
`StretchRect`. Each call logs its return address and the `ebp` chain above it.

- `0x515720` (sprite draw) has one caller: `0x62ec60` in the glyph draw `0x62eb80`. Hooking it alone covers text,
  nothing else. Each call issues 0 or 1 `DrawIndexedPrimitiveUP`; the edge copies are batched into that one call.
- Every draw happens inside one window's draw callback. The engine registers 92 window classes through `0x6216a0`
  (a UTF-16 class name and a callback table); slot `+0x54` is the 3D draw callback, `cdecl (window, matrix)`. The
  per-frame dispatcher `0x622160` walks a sorted list at `0x876bac` (0x54-byte entries: window at `-0x4c`, a 4x4
  matrix at `-0x40`) and calls `[[window+0xc]+0x54]` at `0x6221f7`. A draw whose `stack` holds `0x6221f9` belongs to
  the window class whose draw callback holds the frame below it. Measured paths (drawlist-2, static read, both
  drawlist-1 runs):

| Return address | Call | Caller | Path |
|---|---|---|---|
| `0x510352` (in `0x5101f0`) | DrawPrimitiveUP | `0x62cfd1` | `Sprite3D` draw `0x62c9c0`: textured picture quad |
| `0x5101d2` (in `0x510110`) | DrawPrimitiveUP | `0x62cb28` | `Sprite3D` draw, no picture: colour fill |
| `0x513315`, `0x513622` (in `0x512ec0`) | DrawPrimitiveUP | `0x54696b` | `EFFECT_overlap` draw `0x546880`: transition |
| `0x508c9d` (in `0x508b70`) | DrawPrimitive | `0x5774d0` | `MOVIE3D` draw `0x51a040` -> `0x577480`: movie frame |
| `0x515555` (in `0x515720`) | DrawIndexedPrimitiveUP | `0x62ec65` | `RICHTEXT3D` draw `0x62e030` -> glyph `0x62eb80` |
| `0x517106` | Clear | `0x62bb4d` | frame clear in `0x62bb20` (screen render `0x53e200`), once per Present |
| `0x50fa94` | Clear | `0x546acf` | `EFFECT_overlap` create `0x546810` -> `0x660c00`: capture clear |
| `0x50fa94` | Clear | `0x53f049` | startup clear in WinMain init `0x53ef10` |

  `Sprite3D` draw `0x62c9c0` has more branches, not yet seen in a trace: mask (`0x5136e0`, node `+0x84`),
  `0x516000` (node `+0x2c`), `0x5181d0` (node `+0x90`), `0x516e20` (node `+0x8c`), and two picture types with their
  own transforms (`0x7bd650`, `0x7bd668`). The window's node is `[window+0x1c]`; its picture is `[node]`, turned into a
  texture by `0x5379e0`.

## Window and texture identity (drawlist-3)

The recorder replaces the dispatcher's `mov eax,[eax+0x54]; call eax` at `0x6221f4` with a call to a thunk that
logs the window, calls the callback and marks its end (`recorder/proxy/src/drawlist/window.rs`). Open windows form a
stack, so a nested dispatch attributes to the innermost one. The `ebp` rule above fails for glyphs: the glyph path's
frames end the walk before `0x6221f9`. The class table is the 0x7c-byte registration copy: UTF-16 name at `+0`. The
draw state is the dispatcher's 0x54-byte entry copy: world matrix, then inherited alpha (float, `+0x40`).

`IDirect3DDevice9::CreateTexture` (slot 23) is hooked with a 14-deep stack. Measured creation paths (drawlist-3 run 2):

| Kind | Path (callers, innermost first) | Pool / format |
|---|---|---|
| picture | `0x515f..` <- `0x537aff`/`0x537b5b` <- `0x537ac3` <- `0x537687` <- `0x5353ea` <- `0x5352ad` | pairs: SYSTEMMEM and MANAGED, A8R8G8B8 |
| glyph | `0x515f..` <- `0x533e17`/`0x515db9` <- `0x533dc6` <- `0x533b45` (`TextTex`) | pairs, A8R8G8B8 |
| capture | `0x515ff3` <- `0x53762b` <- `0x5353ea` <- `0x54214c` <- `0x546ab6` (`EFFECT_overlap` create) | DEFAULT render target, X8R8G8B8 |
| movie | `0x508d9f` <- `0x50907b` <- `0x5769d8` | MANAGED, format 50 |

## Texture names (drawlist-4)

- Picture: `0x537550` is the picture resource type's load callback (`[type+0x60]`, called at `0x5353e8` by the
  resource lock `0x535300`), `cdecl (key*)` with the UTF-16 name at `[key]`. A name holding `$` is a blank texture
  (`%d,%d,%d` after the `$`; the capture path `0x53762b`); any other is loaded as a `DIB` (`0x52ea20`) and made into
  one whole-picture texture (`0x537b80`, 2 mip levels). It returns a 0x10-byte record, texture at `+8`. The recorder
  logs `dl_picture` (`name`, `record`, `tex`). The PC has no DZI level or tile split: a picture is one texture of the
  whole image (1600x1200, 1024x1024, ...). marie's `dzi:<file>#<level>/<tile>` names compare by file.
- Capture: the same callback, names ending in `$` (11 in drawlist-4 run 1). The text before `$` is the slot label.
- Glyph: D3D glyph textures are shared (89 created for 323 `TextTex` objects, drawlist-3 run 2), so they name no
  glyph. A glyph draw's identity is its quad: `dl_draw.quad` -> `dl_quad.texture` (the `TextTex` object) ->
  `dl_glyph` (every `0x533c00` call in draw-list runs: `texture`, `code_point`, `size`, `font` pointer, `flags`).
- Movie (drawlist-5): the `MOVIE3D` draw calls `0x577480(player, ...)` (`cdecl`, three arguments; called at
  `0x51a1b9`, `0x51a218`, `0x51a279`). The player's decode thread `0x5769f0` opens its stream with `0x575ec0(player)`,
  which hands the player pointer itself to the stream open `0x699620` as the UTF-16 path: the file name sits at
  `[player+0]`. `[player+0x398]` counts decoded frames, `[player+0x3a0]` holds the Y, U and V plane textures
  `0x575d10` fills. The recorder hooks `0x577480` and logs `dl_movie` before the draw; the draw that follows in the
  same frame is `movie:<file>@<decoded>`.
- Movie upload (drawlist-diff-4, static read): the decode thread stores each packet's timestamp (u64 ns) at
  `[player+0x390]`, then calls `0x576870` (thiscall `(player, data, size)`). It decodes the packet and drops the frame
  when it is over 330 ms late (`0x5762b0`: now minus the first upload's ms `[player+0x39c]`, against the timestamp);
  otherwise it fills the three planes and increments `[player+0x398]`. Then the thread sleeps until that timestamp
  (`0x576310`). So a frame is uploaded one frame period before its timestamp, `[player+0x398]` counts uploads (not
  decoded frames, not the frame index), and only the constructor `0x574ee0` zeroes it and `[player+0x39c]`. The
  recorder hooks `0x576870`: `dl_movie_upload` (`player`, `decoded`, `ns`) per upload, and `dl_movie.shown_ns`, the
  timestamp of the upload `decoded` counts. The movie frame a draw shows is `shown_ns` over the frame period.
  `dl_movie_upload.clock_ms` logs `[player+0x39c]` (the decoder's clock zero), and both events log `ms`, the engine's
  `timeGetTime`. The zero is on another base: `clock_ms` equals the first upload's `ms` minus a constant per run
  (movie-final, quiet traces: 118,579,691 ms in a, 118,671,554 ms on all 6 players of b). A draw's movie clock is its
  `ms` minus its player's first upload `ms`, exact in the decoder's own whole ms.
  Measured (drawlist-diff-4 movie run 2, `mv_01e`, 60 s under Wine, 1,254 movie draws): the first timestamp is 3 ms,
  then one per 33.3 ms. 24 uploads skip frames (drops), so `decoded - 1` equals the shown frame index on 463 draws only
  and trails it by up to 78 frames by the end. `decoded` is not a frame index; the drawlist-diff-3 mapping
  (marie +1/+2 against `decoded`) has to be redone against `shown_ns`.
- A new player's first draw waits for its first upload (main-28, static read and two traces): `0x577480` loops
  `Sleep(1)` (`call [0x7181d4]`, kernel32 `Sleep`) while `[player+0x398]` is 0 (`0x577487`-`0x5774a2`), so the change
  frame's movie draw never shows an empty texture. `dl_movie` logs before that wait, so its `decoded` 0 on a change frame
  is the hook's reading, not the draw's. `mv_54` (leftovers-19 i6, runs 1 and 2, `scripts/change_frame.py`): the draw
  call is issued 51.0 and 6.8 ms after the hook, after the upload of packet 0; the change frame's Present comes 80 and
  45 ms after its clock. The movie's clock zero (`[player+0x39c]`, the first upload) falls 41 and 8 ms after the hook,
  74 and 22 ms after the engine's open log line: the file read and the first decode on the host, not a fixed wait.
- `Clear` draws carry whatever texture stage 0 holds; they sample none. A clear is fully identified by its call site,
  colour and rect (decided after drawlist-4): the record carries `color`, `flags`, `rects`, `rect`, `z`, `stencil`.

Measured (drawlist-4 run 1, `identity.py`): 314,515 draws; texture named 314,513 (all but the 2 movie draws);
window and texture named 307,669 (97.8%). The rest are the 6,844 clears outside any window callback, named by site
(`0x517106` frame clear 6,831, `0x50fa94` 12, `0x515ff3` 1), and the 2 movie draws.

Measured (drawlist-5, `identity.py` with the clear and movie rules above): full identity 100% in both runs.
- Run `full` (drawlist-4's plan, 200 s, a second Wine run beside it): 214,383 draws: glyph 193,353, picture 13,896,
  clear 5,459, untextured fill 1,513, capture 161, movie 1. Clears: 5,448 at `0x517106` and 11 at `0x50fa94`, all
  colour `0xff000000`, flags `0x1` (target only), rect null (whole viewport).
- Run `movie` (no input plan, the prologue movie not skipped, 60 s): 24,466 draws: clear 9,968, movie 9,196, picture
  5,302. Every movie draw has a `dl_movie`; one file, which holds the movie tag's `src`. `decoded` never decreases:
  0 on the first draw (the draw then waits for a frame), 1,437 at the end, 1,434 distinct values (the PC draws the
  same movie frame about six times at Wine's frame rate). Whether `decoded` restarts when a movie loops is not measured.
- `decoded` against marie's `movie:<file>@<frame>` (drawlist-diff-3, `movie_map.py`: run `movie` against a marie run at
  the `--times` of the PC's frames, anchored on `_ms_clear`): 9,196 pairs. Marie's frame minus `decoded` is +1 on 6,101
  and +2 on 2,837; the PC decodes one frame per 33.3 ms, as marie counts. The first draw is `decoded` 0 against marie 3
  (the PC's draw waits for the first frame). The last ~220 draws drift to -28 (the PC's frames came slower than its
  decoder there; that run shared the machine with a second Wine run). So `decoded` is marie's frame minus 1 or 2, a read
  that trails the shown frame by a decoder tick.

## The record

One JSON object per line. Both sides write the same fields; the recorder's trace adds `seq` and `t_us`.

- `dl_frame`: `frame` (Present count), `ms` (engine clock at Present), `quads`, `draws` per call kind, `in_quad`
  (draws attributed to a hooked quad), `sites` (other draws per return address). Written after the frame's draws.
  The recorder adds `clock` (`[0x88f6a0]`, the masks' clock) and `now` (`[0x7e56fc]`, the clock the frame's text
  reveal read, `text_speed`'s `now`; a script call after the Present still reads it, so a segment that `_ms_out` starts
  there starts at it). `now` counts from another origin than `ms`, and the origin moves when the reveal clock pauses
  (window-fade-11 run 1: `clock - now` 127222995 to frame 589, 127223095 from frame 591). `now` latches with `clock`
  (`clock - now` steady to 1-3 ms, apart from single frames), and the frame's tween pass runs a median 3 ms later
  (1,104 frames). Of 47 segment starts, 39 equal the `now` of the frame before their `_ms_out` call; the other 8 open
  with the window's show fade, 303-335 ms after the call. `drawlist-diff` maps `now` to ms on the median `clock - now`
  of the frames around it, plus that pass lag, and times a call after a Present at the last frame's clock plus the lag.
  The 8 show segments start at the `now` of the first frame whose tween pass reaches the fade's end (base + the window
  tween's `end`), 3-35 ms after it at Wine's frame rate (window-fade-12: all 8). Marie starts them at the fade's end, so
  `drawlist-diff` times their reveal from the fade's end: fade end + `now` - start. Every other segment's reveal is
  timed from its `_ms_out` call, the start frame's `clock` plus the pass lag, + `now` - start: a stall frame can latch
  `now` off its `clock` (window-fade-12: frame 1797, a page's glyph uploads, 8 ms), and the PC's glyphs follow
  `now` - start, not the clock.
- `tween_tick` (recorder only): `frame`, `ms`, `base`, `now`, `pass`. The main loop's tween pass (`0x642390`, run
  once per loop pass before the draws) evaluates every tween at now = `timeGetTime()` - base, so base + now is the time
  the frame's tween values belong to; `drawlist-diff` times a PC frame by it. No event while no tween runs. In
  draw-list runs `tween_build` is logged for every tween, and its `ms` is the base when it starts the first one.
- `dl_draw`: `frame`, `order` (draw order in the frame, shared with quads), `call` (`dp`, `dip`, `dpup`, `dipup`,
  `clear`, `stretch`), `ret`, `site` (first exe address: `ret` or up the stack), `stack`, `quad` (the owning quad's
  `order`, or null), `tex` (stage-0 texture pointer), `ps` (pixel shader pointer, 0 for fixed function), `fvf`,
  `blend` (`ALPHABLENDENABLE`, `SRCBLEND`, `DESTBLEND`, `BLENDOP` as D3D9 values), `prim`, `count`; `UP` draws add
  `stride` and `v`: up to six vertices, each position (3 floats, or 4 with `rhw`), diffuse word, first UV.
- `dl_draw` also carries the device state that changes what a draw shows beyond its vertices: `stages`, one object per
  active texture stage from stage 0 up to the first whose `COLOROP` is 1 `DISABLE` (logo-fix-10), each `ops` (`COLOROP`,
  `COLORARG1`, `COLORARG2`, `ALPHAOP`, `ALPHAARG1`, `ALPHAARG2`, `TEXCOORDINDEX`, `COLORARG0`, `ALPHAARG0`, `RESULTARG` as
  D3D9 values), `tex` (that stage's texture pointer) and `filter` (sampler `MAGFILTER`, `MINFILTER`, `MIPFILTER`:
  0 none, 1 point, 2 linear; mask-fix-13); traces from ef-4 to logo-fix-9 carry `stage0`, `stage1`, `tex1`
  and `stage2_colorop` instead;
  `tfactor` (`D3DRS_TEXTUREFACTOR`, ARGB word) and `xform`, the id of the world, view and projection transforms it draws with.
- `dl_transform`: `frame`, `xform`, `world`, `view`, `proj` (16 floats each, row-major `D3DMATRIX`). Logged when a draw's
  transforms differ from the last record's, before that draw; ids count up from 1 per run.
  `drawlist-diff` projects an `XYZ` draw's vertices through them (row vector x world x view x proj, divide by w,
  viewport 1280x720) and takes stage 0's factor as its colour (ef-5). Checked on ef-4 run 1: 250_a at its first tag
  projects to -640,-2520,1920,1320, tall-pc-2's hand placement (page -400,-1500 at x1.6, y x1.6-120); the title
  pictures (world 0.8 on a 1024x576 view) land on their raw vertices.
- `dl_draw` also carries `window` (pointer) and `class` (null outside any window callback). A `clear` adds `rects`
  (the count), `rect` (`[[x1,y1,x2,y2],...]`, or null for the whole viewport), `flags`, `color` (ARGB word), `z`,
  `stencil`. A `stretch` adds `src` and `dst` and `filter`.
- `dl_draw` also carries `rt`, render target 0 at the draw (main-7): `surf` (surface pointer), `tex` (the texture it
  is a level of, 0 for the back buffer or a plain surface), `w`, `h`, `format` (D3DFORMAT). `stretch`'s `src` and `dst`
  are the same objects; traces before main-7 carry them as bare surface pointers.
- `dl_window`: `frame`, `window`, `class`, `group` (`[window+0x2c]`), `matrix` (16 floats), `alpha`; `Sprite3D` adds
  `node`, `picture`, `color`, `rect`, `mask`. Logged when any of these change for that window.
- `dl_texture`: `frame`, `tex`, `w`, `h`, `levels`, `usage`, `format`, `pool`, `hr`, `ret`, `stack`.
- `dl_quad`: `frame`, `order`, `dest` and `src` (four floats each, as `0x515720` gets them), `texture`, `flags`
  (low nibble = edge mode), `fill`, `fill_2`, `edge` (ARGB words).

Pointers identify a texture within one run only; `dl_picture` and `dl_glyph` give the stable names (above).
- `dl_picture`: `frame`, `name` (the loader's UTF-16 name), `record`, `tex`. The latest one for a `tex` names it.
- `dl_glyph`: `frame`, `texture` (the `TextTex` object a glyph quad draws), `code_point`, `size`, `font`, `flags`.
- `dl_movie`: `frame`, `player`, `file` (the player's UTF-16 path), `decoded` (`[player+0x398]`), `shown_ns` (the
  timestamp of the frame the planes hold, null before the first upload). Logged just before the `MOVIE3D` draw it names.
- `dl_movie_upload`: `frame`, `player`, `decoded` (the count after it), `ns` (the frame's timestamp).

## How frames align

The PC presents faster than 30 fps under Wine (about 160 fps during the movie, about 51 with text on screen). A diff
compares each marie frame with the PC frame whose `ms` is the latest at or before it. Engine ms, not frame number, is
the key: frame counts differ by machine.

## Diff units

- Position: screen pixels at the PC's 1280x720 back buffer; marie scales to it before comparing. Tolerance is a diff
  option, default 0.
- Colour and alpha: 1/255 steps of the ARGB words.
- Order: the sequence of quads in a frame, compared as a list; an insertion or a swap is one finding.
- Blend: the four blend states, compared exactly, but for one pair: the PC's screen (`INVDESTCOLOR`, `ONE`) is marie's
  (`ONE`, `INVSRCCOLOR`), the same colour for the same premultiplied source; every PC draw with it premultiplies in
  texture stage 1 (logo-fix-24: 2,867 draws in two traces, the title's focus glow).
- Hidden quads: a quad that a later quad in the same frame covers whole, where that later quad is opaque (a clear,
  blending off, or an untextured fill at alpha 255), cannot show and is dropped on both sides before pairing. A
  textured quad never hides: its texels may be transparent. On mask-fix-6 diff-2 this removed 13 PC quads and 8 spans
  (title pictures under the PC's black fill at 7,044 ms; the window plate under a full-screen fill at 11,553 and 56,253).

## What marie writes (part 3)

`marie --drawlist <file> --at-ms <ms,...|from..to[:step]> <data4.dat> <out dir> <frames>` writes `dl_quad` and
`dl_frame` records from `gfx::DrawList` (`trace::drawlist`, linked by the desktop and vita-app alike).

- The list at engine time `t` is the scene of the last frame at or before `t` (`engine::frame_at`), drawn at `t`
  itself, so a tween's value is exact between frames. The text that frame drew lies over it unchanged: the reveal is
  frame-quantised.
- Loads finish on the frame that asks for them, so a time gives the same list on every run (two prologue runs over
  `0..60000:100`: byte-identical files).
- `dl_quad`: `frame`, `order` (across passes), `target` (`display` or `capture:<slot>`), `dest` (left, top, right,
  bottom in the PC's 1280x720 pixels: display x and y-2 times 4/3; mirrored layers keep right < left), `src` (UV),
  `texture`, `fill` (the colour factor as an ARGB word), `blend` (D3D9 `ALPHABLENDENABLE`, `SRCBLEND`, `DESTBLEND`,
  `BLENDOP`), `program`, `corners` (the texture's top-left, bottom-left, top-right and bottom-right corners on screen,
  same pixels). A DZI tile also carries `picture`: `texels` (the picture texels it shows, left, top, right, bottom),
  `size` (the picture's width and height), `pitch` (the tile grid's cell side in texels) and `empty` (the grid's cells,
  row-major, that are fully transparent in the source, which marie draws no tile for). `drawlist-diff` joins a
  picture's tiles into the PC's one quad and reports any other cell marie leaves undrawn. The mask capture's
  `ReplaceAlpha` has no D3D9 blend-state form; it is written `[1,1,2,1]`.
- `dl_clear`: `frame`, `target`, `color` (ARGB word), `rect` (always null: a pass clears its whole target). One per
  pass, before the pass's quads; it takes no `order`.
- `dl_frame`: `frame` (marie's 30 fps frame), `ms` (the requested time, with up to three decimals: `--at-ms` takes
  `7533.333`, frame 226's own time, so a record lands on the frame it names), `quads`, `passes`. No `draws`, `in_quad` or
  `sites`: marie has no call sites.
- Texture names: `dzi:<file>#<level>/<tile>` (the tile name from the DZI), `png:<file>`, `movie:<file>@<movie frame>`,
  `mask:<file>`, `glyph:<code point>`, `fill` (the white texture fills tint), `capture:<slot>`. Part 2 names the
  PC's textures the same way.
- Each glyph is written as its edge copies then its fill, one quad each; the PC batches them into one draw.
  The PC's `dl_quad.dest` is the glyph rect before `0x513c20` moves the fill one unit right and down; marie's
  fill quad is already moved, so `drawlist-diff` moves it back one 1280x720 pixel before comparing (text-offset: the
  +1 px on every glyph, 3,247 spans, was this; 0 after).

## Comparing a label, start to finish

This compares what marie draws with what the PC draws over one script label. It needs a PC trace with the draw list,
marie's draw list at the PC's own frame times, and `tools drawlist-diff`. Build first:
`cargo build --release -p platform-desktop -p tools` (binaries `target/release/marie` and `target/release/tools`).

### 1. The PC trace

When a trace with the draw list already covers the label, reuse it: draw-list traces are 0.2-0.6 GB and take a Wine
run to make. When none does, record one with `recorder/run-reference.sh <seconds>` under Wine:

- `MARIE_RECORDER_WINE=1`, `MARIE_RECORDER_DRAWLIST=1`, `MARIE_RECORDER_LABEL=<label>` (the label plays where the
  title starts the story), `MARIE_RECORDER_CLOCK_SCALE=4` (the game clock runs 4x, so a 800 s scene records in 200 s).
- `MARIE_RECORDER_SAVES=<name>` on a fresh save tree (`MARIE_RECORDER_G_PRO=1` to skip the first-boot prologue), and
  `MARIE_RECORDER_INPUT_PLAN=<plan>` for the clicks and keys that move the pages (format in
  `recorder/proxy/src/input.rs`; choice-4/plan.txt is a worked example).
- The script's header lists every variable. The trace lands as `run-<n>-trace.jsonl` in `$MARIE_EVIDENCE`. Keep the
  save tree's `global.dat`: marie needs the same global flags.

### 2. Marie's inputs

Marie must see the same clicks at the same story points. Turn the trace's `input` events into a `marie --inputs` file
(one `<frame> <word>` line each: `confirm`, `forward`, `back`, `tap x y`, `hover x y`). choice-4/scripts/pc-inputs.py
does it: each input's ms is the last `dl_frame` before it, counted from the PC's first `MALIE_LABLE` call to marie's
frame of that call (run marie once without inputs and read its trace for that frame).

### 3. A first marie run over the span

    marie --pc <game dir> [--global <global.dat>] --label <label> --play --inputs <inputs> \
      --drawlist first.jsonl --at-ms <from>..<to>:100 <game dir>/data4.dat first <frames>

Run it with the game folder as the working directory. `--play` makes marie wait for the inputs at each page, as the
PC does. `<frames>` must reach the span's end at 30 fps. Marie runs every frame from the label's start even when
only a late span is recorded, so a span deep into a label costs the whole run up to it (step 7).

### 4. The PC's times

    tools drawlist-diff --times --trace first/trace.jsonl <pc trace> first.jsonl > times-1.txt

This prints one `--at-ms` entry per PC frame, aligned on the script calls both runs made: the frame's time, its two
tween passes before (the message window draws two passes late), its glyph reveal time and, where needed, its picture
time, each with the times 1 ms before and after. Keep only the span you want: the entries are in time order, so cut
the comma list by its leading ms.

### 5. Marie at the PC's times, to the fixpoint

Run step 3 again with `--at-ms-file times-1.txt` in place of `--at-ms`, writing `second.jsonl`, then step 4 on it
(`times-2.txt`). When `times-2.txt` equals `times-1.txt` the times are a fixpoint: marie's records sit at the PC's own
frame times. Otherwise run again on `times-2.txt`. Entries past marie's last frame drop out of the second list; when the rest are equal, the times are already a fixpoint (drawlist-pilot: 1,065 of 1,092 equal, the 27 others after the choice). A run whose anchors moved (a different marie build) needs one more
round; never feed a run's own output file back as its input in the same command.

### 6. The diff

    tools drawlist-diff --all --trace second/trace.jsonl <pc trace> second.jsonl > diff.txt

Exit 1 means differences were found. The header gives the frames compared, the anchors (shared script calls, as
`label@PC ms/marie ms`) and the time gap to marie's record (0 at the fixpoint; a large max means a record is missing).
The anchors are script calls, dialog calls, sweep starts, window fades and the `<ef>`, `<layer>` and `<shake>` tags; a
tag pairs by all its attributes, so the PC's `<layer>` tags a `<char>` or `<cg>` makes pair with nothing. Each tag's tween
keeps its time since its own tag: the PC's decode hold on a `<layer>` (151 ms in re_9_9_f) and its late end of a `<wait>`
(4 ms before r_6_6_i's `<shake>`) are machine time, not behaviour (layer-camera-11).
The title's open is the same: the PC's two `main@title` calls of one step fall 3 ms apart and its center1 sweep starts
at the second (`mask_tick` `start`), where marie's are both at 0, so marie's sweep reads 1-2 of 510 ahead on all 62
frames and the PC's last sweep frame (1,008 ms) falls after marie's end; marie's records between two of its 30 fps
frames keep the earlier frame's script state, so the record at 7,023.7 ms shows the title before `showTitle`
(7,016.7), which marie's next frame (7,033.3) draws (moving-12 r71, one fresh clock-1 PC run).
Sweep starts and window fades pair by time, not by name: each PC one takes marie's of its kind between the same two
call anchors, the one nearest the time the anchor before gives it, in order. The PC logs a 0 ms `<cg>`'s sweep before
the calls of its frame timed after the tick, marie after them, and the name match paired the masked change after it
with marie's 0 ms sweep (layer-camera-21: r_6_6_i 53,800-54,600 ms 92 -> 4 spans, 148,150-148,900 ms 131 -> 1).
A `<layer>` tag with a `time` is a tween on the reveal clock `now`: the PC starts it at the `now` of the last frame
presented before the tag (8 of 8 `<layerwait>`s after one wait from it), so the diff times the tag there, on the median
`clock - now` plus the pass lag. A frame the PC presents inside a `<layer src>` load latches `now` 16-18 ms after its
`clock`; the tag's `clock` would put marie's tween that far ahead (re_9_9_f's 150 ms turn: 28 corner spans, layer-camera-12).
A `<cg>` with no mask is the same `EFFECT_overlap` (layer-camera-13, r_6_6_i at 111,633 ms): its create clears the
capture (`0x50fa94`, called from `0x546acf`) and paints the old screen into it with the ordinary draws up to the next
frame clear; then each frame draws the new scene and the capture over it through the sprite path (`0x510352`, class
`EFFECT_overlap`, the alpha in `TFACTOR`). The diff leaves the capture's draws out and types that quad a transition, as
marie's `capture:0`; marie traces this change's sweep start too, and the PC logs `mask_tick` for it. Its alpha is
`floor(255 x (1 - (clock - start) / time))` on the mask's `clock`, 119 of 119 frames (`overlap-clock.py`).
Every sweep, masked or not, reads that clock: `mask_tick`'s progress is `(clock - start) / time` in 1,232 of 1,232
ticks of r_6_6_i's 14 timed sweeps (layer-camera-14, `mask-clock.py`). The start is the clock when the effect's task is
added (`0x621cb0` stores `0x6492d0` at `task[+0x10]`; a new task through `0x620c40` the same), so a sweep's first tick
reads progress 0 and its first frame draws the capture at 0xff, every effect class alike. Marie's screen sweeps start on
their frame and draw 0xff there too: sample marie on its own frame times (`frame_time`), as a grid such as
`20600..21400:33` lands 0.7 ms short of each frame and shows the frame before, 32 ms on (leftovers-16 i2: backlog
close 0xff at 20666.666 ms, the 0xe3 leftovers-15 read was the 20699 sample). The clock is not the frame's tween pass (frame
6252: 16 ms before it), so the diff compares a frame's transition quads with marie's record at that clock's time, and
`--times` names it. At the fixpoint marie's unmasked fade matches in 119 of 119 frames, once it truncates its alpha to
the PC's byte as crossfades do (`effect-alpha.py`).
A masked change's two `EFFECT_overlap` draws take `1 - mask` in texture stage 0 and add (`ADD`) or subtract (`SUBTRACT`)
`TFACTOR` in stage 1: the diff reads that signed byte and the stage 0 texture's mask file, and marie's sweep from its
`mask_weight` and `mask` programs and the mask its capture pass last drew; both compare (layer-camera-16, r_6_6_i at
102,200 ms, mask4: 146 of 146 ticked frames equal). Every `--at-ms` time inside the frame that takes a capture carries that
frame's capture pass: marie's scene draws it only at the frame's own time, which an off-grid time never equals, so the
diff named the slot's earlier mask (layer-camera-19, r_6_6_i at 126,066 ms: mask7 vs center1 on 2 x 197 frames -> 0). When
the requested times hold no frame of a change's capture at all, the mask is `unknown`: with `--trace`, a mask whose
capture pass is older than a later `sweep` event before the draw belongs to an earlier change (layer-camera-22, r_6_6_i
at 126,066 ms under times from 126,302: `rotate2 vs center1` on 2 x 175 frames -> `unknown vs center1`; with the times
from 126,000, which hold the capture frame, 126,000-126,700 has 0 spans). The PC can draw a change for frames before its first `mask_tick`, at
sweep 255: those frames load the new picture, and the diff never pairs them (layer-camera-17).
A `<cg>` that hides the window starts its change 305 to 318 ms after the hide's base on the PC (7 changes of r_6_6_i and
re_9_9_f, mean 311.4): 5 to 18 ms after the 300 ms hide ends. Marie starts it one 30 fps frame after the end, 333.3 ms in
all 7: mean error +21.9 ms (+15.3 to +28.3). Starting at the end itself was -11.4 (-18 to -5), so the frame-after rule
doubled the error at 30 fps (layer-camera-18, `hide-start.py`). Marie now starts it one PC step, 16.7 ms, after the
hide's end, off its own frame grid: the sweep reads its own clock, so marie's first frame after it shows what the PC's
would. Error over the 7: mean +5.2 ms, mean |error| 6.0, -1.3 to +11.7 (layer-camera-20, `hide-start-4.txt`).
A `<cg>` hides the window when its `msg-hide` is `true` (any case) or absent and the window is shown or showing. Its
reader `0x64e5d0` takes any other value as false, and `0x661df0` returns at once when `[0x8912fc]` already holds the state
asked for, which a hide stores as it starts. 34 of 34 `<cg>`s over the 4 PC traces hide exactly by this rule
(layer-camera-20, `cg-hide.py`). Marie hid unless the value was `0`, so the script's 70 `msg-hide='false'` (one `flase`)
hid the window: r_6_6_i's 54,200 and 148,233 ms changes. r_6_6_i's 88,233 ms change hides nothing on either side: a
`<msgframe visibility=false>` hid the window just before it, and its blocking return holds the `<cg>` to the frame after
the fade's end. The PC starts that change 308 ms after the msgframe's hide, marie 300.
Then two lists, each line `marie ms first..last xN: [label] finding`:

- "difference spans": ordinary differences. `only in marie` or `only on the PC` is a quad on one side; `fill A vs PC B:
  a+n` an ARGB difference (marie minus PC); `dest` a position; `movie frame marie minus PC +n` a movie frame offset.
  Glyph lines name the glyph's place on its page.
- "within the PC clock's 1 ms": a value marie had 1 ms before or after. The PC's clock reads whole ms, so these are
  read as timing, not error, but they still count.
- "within the PC camera's window": a camera-drawn quad's position (marie's scene pictures, movies and transitions)
  that marie had at one whole ms between the PC's previous Present and the frame's tween pass, where that one ms puts
  every camera-drawn quad of the frame on the PC's. The PC reads its camera's clock somewhere in that window, not at the
  pass (layer-camera-9: 0-5 ms behind on all 161 frames of r_6_6_i's turn, zoom and turn agreeing to 0.00 ms). Only
  frames whose pictures moved since the PC's frame before are weighed, and `--times` names those ms. They still count.

Read it from the top: the first line of a cause usually explains the ones after. Split by `[label]`: lines under
`main` and `main@title` are boot and title, not the label. Check each line against "Known differences from the PC"
below before calling it a marie bug.

### 7. Known limits

- The span costs the whole label up to it: marie runs every frame from the label's start (drawlist-pilot: 23,720
  frames to r_1_1_b's first choice in 225-234 s, about 101 frames a second), and a run is capped at 270 s, so one
  label of about 13 minutes of engine time is the most one run reaches.
- Character pictures: marie's base and expression tiles do not merge into one rect yet (choice-7), so each tile is a
  line, and the window frame that pairs against a tile shows as `only in marie`.
- Starting from a save (`--load`) instead of the label gives a different first anchor: the diff refuses it, and
  `--partial` compares it anyway at the risk of pairing calls with the wrong scene.
- A PC trace's frame times come from Wine; a Wine stall puts frames between two 60 Hz steps a real PC never draws
  (logo-fix-14).
- cut01's slide (prologue, 47.7 s) runs on a clock the recorder does not log; its two 1-2 ms lines stay.

## Known differences from the PC

Lines the diff prints that are true differences, kept in the diff on purpose:

- A page's last glyph held one step short (window-fade-20, prologue glyph 137 edge and fill a+1 at 17,109.666): the PC
  draws the page's last record (`dl_quad` order 306, a 4x4 px quad) at 0xfe on frames 837-843, at text_fade progress
  1, and 0xff from frame 844; marie draws 0xff. The frames sit in a load stall (835-838 take 70-145 ms each), and
  timing frames with no tween pass at their clock plus the pass lag is what brings frame 837 before the next anchor.
  An f32 emulation of `scene::text::reveal_alpha`'s end clamp never leaves the last record below 1.0 at progress 1,
  so the PC's cause is still open (its alpha path `0x62e2cd`-`0x62e35e`).

### 8. What a page record holds and does not (moving-9, moving-10)

A `page` record (recorder `drawlist/page.rs`, ours `tools page-fold`) holds per picture its file, box, vertex alpha,
texture factor and blend, and per page the glyph count, box and an order-sensitive hash of the glyph rects. Not held:

- Tint: the picture's vertex RGB. Both sides read the ARGB and keep only its alpha; a tinted or darkened picture at the
  right alpha passes. Only `drawlist-diff` over a full draw list sees it.
- Texture part: the UVs. A crop or a scroll inside a picture at a fixed box passes; `drawlist-diff`'s `corners` hold it.
- Flips and turns: the box is the corners' bounding box, so a mirrored or 180-degree turned picture passes the page.
- Sampling and level: point or linear, the mip level. No tool compares it; row 74 measured it by hand.
- Filter and mask sweep: a picture's `@` filter and a masked change's sweep byte. Only `drawlist-diff`.
- Glyph face and size: only the box and rect hash, so a face swapped at equal metrics passes.
- Glyph fill, edge colour and edge width, glyph alpha: no record holds them. A text colour or a half-faded page passes.
- Clear colour: the PC's `Clear` is not in the record; ours counts clear quads in `left_out` only.
- Order across kinds: glyphs are counted apart from the picture list, so a picture drawn over the text passes.

Added since (moving-9, moving-10; `tools page-diff` judges each where both sides hold it, older records still read):
the vertex RGB (field 10), glyph fill and edge counts, the clear; and from moving-10 per picture the texture part in
the picture's texels to 1/256 (field 11; ours only where its list names the picture grid, a DZI picture), the turn
(field 12: 4 a quarter turn, +2 screen `x` against the texture, +1 `y`), stage 0's mag, min and mip filter (field 13,
the PC only: ours' sampling is the backend's, not in the list) and the blend op, alpha test, colour write, alpha
reference and function (field 14; ours 0, 15, 0 and `ALWAYS` by construction); per page `glyph_lines` (per line, a new one at a glyph wholly above or below the
line so far: its rects' hash, box and count) and `captures` (per render-target texture drawn into, in first-draw
order: draw count and box; the PC's draws there no longer count as page pictures). Draw counts differ by unit (ours
tiles), so only the targets and boxes compare. Still not held: the scissor, the glyph face, the order across kinds.
