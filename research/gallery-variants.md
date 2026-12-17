# Four shared CG variants missing from the 18+ gallery

The 18+ gallery drops `21_e`, `21_f`, `119_c` and `250_c` because the 18+ script never draws them. Every draw of the four sits in a `data3` block that `data4` does not have: the extras `r_mor`, `r_ver` and `ma_ed`, and the `re_13_2` branch. None of the four is a real omission today.

All facts come from structure, counts and hashes. No story text was read into this report. Opcodes, the label model and block ranges are the ones in `research/splice.md`. The method follows `research/extra-cgs.md`.

## Short answers

- **Q1, which labels draw each variant:** 9 draws in `data3`, under 5 labels. `data4` draws none of the four, and its VM_DATA holds no token containing any of the four ids.
- **Q2, picture files:** each variant lives only in `data1`: `picture/event/<id>.dzi`, `.svg`, tiles and a 256×144 `picture/event/thumbnl/<id>.png`. `data4` has 4:3 versions of the sibling variants (`21_a`–`21_d`, `119_a`, `119_b`, `250_a`) but not of these four.
- **Q3, classification:** all four are **no longer drawn** in the 18+ script. `119_c` and `250_c` come back if the extras are spliced. `21_e` and `21_f` come back only if `re_13_2` is spliced.
- **Q4, completing the gallery and adding rows back:** the 18+ gallery can be filled without the four, because it does not list them. Once the blocks that draw them are spliced, widening three existing rows lists them. No new thumbnail is needed.
- **Q5, reverse direction:** the 18+ script draws two group variants that its gallery omits, `82_d` and `89_f`, and neither is drawn by `data3`. A third, `30_d`, is drawn by both scripts and omitted by both galleries. 18 cut-in ids and 126 effect and backdrop pictures are also drawn and omitted. No `h` variant is omitted.

## Inputs

| File | SHA-256 |
|---|---|
| `data3.dat` → `data/system/exec.dat` | `1887acb482a0793460e972a78b0501ae16c69298ecae1d72df8df51f9b021a1e` |
| `data4.dat` (r18 patch) → `data/system/exec.dat` | `a2f352d393e6164ae10d6b6518d4b35375e4936aa90f5d41e8f478ef7808b0e9` |
| `data3.dat` → `data/extra/cg.csv` | `978ad39175aeb14fd177f73ccc49e6d55bbc8271261267bb7ecdd8f9d1cf4385` |
| `data4.dat` → `data/extra/cg.csv` | `4531493b0d706d594ebec251e3ca0c0bc759460ed4610a0aae1df2fb5c161446` |

All four hashes match `research/extra-cgs.md`. The file inventory comes from listing all four archives.

The gallery rows involved:

| Group | `data3` `cg.csv` | `data4` `cg.csv` |
|---|---|---|
| 21 | row 76: `cg,21_a,21_b,21_c,21_d,21_e,21_f` | row 90: `other,21_a,21_b,21_c,21_d` |
| 119 | row 154: `cg,119_a,119_b,119_c` | row 172: `other,119_a,119_b,,` |
| 250 | row 150: `cg,250_a,250_c` | row 168: `other,250_a,,,` |

## Method

1. Linear sweep of `VM_CODE` with the operand table in `research/splice.md`. The sweep decodes 899,913 instructions in `data3` and 808,242 in `data4`, the same counts as `research/splice.md`.
2. For every VM_DATA push (`0x09`, `0x0A`, `0x0C`), match `src='<id>'` in the pushed string. Attribute the push to the nearest preceding label. Record the tag kind (`<cg>` or `<layer>`) and the next call.
3. Every one of the 13,475 `data3` and 11,452 `data4` `src` pushes feeds a `tag` call, except 23 `data3` `<select>` pushes that are not picture draws.
4. Flow walk from every label and function entry, following jumps. It reaches all 9 `data3` draw sites of the four variants, and all 7 `data4` draw sites of `30_d`, `82_d` and `89_f`. One jump at `0xe7f`, inside the helper functions before the first scene, has an out-of-range target in both files. It is far from every site here.
5. Check for runtime-built names. Each script has only two `src` strings with a format specifier, `BG_Day?date=%d_%d` and the `calender` layer. No CG name is built at runtime.
6. Raw substring cross-check. In `data4`'s VM_DATA, no token contains `21_e`, `21_f`, `119_c` or `250_c`. In `data3`'s VM_DATA, each id occurs as its own token.
7. Gallery coverage: compare each `cg.csv`'s variants against every drawn id that names a `picture/event/<id>.dzi` in any archive.

## Q1: draws per variant

Offsets are `data3` `VM_CODE` offsets. `data4` has zero draws for all four.

| Variant | Label | Tag | Offset | Block |
|---|---|---|---|---|
| `21_e` | `re_13_2_b` | `<cg>` | `0x265b68` | `re_13_2` |
| `21_f` | `re_13_2_b` | `<layer>` | `0x2661c2` | `re_13_2` |
| `119_c` | `r_mor_tr08` | `<layer>` ×2 | `0x18583`, `0x185f2` | extra `r_mor` |
| `119_c` | `r_mor_tr12` | `<cg>` | `0x1af04` | extra `r_mor` |
| `119_c` | `r_ver_tr08` | `<layer>` | `0x268f3` | extra `r_ver` |
| `250_c` | `ma_ed_ma_ed_2` | `<layer>` | `0x39b3f` | extra `ma_ed` |
| `250_c` | `re_13_2_b` | `<layer>` ×2 | `0x264031`, `0x26656d` | `re_13_2` |

Each offset falls inside the block range that `research/splice.md` gives: `r_mor` `0xeb9a`–`0x1b36a`, `r_ver` `0x1b36a`–`0x3525c`, `ma_ed` `0x3525c`–`0x3dfeb` and `re_13_2` `0x25d394`–`0x274f8a`. None of the five labels exists in `data4`.

The sibling variants are drawn in route scenes that both scripts share. Examples are `21_a`–`21_d` in `r_6_6_h`, `ma_10_m_10d` and `ke_13_ke_13p`, `119_a` in `ka_13_13_c`, `119_b` in `ka_12_12_c`, and `250_a` in `re_13_13_e`. Those draws are present in both scripts. That is why `data4` kept the groups and dropped only the variants.

## Q2: picture files

| Variant | `data1` | `data2` | `data3` | `data4` |
|---|---|---|---|---|
| `21_e` | `.dzi`, `.svg`, 37 tiles, `thumbnl/21_e.png` | none | none | none |
| `21_f` | `.dzi`, `.svg`, 38 tiles, `thumbnl/21_f.png` | none | none | none |
| `119_c` | `.dzi`, `.svg`, 38 tiles, `thumbnl/119_c.png` | none | none | none |
| `250_c` | `.dzi`, `.svg`, 51 tiles, `thumbnl/250_c.png` | none | none | none |

All four are 1600×906 (16:9) pictures with no `.tf` sidecar. Their thumbnails are 256×144, 8-bit colormap PNGs.

| Sibling | `data1` size | `data4` size | `data4` `.tf` |
|---|---|---|---|
| `21_a`–`21_d` | 1600×906 | 1600×1200 | yes, `16:9,translate(0 50)` |
| `119_a`, `119_b` | 1600×906 | 1600×1200 | yes, `16:9,translate(0 54)` |
| `250_a` | 1600×2400 | 1600×2400 | none |

`data4` also ships `picture/event/thumbnl/` PNGs for the siblings, as 256×144 RGB. The gallery row thumbnails already exist in `data4`: `extra/thumbnail/21_a.png` and `119_a.png` are 128×96 RGBA, and `250_a.png` is 128×96 RGB.

`250_b` and `250_d` exist in `data1` (1600×1200 each, no `thumbnl` PNG). Neither script draws them and neither gallery lists them.

## Q3: classification

| Variant | Still drawn in the 18+ script | Replaced by an 18+ variant | No longer drawn | Comes back with |
|---|---|---|---|---|
| `21_e` | no | no evidence | **yes** | `re_13_2` splice |
| `21_f` | no | no evidence | **yes** | `re_13_2` splice |
| `119_c` | no | no evidence | **yes** | `r_mor` or `r_ver` splice |
| `250_c` | no | no evidence | **yes** | `ma_ed` or `re_13_2` splice |

"No evidence" for replacement: the four are drawn only in blocks that `data4` lacks entirely, so there is no shared passage to align. No `data4` label stands where those blocks were.

## Q4: completing the gallery, and the rows to add back

**Today.** None of the four is drawn in the 18+ script. The 18+ gallery does not list them. Every variant that `data4`'s gallery does list is drawn at least once by `data4`. So a playthrough can fill the 18+ gallery without the four, and listing them now would add entries that never unlock.

**After the splice.** Marie's patcher splices the five extras. Whether `re_13_2` becomes a sixth Extra Story is an open decision. Once a block is spliced, its draws run in 18+ mode and the variants become reachable. These are the widened rows:

| Condition | Row 90 | Row 168 | Row 172 |
|---|---|---|---|
| Extras spliced, no `re_13_2` | unchanged | `other,250_a,250_c,,` | `other,119_a,119_b,119_c,` |
| Extras and `re_13_2` spliced | `other,21_a,21_b,21_c,21_d,21_e,21_f` | `other,250_a,250_c,,` | `other,119_a,119_b,119_c,` |

Variant order follows `data3`'s rows. Rows 168 and 172 sit on the block of rows 161–176, whose rows all have 5 fields, so they keep 5 fields. Row 90 sits on the block of rows 81–96, whose rows all have 5 fields. Adding `21_e` and `21_f` makes row 90 7 fields wide. Following `data4`'s convention, the other 15 rows on that block would be padded to 7 fields. The engine does not need the padding (`research/extra-cgs.md`, "The engine side").

No new thumbnail is needed. A gallery tile draws `picture/event/thumbnl/<first variant>.png` (`research/extra-cgs.md`, "The engine side"), and `21_a.png`, `250_a.png` and `119_a.png` exist there. The new variants would show `data1`'s 16:9 picture next to `data4`'s 4:3 siblings. The engine reaches it through the archive fallback, because `data4` does not override the name.

**Not adding them is also consistent.** If the rows stay as they are, the spliced scenes still draw the variants. The gallery simply does not show them, which is what the 18+ edition does now.

## Q5: reverse direction

`data4` draws 713 distinct ids that name a `picture/event` picture. 147 of them are not in `data4`'s `cg.csv`.

| Kind | Count | Ids | Also missing from `data3`'s gallery |
|---|---|---|---|
| Group variants, 18+ only | 2 | `82_d`, `89_f` | not drawn by `data3` |
| Group variant, shared | 1 | `30_d` | yes, drawn by both scripts in `ke_12_ke_12f1` and `ke_12_ke_12j` |
| Cut-ins | 18 | `14_cut`, `24_cut`, `24_cut2`, `113_cut`, `210_cut`, `210_cut2`, `211_cut1`, `211_cut2`, `212_cut1`–`212_cut3`, `black_cut1`–`black_cut4`, `cut26_c`, `cut44_c`, `cut44_d` | yes, all 18 |
| Effects and backdrops | 126 | `zan*`, `tuki*`, `flick_*`, `bike*`, `sora*` and similar | yes, all 126 |
| `h` variants | 0 | none | |

**`82_d`.** `data4` draws it as a `<layer>` once in `ke_10_ke_10l` (`0x144872`) and once in `ke_10_ke_10m` (`0x144d70`). In those two labels `data3` draws `82_b` as a `<layer>` instead, and `data4` draws no `82_b` there. `82_d` exists in `data1` (1600×906) and `data4` (1600×1200, `.tf`), both with a `thumbnl` PNG. `data4`'s row 92 is `other,82_a,82_b,82_c`.

**`89_f`.** `data4` draws it as a `<layer>` in `re_10_re_10f` (`0x153fcf`), and as a `<layer>` and a `<cg>` in `ke_12_ke_12m` (`0x1b2128`, `0x1b2138`). It exists only in `data4`: 1600×1200 with a `.tf` and a `thumbnl` PNG. Its DZI reuses tiles from `89_a` and `89_e`, so it is a partial edit of the `89` set. `data4`'s row 157 is `other,89_a,89_b,89_c,89_d,89_e`.

Both are live draws in route scenes, and neither breaks gallery completion, because they are not listed. Adding them would mean `other,82_a,82_b,82_c,82_d` and `other,89_a,89_b,89_c,89_d,89_e,89_f`. Row 92's block has 5 fields per row and row 157's block has 11, so `82_d` widens its block to 6 fields and `89_f` fits. Whether the 18+ developers left them out on purpose is not recorded anywhere in the data.

For comparison, `data3`'s own gallery omits three group variants that only `data3` draws: `44_b_b`, `60_e_b` and `216_a_b`, all in `data1` only. It also omits `30_d`, the same 18 cut-ins, and 131 effects and backdrops. `data4`'s gallery lists `siro`, `mask_a` and `mask_b`, which `data3`'s does not.

## Not verified

- **Whether a `<layer>` draw unlocks a gallery entry.** `21_f` and `250_c` are drawn only as `<layer>`. 110 of `data3`'s and 97 of `data4`'s gallery variants are also drawn only as `<layer>`. So either `<layer>` draws unlock entries, or both galleries have entries that never unlock. Which draw tags reach `MalieSystem_CGMode_EntryCheck` in `libmalie.so` was not traced.
- **Mixed aspect in one row.** How the 18+ gallery viewer shows a 16:9 `data1` picture with no `.tf` beside 4:3 siblings.
- **What else `picture/event/thumbnl/` is for.** Gallery tiles read it (`research/extra-cgs.md`). Every gallery variant in both editions has one, but so do 162 non-gallery pictures in `data1` and 238 in `data4`.
- **Reachability from a new game.** Shown per label from label and function entry points. That each label is reached in play is taken from `research/splice.md` and `research/aa-only-scenes.md`.
- **Intent.** Nothing in the data says why `82_d`, `89_f` and `30_d` were left out of the galleries.
