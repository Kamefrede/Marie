# Italics: the script's `07 0F`/`07 10` runs in both engines

The PC draws `07 0F`/`07 10` runs as a 15° synthetic slant. The Android engine parses the codes and ignores them: it has no italic path of its own.

Sources: a static read of `libmalie.so` (APK v1.0.6) and `malie_fabula.exe` (r18 patch, 4,203,520 bytes), and the 18+ `exec.dat` from `data4.dat`. No story text was read into this report: only counts, offsets, code points and label names.

Addresses are **ELF virtual addresses** for `libmalie.so`. Exe addresses are VAs with image base `0x400000`.

## Short answers

- **Q1, what the Android engine does: parsed and ignored.** The RichString builder skips `07 0F` and `07 10` as two bytes and changes no state. Nothing else reads them.
- **Q2, how the Android engine draws glyphs.** One FreeType face is rasterised at 28 px into a 32×32 cell of a shared glyph atlas. The atlas is keyed by the 16-bit Shift_JIS code alone. Each glyph is then drawn as an axis-aligned textured quad. The rasteriser is `TextOut` (`0xc0134`), with the box from `_getCharGlyphRect` (`0xc0444`). The PC differs: its recorder capture shows AnticCezanne Pro M at 25 ppem (see `research/english-text.md`, "Fonts").
- **Q3, how the PC draws bit `0x100`: a 15° synthetic slant of the glyph quad.** The PC never re-rasterises. It draws the upright glyph bitmap through a sheared Direct3D 9 world matrix: `x' = x + tan 15° × (bottom − y)`. `bottom` is the glyph's own ink-box bottom. The advance and layout don't change. See "How the PC draws bit `0x100`".
- **Q4, count.** The 18+ script has **622 italic runs** in 578 messages across 247 labels. Every run opens and closes inside one message, and none nests.

## Q1: What `libmalie.so` does with `07 0F` / `07 10`

**The builder ignores them.** `FUN_000ab538` turns a message into items (`research/english-text.md`, "Item builder"). At `0xab646` it tests for `0x07` and sets the read position to the code plus 2 (`0xab64e`). It then dispatches on the subcode (`0xab654`–`0xab688`):

| Subcode | Builder action |
|---|---|
| `01` | ruby, through the breaker `0xac050` |
| `02` / `03` | align set / reset |
| `04` | newline item |
| `05` | skip a `u16`-length block |
| `07` | nested breaker call, then skip a string |
| `08`, `0C`, `3C` | skip a NUL-terminated string |
| anything else, `0F` and `10` included | branch back to the loop head `0xab5cc`. The 2 bytes are consumed, and no state changes. |

**The walker ignores them too.** `FUN_000aafa2` counts pauses and voices. Its `07` dispatch (`0xaaffc`–`0xab022`) knows `01`, `02`, `06`, `07`, `09`, `0C` and `3C`. Any other subcode returns to `0xaafc8` after consuming it.

**The codes are reached.** Messages go through `_ms_message` as raw strings (`research/splice.md`), so the builder sees every byte.

**What the PC does.** The PC tokenizer `FUN_00671d70` turns `07 0F`/`07 10` into token types `0xE`/`0xF`. The breaker `FUN_00671290` then sets and clears bit `0x100` of a style word at `0x8927a0` (`0x671537`, `0x671546`). It passes that word to the token writer `FUN_006711e0`, which stores it at token offset `+0xC` (`0x892abc`). The PC data ships only two fonts, `anticcezannepro.otf` and `tsukugopro-m.otf`, and neither is an italic face. The PC synthesises the slant at draw time. "How the PC draws bit `0x100`" traces the rest.

## How the PC draws bit `0x100`

Static read of `malie_fabula.exe`.

### Short answer

The PC draws a flagged glyph as its normal upright bitmap on a **sheared quad**. The shear is a Direct3D 9 world matrix with `m21 = tan(−15°) = −0.26795`. It pivots on the bottom-left corner of the glyph's ink box. Every quad of that glyph gets it, so the outline and shadow copies slant too. Nothing else changes: same face, same bitmap, same advance, same line breaks. There is no emboldening, no second face and no `lfItalic` request.

### Path from flag to draw

| Step | Function | What happens to bit `0x100` |
|---|---|---|
| 1. Tokenize | `FUN_00671d70` | `07 0F` / `07 10` become token types `0xE` / `0xF` |
| 2. Break | `FUN_00671290` | type `0xE` ORs `0x100` into the style word `0x8927a0` (`0x671537`). Type `0xF` clears it (`0x671546`) |
| 3. Token record | `FUN_006711e0` (body text), `FUN_00671170` (ruby) | the style word goes to token `+0xC`: `0x892abc` for body tokens, `0x899ad4` for ruby tokens. Both arrays have a stride of `0x1C` |
| 4. Layout | `FUN_00672430`, called from `FUN_00670e10` | per glyph, it copies token `+0xC` as a `u16` to **glyph record `+0x2C`** (`0x67278f` load, `0x672793` store). Glyph records are `0x38` bytes |
| 5. Format | `FUN_0062dd30` ("RichString_Format") | it allocates the glyph records at RichString `+0x84` and one glyph texture per record at `+0x8C` |
| 6. Draw loop | `FUN_0062e030` (RichString draw, from the vtable at `FUN_0062e610`) | per record, it calls `FUN_0062eb80(record, glyphTexture, colour, shadowColour, mode)`. `mode` is 0 to 3 |
| 7. Glyph draw | `FUN_0062eb80` | it builds the quad rect from record `+0x14..+0x20` as floats. It passes `(short)record[+0x2C] | mode` as the flags (`0x62ec4f`) |
| 8. Sprite draw | `FUN_00515720` → `FUN_00513c20` | `FUN_00513c20` tests `flags & 0x100` at `0x513c7a`. When the bit is set, it builds the shear (next table) |

`FUN_0062eb80` is the only reader of record `+0x2C` in the exe. A scan of every word load at offset `0x2C`, and every test of `0x100`, found no other reader. The other two layout callers, `FUN_00652980` and `FUN_0065f9c0`/`FUN_0065fb10`, only measure text and draw nothing. The low nibble of the flags (`mode`, 0 to 3) selects which outline and shadow quads `FUN_00513c20` emits.

Glyph record `+0x24` holds the colour, not the flag.

### The shear, in `FUN_00513c20`

| Address | Instruction or call | Meaning |
|---|---|---|
| `0x513c78` | device vtable `+0xB4`, state `0x100` | `GetTransform(D3DTS_WORLD, &W)` keeps the current world matrix |
| `0x513c87` | load double `[0x71d430]` | `−0.2617993950843811`, which is −15° in radians (π/12 at float precision) |
| `0x513cfd`–`0x513d25` | identity matrix, then `call 0x6a3360` | `0x6a3360` is the CRT's SSE2 `tan`. The result goes to `m21` (`[EBP−0x6E4]`), so `S = [[1,0],[tan(−15°),1]]` |
| `0x513d6a`, `0x513d95` | `D3DXMatrixTranslation`, twice | `T1 = (−left, −bottom)` and `T2 = (+left, +bottom)`. `left` and `bottom` are rect fields `[0]` and `[3]` |
| `0x513daf`–`0x513dd7` | `D3DXMatrixMultiply`, three times | `M = T1 · S · T2 · W` |
| `0x513df6` | vtable `+0xB0`, state `0x100` | `SetTransform(D3DTS_WORLD, M)` |
| `0x513e20` | vtable `+0x164`, `0x142` | `SetFVF(XYZ \| DIFFUSE \| TEX1)`. The vertices are untransformed, so the world matrix applies |
| end of function | vtable `+0xB0`, state `0x100`, `W` | it restores the old world matrix after the one `DrawPrimitive` batch (`FUN_00517270`) |

Direct3D uses row vectors, so a vertex `(x, y)` maps to `x' = x + (y − bottom) × tan(−15°)`, and `y' = y`. Screen y grows downward, so the top of the glyph moves right by `0.26795 × (bottom − y)`. That is a forward lean of 15°.

Supporting evidence for the names in that table:

- `0x6a3360` is `tan`. It has the MSVC SSE2 libm entry shape (MXCSR check, `PEXTRW` exponent range test, x87 fallback `0x6b465f`). Its other callers, `FUN_00664ee0` and `FUN_00664f30`, build 2×3 skew matrices from `angle × 0.017453292` (π/180, float at `0x71a798`).
- The D3DX helpers are statically linked behind CPU-dispatch thunks (`0x40a8ae`, `0x409f17`, `0x40a43d`), and the exe holds the string `DisableD3DXPSGP`. The names come from their argument shapes: `(out, x, y, 0)`, `(out, a, b)` and `(out, NULL, m)`. The dispatch targets were not read.
- The vtable offsets are `IDirect3DDevice9` slots 44 (`SetTransform`), 45 (`GetTransform`) and 89 (`SetFVF`). The device pointer is at `0x7e58c8`.

### The pivot is each glyph's own ink-box bottom

The quad rect is record `+0x14..+0x20`. Layout fills it from `FUN_0050d8b0`, which calls DC vtable slot 6 (`+0x18`). The OTFs in `.\data\font` register with flag 0 in the font list `0x7e54f8` (`FUN_0050a280` → `FUN_0050a520`/`FUN_0050a630`). Flag 0 makes `FUN_0050d670` open them with the statically linked FreeType (`FUN_0050c7b0`, "FreeType: init" at `FUN_0050d560`). The DC is then `FT_DC` (vtable `0x71d2b4`), and slot 6 is `FUN_0050d3b0`. For horizontal text it does:

- `FT_Set_Char_Size(face, 0, size << 6, 0, 0)` (`FUN_005cca80`), `FT_Get_Char_Index` (`FUN_005c9d90`), `FT_Load_Glyph(face, index, 2)` (`FUN_005ca5b0`, no hinting).
- left `horiBearingX >> 6`, top `(−63 − horiBearingY) >> 6`, right `(bearingX + width + 63) >> 6`, bottom `(height − bearingY + 63) >> 6`, relative to the pen and baseline.

That is the same box as `_getCharGlyphRect` in `libmalie.so`. So the pivot sits at the ink bottom, rounded up to whole pixels:

- On a glyph that sits on the baseline, the pivot is the baseline, or 1 px below it for overshoot.
- On a descender (`g`, `p`, `y`), the pivot is below the baseline. The baseline part of the glyph shifts right by `0.268 × descent`, about 1–2 px.
- On a floating glyph (`'`, `"`, `-`), the pivot is the glyph's own bottom, above the baseline. It slants less than a true oblique would place it, by `0.268 × height above baseline`.

System fonts found by `EnumFontFamiliesExW` register with flag 1 and use the GDI `W_DC` (vtable `0x71d290`). There slot 6 (`FUN_0050d500`) returns `(0, 0, cx, cy)` from `GetTextExtentPoint32W`, so the pivot would be the cell bottom. The PC ships its two fonts as OTFs, so the FreeType box applies.

### What the slant does and doesn't change

- **Shear target: the quad.** The glyph texture is the upright bitmap. The slant happens on the GPU, through the texture sampler. The sampler filter for these quads was not read.
- **No clipping.** The quad itself is sheared, so the slanted glyph is never cut by a cell.
- **Advance unchanged.** Layout (`FUN_00672430`) and line breaking (`FUN_00671290`) finish before the draw, and neither reads bit `0x100` for widths. Italic words keep their upright width.
- **Ruby.** Ruby tokens carry the style word too (`FUN_00671170`, `0x899ad4`). The second layout loop copies it to `+0x2C` as well. The 18+ script has no ruby inside an italic run (Q4).

### The PC slant as a FreeType transform

| | PC | FreeType's own oblique (`FT_GlyphSlot_Oblique`) |
|---|---|---|
| Angle | 15°, `tan = 0.26795`, 16.16 value `0x4498` | about 12°, `0x366A / 65536 = 0.21255` |
| Pivot | glyph's ink-box bottom (`(height − bearingY + 63) >> 6` px below baseline) | baseline (glyph origin) |
| Applied to | quad vertices, bitmap sampled on the GPU | outline, before rasterising |
| Advance | unchanged | unchanged |

A rasteriser matches the PC's geometry with one FreeType transform per italic glyph. Let `k = 0x4498` (tan 15° in 16.16). Let `b` be the upright box bottom in pixels, `(height − bearingY + 63) >> 6`, positive below the baseline. Then:

```
FT_Matrix m = { 0x10000, 0x4498, 0, 0x10000 };   /* xx, xy, yx, yy */
FT_Vector d = { FT_MulFix(0x4498, b * 64), 0 };  /* 26.6 */
FT_Set_Transform(face, &m, &d);
```

In FreeType's y-up space, `x' = x + k·y + k·b`. That equals the PC's `x + tan 15° × (bottom − y_screen)`. Read `b` from an upright load first, because FreeType doesn't transform `slot->metrics`. `b` can be negative on floating glyphs, which shifts them left, as the PC does. The outline is sharper than the PC's sampled bitmap. Only that sampling differs.

**Cell width.** Slanted this way at 28 px, unhinted (FreeType 2.13), none of the 95 italic characters overflows the engine's 32 px glyph cell in either font. The widest are U+2015 at 29 px, then `W` at 28 px and `M` at 27 px in TsukuGoPro. In AnticCezannePro they are U+2015 at 29 px, then `W` and `%` at 26 px. The tallest box is `Q`, at 28 px. A slant moves a glyph's right edge, but the cell holds the bitmap from its own left edge, so only the width counts.

A bundled italic face is the alternative to a synthetic slant. The PC data ships no italic face. The previous Vita port replaced its slant with Literata Italic, a port choice rather than engine behaviour.

## Q2: How the Android engine draws glyphs

### Font

- `initFont` (`0xbff98`) opens one face, `.\data\font\TsukuGoPro-M.otf`, at 28 px (`research/english-text.md`, Q2). The face pointer sits at `0x6ebad0`, and the font mutex at `0x6ebad8`. The mutex is a bionic `pthread_mutex_t`, set up by `ms_InitializeCriticalSection`.
- `CreateFontIndirect` keeps only the height. Face names, weight and `lfItalic` are not read. The engine has no italic flag anywhere in its font path.

### Glyph atlas

- **`Texture_CreateFromCode`** (`0xb1e0c`) looks a code up in a `std::map<uint16_t,int>` from code to cell. A miss takes a free cell out of 1,024 (`0x400`), or evicts the oldest code through an LRU vector. Each cell is 32×32 in one shared texture. The key is the Shift_JIS code alone, so **an italic glyph needs a code of its own** to get a separate cell.
- **`makeFont_GLES`** (`0xb181c`) fills a cell. It renders through the emulated GDI: a compatible DC, a 32×32 32-bit bitmap, `CreateFontIndirect` with height −28, then `TextOut`. It uploads the bitmap with `glTexSubImage2D`, then sets the cell's width and height from `_getCharGlyphRect`.
- **`TextOut`** (`0xc0134`) is the rasteriser. Per character it runs `convSJIS2UCS2`, `FT_Get_Char_Index`, `FT_Load_Glyph(face, index, 2)` (no hinting) and `FT_Render_Glyph`. It copies the 8-bit coverage into the bitmap as `alpha << 24 | 0xFFFFFF`, at the pen position. It ignores `bitmap_left`/`bitmap_top` and doesn't clip to the bitmap. Its only caller is `makeFont_GLES`.
- **`_getCharGlyphRect`** (`0xc0444`) loads the same glyph and returns its box from `slot->metrics`: left `horiBearingX >> 6`, top `(-63 - horiBearingY) >> 6`, right `(bearingX + width + 63) >> 6`, bottom `(height - bearingY + 63) >> 6`. The builder calls it per item (`0xab7de` and four more sites) and stores the box at item offset `+0x1C`.

### Layout and draw

- **Layout** `FUN_000aa908` writes one 0x34-byte glyph record per item. A record holds the code (`+0x00`), the screen box (`+0x04`–`+0x10`), the pen position with the glyph box applied (`+0x14`–`+0x20`), the colour (`+0x24`) and the font scale as a float (`+0x30`).
- **`drawRichString2`** (`0xbb250`) draws each record as two axis-aligned quads, a shadow and then the fill, from the atlas cell's source rect (`TextTexRes2_getSrcRect`). All quads go into one vertex buffer and one `draw3D_GLES(4, …)` call. The fill colour is `alpha << 24 | colour & 0xFFFFFF`, so the top byte of `+0x24` is never used.

### What FreeType already offers

`FT_Set_Transform` (`0x23652e`), `FT_Outline_Transform` (`0x2375ba`) and `FT_Outline_Embolden` (`0x237fb8`) are exported, but no engine code calls them. `FT_Load_Glyph` applies a face's transform itself (`FT_Outline_Transform` call at `0x23986c`). A shear set before a glyph load and cleared after it therefore slants that glyph only. FreeType transforms the outline and the advance, but not `slot->metrics`. An x-shear leaves the advance unchanged, so italic text keeps the upright width.

## Q4: Italic runs in the 18+ script

Counted on the PC `exec.dat` in the r18 `data4.dat` (36,526 messages):

| Measure | Value |
|---|---|
| `07 0F` / `07 10` | 622 / 622, balanced in every message, never nested |
| Messages with a run | 578 |
| Labels with a run | 247. `r_1_1_j` has a run in its first message (msg 1466) |
| Run length, visible units, min / p50 / p90 / max | 1 / 5 / 32 / 172 |
| Characters inside runs | 6,268 ASCII non-space, 841 spaces, 1 U+2014 |
| Distinct characters inside runs | 53 ASCII plus U+2014 |
| Runs that start a message | 15 |
| Runs holding a line break (`0A`, `07 04`), pause (`07 06`), voice (`07 08`/`07 09`), ruby (`07 01`) or inline image (`06 n`) | 0 |

`research/english-text.md` reports 97 more pairs in the five extras and 26 in `re_13_2`. They were not recounted here.

## Not verified

- The PC was read statically, never run. No PC screenshot confirms the 15° lean.
- The D3DX helper names (`Translation`, `Multiply`, `Inverse`) come from argument shapes. The dispatch targets behind `0x40a8ae`, `0x409f17` and `0x40a43d` were not followed.
- `0x6a3360` is `tan` by its shape and its skew-matrix callers, not by a symbol.
- The PC projection was not read. A y-down screen space is inferred from upright glyphs drawn with texture top at rect top. A y-up projection would flip the lean.
- The texture sampler filter for glyph quads.
- Which font name the English build's config picks. Both shipped fonts are OTFs on the FreeType path, but a same-named system font was not ruled out.
