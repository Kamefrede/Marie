# Amantes amentes-only main-story scenes

Outside the five extras and `re_13_2`, the Amantes amentes script has exactly one main-story scene that the 18+ script lacks. It is a 45-message block at the end of `re_13_13_e2`, on `re`'s `re_13_13_f` ending, just before the credits.

All facts come from structure, counts and hashes. No story text was read into this report. Opcodes and operand sizes are the ones in `research/splice.md`.

## Short answers

- **Q1, the `re_13_13_f` ending:** both scripts have it. In both, `re_13_13_f` ends with the credits movie (`ed_4b` in `data3`, `ed_4` in `data4`). It then runs `re_13_13_ed` only when `ru_flug == 1` and `re_save == 1`. The two `re_13_13_ed` copies hold 34 shared strings, with 3 single-line edits. `data3` adds one string, in the branch that sets `g_amanti`. The scene `data4` really lacks sits *before* the credits: a 45-message block at the end of `re_13_13_e2`.
- **Q2, the five `data3`-only labels:** none is a missing scene. `re_10_z4` and `re_13_z4` are the join points after two choices, and `data4` inlined their text into `re_10_test` and `re_13_13_p`. `r_3`'s text moved to `data4`'s new sub-label `r_3_3_a`. `ma_7_ma_7c` and `r_ru_ru_b` are the all-ages versions of passages that `data4` replaced with 18+ scenes (`ma_7_h13`, and `r_ru_h08`, `r_ru_ru_h01`, `r_ru_h09`).
- **Q3, added runs inside shared labels:** only one block is a pure addition: `re_13_13_e2`, 45 strings and 35,662 B, with nothing in its place in `data4`. The next largest runs (`ka_9_ka_09_d`/`ka_9_h04`, `ka_7_kk_7m`, `ka_8_h03`) are all-ages versions that `data4` swapped for 18+ text. Everything else is scattered line edits: 283 labels, median 3 strings each.
- **Q4, self-containment:** the `re_13_13_e2` block is self-contained. It has no jumps, loads only `malie`, calls 10 shared functions, and its 96 voice files and 3 event pictures all resolve. At `data4` `VM_CODE` offset `0x232363`, where the block would sit, the instruction is a 5-byte `push 3000` on an empty stack.

## Inputs

The same files as `research/splice.md`:

| File | SHA-256 |
|---|---|
| `data3.dat` → `data/system/exec.dat` | `1887acb482a0793460e972a78b0501ae16c69298ecae1d72df8df51f9b021a1e` |
| `data4.dat` (r18 patch) → `data/system/exec.dat` | `a2f352d393e6164ae10d6b6518d4b35375e4936aa90f5d41e8f478ef7808b0e9` |

The linear sweep reproduces `research/splice.md`: 899,913 instructions in `data3` and 808,242 in `data4`, with every label on an instruction boundary. Grouping message pushes by the nearest preceding named label gives 482 and 443 labels with text, and 39,944 and 36,525 referenced strings.

**Method.** Strings are compared by a normalised hash. The SHA-1 is taken after stripping voice tags (`07 08 … 00`), keeping ruby bases and dropping control characters. A string is "`data3`-only" when its normalised hash occurs nowhere in `data4`. Per label, `difflib` aligns the two hash sequences. Each changed block is then scored by its `data3`-only and `data4`-only bytes. A block with many `data3`-only bytes and almost no `data4`-only bytes is an addition. A block with similar amounts on both sides is a rewrite.

**A VM fact.** The variable table's fourth `u32` is not always 1. `music_mode` has 2 there and the same address as a scenario variable (`l_ke` in `data3`, `re_save` in `data4`). It is a function symbol, not a variable. Address-to-name maps must skip entries whose fourth field is not 1.

## Q1: the `re` ending, `data3` against `data4`

String counts per label, with the `difflib` blocks (e = equal, r = replace, d = `data3` only):

| Label | `data3` | `data4` | Alignment |
|---|---|---|---|
| `re_13_13_q` | 188 | 188 | 4 single-line edits |
| `re_13_13_d` | 159 | 159 | 2 single-line edits |
| `re_13_13_e` | 62 | 61 | 2 small edits |
| `re_13_13_d2` | 224 | 224 | 1 single-line edit |
| `re_13_13_e2` | 80 | 34 | 5 single-line edits, then **d46** |
| `re_13_13_f` | 194 | 194 | 1 single-line edit |
| `re_13_13_ed` | 35 | 34 | 3 single-line edits, then d1 |

**After the credits.** The code after the credits movie is identical in shape:

| | `data3` | `data4` |
|---|---|---|
| Credits call | `MALIE_MOVIE ed_4b` at `0x25bffe` | `MALIE_MOVIE ed_4` at `0x234ea6` |
| Gate | `ru_flug == 1 && re_save == 1` → `re_13_13_ed` | same |
| Gate fails | store `g_ex = 1`, `MALIE_END` | `MALIE_END` |
| `re_13_13_ed` | 34 shared strings. Then stores `g_ru`. Unless `g_amanti` is set or `g_re_13_2` is clear, stores `g_amanti` and shows 1 extra message (index 38590). Then `re_13_re_13end` stores `g_ex` and ends | the same 34 strings, no flag stores, `MALIE_END` |

Both editions set the gate variables at the same points: `ru_flug` in `re_8_8_f`, only while `rusaruka == 1`, and `re_save` in `re_10_10_d1`. The `re_13_13_f` ending `re_13_13_ed` is therefore in both scripts, under the same gate. The extra message 38590 sits next to the `g_amanti` store, which unlocks the `re_ed` extra. It belongs with the extras' unlock flags, not with the main story.

**Before the credits.** `re_13_13_e2` has no jumps, so `data3` plays its tail unconditionally and falls through into `re_13_13_f`. The two scripts agree up to message 38315 (`data3`) and 36297 (`data4`). Both then run `_ms_out`, `_ms_pause`, `_ms_out`, `_ms_page` and `_ms_clear`. At that seam:

- `data4` (`0x232363`–`0x232382`): `push 3000; MALIE_SOUNDSTOP`, a tag, `push 4000; MALIE_WAIT`, then the `re_13_13_f` label.
- `data3` (`0x2580f4`–`0x25950b`): a sound stop, a fade to black and a wait. Then messages 38316–38360 with 96 voice lines and event CG `301_a`/`301_b`/`301_c`. Then the same sound stop, tag (hash `08f5df2b`) and wait as `data4`. Then message 38361 and `re_13_13_f`.

Message 38361 is a common 16-byte string that also appears in 11 other `data4` scenes. So the new content is exactly messages 38316–38360.

Two more facts mark this block as an Amantes amentes addition. Event CG `301_*` is used nowhere else in either script. `data3`'s `extra/cg.csv` lists it as row 158 (`cg,301_a,301_b,301_c`), and `data4`'s `cg.csv` has no `301` row. The pictures live only in `data1`.

## Q2: the five `data3`-only labels

| Label | `data3` strings | In `data4` | Where the text went | Reached by |
|---|---|---|---|---|
| `re_10_z4` | 10 | no label | All 10 inlined at the end of `re_10_test` | Both answers of the `re_10_test` choice. `re_10_z2` increments `makina` and jumps here, `re_10_z3` falls through |
| `re_13_z4` | 7 | no label | Inlined at the end of `re_13_13_p` (4 unique, 3 repeated) | Both answers of the `re_13_13_p` choice. `re_13_z2` increments `makina` and falls through, the other answer jumps here |
| `r_3` | 7 | label, 0 strings | 5 in `r_3_3_a`, 2 edited into 1 | `r_2_2_l` ends with `jmp r_3`. `data4`'s `r_3` adds a `flug01 == 1` branch to `r_3_3_x_x`, else `r_3_3_a` |
| `ma_7_ma_7c` | 67 | label, 0 strings | 19 in `ma_7_h13`, 5 repeated, 1 elsewhere, **42 absent** (8,724 B) | `ma_7_7_b` when `l_ma >= l_re` fails. `data4` keeps the gate, adds a `g_ma` test, and falls from the empty label into `ma_7_h13` (262 strings) |
| `r_ru_ru_b` | 952 | label, 0 strings | 651 in `r_ru_ru_h01`, 45 in `r_ru_h09`, 29 in `r_ru_h08`, 107 repeated, **119 absent** (23,630 B) | Fall-through from `r_ru_ru_a`. `data4` falls from the empty label into the three 18+ labels (1,203 strings) |

Combined alignments confirm the first three. `re_10_test + re_10_z4` against `data4`'s `re_10_test` differs by 3 single-line edits and 1 dropped string. `re_13_13_p + re_13_z4` against `re_13_13_p` differs by 1 dropped string. `r_3` against `r_3_3_a` differs by one edit. `data4` simply removed the two choices and kept the shared continuation.

The last two hold text that `data4` lacks. But in each case `data4` has a longer 18+ passage at the same point in the flow. The absent strings form runs of at most 26 (`r_ru_ru_b`) and 25 (`ma_7_ma_7c`). They are the all-ages versions of those scenes, not added scenes.

## Q3: runs of `data3`-only strings inside shared labels

Every changed block with at least 5 `data3`-only strings, grouped. Bytes are UTF-16 string bytes.

| Block | `data3`-only | `data4`-only at the same spot | Kind |
|---|---|---|---|
| `re_13_13_e2`, messages 38316–38360 | 45 strings, 35,662 B, one run | 0 | **Addition** |
| `ka_9_ka_09_d` + `ka_9_h04` | 307 strings, 117,188 B, runs ≤ 32 | 223 strings, 83,272 B | All-ages version of the 18+ `ka_9_h04` |
| `ka_7_kk_7m` (last 78 strings) | 80 strings, 16,134 B, runs ≤ 16 | 188 strings in `kk_7m` + `ka_7_h12` | All-ages version of `ka_7_h12` |
| `ka_8_h03` | 15 strings, 11,554 B | 17 strings, 14,064 B | All-ages version |
| `re_11_11_b`, `ma_7_7_b`, `ma_7_ma_7d` | 5–9 strings, ≤ 2,200 B each | 1–8 strings | Line edits |
| 26 other blocks (`ma_10_m_10b`, `ka_11`, `ma_11_12_b`, …) | 5–10 strings each | about the same count, bytes within ±20 | Line re-splits |

`ka_8_ka_08b` looks like a 197-string deletion in a plain alignment, but the text moved to `data4`'s new sub-label `ka_8_ka_08_01`. Combined, the two differ by one edit.

**Budget.** `data3` holds 6,743 strings (2.34 MB) whose normalised hash is absent from `data4`. All of them fall into the classes above:

| Class | Strings | Bytes |
|---|---|---|
| Five extras | 3,808 | 993,112 |
| Scattered edits in 283 shared labels (median 3, max 33 per label) | 1,348 | 803,746 |
| `re_13_2` | 977 | 331,298 |
| All-ages versions of 18+ scenes | 563 | 177,230 |
| `re_13_13_e2` block | 45 | 35,662 |
| `r_3` edits | 2 | 1,404 |

## Q4: is the `re_13_13_e2` block self-contained

**Self-containment.** Facts for `data3` `VM_CODE` `0x2580f4`–`0x25950b` (5,143 B, 1,878 instructions):

- **Jumps:** none.
- **Variables:** `malie` only (96 loads). `malie` sits at `0x4c4` in `data3` and at `0x4a4` in `data4`, as for the extras.
- **Functions:** 10, all with matching ids: `_ms_message`, `_ms_out`, `_ms_pause`, `_ms_page`, `_ms_clear`, `tag`, `MALIE_SOUND`, `MALIE_SOUNDSTOP`, `MALIE_WAIT`, `FrameLayer_SendMessage`.
- **Messages:** 46 (38316–38361), all pushed with `0x0D`. 45 are new. 38361 matches an identical `data4` string.
- **VM_DATA:** 115 distinct constants (3,552 B). 109 (3,150 B) are absent from `data4`. 7 of the block's constant pushes use the narrow form, which `data4`'s larger VM_DATA would need as `0x0C`.
- **Assets:** all 96 voice files exist in `data1`/`data2`. Event pictures `301_a`, `301_b` and `301_c` exist only in `data1`. `data4` does not override them, so in 18+ mode they draw at 16:9 without a `.tf` sidecar, like the 3,664 `data1`-only assets of the extras. The block's two transition masks, `mask1` and `mask2`, exist as files only in `data4` (`picture/mask/`). The Android engine draws named masks in code and never reads `picture/mask/*.png` (`research/libmalie.md`), so those files do not decide whether the masks work in either mode.

**Seam.** At `data4` `0x232363` the stack is empty (the previous instruction is a `pop`). The instruction there is `0d b8 0b 00 00` (`push 3000`), 5 bytes, exactly the size of `jmp` (`00` + `u32`). No jump and no label points into `0x232363`–`0x232381`. `data4`'s `VM_CODE` ends at `0x23615d` with `system_onInit`. `re_13_13_f` starts at `0x232382` and opens with a 9-byte `pstr re_13_13_f; call out_debug; pop`.

**Gallery.** `data4`'s `extra/cg.csv` differs from `data3`'s: a category first column (`other`) and 9 columns, against `cg` and 11. `data4` expects a 128×96 thumbnail under `extra/thumbnail/`. `data1` ships only a `picture/event/thumbnl/301_a.png`. The engine marks a CG seen when it is drawn.

**Saves.** A save stores a `VM_CODE` offset, so a save made inside a label is tied to that script's layout.

**Not a missing scene.**

- **The all-ages versions** (`ka_9_*`, `ka_7_kk_7m`, `ka_8_h03`, `ma_7_ma_7c`, `r_ru_ru_b`) are alternatives to 18+ scenes at the same point in the flow. Offering both would mean a new "all-ages scenes" mode with its own branches. That is a content decision, not a missing scene.
- **The five labels** need nothing: their text is already in `data4`, or it is an all-ages version.
