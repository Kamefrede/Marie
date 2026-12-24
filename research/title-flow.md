# The title flow: from dialog 441 to the story on New Game

This note covers what `data4`'s title does between `MalieSystem_OpenDialog(441)` and the first story label. It also covers
how a scenario's end returns to the title. Facts come from `data4`'s `screen/title/title.nut`, a disassembly of `data4`'s
`exec.dat`, and the reference trace of recorder run anchors-1. Labels and data offsets stand in for text. No story text
went into this note.

## Inputs

| File | SHA-256 |
|---|---|
| `data4` `screen/title/title.nut` | `7273689e601c01d2a104107c2786dbb983382dceefd815c0ebf5639a517f3763` |
| `data4` `system/exec.dat` | `a2f352d393e6164ae10d6b6518d4b35375e4936aa90f5d41e8f478ef7808b0e9` |
| Reference trace, run anchors-1 | `evidence/step4-anchors/recorder/run-1-trace.jsonl` (outside git) |

## Short answers

| Question | Answer | Source |
|---|---|---|
| What New Game does | `setFlag("f", 1)`, then `playLabel("maliescenario")` | `title.nut`, `newgame_btn.onClick` |
| What Prologue does | `setFlag("f", 0)`, then `playLabel("maliescenario")` | `prologue_btn.onClick` |
| What a first boot does | `showLogo`; at its end, when `g_pro` is clear, `setFlag("f", 0)` and `playLabel("maliescenario")` | `showLogo_onComplete` |
| Which label the VM continues at | `maliescenario`, from its start, with an empty stack | trace: no `main@adv` native runs after dialog 441 |
| How `f` picks the path | `r_0` tests `f == 0` (variable address 48) through `qj_flag`: 0 jumps to `r_0_1_pro`, else to `r_1` (code `0x3e31`) | `exec.dat` `0x10d7`-`0x10ee` |
| What `System_GetResult` returns | 0 after `main@title`'s message 157; 1 once, right after a scenario's `MALIE_END` | trace seq 2247, 70138, 70143 |
| Which button has focus | New Game (`onComplete` calls `E("newgame_btn").focus()`) | `title.nut` |
| Where `g_pro` is set | inside `r_0_1_pro`, at code `0x3dc4`, before the prologue's two closing `MALIE_END` calls | `exec.dat` |
| What `g_pro` clear refuses | Title (`0x61f438`), the jump to the next choice (`0x64f6a2`) and the Load screen's Save tab (`0x4f0010`), all through `0x61eb70`, which reads the variable at each use and passes when the script has none | `malie_fabula.exe`; prologue-gates runs |

## `main` in `exec.dat`

`main` (code `0xf8a`) calls `run` and `_obj_ALL_CLEAR`, then loops:

```
main@title:  FrameLayer_SendMessage(malie, 157, d1472, d1582)
             result = System_GetResult()
             if result != 0: goto main@title
             MalieSystem_OpenDialog(441)
main@adv:    _screen_id = 300; System_ChangeScreen(300); tag(d1584); _ms_clear
             MALIE_FONTPOSITION(0); MALIE_TEXTMODE(0)
             call maliescenario
             MALIE_SOUNDSTOP(2000); MALIE_CG(..., d44, ...); MALIE_SOUND_CTRL(1)
             goto main@title
```

The reference never runs `main@adv`. `playLabel` starts `maliescenario` afresh instead.

## How a scenario's end returns to the title

`MALIE_END` sends `FrameLayer_SendMessage(malie, 1000, 0, 0)`. In the reference trace that native has no `native_ret`
(seq 69983): it never returns to the script. The next natives are:

| seq | Native | Return |
|---|---|---|
| 70137 | `System_GetResult()` | 1 |
| 70139 | `FrameLayer_SendMessage(malie, 157, d1472, d1582)` | 0 |
| 70142 | `System_GetResult()` | 0 |
| 70144 | `MalieSystem_OpenDialog(441)` | none logged |

So the engine resumes `main` at the `System_GetResult` after the last message 157, and that call returns 1. `main` then
loops once more and opens the title. Marie keeps the VM's registers and stack at each message 157 and restores them on
message 1000. Variable memory is not restored, so `g_pro` set by the prologue survives. How the PC stores the resume
point is not read from `malie.exe`; the trace fixes only the order and the return values.

## The title screen

`title.nut` lists six buttons: `prologue newgame load config extra end`. Their hit boxes are the `<id>_btn` elements of
`title.svg`, all 226×41 at x 527, at y 360, 410, 460, 510, 560 and 610. These are in the 1280×720 space `title.nut` sets
as `screenSize`. The reference logs New Game's centre as 640, 430.5, which matches.

| Button | `onClick` | Marie |
|---|---|---|
| Prologue | `f = 0`, `playLabel("maliescenario")` | ported |
| New Game | `f = 1`, `playLabel("maliescenario")` | ported |
| Load, Config, Extra, End | `openDialog("load" / "config" / "extra" / "end")` | "not yet" |

Extra is disabled until `g_ex` is set (`showButtons`).

**The title's music under each button** (system-se-3 PC boots 1-5, `pc-sounds-<n>.txt`; Return to `ImageWnd`, clicks
at the buttons' centres). New Game by Return or click: ok, then `14.ogg` 100 -> 0 over 300 ms (state 2, stop) on the
same frame. Extra by Return: no ok; opening Extra fades `14.ogg` 100 -> 0 over 300 ms (state 2) on the frame of
`openDialog: extra`, and nothing plays in the next 9 s. Load, Config and End by click or Return: no ok, and the music
plays on (no kind-0 tick to the traces' ends, 8-34 s after the open). A click on Extra was not traced. Escape closed
Load (`App_EndModal 0`, no sound); in Config two Escapes only moved its focus.

The engine calls `showLogo` on a first boot and `showTitle` on a return from a scenario (trace seq 3254, 70185). The
second title in run anchors-1 ran `onLoad` and `showTitle`, then `onComplete` focused New Game.

## The entrance: `showTitle`, `onComplete`, `showButtons`

Read from `title.nut` (hash above) and checked against PC run choice-4 run 1 (`evidence/choice-4/pc/run-1-trace.jsonl`,
Wine, `g_pro` set). The trace's `tween_build` events give each tween's start and end on Tweener's clock, which counts ms
from `showLogo` (`base` 2,595,749). Curves by address: `0x63f860` easeOutExpo (Tweener's default, the logo's too),
`0x63f2c0` linear, `0x640080` easeOutSine.

**`onLoad`** (every opening): `initItem` sets `brand_logo`, `title` and `frame` to alpha 0.01. `initButtonEx(id, "")`
sets each button's alpha to 0.01 and its centre to its `<id>_btn` centre, with no offset and no scale, and disables its
hit box. So until the entrance reaches them, every picture is drawn in place at alpha 0.01.

**`showTitle`** runs from `showLogo_onComplete` when `g_pro` is set, and on a return from a scenario. Times are from
its call. The title's centre in `title.svg` is 642, 182 (rectangle 264, 12, 756x340).

| From ms | To ms | Element | Tween | Curve | Trace (`start`-`end`, Tweener ms) |
|---|---|---|---|---|---|
| 0 | 0 | `title` | centre to 640, 360 (the screen's centre), scale 1.1, about its own centre | set | 6,044-6,044 |
| 1,000 | 2,000 | `title` | alpha 0.01 to 1, scale 1.1 to 1 | easeOutExpo | 7,044-8,044 |
| 2,000 | 7,000 | `title` | centre 640, 360 to 642, 182 | linear | 8,044-13,044 |
| 2,000 | 7,000 | `frame` | alpha 0.01 to 1 | linear | 8,044-13,044 |
| 7,200 | 8,200 | `frame` | alpha 1 to 1, then `onComplete` | easeOutExpo | 13,244-14,244 |

The same call also tags `<sound type='system' src='title'>`. In this run `showTitle` ran at Tweener ms 6,044, the first
Wine step at or after `showLogo`'s 6,000 (the step before was at 5,996). On a 60 Hz PC that step is 6,000.

**`onComplete`** (8,200 ms into `showTitle`; trace Tweener ms 14,392 is the next tick): `showButtons(0)`, the tag
`<systemvoice src='title'>`, then New Game takes the focus (`setFocus 10101 SVGButton`).

**`showButtons(0)`**: for button `i` in `prologue newgame load config extra end`, a tween from `onComplete` + 1,000 +
100·i ms over 500 ms, easeOutSine, to alpha 1 at its `<id>_btn` centre (where it already is). Each enabled button's hit
box is enabled at once, before its picture shows. Extra without `g_ex` stays disabled and tweens to alpha 0.5 instead
(`title.svg` has no `extra_d`). Trace: 15,296-15,796, 15,396-15,896 ... 15,796-16,296, and the logged centres
640, 380.5 to 640, 630.5 in steps of 50.

The whole entrance, from `showTitle`'s call: title in at 1-2 s, slide and frame at 2-7 s, buttons at 9.2-9.7 s (Prologue)
to 9.7-10.2 s (End). The PC draws the title from `showTitle`'s call: the first title frame of logo-fix-21's diff (marie
7,060.7 ms) is `showTitle`'s call in marie's time, and fitting `pc-title-appear.txt` to the table above gives that start
within 0.1 ms for 92 slide frames and 1.7 ms for 8 scale frames; the 91 frame alphas put it 0.1-19.7 ms later, inside
one 8-bit alpha step of the 5 s fade (19.7 ms) (`evidence/logo-fix-22/fit.txt`, from `scripts/fit_entrance.py`).

**A return from a scenario** runs `onLoad` then `showTitle`, the same entrance without the logo (trace anchors-1 seq
70185). `restore` and `restoreButtons` (everything at once, no delay) serve only `restoreScene` and `restoreAS`, the
returns to Extra's scene viewer and Another Story, which marie lacks.

**Input in choice-4 run 1:** the Return (`input_state` vk 13 at seq 8833) came at Tweener ms 24,424, 8.2 s after the last
button finished and 10 s after New Game took the focus. The story did not start. The click at Tweener ms 30,444 started
it. So that Return was not inside the entrance: the recorder's `t_us` (9.67 s) is not the game's clock, which ran 5,880 ms
while `t_us` ran 1,470 ms between seq 7153 and 8828 in this Wine run.
