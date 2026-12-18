# English text in the Malie engine: encoding, fonts and line breaking

This is a static read of the Android `libmalie.so` (APK v1.0.6), `malie_fabula.exe` (r18 patch) and the `exec.dat` string tables in `data3` and `data4`. No story text was read into this report: only code points, counts, addresses and hashes.

Addresses are **ELF virtual addresses** for `libmalie.so`. Exe addresses are VAs with image base `0x400000`.

## Short answers

- **Encoding.** The `ccc` tables are **JIS X 0213 plane 1**, not plain JIS X 0208. `jis2ucs.bin` holds 7,769 entries, including 183 accented Latin letters, en dash, curly quotes and ellipsis. `convSJIS2UCS2` decodes plane 1 with the standard Shift_JIS-2004 formula, so lead bytes `0x85`–`0x86` work. Every character in the English text maps, **except U+2014 EM DASH**: 5,157 in the 18+ script, 427 in the five extras and 230 in `re_13_2`. Encode U+2014 as `0x815C`. That is JIS `0x213D`, which the table decodes to U+2015.
- **The `ccc` tables come from the game data, but widening them is not needed.** `ms_initCType` loads them from `.\data\ccc\`. The APK and PC copies are byte-identical. A second remap layer, `.\data\system\code.csv`, is read by `loadCode` and checked first on every decode. It can map any double-byte code to any UCS-2 code point.
- **Fonts.** The Android engine loads one face from a hard-coded path, `.\data\font\TsukuGoPro-M.otf`, at 28 px. It ignores face names, so `malie.ini`'s `SystemFont`/`FONT01=AnticCezannePro` do nothing there. The PC is different. Its recorder trace (`glyph_face` and `glyph` events) shows FOT-AnticCezanne Pro M, unhinted (load flags 2), CFF stem darkening on at FreeType's default parameters, at 25 ppem. `malie.ini` sets `FontSize=20` for the 1024-wide logical screen, and the PC's back buffer is 1280 wide (`BackbufferSize: 1280 x 720` in the same trace). 20 × 1280 / 1024 = 25, which is the likely origin of 25 ppem; a run at another back-buffer width would confirm it. The rest of this bullet describes Android. Advances are proportional: FreeType's `advance.x >> 6`, unhinted. There is no kerning, because `FT_Get_Kerning` has no caller. Widths are floored twice, so Latin text sits about **9% tighter** than its true advances. A space gets 5 px instead of 6 at size 20.
- **Line breaking.** Android wraps at **any character** and applies only a Japanese kinsoku table. English words split mid-word. The PC English text is **not pre-broken**: 14,057 of 57,280 segments are wider than 50 em. The PC exe wraps between **word tokens** and zeroes the width of spaces at line edges.
- **Control codes.** `07 01` ruby, `07 04` line break, `07 06` click pause, `07 08` voice start and `07 09` voice end mean the same on Android. `06 n` (an inline image, used in 18 strings) works too. **`07 0F`/`07 10`** (622 pairs) set and clear a style flag `0x100` on PC. Android ignores both codes, so the styled span renders plain.

## Inputs

| File | SHA-256 (prefix) | Use |
|---|---|---|
| `libmalie.so` | as in `research/libmalie.md` | Android engine |
| `malie_fabula.exe` (r18) | as in `research/pc-data.md` | PC engine |
| `ccc/jis2ucs.bin` | `d1c0f65a…` (APK = PC) | decode table |
| `ccc/ucs2jis.bin` | `349e34b8…` (APK = PC) | encode table |
| `font/tsukugopro-m.otf` | `a7f15696…` (APK = PC) | Android's font |
| `font/anticcezannepro.otf` | `c730fa5c…` (PC only) | PC English font |

## Q1: Encoding

### What the text uses

The counts below are visible characters only. Ruby bases are counted, while voice names and control codes are not. ASCII is left out: 83 distinct ASCII characters in the 18+ script.

| Code point | 18+ script | 5 extras (msgs 135–4232) | `re_13_2` (38591–39944) | JIS X 0213 |
|---|---|---|---|---|
| U+2014 EM DASH | 5,157 (+22 in ruby readings) | 427 | 230 | **none** |
| U+2015 HORIZONTAL BAR | 1,586 | 3 | 4 | `0x213D` |
| U+00FC ü | 87 | 18 | — | `0x2971` |
| U+00EF ï | 83 | 5 | 3 | `0x2965` |
| U+00E4 ä | 75 | 14 | — | `0x295A` |
| U+2234 ∴ | 64 | — | — | `0x2168` |
| U+00F6 ö | 60 | — | 1 | `0x296C` |
| U+00E9 é | 58 | 11 | 1 | `0x295F` |
| U+2019 ’ | 30 | 3 | — | `0x2147` |
| U+00E0 à | 29 | 4 | — | `0x2956` |
| U+00F0 ð | 21 | — | 2 | `0x2966` |
| U+00DF ß | 17 | — | — | `0x2955` |
| U+2026 … | 11 | — | — | `0x2144` |
| U+25A0 ■ | 11 | — | 20 | `0x2223` |
| U+00F3 ó | 11 | 2 | — | `0x2969` |
| U+201C “ / U+201D ” | 8 / 8 | — | 2 / 2 | `0x2148` / `0x2149` |
| U+00A0 NBSP | 1 | 8 | — | `0x2922` |
| U+00E1 á, U+00ED í, U+2013 – | 6, 0, 3 | 5, 5, 0 | 0, 0, 3 | mapped |
| 22 more singletons (æ ç â ´ ° Д д Ⅲ Ⅶ Ⅹ ∇ 【】 ＼ ｀ ！ 〃 U+3000 U+FF9F, ‘) | 1–5 each | — | — | all mapped |

VM_DATA strings (33,679 in `data4`) contain 33 distinct non-ASCII characters, and all of them map. Labels and variable names are pure ASCII.

### How the engine decodes

- `convSJIS2UCS2` (`0xa89a0`) first calls `convCode` (`0xa8920`). That is an `std::map<int,int>` lookup built from `code.csv`. On a miss, `0xA1`–`0xDF` index the table directly. A double-byte code goes through `sjis_jis` (`0xa88e0`) into `jis2ucs[jis]`.
- `sjis_jis` is the standard Shift_JIS-2004 plane-1 formula: lead `<0xA0` uses an offset of `-0x70`, otherwise `-0xB0`. Lead `0x85` therefore lands in JIS row `0x29`, the JIS X 0213 Latin row. Leads `≥0xF0` are not converted, so plane 2 is unsupported.
- The lead-byte test everywhere is `0x81–0x9F` or `0xE0–0xFC`: in `GetTextExtentPoint32`, in `TextOut`, in the item builder `0xab538` and in the walker `0xaafa2`.
- **`code.csv`.** `loadCode` (`0xa8ba4`, called from `MalieSystem_setup`) reads `.\data\system\code.csv` through `CSV_CreateFromFile`. Each row is `<char>,0x<ucs>`. The key is `(byte0 << 8) | byte1` of column 1, so only double-byte keys can ever match. Two keys are hard-coded, for U+2122 and U+00AE. The APK file has 16 rows that map box-drawing codes `0x84AA`–`0x84B9` to ð É Á Þ ʺ ɻ Ö é Ê Ø ç ä ü ß ö æ. The Japanese script used them as placeholders for German letters. The PC data has no `code.csv`.
- Glyph lookup (`_getCharGlyphRect` `0xc0444`), measuring (`GetTextExtentPoint32` `0xc060c`) and drawing (`TextOut` `0xc0134`) all call `convSJIS2UCS2`. A remap therefore changes both the glyph and its width.

### The em dash

There are two ways to show U+2014:

- **`0x815C`.** It renders the font's U+2015 glyph. The justify code in the draw routine `0xaa908` adds no extra spacing after `0x815C`, so dash runs stay joined. The text has 20 double and 2 quadruple em-dash runs, plus 103 double and 2 long U+2015 runs.
- **A `code.csv` row such as `―,0x2014`.** It renders the true em-dash glyph and keeps the joined-run exception. Glyphs 138 (U+2014) and 661 (U+2015) differ in both fonts, while both advances are 1000 units. The row would also turn the 1,593 real U+2015 into em dashes. Both characters are used as dashes in this text.

## Q2: Fonts

- `initFont` (`0xbff98`) runs `ms_initCType`, then `FT_Init_FreeType`. It then calls `FT_New_Face(".\data\font\TsukuGoPro-M.otf")` and `FT_Set_Pixel_Sizes(face, 28, 28)`. `FT_Stream_Open` uses `ms_fopen`, which reads through the archives, so an archive entry at that path is enough.
- `CreateFontIndirect` (`0xc03c4`) keeps only the height and stores `scale = height / 28`. `RichString_SetDefault` and `RichString_SetFontSize` copy a face name into `LOGFONT`, but nothing reads it. `System_FontList_Create` (`0xc1044`) enumerates nothing on Android.
- The PC exe enumerates `.\data\font\*.otf` and picks `FONT%02d` from `malie.ini`. The English PC build uses AnticCezannePro.
- **Coverage.** Both OTFs are CID CFF fonts with the same 10,014-code cmap. Both have a glyph for every character in the table above. They carry a `GPOS` table but no `kern` table.
- **Width.** Each glyph advance is `int(int(advance_px_at_28) * size/28)` (`GetTextExtentPoint32`). Each character is its own item, placed at the running sum of these integers (`0xaa908`). Over the whole 18+ text at size 20, the Android total is 0.917× of the true advances with TsukuGoPro, and 0.904× with AnticCezannePro. Full-width CJK (1000 units) loses nothing.
- **Kerning.** None on Android, because `FT_Get_Kerning` is linked but never called. The PC exe uses no pair kerning either, and the fonts have no `kern` table. Nothing to port.

## Q3: Line breaking

### Android

- **Item builder** `FUN_000ab538`. Each character becomes one item, measured alone. Single bytes `01 rgb`, `02`, `03 n` and `04` set colour, reset colour, set font size and reset font size. `06 n` is an inline image (ex-char). `0x0A` and `07 04` start a new line item.
- **Breaker** `FUN_000ac050`. It fills a line greedily until the next item overflows. Unless a global flag is set, it then walks back to the last index `i` where `CharCode_IsHead(item[i])` and `CharCode_IsEnd(item[i-1])` both hold. `、` and `。` (`0x8141`/`0x8142`) may hang at the line end. When no break point exists, it breaks at the overflow point. On wrapped lines, it zeroes leading `0x8140` full-width spaces, but not ASCII spaces.
- **Kinsoku table.** It sits at ELF `0x33926e`: 448 hash slots of `(u16 sjis, u16 flags)`, 103 used. Flag 1 means no line head (84 codes, including ASCII `! % ) , . : ; ? ] }`). Flag 2 means no line end (3 codes). Flag 4 means indent (1 code). Flags 6 mean opening brackets (15 codes, including ASCII `( [ {`). Letters, digits and spaces carry no flag, so **every letter boundary is a break point**. `CharCode_IsHead`/`IsEnd` are called only from `0xac050`.
- **Hanging indent.** When a paragraph starts with an opening bracket from the 15-pair table at `0x33996e`, wrapped lines indent by that bracket's width until the matching closer. The pairs include `(`, `[`, `{`, `‘`, `“` and the CJK brackets.
- **Justify.** When a line wraps and its align is 0 (left) or 2, the breaker sets align 3. The draw routine then spreads the slack evenly after **every character**, except after `0x815C`. With word wrap in place, that becomes letter-spacing of roughly a word's width per line.

### PC (`malie_fabula.exe`)

- **Tokenizer** `FUN_00671d70`. A word token is a run of ASCII letters and digits, `. _ ' , " ! ? : ;`, and U+00C0–U+02B8. A `-` ends the token and stays with it, so the line can break after a hyphen. A run of spaces is its own token. Every other character is a one-character token, including the em dash, curly quotes, `…` and CJK.
- **Breaker** `FUN_00671290`. It breaks between tokens. Kinsoku uses a 102-entry table re-keyed to UCS-2 (VA `0x7be5e8`), through `FUN_0069a4f0` (no-end) and `FUN_0069a520` (no-head). Android uses 103 entries and the PC 102. Which entry the PC lacks was not checked. Spaces at both edges of a wrapped line get width 0. It also promotes align 0/2 to 3 on wrapped lines.
- **Justify** in `FUN_00672430` spreads the slack per token, so it adds space between words, not letters.
- **Control codes.** The tokenizer's `07 xx` handling matches Android: `01` ruby, `02 n`/`03` align set/reset, `04` newline, `06` pause, `08` voice, `09` voice end. It adds `0F`/`10`, which set and clear flag `0x100`. Layout copies that flag into each glyph record's flags at offset `+0x2C` (`0x672793`). Glyph records are `0x38` bytes, and `+0x24` holds the colour. The renderer draws a flagged glyph as a 15° slanted quad (`research/italics.md`).
- **Hanging space.** The PC lets the space at a line break hang past the edge, so a line sometimes fits one more word than an overflow test that counts that space.

### Word wrap on the Android breaker

Making the Android breaker wrap English like the PC takes three rules beyond the PC tokenizer's word characters. Each was found by running the text through it.

- **Curly quotes are word characters.** U+2018–U+201D serve as the text's apostrophe, so a break must not fall after one inside a word. The PC tokenizer makes them one-character tokens.
- **No line starts with an ASCII space.** A break between `)` or `—` and a following space would otherwise indent the next line.
- **No walk-back on the last line.** The breaker asks `CharCode_IsEnd` about the last item even when the whole rest of the text fits, and walks back on a "no" (code at `0xac25e`). With a word-aware `IsEnd`, that puts the last word of every paragraph on its own line. A line that fits must end where it is.

### The PC data relies on wrapping

The table below measures segments between hard breaks (`\n`, `07 04`) in the 18+ script, in em of AnticCezannePro.

| Measure | Value |
|---|---|
| Segments | 57,280 (6,260 strings have more than one) |
| Width p50 / p90 / p99 / max | 28.4 / 72.9 / 119.7 / 307.9 em |
| Wider than 40 / 50 / 60 em | 19,649 / 14,057 / 9,621 |

At size 20, 50 em is 1,000 px, wider than any message box. The text is authored for engine word wrap.

## Q4: Ruby and control codes on Android

| Code | PC meaning | Android handler | Same? |
|---|---|---|---|
| `07 01 base \n reading \0` | ruby (471 in 18+, 3 in extras) | builder → `0xac050(1,…)`. The reading renders at half the font size. | yes |
| `07 04` | line break (2,137) | builder: zero-width newline item, keeps the hanging indent | yes |
| `07 06` | click pause (57,233) | walker mode 3 (`RichString_GetPauseCount`) | yes |
| `07 08 name \0` | voice start (27,325) | walker mode 4. The builder skips the name. | yes |
| `07 09` | voice end (27,228) | walker mode 4 | yes |
| `07 0F` / `07 10` | style flag `0x100` on/off (622 pairs; 97 in extras, 26 in `re_13_2`) | not handled. Skipped as 2 bytes. | **no**: the span renders plain |
| `06 n` | inline image `screen\char\NN.png` (853 pairs in 18 strings, n = 10–21) | builder type 6. `RichStringLayer_Register` (`0x9d084`) loads `char\%02d.png` for n = 0–99 through `MalieSystem_GetScreenPath`. | yes. `data3`/`data4` ship `char/01`–`26.png`. |
| `0x0A` | newline (28,088) | new line item | yes |

`07 01`'s reading may contain `–`, `—`, `’`, `ß`, `ä`, `ö` and `ü` (46 cases). Encode readings like body text.

