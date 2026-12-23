# Inline images in message text (`06 n`)

Static read of the PC exe (evidence/files-8/exe.dis) and a count over data4 (`tools text-codes`, evidence text-forms-3
`text-codes.txt`). One PC run (text-forms-3 run1, Wine, clock 1, label `re_13_13_e`, New Game's click) checks the draw; its
numbers are in evidence text-forms-3 `image-quads.txt`.

## Count

- 853 runs in 18 messages, 5 labels. The soonest is `re_13_13_e`, its message 0 (message 35979).
- 12 distinct pictures, n = 10 to 21. Each is `data/screen/char/NN.png`, an 18x18 PNG of 632 to 912 bytes, 9,385 bytes
  in all.

## What the PC does

- **Load.** `0x62bbc0` runs once: for n = 0 to 99 it formats `char\%02d.png` (`0x766d24`), resolves it as a screen
  path (`0x61e970`), appends `@font` and loads the picture (`0x5345c0`) into `0x88c060[n]`. For a picture that loads, it
  reads the picture's pixel size (`0x5344b0`) and stores width and height at `0x891f78[n]` (`0x670ff0`).
- **`@font`** (`0x50ad64` -> `0x50b2d0`) rewrites the picture as a glyph: every texel white, its alpha the source's green
  channel. The files are white marks on opaque black: the black goes clear, the mark's grey edge is its coverage.
- **Token.** The lexer (`0x671dff`) makes `06 n` one token of kind 3, text `06 n`, two units. It is never a word
  character, so a run of images may break between any two of them. Its first unit (6) is in neither kinsoku list, so
  the walk-back treats it as an ordinary token.
- **Measure.** `0x671d30` measures a token whose first unit is 6 as the stored picture size: its advance is the
  picture's width and its height the picture's height, whatever the text size. Every other token goes to the font's
  measure (`0x50d780`).
- **Record.** The second layout loop (`0x6726cd`) stores code 6 at `+0x0` and `n` at `+0x2` (`0x8928a2`). Its ink box is
  `SetRect(0, -A, w, h - A)` (`0x6726fc`, user32 `SetRect` through `0x718334`) with A the layout ascent `[0x892810]`,
  so the picture's top sits on the pen box's top, the line's ascent above the baseline. Then the ink box is offset by
  the pen place as a glyph's is (`0x6727dd`).
- **Texture.** When a page's textures are made (`0x62dedd`), a record whose code is 6 takes picture `n % 100`
  (`0x88c060[n % 100]`, falling back to picture 0) in place of a glyph texture; other records get a glyph texture
  (`0x533c00`).

## What the PC draws (run1)

- At start the trace loads `char\01.png@font` onward, before any page (`dl_picture`, frame 0).
- On the page, each image is one `RICHTEXT3D` draw, as a glyph is: a `dl_quad` with `dest` 18x18 and `src` 18x18 under
  the text's world scale 0.75, fill `0xffffffff`, edge `0xff000000`. The draw holds 18 triangles, the edge copies and
  the fill, offset as a glyph's are (the first copy at +0.25, -0.75). The texture is 32x32, sampled linear (`filter`
  2, 2, 2) from texel 0.5 to 18.5.
- The vertex alpha ramps up over frames (0x19, 0x99, 0xb7 to 0xff), as a glyph's reveal does.
- 14,153 image draws over 657 frames.

## Open

- The draw size: whether the 18 px picture is scaled by the display scale (0.75) as a glyph's box is.
- The italic lean of an image record (none of the 853 sits in an italic run is unchecked).
- The backlog's handling of an image record.
- Ours: built (scoreboard row 22; filled with the message colour as glyphs, counted inside italic runs). Ours against
  run1, every glyph and picture of the page: row 22's record.
