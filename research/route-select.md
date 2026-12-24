# Route selection on New Game: from Amantes amentes into the 18+ script

Amantes amentes offers route selection on New Game. The engine half of it exists in the Android `libmalie.so` too. This note covers the dialog, the values it writes, and how the `data3` and `data4` scripts read them.

All facts come from structure, counts, offsets and hashes. No story text or choice text was read into this report.

## Short answers

- **Q1, how it is offered:** New Game opens a native dialog named `route` (`dcsRoute`, laid out by `screen/route/route.svg`). It has six buttons: New Game, one per route (`ma`, `ka`, `ke`, `re`) and Close. It has no unlock flag. On PC, `data3`'s `title.nut` opens it from the New Game button, and the PC ownership check is a stub that returns 1. In `libmalie.so`, the native title screen `kcsTitle` opens it from a title button, and greys out routes the reader has not bought.
- **Q2, what the script does with the pick:** the engine writes the pick into the scenario variable `route` (0 New Game, 1 `ma`, 2 `ka`, 3 `ke`, 4 `re`), sets `f` to 1 and runs `maliescenario`. `f = 1` skips the prologue. The reader still plays the common route with all its choices. `route` is read at 6 branch points. Each one jumps to the same label that the normal choice or affection test would reach. Nothing sets affection variables. The `kasumi` and `kei` flags are set by the target labels themselves.
- **Q3, does `data4` accept the same entry points:** yes. All 12 target labels exist in `data4`, and `data4`'s own branches jump to exactly those labels. But `data4` guards those branches with play-order locks (`g_ex`, `g_ma`) and an extra `ka` commitment from `r_3v2` (`kasumi = 1`). One branch point moved: the `ma`/`re` split now sits at the end of the 18+ scene `ma_7_h07`, not at the end of `ma_7_7_b`. A seventh site matters in `data4`: `ka_7_kk_7n` tests `kasumi` first, so after `r_3v2` a jump to the `ke` side still enters the `ka` route.

## Inputs

| File | SHA-256 |
|---|---|
| `data3.dat` → `data/system/exec.dat` | `1887acb482a0793460e972a78b0501ae16c69298ecae1d72df8df51f9b021a1e` |
| `data4.dat` (r18 patch) → `data/system/exec.dat` | `a2f352d393e6164ae10d6b6518d4b35375e4936aa90f5d41e8f478ef7808b0e9` |
| `screen/route/route.svg` (byte-identical in `data3` and `data4`) | `1534a1bc9787e3f0e8a2a6463a17b30041220b1a203f04096c6259c578619fa1` |
| Android `lib/armeabi-v7a/libmalie.so` | `abe830a29c4847e09b2d497664d2915be934c1cfc9238b7b5ed7f480e3809354` |

Disassembly used the operand table in `research/splice.md` and the opcode names from crskycode's `Script.cs` (`0x0F` PUSHZ, `0x14` ADD, `0x1E` LAND, `0x1F` LOR, `0x21`–`0x26` LT, LE, GT, GE, EQ, NE). Addresses below are ELF virtual addresses in `libmalie.so`.

## Q1: how the choice is offered

**Dialog art and layout.** `screen/route/` holds `route.svg` plus `frame`, `game_root01`, `newgame`, `marie`, `kasumi`, `kei`, `rea`, `trial`, `buy`, `back` and `close` art, each with `_n` (grey) and coloured variants. `data4` ships the same `route.svg` and a texture set whose combined hash matches `data3`'s. So no new art is needed.

The SVG defines 6 `ui:button` elements: `newgame_chk`, `marie_chk`, `kasumi_chk`, `kei_chk`, `rea_chk` and `close_btn`. The five route buttons are check-buttons: "checked" draws the coloured art and "unchecked" draws the grey art.

**PC title screen.** The two `title.nut` files differ in three places that matter here:

| | `data3` | `data4` |
|---|---|---|
| `buttons` list | `prologue newgame load config extra end story` | same without `story` |
| `newgame_btn.onClick` | `MalieSystem.openDialog("route")` | `setFlag("f", 1)` then `playLabel("maliescenario")`, with the `openDialog("route")` line commented out |
| Unlock test | only `extra` is greyed until `g_ex` | same |

So route selection is offered from the first New Game, with no flag. On PC the dialog's ownership function returns 1 (`research/pc-data.md`), so every route is enabled.

**The Android engine.** `libmalie.so` has no Squirrel interpreter: no `getElementById`, `openDialog` or `.nut` strings. Its title screen is the native `kcsTitle` (0xeaef4–0xef000). It loads `title\title.svg` and binds buttons by `%s_btn`. `kcsTitle_open` sets `route` to 0 when the title opens (`SetFlagInt("route", 0)` at 0xee780). One title button calls `MalieSystem_openDialogEx("route")` (0xeee6a–0xeeea2), which dispatches to `dcsRoute_open` (0xe0b4c, loaded at 0x9203a inside `MalieSystem_openDialogEx`, 0x91f44). So on Android, the title screen opens the route dialog natively, and `title.nut` plays no part.

**Purchase gating in `libmalie.so`.** When the dialog is built, a helper at 0xe07ec sets each button's check state:

- `all` = owned `complete`, or owned `marie`, `kasumi`, `kei` and `rea`, or `MalieSystem_isSupporter`.
- New Game is checked when `all` holds. Trial is always checked. Each route is checked when `all` holds or its own item is owned.

The click handler (0xe0d64) does not test ownership. Ownership only changes the art from coloured to grey. Ownership comes from `inapp_isOwnedItem` (0xc7aec).

## Q2: what the script does with the pick

**Engine side.** `dcsRoute_createDialog` (0xe0964) binds 6 names to message ids 10200–10205. The names come from the table at 0x38e1b8: `newgame`, `trial`, `marie`, `kei`, `kasumi`, `rea`. A click on id 10200+n runs this sequence (0xe0d84–0xe0db6):

1. `MalieSystem_SetEnableReturnTitle(1)`
2. `MalieSystem_SetFlagInt("route", table[n])`, with the table at 0x339a98 = `0 0 1 3 2 4`
3. `MalieSystem_SetFlagInt("f", 1)`
4. `MalieSystem_ExtraStory_play("maliescenario")`

So the button-to-value map is: New Game 0, Trial 0, `ma` 1, `ke` 3, `ka` 2, `re` 4. The `trial` name has no button in `route.svg`. `SetFlagInt` looks the name up with `ProcessorMemory_Find` and silently does nothing when the variable is missing (0x856a8).

**Button binding.** `libmalie.so` binds `%s_btn` (it tries `item#<name>` first). The PC exe binds `%s_chk`. The binding loop walks `newgame`, `trial`, `marie`, `kei`, `kasumi`, `rea` and stops at the first name it cannot find (0xe0a3e–0xe0a5e). With the PC `route.svg`, which has `*_chk` ids and no `trial` button, it stops at once, so no route button binds.

**Script side, `data3`.** `route` is class 0 (a scenario variable) at address 0x20. No instruction in `data3` stores it, so only the engine writes it. `a0`, the start-of-game reset, does not clear it. `r_0` tests `f == 0` to play the prologue `r_0_1_pro`, else it jumps to `r_1`.

`route` is loaded at 15 instructions in 6 labels. Each test sits at the label's end, after its text, just before the original test:

| Site | Route test | Otherwise |
|---|---|---|
| `r_6_6_z` | 0 → `r_6_n1`; 1 or 4 → `r_6_6_s`; 2 or 3 → `r_6_6_q` | `r_6_n1`: affection compare of `l_ka`, `l_ke` against `l_ma`, `l_re` → `r_6_6_q` or `r_6_6_s` |
| `ka_7_kk_7k` | 2 → `ka_7_kk_7k2`; 3 → `ka_7_kk_7m` | a choice with two pairs of options, picked by `g_hint` |
| `ma_7_7_b` | 1 → `ma_7_ma_7d`; 4 → `ma_7_ma_7c` | `l_ma >= l_re` → `ma_7_ma_7d`, else `ma_7_ma_7c` |
| `ma_7_ma_7i` | 1 → `ma_7_ma_7i3`; 4 → `ma_7_ma_7i2` | `l_ma >= l_re` → `ma_7_ma_7i3`, else `ma_7_ma_7i2` |
| `ma_7_ma_7j` | 1 → `ma_7_ma_7k`; 4 → `ma_7_ma_7l` | `l_re > l_ma` → `ma_7_ma_7l`, else `ma_7_ma_7k` |
| `ma_7_ma_7m` | 1 → `ma_7_ma_7n`; 4 → `ma_7_ma_7o` | `l_re > l_ma` → `ma_7_ma_7o`, else `ma_7_ma_7n` |

So the route tree is: `r_6_6_q` leads to the `ka`/`ke` split at `ka_7_kk_7k`, and `r_6_6_s` leads to the `ma`/`re` splits in `ma_7`.

**State.** The route jump mimics a choice only by its target. `ka_7_kk_7k2` stores `kasumi = 1` and `ka_7_kk_7m` stores `kei = 1`. Then `ka_7_kk_7n` tests `kasumi`, then `kei`, to enter `ka_8` or `ke_8`. No `l_*` affection variable is loaded after `ma_7_ma_7m`, so skipping the affection tests leaves nothing inconsistent. The `r_ru` side path (`ma_7_ma_7b`: `l_re > l_ma && l_ru == 2`, only once `g_ma` is set) is not overridden by `route` in `data3` either. It returns to `ma_7`, which then skips straight to `ma_7_ma_7e` and past the `ma_7_7_b` test.

**Saves.** `route` is a scenario variable, so saves carry it. The Prologue path does not reset it. `kcsTitle_open` resets it to 0 on every title visit.

## Q3: does the 18+ script accept the same entry points

**Variables.** `data4` has no `route` variable. Its variable memory block is `0x5c8` bytes. So a route pick on the 18+ script is ignored, and the game starts as a normal New Game. A variable at an address above 255 does not fit the one-byte push, so its loads use `0x0D push` rather than `0x11`. A variable appended after `data4`'s `0x5c8`-byte block lands there.

**Play-order locks.** `data4` adds tests that `data3` lacks. They hide some choices until `g_ex` or `g_ma` is set, and they order `ma` before `re`:

| Label | `data4` test |
|---|---|
| `r_1_1_b`, `r_4_4_e`, `r_5_5_b` | `g_ex == 0` skips the choice |
| `r_1_1_g`, `r_2_2_d`, `r_3_3_b`, `r_6_6_m` | `g_ma == 0` skips the choice |
| `r_1_1_b`, `r_6_6_d` | some options are visible only when `g_ex == 1` or `g_ma == 1` |
| `r_3_3_x` | three `l_ka`/`l_ke`/`g_ex`/`g_ma` tests → `r_3v2` |
| `r_6_test` | `g_ex == 0` → `r_6_6_q`; `kasumi == 1` → `r_6_6_q`; then the `data3` affection compare |
| `ka_7_kk_7k` | `kasumi == 1` → `ka_7_kk_7k2`; else a 2-option choice |
| `ma_7_h07`, `ma_7_ma_7i`, `ma_7_ma_7j`, `ma_7_ma_7m` | `g_ma == 0` → the `ma`-side target; then the `data3` affection compare |

`g_ex` is set at `ka_13_13_x`, `ke_13_ke_13u` and `ma_13_13_ed`. `g_ma` is set at `ma_13_13_ed`. `r_3v2` is new common-route content: its choice either stores `flug01 = 1` and returns to `r_3`, or stores `kasumi = 1` and `ka_hflug = 1` and goes on to `r_4`.

**Site mapping.** Each `data3` site has a `data4` counterpart. The counterpart's first condition expression is 8–9 bytes long, and no jump or label lands inside it:

| `data3` site | `data4` site | `data4` condition bytes | Note |
|---|---|---|---|
| `r_6_6_z` end | `r_6_test` | `0x7784e`–`0x77856` | `r_6_6_z` falls into `r_6_test` |
| `ka_7_kk_7k` | `ka_7_kk_7k` | `0x87b59`–`0x87b62` | |
| none | `ka_7_kk_7n` | `0x8bbbf`–`0x8bbc8` | new site, see below |
| `ma_7_7_b` end | `ma_7_h07` end | `0x93040`–`0x93048` | the split moved after the 18+ scene |
| `ma_7_ma_7i` | `ma_7_ma_7i` | `0x9cdeb`–`0x9cdf3` | |
| `ma_7_ma_7j` | `ma_7_ma_7j` | `0x9e3f6`–`0x9e3fe` | |
| `ma_7_ma_7m` | `ma_7_ma_7m` | `0x9f206`–`0x9f20e` | |

**Why a seventh site.** After `r_3v2`, `kasumi` is already 1. A jump to the `ke` side reaches `ka_7_kk_7m`, which stores `kei = 1`. Then `ka_7_kk_7n` tests `kasumi` first and enters `ka_8`, the `ka` route. `ka_7_kk_7n`'s `ka` and `ke` continuations are `ka_7_kk_7o` and `ka_7_kk_7p`. For `ma` and `re`, a stale `kasumi = 1` is harmless: it is only read in `r_6_test` and the two `ka_7` labels, and `ka_hflug` only in `ka_11`.

**Labels that differ.** Every route jump lands on `data4`'s own version of the target, the same label `data4`'s normal path enters. The reader gets the 18+ edition's text. Message-hash comparison per label:

| Label | `data3` strings | `data4` strings | `data3` strings also in `data4` |
|---|---|---|---|
| `r_6_6_q` | 64 | 65 | 63 |
| `r_6_6_s` | 13 | 12 | 10 |
| `ka_7_kk_7k2` | 28 | 28 | 27 |
| `ka_7_kk_7m` | 178 | 102 | 79, then `data4` adds the 18+ label `ka_7_h12` |
| `ma_7_7_b` | 138 | 120 | 111, then `data4` adds `ma_7_h07` (169) |
| `ma_7_ma_7c` | 67 | 0 | `data4` falls straight into the 18+ label `ma_7_h13` (262) |
| `ma_7_ma_7d` | 90 | 90 | 75 |
| `ma_7_ma_7i2` / `i3` | 10 / 3 | 10 / 3 | 9 / 3 |
| `ma_7_ma_7k` / `l` | 21 / 43 | 21 / 43 | 21 / 42 |
| `ma_7_ma_7n` / `o` | 3 / 11 | 4 / 10 | 2 / 8 |

**`ma_7_h07` sits on both paths.** In `data4`, both the `ma` and the `re` path play `ma_7_h07` before the split. A test at `ma_7_7_b`'s end, where `data3` splits, would skip it.

## What our engine does (aa-4)

- **Tests:** the old port's six, behind the 18+ script's own locks (`format::splice`, `ROUTE_SITES`).
- **PC dialog (`dcsRoute`, static read):** opens under `center1` over 0.5 s (`0x4f0b9a`), keeps the title's track (`0x4f0bd6`), focuses New Game (`0x4f0bc6`). A press writes `route`, sets `f` to 1 and plays `maliescenario` (`0x4f065c`-`0x4f0685`).
- **Ours differs:** a locked route is grey and takes no input; New Game opens no dialog while every route is locked.
- **Assumed:** the close runs under `center2`; the arrows step in the file's order. Close is no tab stop, so the pad closes with Cancel.
