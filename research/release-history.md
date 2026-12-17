# How each release played its openings and title

How the original releases played their openings and whether any title screen changed with progress.

Facts come from both `exec.dat` scripts, both `title.nut` files, VNDB, Japanese Wikipedia, atwiki, a light upload and community guides. No movie was watched for this note. Nothing here describes story or movie content.

## Short answers

| Question | Answer | Confidence |
|---|---|---|
| Did any release play an opening after a route ending? | No. No source and neither script does it | high for the two PC scripts, medium for the other releases |
| Where did openings play? | Once, at the end of the prologue. Older openings were gallery-only | high for Acta est Fabula HD and Amantes amentes, inferred for the rest |
| Did a title screen change with progress? | No. The only progress gates are the Extra button (`g_ex`) and the forced prologue (`g_pro`) | high for the two scripts, medium for the rest |

## 1. Openings per release

| Release | Date | Opening | Where it played | Source |
|---|---|---|---|---|
| Also sprach Zarathustra | 2007-12-21 | "Einsatz" | not found. Inferred: after the prologue | Japanese Wikipedia |
| die Wiederkunft | 2009-07-24 | "Einsatz" (`mv_101`) | not found. Inferred: after the prologue | Japanese Wikipedia |
| Acta est Fabula, Scharlachrot Grün | 2009-12-25 | "Gregorio" (`mv_201`) | not found for the 2009 disc. "Einsatz" became an insert song | Japanese Wikipedia, NamuWiki |
| Amantes amentes | PSP 2012-06-28, PC 2012-08-31, Android 2015-08-19, iOS 2016-12-02 | "Jubilus" (`mv_301`) | after the prologue | light's prologue upload, YouTube `qrkog6iuWng`, a blog playthrough |
| Acta est Fabula HD, Amantes amentes HD | 2017-09-29 (Japan) | as above | see the scripts below | VNDB |
| English PC, Amantes amentes | 2017-06-02 | "Jubilus" | end of `r_0_1_pro` (`data3`) | the PC script |
| English 18+ patch, Acta est Fabula | 2017-12-15 (unsettled: an earlier `pc-data.md` said 2017-12-14, and no `data4.dat` file date was found to settle it) | "Gregorio" | end of `r_0_1_pro` (`data4`). `mv_101` only in the gallery | the PC script |
| Switch, Amantes amentes | 2018-10-18 | "Einsatz ~zugabe~", new | not checked | Japanese Wikipedia |

- **The PS Vita release was announced around 2015 and never shipped.** No PS4 release was found.
- **No source puts an opening anywhere but after the prologue.** None shows one at a route start, an act start, after an ending, or as a title loop. The 2007, 2009 and Switch placements rest on no written source.
- **`mv_101` is gallery-only in `data4`'s Acta est Fabula.** It sits in `data4` `extra/movie.csv` as slot 58, the last. No `data4` instruction plays it.

## 2. Title screen per release

- **No source shows a title that changes with progress.** The two PC programs use different title art and music. That difference is between programs, not between clear states.
- **Both `title.nut` files read three flags only.** `g_ex` enables the Extra button. `g_pro` forces the prologue when it is 0. `g_after` shows an `after` button no list contains. Neither nut plays a movie.
- **Amantes amentes unlocks content, not art.** Its title menu opens five side stories one by one, and its New Game screen adds route buttons. The title art stays the same.

## 3. Every long-movie site in the PC scripts

Long means the prologue intro, the openings and the endings, 99–276 s. The `title*` movies are 9 s act cards (`title1.webm`, `title7_k.webm`: 9.015 s).

| Script | Label | Movie | Condition |
|---|---|---|---|
| `data4`, `data3` | `r_0_1_pro`, first movie | `mv_01e`, `mv_01` | none |
| `data4`, `data3` | `r_0_1_pro`, last movie, then `MALIE_END` | `mv_201`, `mv_301` | none |
| `data4`, `data3` | `ka_13_13_x` | `ed_2b`, `ed_2c` | reached only on that route |
| `data4`, `data3` | `ke_13_ke_13t` | `ed_3`, `ed_3b` | reached only on that route |
| `data4`, `data3` | `ma_13_13_z3` | `ed_1b`, `ed_1c` | reached only on that route |
| `data4`, `data3` | `re_13_13_f` | `ed_4`, `ed_4b` | reached only on that route |
| `data3` | `re_13_2_tr5` | `ed_4b` | reached only on that route |
| `data3` | `ma_ed_b`, `re_ed_c`, `re_ed_d` | `ed_5a`, `ed_7a`, `ed_6a` | reached only through those labels |

- **No opening plays at a route or act start.** Route and act starts play only the 9 s cards (`title7_k` to `title13_re`, `title_r_we`, `title_r_ver`, `title_ma_ed`, `title_re_ed`). The list is complete.
- **No `op*` call exists.** `op800` is in no script.

## Not established

- Where the 2007, 2009 and Switch releases played their openings. A full Japanese let's-play of Acta est Fabula with chapter timestamps would settle the 2009 case.
- Whether the HD, Switch or mobile galleries list older openings.

Sources: VNDB release lists v548 and v32116, Japanese Wikipedia "Dies irae -Also sprach Zarathustra-", `w.atwiki.jp/diesirae/pages/20.html`, YouTube `qrkog6iuWng`.
