# Reaching every route ending

Static analysis of the spliced 18+ script. Marie's Rust patcher (`crates/exec/src/splice.rs`) builds that script from `data4` plus `data3`'s `re_13_2` and five extras (`research/splice.md`). The splice also brings in `data3`'s `route` tests, which `data4` lacks, checked against measured runs. Labels, variables, counts and ids only.

## Short answers

- **Structure:** one common route (`r_1`–`r_6`, about 8,000 pages) splits at `r_6_test` into a `ka`/`ke` side (`ka_7`) and a `ma`/`re` side (`ma_7`). There are 6 ending points: `ka_13_13_x`, `ke_13_ke_13u`, `ma_13_13_ed`, `re_13_13_f` (gate fails), `re_13_13_ed` and `re_13_2_re_13_2end`.
- **Order:** a fresh install reaches only `ka` or `ke`. Either ending sets `g_ex`, which opens `ma`. `ma_13_13_ed` sets `g_ma`, which opens `re` and the side path `r_ru`. `re_13_13_ed` also needs `r_ru`. In `data3`, `re_13_2` needs `ru_flug == 0` and `makina == 2`. `data4` has no `makina`, so the gate the spliced script uses is a splice decision these notes do not settle.

## Inputs and method

The spliced PC script built from `data3` (`1887acb4…`) and `data4` (`a2f352d3…`) has 889 labels (643 named) and 42,024 messages, SHA-256 `451777c0…`. A scratch decoder rebuilt each branch condition. A label-level walker then ran the control flow with given variables and choice answers, counting `_ms_message` calls. One message is one page.

## 1. Route and ending structure

### Play-order locks

| Lock | Where | Effect while the flag is 0 |
|---|---|---|
| `g_ex` | `r_1_1_b`, `r_4_4_e`, `r_5_5_b` | choice skipped, to `r_1_1b_b1`, `r_4_4_e_a1`, `r_5_5_c` |
| `g_ma` | `r_1_1_g`, `r_2_2_d`, `r_3_3_b`, `r_6_6_m` | choice skipped, to `r_1_1_h1`, `r_2_2_f1`, `r_3_3_c1`, `r_6_6_o` |
| options | `r_1_1_b` | options 0 and 2 need `g_ma`, option 1 needs `g_ex`, option 3 always shows |
| options | `r_6_6_d` | option 1 needs `g_ex` |
| `g_ex` | `r_6_test` | always `r_6_6_q`, the `ka`/`ke` side |
| `g_ma` | `ma_7_h07`, `ma_7_ma_7i`, `ma_7_ma_7j`, `ma_7_ma_7m` | always the `ma` target |
| `g_ma` | `ma_7_ma_7b` | no `r_ru` |

`g_ex` is set at `ka_13_13_x`, `ke_13_ke_13u`, `ma_13_13_ed` and `re_13_2_re_13_2end`. `g_ma` is set at `ma_13_13_ed` only. In the spliced script the other `re` endings set neither. In `data3`, the failed `re_13_2` gate at `re_13_13_f` stores `g_ex = 1` (`research/aa-only-scenes.md`).

### Branch points

| Site | Test, in order |
|---|---|
| `r_3_3_x` | `g_ex == 0 && l_ka == 1 && l_ke == 0`, or `g_ma == 0 && l_ka == 2 && l_ke == 0`, or `l_ka == 3` → `r_3v2` |
| `r_3v2_3_x` | choice 0 → `r_3v2_h01` (`kasumi = 1`, `ka_hflug = 1`, then `r_4`). Choice 1 → `flug01 = 1`, back to `r_3` |
| `r_6_test` | `g_ex == 0` → `r_6_6_q`. `kasumi == 1` → `r_6_6_q`. `route` 1/4 → `r_6_6_s`, 2/3 → `r_6_6_q`. Else `(l_ka ≥ l_re && l_ka ≥ l_ma) \|\| (l_ke ≥ l_re && l_ke ≥ l_ma)` → `r_6_6_q`, else `r_6_6_s` |
| `ka_7_kk_7k` | `kasumi == 1` → `ka_7_kk_7k2`. `route` 2 → `k2`, 3 → `ka_7_kk_7m`. Else choice 0 → `k2` (`kasumi = 1`), 1 → `kk_7m` (`kei = 1`) |
| `ka_7_kk_7n` | `kasumi == 1` → `ka_8`. `kei == 1` → `ke_8` |
| `ma_7` | `rusaruka == 1` → `ma_7_ma_7e`, past `ma_7_7_b`, `ma_7_h07` and `ma_7_h13` |
| `ma_7_ma_7b` | `g_ma == 1 && l_re > l_ma && l_ru == 2` → `r_ru` (sets `rusaruka`, returns to `ma_7`) |
| `ma_7_ma_7m` | after the lock and `route`: `l_re > l_ma` → `re_8`, else `ma_8` |
| `re_8_8_d` | choice 1 → `re_8_8_f`, which sets `ru_flug = 1` **only while `rusaruka == 1`** |
| `re_10_re_10c` | choice 1 → `re_save = 1` |
| `re_13_13_q` end | `data3`: `ru_flug == 0` and `makina == 2` → `re_13_2`. The spliced script's gate (`g_hint` and `ru_flug == 0`) is a splice decision, not engine behaviour |
| `re_13_13_f` end | `ru_flug == 1 && re_save == 1` → `re_13_13_ed`, else `MALIE_END` |

`l_ru` rises only through `r_1_1_b` option 2 and `r_3_3_b` option 1. Both are choices that exist only while `g_ma` is set. So `l_ru == 2`, `r_ru` and `re_13_13_ed` all wait for the `ma` ending. `a0` resets every affection and route flag, but not `route` or `f`.

### Endings

| Ending label | Credits movie | Needs | Flags it sets |
|---|---|---|---|
| `ka_13_13_x` | `ed_2b` | `kasumi = 1` at `ka_7_kk_7n` | `g_ex` |
| `ke_13_ke_13u` | `ed_3` (in `ke_13_ke_13t`) | `kei = 1`, `kasumi = 0` | `g_ex`, `g_segen` |
| `ma_13_13_ed` | `ed_1b` (in `ma_13_13_z3`) | `g_ex`, `ma` side | `g_ex`, `g_ma`, `g_amor` |
| `re_13_13_f`, gate fails | `ed_4` | `g_ma`, `re` side | none |
| `re_13_13_ed` | after `ed_4` | `r_ru`, `re_8_8_d` 1, `re_10_re_10c` 1 | `g_ru`, plus `g_amanti` once `g_re_13_2` is set |
| `re_13_2_re_13_2end` | `ed_4b` (in `re_13_2_tr5`) | spliced gate: `g_hint`, `ru_flug == 0` (`data3`: `ru_flug == 0`, `makina == 2`) | `g_re_13_2`, `g_ex`, plus `g_amanti` once `g_ru` is set |

Every run also sets `g_wolf` (`r_1_1_j`) and `g_morgen` (`r_6_6_r` or `r_6_6_t`). The script has 20 story choice sites, plus `re_ed_b` in the extras. Every label named in this report opens with `MALIE_LABLE`.

The 14 rows of `extra/scene.csv` need these paths: `r_3v2_h01` and `ka_11_h05` need `r_3v2`. `ka_11_kah2007` needs `ka` without it. `ka_7_h12` and `ke_10_h12` need `ke`. `ma_7_h13` and `re_11_h11` need `re` without `r_ru`. `r_ru_h08` and `r_ru_h09` need `r_ru`. `ma_7_h07` needs `ma` or `re` without `r_ru`. Four rows are not in that walk, and the Vita3K runs below place them. `ka_7_h02` played in both R1 (`ka`) and R2 (`ke`). `ka_8_h03` and `ka_9_h04` played only in R1. `ma_11_h10` played only in R3 (`ma`).

## 2. Cheapest faithful entry per ending

Pages come from the walker.

| Ending | From New Game | From the branch label | Last chapter only |
|---|---|---|---|
| `ka_13_13_x` | 13,741, or 13,880 through `r_3v2` | `ka_7`, `kasumi=1`: 5,727 | `ka_13`: 1,394 |
| `ke_13_ke_13u` | 16,109 | `ka_7`, choice 1: 8,095 | `ke_13`: 1,691 |
| `ma_13_13_ed` | 15,000, `g_ex=1` | `ma_7`, `g_ex=1`: 7,005, no choices | `ma_13`: 2,011 |
| `re_13_13_f` | 14,619, `g_ex=1,g_ma=1` | `ma_7`, `route=4`: 6,614 | `re_13`: 1,234 |
| `re_13_13_ed` | 15,554 | `ma_7_ma_7b`, `l_re=1,l_ru=2`: 7,535 | `re_13_13_f`, `ru_flug=1,re_save=1`: 228 |
| `re_13_2_re_13_2end` | 15,254–16,070 | `re_13_13_q`, `g_hint=1`: 1,541 | same |

A branch-label entry is faithful when it sets every scenario variable the later labels read. `ka` needs `kasumi`, plus `ka_hflug` for `ka_11_h05`. `ke` needs `kasumi = 0`. `re` needs `rusaruka`, `re_birth`, `ru_flug` and `re_save`. `f_ke` is never stored, so it stays 0. The one known difference is the message frame: a mid-route label starts with the engine's default frame.

**Choices and hidden options.** Up and Down move the choice cursor, and Cross confirms the focused option (`research/controls.md`). Hidden options make cursor position differ from the result index: with `g_ex` set and `g_ma` clear, `r_1_1_b` shows options 1 and 3 only. A choice answer is therefore a result index, not a cursor position.

## Side findings

- **`ru_flug` is conditional.** `re_8_8_f` stores `ru_flug = 1` only while `rusaruka == 1`. In practice, a `re` run without `r_ru` always reaches `re_13_2` under the spliced gate.
- **A `ma` pick can play `r_ru`.** `ma_7_ma_7b` has no route test. With `g_ma` set, `l_re > l_ma` and `l_ru == 2`, a `ma` pick plays `r_ru` and then the `ma` route. Amantes amentes behaves the same way (`research/route-select.md`, Q2).


## Runs

Measured runs from the branch labels in the table above confirmed the static walk. Every run is a harness scenario in Vita3K, on Debug builds of the branches that landed as 95da2f3 (R1), 9d5d1a9 (`re_13_2`, `ka_11` and extras runs) and ac8c55e (R2 to R5, and R1 rerun on all five archives). No run was repeated on hardware. Evidence sits in `~/.cache/marie/evidence/126/` and `127/` (scenario logs and markers).

A run's page count is its `page new` markers: the harness hook on `MalieSystem_IncReadPage` (0x90880) marks each page the reader passes, as `new` when it sat beyond the label's read count. The static table counts the walker's message pages instead. R1 logged 14,038 `page new` and 13,882 `page clear` markers (`Message_onClear`). The walker gives 13,880 for the same path. Which engine event the extra 156 `page new` markers stand for is unsettled.

- **Ending flags persist.** An ending's flag reaches `system.dat` through `MalieSystem_End`'s save, with no config close needed. After `ka_13_13_x` the next boot read `g_ex 1` at the title. After `ma_13_13_ed` the next boot read `g_ma 1`. `g_pro` also survives.
- **Both orders set `g_amanti`.** `re_13_2_re_13_2end` entered with `g_ru=1` ends with `g_ex 1`, `g_amanti 1`, `g_re_13_2 1` and `ru_flug 0`, in 1,554 pages. `re_13_13_ed` entered via `re_13_13_f` with `ru_flug=1,re_save=1,g_re_13_2=1` ends with `g_amanti 1` and `g_ru 1`, in 229 pages.
- **`ka_11` with `kasumi=1,ka_hflug=0`** goes to `ka_11_kah2007`, then `ka_12`, in 730–736 pages.
- **Extras.** `r_we_tr11` 521 pages, `r_mor_tr12` 898, `r_ver_tr20` 1,515, `ma_ed_b` 729. `re_ed_b` answer 0 ends at `re_ed_c` (362), answer 1 at `re_ed_d` (387, of which 268 already read). No extra changes a flag.
- **The walker's per-label counts overstate.** A per-label span count gives `re_ed_d` 165 messages, dead branches included. A walk from `re_ed` with answer 1 gives 119, which the run matches.
- **New Game to `ka_13_13_x`** with `r_1_1_f` 0, `r_2_2_i2` 1, `r_3_3_f` 0–4 once each, `r_3v2_3_x` 0, `r_4_4_c` 0, `r_4_4_f` 0, `r_6_6_d` 0, `r_6_6_i` 0: 166 labels, the last `ka_13_h_end` then `ka_13_13_x`. Flags at the end: `g_ex 1`, `g_wolf 1`, `g_morgen 1`, `kasumi 1`, every other flag 0. Skip stays on through movies and every choice, and turns off only at the story end.
- **`ma_13_13_r2` opens a second movie while one plays.**

| Run | Entry | Labels, movies | Pages | Ending flags |
|---|---|---|---|---|
| R1 | New Game, `route 0` | 166, 35 | 14,038 | `g_ex 1`, `kasumi 1` |
| R2 | `ka_7`, `ka_7_kk_7k` 1, `ke_8_ke_8e` 0, `ke_12_ke_12h` 0 | 104, 26 | 8,095 | `g_ex 1`, `g_segen 1`, `kasumi 0`, `kei 1` |
| R3 | `ma_7`, `g_ex=1` | 107, 38 | 7,005 | `g_ex 1`, `g_ma 1`, `g_amor 1` |
| R4 | `ma_7`, `g_ex=1,g_ma=1,l_re=1`, `re_8_8_d` 0, `re_10_re_10c` 0 | 101, 21 | 6,614 | `g_ru 0`, `rusaruka 0`, `ru_flug 0`, `re_save 0` |
| R5 | `ma_7_ma_7b`, `g_ex=1,g_ma=1,l_re=1,l_ru=2`, `re_8_8_d` 1, `re_10_re_10c` 1 | 100, 20 | 7,535 | `g_ru 1`, `rusaruka 1`, `ru_flug 1`, `re_save 1` |

R5 passes `r_ru`, then `re_8_8_f` after answer 1 at `re_8_8_d`. R4 keeps `g_hint 0`, so `re_13_13_q` goes on to `re_13_13_f`.
