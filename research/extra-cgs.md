# The 25 Amantes amentes-only gallery CGs

Every one of the 25 CG groups is drawn by the Amantes amentes script, and none is drawn by the 18+ script. 16 groups belong to the five extras, 6 to `re_13_2`, 1 to the `re_13_13_e2` block, and 2 to all-ages scenes that `data4` replaced with 18+ CGs. No group is referenced nowhere.

All facts come from structure, counts and hashes. No story text was read into this report. Opcodes, the label model and the hashing method are the ones in `research/splice.md`.

## Short answers

- **Q1, which labels draw each group:** 141 draws in `data3`, under 27 labels. `data4` draws none of the 25 groups. The `data4` hits that a raw substring count found (`305_a`, `316_a`, `320_a`, `327_a` and others) are all inside voice file names such as `v_me3305_a` and `v_er3327_a`.
- **Q2, classification:** five extras 16 groups, `re_13_2` 6 groups, `re_13_13_e2` block 1 group, all-ages scenes that `data4` replaced 2 groups. Group `322` is also drawn once in `ke_8_ke_8a`, a scene both scripts share. Referenced nowhere: 0 groups.
- **Q3, picture files:** all 51 variants live only in `data1`. Each has `picture/event/<id>.dzi`, `.svg`, DZI tiles and a 256×144 `picture/event/thumbnl/<id>.png`. `data2`, `data3` and `data4` hold none of them. No variant has a `.tf` sidecar.
- **Q4, groups we may not splice:** `322` and `324` are the all-ages stand-ins for the 18+ CGs `h04`/`h05` and `h20`. The script and both gallery files show the swap. The six `re_13_2` groups depend on whether `re_13_2` becomes a sixth Extra Story.
- **Q5, what the 18+ gallery needs:** one row per group, `other,<variant>,<variant>,…`. A gallery tile draws `picture/event/thumbnl/<first variant>.png`, and `data1` holds that 256×144 PNG for every one of the 25 groups, so no new thumbnail is needed.

## Inputs

| File | SHA-256 |
|---|---|
| `data3.dat` → `data/system/exec.dat` | `1887acb482a0793460e972a78b0501ae16c69298ecae1d72df8df51f9b021a1e` |
| `data4.dat` (r18 patch) → `data/system/exec.dat` | `a2f352d393e6164ae10d6b6518d4b35375e4936aa90f5d41e8f478ef7808b0e9` |
| `data3.dat` → `data/extra/cg.csv` | `978ad39175aeb14fd177f73ccc49e6d55bbc8271261267bb7ecdd8f9d1cf4385` |
| `data4.dat` → `data/extra/cg.csv` | `4531493b0d706d594ebec251e3ca0c0bc759460ed4610a0aae1df2fb5c161446` |

Both `exec.dat` hashes match `research/splice.md`. The file inventory comes from listing all four archives.

**The 25 groups.** Comparing the first variant of each row, `data3`'s `cg.csv` has 26 groups that `data4`'s lacks. One of them, `82_b`, is only a reordering: `data3` lists `82_b,82_a,82_c` and `data4` lists `82_a,82_b,82_c`. The other 25 are `301`–`310`, `312`–`322` and `324`–`327`, with 51 variants in total. `data4` lacks none of `data3`'s groups apart from that reordering.

## Method

1. Linear sweep of `VM_CODE` with the operand table in `research/splice.md`.
2. For every VM_DATA push (`0x09`, `0x0A`, `0x0C`), match `src='<id>'` in the pushed string, where `<id>` is one of the 25 groups plus a variant letter. Attribute the push to the nearest preceding label.
3. Check that every match feeds a `tag` call within the next instructions. All 141 do: 56 are `<cg …>` tags and 85 are `<layer …>` tags.
4. Check reachability. A flow walk from every label and function entry, following jumps, reaches all 141 draw sites. None sits in dead code.
5. Check for runtime-built names. The only VM_DATA strings with an open or formatted `src` are the calendar layer and `BG_Day?date=%d_%d`, in both scripts. No CG name is built at runtime.
6. For the shared labels, align `data3` and `data4` by message hash (SHA-1 of the raw UTF-16LE string) with `difflib`, carrying each picture draw along with its neighbouring messages.

**Why `data4` has zero draws.** `data4`'s VM_DATA holds 17 raw matches for these ids, and its string table holds the same 17. Every one is a voice id: 13 `v_er33xx_a`, 2 `v_ra33xx_a`, 1 `v_to0307_a` and 1 `v_me3305_a`. `data3` has the same voice ids plus 4 more, and its 141 picture draws on top.

## Q1 and Q2: draws per group

Offsets are `data3` `VM_CODE` offsets of the first and last draw under that label.

| Group | Label | Draws per variant | Offsets | Class |
|---|---|---|---|---|
| 301 | `re_13_13_e2` | a×2, b×4, c×3 | `0x25814f`–`0x25936d` | `re_13_13_e2` block |
| 302 | `r_ver_tr00` | a×2 | `0x1b3e9`–`0x1c344` | extra `r_ver` |
| 302 | `r_ver_tr05` | a×1 | `0x229e9` | extra `r_ver` |
| 302 | `r_ver_tr10` | a×2 | `0x27a62`–`0x27efa` | extra `r_ver` |
| 303 | `r_ver_tr20` | a×2 | `0x3508e`–`0x350b2` | extra `r_ver` |
| 304 | `re_13_2_tr5` | a×2, b×1 | `0x2749bd`–`0x274b33` | `re_13_2` |
| 305 | `re_ed_b` | a×2 | `0x3f1b0`–`0x40867` | extra `re_ed` |
| 306 | `re_ed_c` | a×1 | `0x424ab` | extra `re_ed` |
| 306 | `re_ed_d` | a×1 | `0x43ac4` | extra `re_ed` |
| 307 | `re_ed_c` | a×1 | `0x42662` | extra `re_ed` |
| 308 | `r_mor_tr01` | a×2, b×1, c×1 | `0x1299d`–`0x13323` | extra `r_mor` |
| 308 | `r_mor_tr07` | a×1 | `0x169c4` | extra `r_mor` |
| 308 | `r_mor_tr08` | a×2, b×1, c×1 | `0x172cf`–`0x17eaf` | extra `r_mor` |
| 308 | `r_ver_tr17` | a×1 | `0x31dfc` | extra `r_ver` (reuse) |
| 308 | `re_13_2_tr2` | a×1 | `0x26d528` | `re_13_2` (reuse) |
| 309 | `r_mor_tr01` | a×6, b×1 | `0x127a3`–`0x1334a` | extra `r_mor` |
| 309 | `r_mor_tr07` | a×1 | `0x169eb` | extra `r_mor` |
| 309 | `r_mor_tr08` | a×2, b×1 | `0x17c8b`–`0x17f2f` | extra `r_mor` |
| 309 | `re_13_2_tr2` | a×1 | `0x26d639` | `re_13_2` (reuse) |
| 310 | `r_mor_tr08` | a×2, b×3, c×3 | `0x17050`–`0x17f51` | extra `r_mor` |
| 310 | `r_mor_tr10` | b×1 | `0x19cf8` | extra `r_mor` |
| 310 | `r_ver_tr17` | b×1 | `0x31e65` | extra `r_ver` (reuse) |
| 312 | `r_mor_tr10` | a×5 | `0x19748`–`0x1a168` | extra `r_mor` |
| 312 | `re_13_2_tr2` | a×1 | `0x26d903` | `re_13_2` (reuse) |
| 313 | `r_ver_tr14` | a×3, b×3 | `0x2d3bd`–`0x2e43b` | extra `r_ver` |
| 313 | `r_ver_tr17` | a×1 | `0x33404` | extra `r_ver` |
| 313 | `re_13_2_b` | b×1 | `0x265e5d` | `re_13_2` (reuse) |
| 314 | `r_ver_tr12` | a×3, b×1, c×5 | `0x2a851`–`0x2b16b` | extra `r_ver` |
| 314 | `r_ver_tr13` | a×1 | `0x2c3c1` | extra `r_ver` |
| 315 | `r_ver_tr17` | a×5 | `0x33712`–`0x340c9` | extra `r_ver` |
| 316 | `r_ver_tr18` | a×2, b×1 | `0x342b2`–`0x3459b` | extra `r_ver` |
| 317 | `ma_ed_ma_ed_2` | a×1 | `0x3ad73` | extra `ma_ed` |
| 318 | `ma_ed_b` | a×3, b×3, c×1 | `0x3d6cf`–`0x3ddab` | extra `ma_ed` |
| 319 | `re_13_2_b` | a×6, b×2 | `0x26319b`–`0x265fb2` | `re_13_2` |
| 320 | `re_13_2_b` | a×9, b–g×1 each, h×2 | `0x2642ad`–`0x267616` | `re_13_2` |
| 321 | `re_ed_d` | a×2 | `0x4272c`–`0x42a33` | extra `re_ed` |
| 322 | `ka_7_kk_7m` | a×1, b×1 | `0xc709a`–`0xc7352` | all-ages scene `data4` replaced |
| 322 | `ke_8_ke_8a` | b×1 | `0xe3c31` | scene both scripts share |
| 324 | `r_ru_ru_b` | a×1, b×1 | `0xfdb56`–`0xfeda0` | all-ages scene `data4` replaced |
| 325 | `re_13_2_b` | a×6 | `0x267392`–`0x267750` | `re_13_2` |
| 326 | `re_13_2_c` | a×1, b×1, c×1 | `0x2677df`–`0x267b88` | `re_13_2` |
| 326 | `re_13_2_t` | a×1 | `0x2719a2` | `re_13_2` |
| 327 | `re_13_2_t` | a×2 | `0x2726b5`–`0x2726ce` | `re_13_2` |

Every variant listed in `data3`'s `cg.csv` for these groups is drawn at least once.

### Classification by home

A group's home is where its first and most frequent draws sit. Five groups are also reused in another block.

| Class | Groups | Count |
|---|---|---|
| Extra `r_we` | none | 0 |
| Extra `r_mor` | 308, 309, 310, 312 | 4 |
| Extra `r_ver` | 302, 303, 313, 314, 315, 316 | 6 |
| Extra `ma_ed` | 317, 318 | 2 |
| Extra `re_ed` | 305, 306, 307, 321 | 4 |
| `re_13_2` | 304, 319, 320, 325, 326, 327 | 6 |
| `re_13_13_e2` block | 301 | 1 |
| All-ages scene `data4` replaced | 322, 324 | 2 |
| Referenced nowhere | none | 0 |

Reuse across blocks:

- `308` and `310` appear once each in `r_ver_tr17`.
- `308`, `309` and `312` appear once each in `re_13_2_tr2`.
- `313_b` appears once in `re_13_2_b`.

So splicing all five extras makes every `r_mor` and `r_ver` group reachable, even without `re_13_2`. Splicing `re_13_2` alone would draw `308`, `309`, `312` and `313`, which the extras also own.

## Q3: picture files

| Archive | What exists for the 25 groups |
|---|---|
| `data1` | All 51 variants: `picture/event/<id>.dzi`, `<id>.svg`, 1,616 tiles under `picture/event/tex/`, and `picture/event/thumbnl/<id>.png` |
| `data2` | nothing |
| `data3` | nothing (only the `cg.csv` rows) |
| `data4` | nothing. No picture, no `.tf` sidecar, no `extra/thumbnail/` file |

Picture sizes from the DZI headers:

| Size | Variants |
|---|---|
| 1600×906 (16:9) | 43 variants, every group except the two below |
| 1600×2400 (tall, for scrolling) | `319_a`, `319_b` |
| 664×906, 796×906, 660×906 (narrow panels) | `320_b`–`320_g`. `320_a` and `320_h` are 1600×906 |

The thumbnails are 256×144, 8-bit colormap PNGs, one per variant. `data3` has no `extra/thumbnail/` folder. I did not trace whether the Amantes amentes gallery reads `picture/event/thumbnl/` or builds thumbnails some other way.

The ids `311` and `323` exist in no archive.

## Q4: why `322` and `324` are not in the 18+ gallery

`322` and `324` are all-ages versions of 18+ CGs. Three independent signs say so.

**`322` stands in for `h04` and `h05`.**

- In `ka_7_kk_7m`, `data3` draws `322_a` and `322_b` inside the 78-message tail that `research/aa-only-scenes.md` already classed as the all-ages version of `ka_7_h12`. At the same point, `data4` runs 176 messages, mostly in `ka_7_h12`, that draw `h04_a`, `h04_b`, `h04_c`, `h05_a` and `h05_b`.
- In `ke_8_ke_8a`, a scene both scripts share, the aligned stretch draws `322_b` in `data3` and `h04_a` followed by `h05_a` in `data4`. The surrounding messages align.
- In the galleries, `data3` row 63 is `322` and follows `220_a`. `data4` puts `h04_a` and `h05_a` at the same place, right after `220_a`.

**`324` stands in for `h20`.**

- In `r_ru_ru_b`, `data3` draws `324_a` just before an 89-message passage. At that point `data4` has a 109-message passage in `r_ru_h09` that draws `h20_a`, `h20_b` and `h20_c`.
- Later, a 48-message stretch has identical message hashes in both scripts. In that stretch `data3` draws `324_b` and `data4` draws `h20_c`.
- In the galleries, `data3` row 106 is `324` and follows `h18_a`. `data4` puts `h19_a` and `h20_a` at the same place.

`ke_8_ke_8a` is the one shared-scene use. In 18+ mode that spot already draws `h04_a`/`h05_a`. So `322` would never be drawn in a merged 18+ script unless the all-ages passages are spliced as well, which is an open decision. Listing `322` and `324` in the 18+ gallery would show two entries that can never unlock, and both duplicate an `h` entry.

**`re_13_2` groups.** `304`, `319`, `320`, `325`, `326` and `327` are drawn only inside `re_13_2`. They unlock only if `re_13_2` is spliced as a sixth Extra Story. Whether to do so is an open decision.

**Gallery placement in `data3`.** `data3` keeps the other 23 groups together in rows 158–180, after `249_a`, roughly in block order: `301`, then the `re_13_2` set, then `r_ver`, `r_mor`, `ma_ed`, `re_ed`, and `304` last. Only `322` and `324` sit inside the route sections. That matches their role as in-route substitutes.

## Q5: what the 18+ gallery needs per group

**Row shape.** `data4`'s `cg.csv` rows are `other,<variant>,<variant>,…`. Rows are padded with empty cells to the widest row of their block, in blocks of 16 rows (or multiples of 16). The file's 213 rows give blocks with 3 to 11 columns. `data3`'s rows are `cg,…`, always padded to 11 columns. Example rows for the new entries:

``
other,301_a,301_b,301_c
other,320_a,320_b,320_c,320_d,320_e,320_f,320_g,320_h
``

The engine does not need the padding ("The engine side" below).

**Thumbnail.** A gallery tile reads `picture/event/thumbnl/<first variant>.png` ("The engine side"). `data1` holds a 256×144, 8-bit colormap PNG there for the first variant of all 25 groups, and for all 51 variants. `data4` also has `extra/thumbnail/<first variant>.png`, a 128×96 RGBA PNG, for each of its 213 rows plus 65 for movies and other screens, but none for the 25 groups. The Android engine reads that folder only for its texture preload.

**Pictures.** The gallery views the `data1` pictures directly. They are 16:9 and have no `.tf` sidecar, unlike every other 18+ gallery picture. `319` scrolls and `320_b`–`320_g` are narrow panels, so their gallery view should be checked on device.

| Group | Row variants | Recommended for the 18+ gallery |
|---|---|---|
| 301 | a, b, c | yes, with the `re_13_13_e2` splice |
| 302, 303, 313, 314, 315, 316 | per `data3` row | yes, with the extras |
| 308, 309, 310, 312 | per `data3` row | yes, with the extras |
| 317, 318 | per `data3` row | yes, with the extras |
| 305, 306, 307, 321 | per `data3` row | yes, with the extras |
| 304, 319, 320, 325, 326, 327 | per `data3` row | only if `re_13_2` is spliced |
| 322, 324 | a, b | no: all-ages stand-ins for `h04`/`h05` and `h20` |

"Per `data3` row" means the variants in `data3`'s `cg.csv`, in the same order: `302` a; `303` a; `304` a, b; `305` a; `306` a; `307` a; `308` a, b, c; `309` a, b; `310` a, b, c; `312` a; `313` a, b; `314` a, b, c; `315` a; `316` a, b; `317` a; `318` a, b, c; `319` a, b; `320` a–h; `321` a; `325` a; `326` a, b, c; `327` a.

## The engine side

Traced in the APK's `libmalie.so`.

- **Unlocks:** `MalieSystem_OpenCG` (its call site at `0x99f44` calls `MalieSystem_CGMode_Entry`) registers every non-empty cell of `cg.csv` as a variant. `MalieSystem_CGMode_EntryCheck` marks a registered variant seen, and `MalieSystem_CGMode_IsCheck` reads it. A name `cg.csv` does not list can never be marked.
- **Column padding is not needed.** Every reader takes one row at a time. `MalieSystem_CGMode_GetDiffCount` counts a row's cells up to its first empty cell, `MalieSystem_CGMode_GetInfo` skips empty cells, and `CSV_RefString` returns an empty string past a row's end.
- **20 tiles a page.** The engine binds the tiles as `item%02d`. The gallery screen `screen/extra/cg.svg` defines `item01`–`item20`, 197×111 rects in a 5×4 grid, in both PC copies (`data3` and `data4`). So the 16-row blocks of `cg.csv` are not pages.
- **Thumbnails come from `picture/event/thumbnl/`, not `extra/thumbnail/`.** A seen tile is `<image … xlink:href='/data/picture/event/thumbnl/%s.png'/>` with the row's first variant, drawn into the tile's 197×111 rect. `extra/Thumbnail/` appears only as the second path that `MalieSystem_GetThumbnailPath` tries, and only for the texture preload. With `data1` absent, seen rows draw blank tiles even when `extra/thumbnail/<id>.png` exists.
- **The Extra button** is enabled by the global `g_ex` (`MalieSystem_ExtraMode_IsOpen`), not by the gallery's unlock count.

## Side findings

- `data3`'s `cg.csv` lists four variants that `data4`'s omits from shared groups: `21_e`, `21_f`, `119_c` and `250_c` (`research/gallery-variants.md`).
- `data3` draws `h18_a` in `r_ru_ru_b`, and `h18_a` exists in `data1`. So at least one `h`-numbered CG is also in the all-ages edition.

## Not verified

- Whether the Amantes amentes gallery of the PC exe reads `picture/event/thumbnl/`. The Android engine does.
- How the 18+ gallery renders 16:9 pictures with no `.tf` sidecar, and the tall `319` and narrow `320_b`–`320_g` variants.
- Reachability is shown per label, from label and function entry points. That each label is reached from a new game is taken from `research/splice.md` and `research/aa-only-scenes.md`, not re-traced here.
