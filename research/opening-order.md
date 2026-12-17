# Which opening belongs after each route ending

This note follows `research/feature-gaps.md`, section 2.

The facts come from archive listings, hashes, `ffprobe`, both `exec.dat` scripts, public release histories and the edition title card in each movie. The movies were watched for their title cards and credits only. Nothing here describes what a movie shows.

## Short answers

- **Only three of the four long movies are openings.** `mv_201` is the Acta est Fabula opening, `mv_101` the die Wiederkunft opening and `mv_301` the Amantes amentes opening. `mv_01e` carries no edition card and no song credit. Both scripts play it as the first instruction of `r_0_1_pro`, so it is the prologue's intro, not a release opening.
- **No one-to-one match exists.** Five slots (the prologue end and four endings) meet three openings. No Also sprach Zarathustra (2007) or Scharlachrot Grün opening is in the game files.

## 1. Which release each movie belongs to

| Movie | Archive, gallery slot | SHA-256 (first 8) | Length | Edition card in the movie | Song (public sources) |
|---|---|---|---|---|---|
| `mv_01e` / `mv_01` | `data4` slot 2 / `data1`, `data3` slot 1 | `41a6a044` (identical) | 276 s | none, no song credit | none |
| `mv_101` | `data4`, slot 58, the last (after `ed_4`) | `4790266b` | 99 s | Also sprach Zarathustra, die Wiederkunft | "Einsatz" |
| `mv_201` | `data4`, slot 1 | `26c6bd5b` | 108 s | Acta est Fabula. song credit present | "Gregorio" |
| `mv_301` | `data1`, `data3` slot 84 (before `ed_1c`) | `14fed488` | 122 s | Amantes amentes | "Jubilus" |
| `op800` | `data1`, no gallery slot | `9e028c3a` | 122 s | same stream as `mv_301` | — |

Supporting facts:

- **Each script plays its own edition's opening at the prologue end.** `data4` (`malie.ini` title Acta est Fabula) plays `mv_01e` then `mv_201` in `r_0_1_pro`. `data3` (Amantes amentes) plays `mv_01` then `mv_301`.
- **No script plays an opening after an ending.** The ending sites play only `ed_*` in both scripts, then reach `MALIE_END`.
- **Encoder.** `mv_01e`, `mv_101` and `mv_201` were muxed by Lavf55.9.100. `mv_301` and `op800` were muxed by Lavf55.0.100, an older batch.
- **`op800`.** It differs from `mv_301` in 16 bytes at offset 330. That is the payload of the Matroska SegmentUID element (`73 a4 90` at `0x147`). So it is the same encode with a fresh id.

Release history (Japanese Wikipedia, GameFAQs, Amazon Japan, atwiki):

| Release | Date | Routes | Opening |
|---|---|---|---|
| Also sprach Zarathustra | 2007-12-21 | `ka` and `ma` routes | "Einsatz" |
| Also sprach Zarathustra, die Wiederkunft | 2009-07-24 | `ka` and `ma` routes (revised) | "Einsatz" (`mv_101`) |
| Scharlachrot Grün | 2009-12-25 | append disc for die Wiederkunft owners, adds the `ke` and `re` routes | Acta est Fabula content; no own movie found |
| Acta est Fabula | 2009-12-25 | `ka`, `ke`, `ma` and `re` routes | "Gregorio" (`mv_201`) |
| Amantes amentes | 2012 (PSP), 2012 (PC), 2017 (PC, English) | adds the `re_13_2` branch and side stories | "Jubilus" (`mv_301`) |

The song for `mv_101` and `mv_301` comes from public sources, not from a credit seen in the movie. Their edition cards were seen.

## 2. Openings against endings and the unlock order

A strict one-to-one match needs five distinct openings. The game files hold three.

- **Unlock ladder.** The forced unlock order makes three flags a ladder. The first `ka` or `ke` clear sets `g_ex`, the `ma` clear sets `g_ma`, and in `data3` the `re_13_2` branch sets `g_ru`. The `ma` route needs `g_ex` and the `re` route needs `g_ma`, so a fresh install reaches the `ka` or `ke` route first and `re_13_2` comes last.
- **Repeats.** The `re_13_13_f` ending (gate fails) adds no rung. In `data4` it stores no flag. In `data3` it stores `g_ex = 1` (`research/aa-only-scenes.md`), which is already set, because the `re` route needs `g_ma` and `g_ma` needs `g_ex`. Likewise a second `ka` or `ke` clear changes nothing, so the ladder can repeat a tier.
- **Flag order at an ending.** `g_ex` is stored at `ka_13_13_x` itself, the label that plays `ed_2b`. Whether the store comes before or after the movie is unchecked.
- **Public order.** The `ka` and `ma` routes shipped in 2007 and die Wiederkunft, `ke` with Scharlachrot Grün and Acta est Fabula, `re` with Acta est Fabula, and `re_13_2` with Amantes amentes.

Movies were checked with `ffprobe`, `cmp` and contact sheets of each movie's edition card.
