# Passing the 18+ scenes

`data4` runs 18+ content at 17 places. Each can be passed, 13 of them through `data3`'s own all-ages code. Facts come from offsets, hashes, names and counts. No text, picture or voice of these scenes was read, opened or printed.

Reproduce with `tools all-ages-check <data-dir>`, which plays each cut both ways in marie's engine.

## How the places were found

- **Messages:** both scripts' messages aligned by normalised hash (`research/aa-only-scenes.md`'s rule), 34,492 against 36,525.
- **The script's own marks:** 13 `<scene caption>` tags, 14 `MALIE_SCENE_END` calls and `scene.csv`'s 14 rows.
- **Names only `data4` uses:** every `h*` picture, and voices. All 429 plays of `v_rn*h` voices count as evidence too.
- **A wording score:** naive Bayes word odds, the marked scenes against messages both scripts share, each scene scored by a model trained without it. Above 4 it takes 28 % of the marked scenes' own messages and 0.43 % of the shared ones. It judges runs and counts, never one message.

## The cuts

A cut leaves `data4` at "in" and comes back at "out". Counts are messages.

| Label | In | Out | `data4` | `data3` in its place | `data3` | Sure |
|---|---|---|---|---|---|---|
| `r_3v2` | `0x42851` | `0x418bc` | 283 | none: the way of a failed gate | 0 | gate and label |
| `ka_7_h02` | `0x7bda9` | `0x7c7ea` | 21 | none | 0 | both labels |
| `ka_7_kk_7m` + `ka_7_h12` | `0x892ae` | `0x8b86c` | 195 | `0xc6ce3`-`0xc7b88` | 78 | hash in, label out |
| `ma_7_7_b` + `ma_7_h07` | `0x91492` | `0x92d6f` | 156 | `0xcd956`-`0xcd9ca` | 4 | hash both |
| `ma_7_ma_7c` + `ma_7_h13` | `0x93070` | `0x95554` | 242 | `0xcdcd3`-`0xce538` | 47 | label in, hash out |
| `ma_7_ma_7d` | `0x95967` | `0x95d3b` | 18 | `0xce9b9`-`0xcec34` | 14 | **soft**: `h` voices only, score 0 |
| `ka_8_ka_08b` | `0xa0192` | `0xa01bb` | 0 | none: one picture flash | 0 | label out |
| `ka_8_h03` | `0xa951a` | `0xa9a6e` | 12 | `0xe23c0`-`0xe2659` | 8 | label in, scene end out |
| `ke_8_ke_8a` | `0xaafb2` | `0xab021` | 0 | `0xe3c2a`-`0xe3c6a`: one picture | 0 | same commands around |
| `r_ru_h08` + `r_ru_ru_h01` | `0xba2dc` | `0xbd90a` | 291 | `0xf2f8b`-`0xf39f3` | 60 | label in, hash out |
| `r_ru_h09` | `0xc7a8e` | `0xc9977` | 161 | `0xfdb56`-`0xff5c2` | 140 | hash both |
| `ka_9_h04` | `0xeadca` | `0xeb790` | 20 | `0x120521`-`0x120db6` | 23 | label in, scene end out |
| `ke_10_ke_10e3` | `0x137419` | `0x137ca2` | 40 | `0x16d46c`-`0x16d59a` | 6 | hash both |
| `ke_10_h12` | `0x138e64` | `0x13dd62` | 420 | `0x16e736`-`0x16e7f7` | 3 | hash in, label out |
| `ka_11_h05` / `ka_11_kah2007` | `0x168981` | `0x16f76e` | 565, one of two versions plays | `0x199993`-`0x199d4b` | 23 | hash in, label out |
| `ma_11_11_j` + `ma_11_h10` | `0x184f44` | `0x188a41` | 304 | `0x1af755`-`0x1af772` | 1 | hash both |
| `re_11_11_b` + `re_11_h11`...`h203_2` | `0x197f0e` | `0x19991c` | 144 | `0x1bef24`-`0x1bef7b` | 3 | hash both |
| **Total** | | | **2,872** | | **410** | |

`r_ru_h09`'s way out is late on purpose. 45 messages before it are the same in both scripts, but `data4` shows `h20_c` over them and `data3` shows `324_b`.

`research/aa-only-scenes.md` calls all of `ka_9_ka_09_d` + `ka_9_h04` an all-ages version. Only the first 20 messages of `ka_9_h04` are. Of the 337 after them, 5 score over 4, so the rest is an ordinary rewrite and keeps `data4`'s text.

**Not placed, left as `data4` has them:** `re_8_8_j` (24 messages `data3` lacks, 22 voices of its own, none scoring over 4), `ka_9_ka_09_d`'s 12 voices, and the movies `mv_01e` and `mv_201`, which only `data4` names.

## What the cuts pass over

- **Flags:** only `r_3v2` sets any: `kasumi` = 1 and `ka_hflug` = 1 on one answer, `flug01` = 1 on the other. `kasumi` is read at `r_6_test`, `ka_7_kk_7k` and `ka_7_kk_7n`. `ka_hflug` only picks between two passed scenes, and `flug01` only steers `r_3`. `rusaruka` is stored after `r_ru_h09`'s way out, so it is still set.
- **Choices:** one, in `r_3v2`. Passing it leaves the flags of its second answer, `flug01` apart. The route stays open: `ka_7_kk_7k` then offers its own choice, as after that answer.
- **Jumps:** `re_11_*`'s three tests of `rusaruka` and `ka_11`'s test of `ka_hflug` stand inside their cuts.

## The rule in and out

1. Go in right after the last shared message's `_ms_clear` and its pop, or at a label. The stack is empty there.
2. Come back right after the last replaced message's `_ms_clear`. `data4`'s own commands that lead out of the scene then run and set the stage.
3. A scene picture may still stand over shared text after the way out. The all-ages way then keeps `data3`'s stage, never `data4`'s.

Both ways were compared by what a save holds at up to 40 pages after each cut: standing commands, every variable, music and looping effect.

| Cut | Differs after the way out | Ends |
|---|---|---|
| `r_3v2` | the flags above, `result`, and four of a choice's own scratch variables | stays |
| `ma_7_h07` | `h09_d` against a character, music `22` against none | the next cut, at 11012 |
| `ma_7_h13` | music `22` against none. The run starts cold, so its missing background is no finding | at 11188 |
| `r_ru_h08` | `h19_c` against `h18_a` | at 13908 |
| `r_ru_h09` | music `17` against `21` | the stop 6 messages on |
| `ke_10_ke_10e3` | `h201_a` and its layers against `204_b` | the next cut |
| `ma_11_h10` | music `22` against `24`; a layer left at opacity 0 | music at 26628 |
| `re_11_h11` | `h204_c`, music `22` against `bg_37b`, music `16`, a character | at 27515 |
| the other nine | nothing (`ka_11_kah2007`: an empty character filter) | |

So nothing needs a mend in code.

## The proof

- **Hardest site, `r_3v2`:** both answers and the passed way reach `r_4` with the same stage and music. `engine-sweep --through g_ex,g_all_ages r_3v2` runs on to the title, save check clean, as does the 18+ way.
- **Every cut:** the save check inside the all-ages part is clean, and turning the switch inside either way leaves that way's end unchanged. `r_3v2` has no page of its own to save on, so the through run covers it.
- **Whole routes with the switch off:** `ma_7`, `ke_10`, `re_11` and `r_ru` reach the title, save check clean, no missing sound.

## What "off" does not cover

- **Pictures:** `data4` draws no `h*` picture outside the cuts. `data3`'s versions draw three of their own: `h18_a`, `h21_a` and `h21_b`.
- **Line edits:** outside the cuts 1,314 messages differ from `data3`'s: 999 edits and 315 with no close match. 14 score over 4 (6 and 8), and in 9 of those `data3` has no equally strong line. The shared messages' own rate, 0.43 %, would give about 6.
- **Shared text:** 138 messages both scripts hold also score over 4. Light kept them in the all-ages edition.
- **`data3`'s versions are light's cut, not a clean slate:** 20 of their 410 messages score over 4.

## The build

- **The test:** a jump at each "in" to a stub that reads `g_all_ages`, a global the splice declares. 0 is the game as it is.
- **Added data:** 20,566 B of code before widening, 410 messages (88,224 B, 3,280 B of index) and up to 8,784 B of constants. All 228 voices are in `data1`-`data3`, and `data4` replaces none.
- **Pictures:** `data4` replaces the files of `h18_a`, `h21_a` and `h21_b`. The all-ages way must draw `data3`'s, kept under a second name as `mount_editions` keeps the title folder. The prototype still draws `data4`'s.
- **Read marks:** a mark is the highest message index read under a label, and copied messages have the highest indices of all. One all-ages page would mark its whole 18+ label read, so skip would pass unread 18+ text, and it would open the scene's Extra tile. The shared text after a cut does the same. While the switch is off, a label that holds a cut needs a mark of its own name. Read in the code (`Engine::read_mark`, `segment_read`), not run.
- **Saves:** a save resumes the way it was made in, to that cut's way out. The switch counts from the next cut. An 18+ save's thumbnail can show the scene, so with the switch off a slot whose label holds a cut should show no thumbnail.
- **Backlog:** needs nothing in the script. Entries read before the switch was turned stay.
- **Route locks:** none depends on a passed scene.
- **Extra, off:** hide the Scenes tab. Hide the 22 `h*` groups of `data4`'s list but `h18` and `h21`, which show the 3 pictures `data3`'s list has. List `322` and `324`. Count the percentage over the groups shown.

**Where light's cut cannot be followed:** `r_3v2` and `ka_7_h02` have no counterpart, so the story goes straight on. `ka_8_ka_08b`'s flash is skipped, as `data3` has none.
