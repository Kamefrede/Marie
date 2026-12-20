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
- Every other draw leaves the exe through one of a few wrappers. Return address, then the caller above it:

| Return address | Call | Caller | Path (named so far) |
|---|---|---|---|
| `0x517106` | Clear | `0x62bb4d` | frame clear, once per Present |
| `0x50fa94` | Clear | `0x546acf`, `0x53f049` | other clears (startup, render targets): open |
| `0x510352` | DrawPrimitiveUP | `0x62cfd1` | open: the main picture/layer path |
| `0x5101d2` | DrawPrimitiveUP | `0x62cb28` | open |
| `0x513315`, `0x513622` | DrawPrimitiveUP | `0x54696b` | open |
| `0x508c9d` | DrawPrimitive | `0x5774d0` | open: fires every frame during the movie |

Naming the open paths (movie, mask transition, picture layers, SVG) is the next slice: read each caller statically,
then hook the wrapper that owns its quad, as `0x515720` owns the glyph's.

## The record

One JSON object per line. Both sides write the same fields; the recorder's trace adds `seq` and `t_us`.

- `dl_frame`: `frame` (Present count), `ms` (engine clock at Present), `quads`, `draws` per call kind, `in_quad`
  (draws attributed to a hooked quad), `sites` (other draws per return address). Written after the frame's draws.
- `dl_draw`: `frame`, `order` (draw order in the frame, shared with quads), `call` (`dp`, `dip`, `dpup`, `dipup`,
  `clear`, `stretch`), `ret`, `site` (first exe address: `ret` or up the stack), `stack`, `quad` (the owning quad's
  `order`, or null), `tex` (stage-0 texture pointer), `ps` (pixel shader pointer, 0 for fixed function), `fvf`,
  `blend` (`ALPHABLENDENABLE`, `SRCBLEND`, `DESTBLEND`, `BLENDOP` as D3D9 values), `prim`, `count`; `UP` draws add
  `stride` and `v`: up to six vertices, each position (3 floats, or 4 with `rhw`), diffuse word, first UV.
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
