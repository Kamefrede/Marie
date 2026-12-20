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

Not yet named: the file, DZI level and tile of a picture texture. Next hook: the picture loader under `0x5352ad`
(its file name argument), keyed by the texture pointer the pair's MANAGED half returns.

## The record

One JSON object per line. Both sides write the same fields; the recorder's trace adds `seq` and `t_us`.

- `dl_frame`: `frame` (Present count), `ms` (engine clock at Present), `quads`, `draws` per call kind, `in_quad`
  (draws attributed to a hooked quad), `sites` (other draws per return address). Written after the frame's draws.
- `dl_draw`: `frame`, `order` (draw order in the frame, shared with quads), `call` (`dp`, `dip`, `dpup`, `dipup`,
  `clear`, `stretch`), `ret`, `site` (first exe address: `ret` or up the stack), `stack`, `quad` (the owning quad's
  `order`, or null), `tex` (stage-0 texture pointer), `ps` (pixel shader pointer, 0 for fixed function), `fvf`,
  `blend` (`ALPHABLENDENABLE`, `SRCBLEND`, `DESTBLEND`, `BLENDOP` as D3D9 values), `prim`, `count`; `UP` draws add
  `stride` and `v`: up to six vertices, each position (3 floats, or 4 with `rhw`), diffuse word, first UV.
- `dl_draw` also carries `window` (pointer) and `class` (null outside any window callback).
- `dl_window`: `frame`, `window`, `class`, `group` (`[window+0x2c]`), `matrix` (16 floats), `alpha`; `Sprite3D` adds
  `node`, `picture`, `color`, `rect`, `mask`. Logged when any of these change for that window.
- `dl_texture`: `frame`, `tex`, `w`, `h`, `levels`, `usage`, `format`, `pool`, `hr`, `ret`, `stack`.
- `dl_quad`: `frame`, `order`, `dest` and `src` (four floats each, as `0x515720` gets them), `texture`, `flags`
  (low nibble = edge mode), `fill`, `fill_2`, `edge` (ARGB words).

Pointers identify a texture within one run only. Part 2 replaces them with a stable name: the file, the mip level and
the tile a texture was created from (hooks on texture creation map pointer to name). Until then the diff compares
geometry, colour and order, and treats textures as opaque per run.

## How frames align

The PC presents faster than 30 fps under Wine (about 160 fps during the movie, about 51 with text on screen). A diff
compares each marie frame with the PC frame whose `ms` is the latest at or before it. Engine ms, not frame number, is
the key: frame counts differ by machine.

## Diff units

- Position: screen pixels at the PC's 1280x720 back buffer; marie scales to it before comparing. Tolerance is a diff
  option, default 0.
- Colour and alpha: 1/255 steps of the ARGB words.
- Order: the sequence of quads in a frame, compared as a list; an insertion or a swap is one finding.
- Blend: the four blend states, compared exactly.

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
  `BLENDOP`), `program`. The mask capture's `ReplaceAlpha` has no D3D9 blend-state form; it is written `[1,1,2,1]`.
- `dl_frame`: `frame` (marie's 30 fps frame), `ms` (the requested time), `quads`, `passes`. No `draws`, `in_quad` or
  `sites`: marie has no call sites.
- Texture names: `dzi:<file>#<level>/<tile>` (the tile name from the DZI), `png:<file>`, `movie:<file>@<movie frame>`,
  `mask:<file>`, `glyph:<code point>`, `fill` (the white texture fills tint), `capture:<slot>`. Part 2 names the
  PC's textures the same way.
- Each glyph is written as its edge copies then its fill, one quad each; the PC batches them into one draw.
