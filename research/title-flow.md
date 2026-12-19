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

The engine calls `showLogo` on a first boot and `showTitle` on a return from a scenario (trace seq 3254, 70185). The
second title in run anchors-1 ran `onLoad` and `showTitle`, then `onComplete` focused New Game.
