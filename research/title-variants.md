# Title variants by routes cleared

This note follows `research/feature-gaps.md` section 3. It works out which editions the title layouts in the game files belong to, and which clear states the script can tell apart.

Facts come from file structure, hashes and engine code. No story text, CG or movie content went into this note.

## Short answers

| Question | Answer | Confidence |
|---|---|---|
| Which edition is each layout | `data3` title: **Amantes amentes**. `data4` title: **Acta est Fabula HD**. `title.new`: **Interview with Kaziklu Bey**, a 2016 spin-off. `title.old`: **Tenmon Dokei no Aria**, a 2015 game by the brand Campus, not Dies irae | high: each logo spells its own name |
| Which clear states differ | The `ke` (`g_segen`), `ma` (`g_ma`, `g_amor`) and `re` (`g_ru`) routes each have a flag in the spliced 18+ script. The `ka` route has none of its own | high: read from `research/splice.md` |
| Progression | two stages: Acta est Fabula HD until the `re` route is cleared, then Amantes amentes | content recommendation |

## Inputs

| File | SHA-256 |
|---|---|
| Android `lib/armeabi-v7a/libmalie.so` | `abe830a29c4847e09b2d497664d2915be934c1cfc9238b7b5ed7f480e3809354` |
| `data3` `screen/title/title.svg` | `287986e29561458e28e3afebb111306ca0f9d00aa5b051b20a94e80adb543ec7` |
| `data4` `screen/title/title.svg` | `adf75660f9f8ab5e1a345dc3dc9f59fc61083c75c971c16105528b3ea3828fae` |
| `data4` `screen/title.new/title.svg` | `ee3e9e0f998843235165cda6d71f1b1e406ae3222b9f9fc63aaa86d90cbb859f` |
| `data4` `screen/title.old/title.svg` | `b32ae5b05bd9d0b45c90ca0d06f5f1fd0e28c1f83906cb04e8b713477e98967e` |
| `data4` `screen/data/screen/title/title.svg` (stray) | `757b247fa6deca5af24b3d83a200ab90fe6b87c987a83a56c31fd51f4f14de6b` |
| Android `assets/data.dat` `data/screen/title/title.svg` | `01be6589c1ae86b60f5568ceec160c92cf61f062fc753c1ea5c971e9ccca1284` |

Addresses in `libmalie.so` below are plain ELF virtual addresses, as in `research/libmalie.md`.

## 1. Which edition each layout belongs to

The logo picture (`title.dzi`, level 0) names its game in Latin letters. The match needs no public screenshot.

| Layout | Logo size | Edition | Release |
|---|---|---|---|
| `data3` `screen/title` | 752×348 | Amantes amentes | the PC Amantes amentes title |
| `data4` `screen/title` | 756×340 | Acta est Fabula HD | the 18+ patch |
| `data4` `screen/title.new` | 1020×232 | Dies irae ~Interview with Kaziklu Bey~ | light, 2016 (PC 2019) |
| `data4` `screen/title.old` | 807×348 | Tenmon Dokei no Aria | Campus, 2015 |
| Android `data/screen/title` | 749×344 | Amantes amentes | the Android build |

- **`title.new` and `title.old` are template leftovers.** Their `title.nut` files share the `as`, `award` and trial code with the `data3` and `data4` nuts, so all four descend from one engine template. Neither is a Dies irae main edition. `title.old` is not a light game at all.
- **The two Dies irae titles differ in art, not in layout.** Both are 640×360 with the same button names. The `data4` title adds `flame`, and `_c`/`_d` button states. `copyright` and the `_n` tiles of `config`, `load`, `newgame` and `prologue` are byte-identical.
- **The stray `data4` copy is a hybrid, not a fifth edition.** `screen/data/screen/title/` holds 12 DZI. Its `frame`, `title` and `light` tiles equal `data3`'s, and its `end` and `extra` tiles equal `data4`'s.

## 2. Which clear states differ

The spliced 18+ script carries these flags at the route endings. All are class-3 globals, so `GLVL` in `savedata/system.dat` keeps them across boots (`research/settings-toggle.md`).

| Flag | Set at | Source | Means |
|---|---|---|---|
| `g_ex` | `ka_13_13_x`, `ke_13_ke_13u`, `ma_13_13_ed` | `data4` | `ka`, `ke` or `ma` route cleared |
| `g_segen` | `ke_13_ke_13u` | `data3` | `ke` route cleared |
| `g_ma` | `ma_13_13_ed` | `data4` | `ma` route cleared |
| `g_amor` | `ma_13_13_ed` | `data3` | `ma` route cleared (same point as `g_ma`) |
| `g_ru` | head of `re_13_13_ed` | `data3` | `re` route cleared |

`data3` also sets `g_wolf` and `g_morgen` at common-route labels (`research/splice.md`, "Unlock flags"). So **the `ke`, `ma` and `re` routes each have their own flag** in the spliced script. In `data4` alone, a `ke` clear cannot be told from a `ka` clear.

**The `ka` route.** No flag is the `ka` route's alone. `g_ex && !g_segen && !g_ma` is true only while `ka` is the one route cleared. Once a second route is done, nothing records whether the `ka` route was among them.

## 3. The engine already swaps the title frame

`kcsTitle_updateFrame` (`0xeaef4`) runs at the end of the title setup (`0xee3d4`). When `MalieSystem_isSupporter()` is true, it calls `SVGLayer2_UI_SetXLinkHref(layer, 0x2712, "#frame_cf")`. The setup binds `frame` as UI id `0x2712`. The Android title defines `frame_normal` and `frame_cf` in `<defs>` and draws `<use id='frame' xlink:href='#frame_normal'/>`. So Android already varies the title, for supporters, by swapping one `use`.

That path changes only `frame`. The two Dies irae titles also differ in `logo`, `light`, `flame` and two buttons, and `logo` has no UI binding. So the frame swap alone cannot turn one Dies irae title into the other.

**Content note.** A progression built only from the two Dies irae titles needs no `ka` route flag: Acta est Fabula HD (`data4`) by default, Amantes amentes (`data3`) once `g_ru` is set. The Kaziklu Bey title belongs to another game, and the Aria title to another brand, so neither fits a route stage. The "Complete Edition" fan mod (posted by MinuteRegular716 on r/visualnovels) ships its first three titles, the releases Also sprach Zarathustra, die Wiederkunft, Scharlachrot Grün. Those three have no art in the game files.

## Side findings

- **Unbuilt hover art in both Dies irae titles.** Both `title.svg` files reference `config_o`, `load_o`, `newgame_o` and `prologue_o`. Neither folder holds those DZI: `data3` has only `_n` for them, and `data4` has `_c`, `_d` and `_n`. Those are ids, not files: each `_o` picture draws the shared glow `end_o.png` or `extra_o.png`, which both folders ship. The highlight draws.
- **`MalieSystem_isSupporter` drives `frame_cf`.** `research/libmalie.md` lists its callers as `MalieSystem_SetTag` and "the title screen". The title caller is `kcsTitle_updateFrame`. The PC title has no `frame_cf`, so a true answer would point `frame` at a missing id.
