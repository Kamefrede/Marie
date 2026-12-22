# Script natives: what the 18+ script calls that libmalie.so lacks

The 18+ script calls 16 natives. Fifteen of them are also called by the Android release's own script, from the same helper functions. Only `qj_flag` is new, and the Android engine returns 0 for it.

All facts come from the `exec.dat` structure, a bytecode sweep and a static read of `libmalie.so` and `malie_fabula.exe`. No story text was read into this report. Function names, counts, offsets and hashes only.

## Short answers

- **Q1, what the 18+ script calls:** 16 distinct natives, all through call opcode `0x04`. No native is reached through `0x03` or `0x2D`. `qj_flag` has 71 call sites. The spliced Amantes amentes blocks add no new native. They call only `FrameLayer_SendMessage`, `tag`, `out_debug`, `System_GetResult` and `qj_flag` (1 site in `re_ed`, 2 in `re_13_2`).
- **Q2, how `libmalie.so` resolves them:** by name, in one place. The call opcode always goes to `FunctionMan_Call`, which matches 8 names with `stricmp` and logs `[CALL] %s` and returns 0 for anything else. `MalieSystem_SetSystemFunc` stores 26 function pointers on the same table entries, but the bytecode VM never reads them. So 8 of the 16 natives work and 8 return 0. No function-pointer path was missed: `FunctionMan_Call` has no indirect call.
- **Q3, the Android script:** it never calls `qj_flag`. Its function table has 106 entries, not 107, and has no `qj_flag` row. At the same branch points it compiles a plain compare-then-`jz`, and it pushes `System_GetResult()` straight into `result`. The other 7 natives that return 0 on Android are called by the Android script too, from the same dead helpers and debug prints. The shipped Android game already lives with them.
- **Q4, what the PC exe does:** `qj_flag` belongs to the PC-only **QuickJump** feature (the `QuickJump` class, log line `quickJump jump %d`). Normally it appends its argument to a branch log and returns the argument unchanged. While a QuickJump replay is in progress, it returns the logged value instead. `libmalie.so` has no QuickJump code, so identity is the exact Android behaviour.

## Inputs

| File | SHA-256 | Bytes |
|---|---|---|
| `data4.dat` (r18 patch) → `data/system/exec.dat` | `a2f352d393e6164ae10d6b6518d4b35375e4936aa90f5d41e8f478ef7808b0e9` | 13,814,427 |
| `data3.dat` → `data/system/exec.dat` | `1887acb482a0793460e972a78b0501ae16c69298ecae1d72df8df51f9b021a1e` | 15,452,166 |
| Android v1.0.6 `assets/data.dat` → `data/system/exec.dat` | `f23d6fb8fe708c68733205e1caa1a059624cbe844481cd708f97e51666f6fd2c` | 8,126,168 |
| Android v1.0.6 `lib/armeabi-v7a/libmalie.so` | `abe830a29c4847e09b2d497664d2915be934c1cfc9238b7b5ed7f480e3809354` | 3,796,568 |
| `malie_fabula.exe` (r18 patch) | `7f8dd40212289f08f05efe180b3c5138329980c82fe049ed7eba57d5b1732cf1` | 4,203,520 |

The Android `assets/data.dat` is CFI-encrypted with the key and 0x800-byte sector layout in `research/libmalie.md`. Addresses in `libmalie.so` below are plain ELF virtual addresses, as in `research/libmalie.md`. Addresses in `malie_fabula.exe` are at the PE's own image base.

## Q1: natives called by the 18+ script

**What counts as a native.** A native is a function-table row with code offset 0. Every one of them also has a class-4 row in the variable table, with the native's table index as its address. The variable table holds no class-4 row outside the function table. `data4` and `data3` both have 43 natives. The Android script has 42.

**How they are called.** A linear sweep with the operand table from `research/splice.md` decodes all three scripts with no unknown opcode. One correction to that table: `0x2D` carries one extra argc byte when the callee's variable-table row has calling convention 1, as crskycode's `Script.cs` handles. No native is called through `0x2D` in any of the three scripts. Every native call is `0x04` (`callb id argc`).

**Natives with at least one call site.** The table counts every call opcode in the whole `VM_CODE`.

| Native | `data4` | `data3` | Android script | Where in `data4` |
|---|---|---|---|---|
| `FrameLayer_SendMessage` | 27,523 | 31,042 | 31,017 | everywhere |
| `tag` | 26,514 | 31,317 | 30,598 | everywhere |
| `out_debug` | 507 | 561 | 562 | the label prologue `pstr <label>; callb out_debug 1; pop` |
| `qj_flag` | **71** | 73 | **0** | branch points across every route |
| `System_TakeScreen` | 30 | 30 | 30 | `_change_screen`, `MALIE_EFFECT`, `_flash`, `_shake`, `_break`, gallery modes |
| `System_GetResult` | 23 | 25 | 25 | the choices, gallery modes |
| `System_Await` | 10 | 10 | 10 | gallery modes |
| `System_GetScreen` | 9 | 9 | 9 | `run`, gallery modes |
| `System_ChangeScreen` | 8 | 8 | 8 | `_change_screen`, `main@adv`, gallery modes |
| `MalieSystem_OpenDialog` | 4 | 4 | 4 | `cg_mode`, `another_mode`, `award_mode` |
| `toaddr` | 4 | 4 | 4 | `calender`, `BG_day` |
| `FrameLayer_GetItem` | 3 | 3 | 3 | the block at code offset 0 (label `CLEAR_BATTLE`) |
| `FrameLayer_SetVisible` | 3 | 3 | 3 | the same block |
| `sscanf` | 2 | 2 | 2 | `calender`, `BG_day` |
| `DayOfWeek` | 2 | 2 | 2 | `calender` |
| `getbgmtime` | 1 | 1 | 1 | `_staffroll` |

The other 27 natives have no call site in any of the three scripts. Examples are `Random`, `System_TimerWait`, the `CSV_*` group and `MalieSystem_PlaySystemSE`.

**The spliced blocks.** Counted over the `data3` ranges from `research/splice.md`:

| Block | Natives called |
|---|---|
| `r_we` | `FrameLayer_SendMessage` 763, `tag` 701, `out_debug` 10 |
| `r_mor` | `FrameLayer_SendMessage` 612, `tag` 672, `out_debug` 13 |
| `r_ver` | `FrameLayer_SendMessage` 1,446, `tag` 1,489, `out_debug` 21 |
| `ma_ed` | `FrameLayer_SendMessage` 434, `tag` 491, `out_debug` 4 |
| `re_ed` | `FrameLayer_SendMessage` 301, `tag` 57, `out_debug` 5, `System_GetResult` 1, `qj_flag` 1 |
| `re_13_2` (optional sixth block) | `FrameLayer_SendMessage` 1,326, `tag` 1,200, `out_debug` 13, `qj_flag` 2 |

`qj_flag` has id `0x25` in both PC scripts, so the spliced sites encode exactly like the `data4` ones.

**The two `qj_flag` shapes.** Every site is `callb qj_flag 1`. The instruction before it shows which shape it is:

| Shape | `data4` | `data3` |
|---|---|---|
| `<compare op 0x1E–0x25>; callb qj_flag 1; jz <else>` | 51 | 51 |
| `callb System_GetResult 0; callb qj_flag 1; push result; store` | 20 | 22 |

The compare shape wraps the script's own conditions, for example its `g_ex` tests. The `System_GetResult` shape wraps 20 of the 23 choice results. The PC exe's scenario compiler still holds the template that emits the first shape: the UTF-16 strings `if (qj_flag(` and `)) {` sit next to `goto %s;`.

## Q2: how libmalie.so resolves a native

**Loading.** `ScenarioProcessor_ReadExecImage` (`0xcbedc`) creates one `FunctionMan` per script. For each function-table row in file order, `FunctionMan_AddInfo` (`0xd8af4`) adds the row to a `PointerList`, by position, and to a `HashTable`, by name. Natives are therefore bound to the **script's own names**, not to fixed ids. The Android script's ids shift by one after `getbgmtime` because it lacks `qj_flag`. That does not matter, since `data4`'s table is read on its own terms. The function table stores names as UTF-16 with the length's top bit set on PC, and as single-byte strings in the Android script. `FunctionMan_Call` compares them with `stricmp` against ASCII, so a table with UTF-16 names matches no native and every lookup returns 0.

**Linking.** `MalieSystem_LoadScenario` and `System_ExecChildScenario` call `MalieSystem_SetSystemFunc` (`0x853cc`). It calls `ScenarioProcessor_LinkFunction` 26 times, which calls `FunctionMan_SetFunction(name, 1, fn)`. That stores the type and the pointer at entry offsets `+0x4` and `+0xc`. The 26 links, with their GOT targets resolved through the ELF relocations:

| Script name | Linked to |
|---|---|
| `System_GetScreen`, `MalieSystem_OpenDialog`, `MalieSystem_PlaySystemSE` | functions of the same name |
| `tag` | `MalieSystem_Tag` |
| `getbgmtime` | `MalieSystem_Sound_BGM_GetTime` |
| `DayOfWeek`, `toaddr` | functions of the same name |
| `FrameLayer_GetItem`, `FrameLayer_SendMessage`, `FrameLayer_SetVisible`, `FrameLayer_SetFocus`, `FrameLayer_SetEnable` | `Frame3DLayer_GetItem`, `Frame3DLayer_SendCommand`, `Frame3DLayer_SetVisible`, `Frame3DLayer_SetFocus`, `Frame3DLayer_SetEnable` |
| `strcpy`, `strcat`, `sprintf`, `sscanf`, `memcpy` | libc functions of the same name |
| `CSV_Open`, `CSV_Close`, `CSV_GetNumber`, `CSV_RefString`, `CSV_GetCount`, `CSV_FindString` | `CSV_CreateFromFile`, `CSV_Delete`, `CSV_GetNumber`, `CSV_RefString`, `CSV_GetCount`, `CSV_FindString` |
| `out_debug` | `debugPrintf` |
| `System_Await`, `System_GetResult` | `MalieSystem_Await`, `MalieSystem_GetResult` |

`qj_flag` is not linked, and the string `qj_flag` does not occur in `libmalie.so`.

**Calling.** `VM_Exec` (`0xd6f30`) loops over the opcode handler `FUN_000e66d4`. Opcodes `0x03` and `0x04` call `FunctionMan_Call(funcman, id, args, argc)` at `0xd6822`. The result replaces the arguments on the stack. Opcode `0x2D` reads entry `+0xc` as a **code offset** and jumps there, so it only works for script functions.
Opcode `0x11` decrements the stack pointer and pushes its operand byte. Opcode `0x0E` increments it (a pop).

`FunctionMan_Call` (`0xd8b90`) fetches the entry by index and compares its name:

| Name | Action | Return |
|---|---|---|
| `FrameLayer_SendMessage` | tail call `Frame3DLayer_SendCommand(a0, a1, a2, a3)` | its result |
| `tag` | `MalieSystem_Tag(ms_refString(a0), …)` for 1–3 arguments, else log `! err function %s` | 0 |
| `System_Await` | tail call `MalieSystem_Await()` | its result |
| `System_GetResult` | tail call `MalieSystem_GetResult()` | its result |
| `System_GetScreen` | tail call `System_GetScreen(a0)` | its result |
| `System_ChangeScreen` | `System_ChangeScreen(a0)` | 0 |
| `System_TakeScreen` | `System_TakeScreen(a0)` | 0 |
| `MalieSystem_OpenDialog` | `MalieSystem_OpenDialog(a0)` | 0 |
| anything else | `dummy_printf("[CALL] %s\n", name)` | **0** |

The disassembly confirms the decompiler here. The function has only direct `bl` and `b.w` branches and never loads entry `+0x4` or `+0xc`. The fall-through is `movs r5,#0` at `0xd8c92`, then `bl dummy_printf`, then `mov r0,r5`. The pointers that `SetSystemFunc` stores are therefore dead for bytecode calls. `ExpressionTree_Calc` reaches the same table through `FunctionMan_FindIndex`, but it does not call the pointer either.

**Verdict per native:**

| Native | Resolution on Android | Matters for `data4`? |
|---|---|---|
| `FrameLayer_SendMessage`, `tag`, `System_Await`, `System_GetResult`, `System_GetScreen`, `System_ChangeScreen`, `System_TakeScreen`, `MalieSystem_OpenDialog` | handled by name in `FunctionMan_Call` | works |
| `out_debug` | linked, but returns 0 (no print) | no: the result is always popped |
| `toaddr`, `sscanf`, `DayOfWeek` | linked, but return 0 | no: only in `calender` and `BG_day`, which have no caller |
| `getbgmtime` | linked, but returns 0 | no: only in `_staffroll`, which has no caller |
| `FrameLayer_GetItem`, `FrameLayer_SetVisible` | linked, but return 0 | no: only in the block at offset 0, which no jump or call reaches |
| `qj_flag` | unhandled, returns 0 | **yes**: 71 branch points |

"No caller" means all of the following. No `0x2D` or `0x04` names the function. No jump from outside lands in its range. `libmalie.so` holds no string with its name, so the engine cannot enter it by label either. That holds for `calender`, `BG_day`, `_staffroll`, `CLEAR_BATTLE`, `Waitress_Map` and `LUN_MAP` in both `data4` and the Android script. The 4 VM_DATA strings that mention `calender` are layer tags used inside `calender` itself.

## Q3: the Android script

The Android `exec.dat` has 214 variables, 106 functions and 923 labels. Its 42 natives are `data4`'s 43 minus `qj_flag`. It calls 15 natives, the same 15 as `data4` without `qj_flag`, with near-identical counts (table in Q1).

The branch points show how the Android build copes. Its script compiler simply never emitted the wrapper:

| Instruction pair | `data3` (PC) | Android script |
|---|---|---|
| `0x25` compare → `jz` | 86 | 122 |
| `0x25` compare → `callb qj_flag` | 37 | 0 |
| `callb System_GetResult` → `callb qj_flag` | 22 | 0 |
| `callb System_GetResult` → `push` | 3 | 25 |

The Android script is the Amantes amentes edition, like `data3`. Its 122 direct compare-then-`jz` pairs match `data3`'s 86 plain pairs plus its 37 wrapped ones, give or take one. Its 25 `System_GetResult` calls match `data3`'s 22 wrapped and 3 plain ones. So the engine never needed `qj_flag`: the Android data was compiled without it.

## Q4: qj_flag in malie_fabula.exe

**Registration.** `FUN_0063b1a0` is the PC counterpart of `SetSystemFunc`. It registers 31 natives through `FUN_006812b0(proc, name, 1, fn)`, including `qj_flag` → `FUN_004fddd0`. On PC, unlike Android, the VM calls the registered pointer.

**The native.** `FUN_004fddd0(v)`:

```
if (qj_target > 0)                  // FUN_004fde20: a QuickJump replay is running
    return qj_log[qj_index++];       // replay the recorded branch value
qj_log.push_back(v);                // FUN_00541450, a vector push_back on qj_log
qj_index++;
return v;
```

Globals: `qj_target` at `0x7b2f90`, the current position at `0x7b2f94`, `qj_index` at `0x7b2f98` and the log vector at `0x7b2f9c`–`0x7b2fa4`. The vector of snapshots at `0x7b2fac`/`0x7b2fb0` holds 16-byte records.

**The feature around it.** Every reader and writer of those globals:

| Function | Role |
|---|---|
| `FUN_004fdb10` | `quickJump jump %d`: picks the snapshot before the target, restores it, sets `qj_target` and rewinds `qj_index` |
| `FUN_004fdcb0` | when the position reaches `qj_target`, ends the replay and truncates the log at `qj_index` |
| `FUN_004fdf80` | records a snapshot: a `QuickJump` object (RTTI `QuickJump::vftable`) with the position and `qj_index` |
| `FUN_004fdd30` | resets the log and snapshots |
| `FUN_004fde70`, `FUN_004fdfc0` | read and write the position, snapshots and log in a save stream |
| `FUN_00714f60` | frees the log at exit |

QuickJump lets the PC reader jump back to an earlier point and replay forward. The replay must take the same branches as the first pass, so every branch value goes through the log. The PC exe also holds a `page_quick_opt` config id. `libmalie.so` has no QuickJump strings or functions. Its only "quick" features are quick save and quick load.

**Consequence.** Outside a replay, `qj_flag(v)` returns `v`. Android never replays, so identity reproduces the PC behaviour exactly. With the stock Android dispatch it returns 0 instead. Then every one of the 51 compare sites takes its `jz` branch, whatever the condition, and the 20 wrapped choices always store 0 in `result`, whatever the reader picked.

## Q5: what the PC does with each `FrameLayer_SendMessage` id

`FrameLayer_SendMessage` is registered at `0x63b27a` with function `0x6217a0`, which tail calls the layer's `+0x4c` proc.
For the `malie` layer that proc is `0x64af30`: a switch on the id (`[ebp+0xc]`), with the 3rd and 4th arguments as `a3`
and `a4`. Ids 10 to 250 go through a byte table at `0x64b834` into a jump table at `0x64b720`; 300, 400 to 403 and 1000
are compared directly. Every case returns 0 except where noted. Chapter 1 counts are sends from `r_1` to the first
choice (`marie` at 7,300 frames).

| Id | Ch. 1 | Case | Effect (read from code unless marked) |
|---|---|---|---|
| 140 | 13 | `0x64d8b0` | When `a3` differs from the playing track (`0x88bbb4`): stores it, starts BGM channel 0 at volume 1.0 from `data\bgm\` plus `a3` as `%02d` below 100, `%d` above (`0x627320`); `a4` is passed to the start as a time |
| 141 | 13 | `0x64d8e0` | Track number cleared; channel 0 stops through `0x627850` with `a4` as the fade (0 while `0x5096f0` is set, assumed skip). Unit ms: assumed from the 300 another caller passes and the script's 3000 |
| 142 | 376 | `0x64d6d0` | Copies the string `a4` into the backlog's voice slot (`0x890a68`) and plays it (`0x64e4d0`): skipped when the name parses as `v_` + character whose voice is off (`0x627170`, `0x6293c0`) or `0x5096f0` is set. The other callers of `0x64e4d0` are the `<voice>` tag (`0x64d250`) and the backlog replay (`0x653010`): the `07 08` names in message text start nothing |
| 172 | 336 | `0x652fa0` | Copies the string `a4` (or, when `a4` is 0, `0x509b60(a3)`) into the backlog's speaker slot (`0x88fa10`) |
| 173 | 12 | `0x64d800` | `0x660030(a3)`: stores `a3` in `0x8912ac` (with a log line); the backlog entry saves the matching getter at 224 |
| 190, 191 | 4, 6 | `0x61fd10` / `0x61fdd0` then `0x51b1c0` / `0x51b1d0` | Compares `a4` with the string at `0x875850`; the rest not read |
| 220 | 682 | `0x61f0f0` | `_ms_page`, already handled (`0x61f100(0xcc)`) |
| 221 | 157 | `0x61f130` | `_ms_pause`, already handled |
| 222 | 682 | `0x61f1a0` | `_ms_clear`: files the backlog entry (`0x652530`: speaker, page text, voice slot) and empties all three |
| 223 | 839 | `0x61f0d0` | `_ms_out`: `0x620130` (in mode 2 posts `WM_COMMAND 0x9c69` once), increments the entry's segment count (`0x88fa04`), `0x61f1e0(0)`; not a no-op |
| 224 | 682 | `0x61f140` | `_ms_message`: appends to the backlog text (`0x652e50`, marks the entry named when the speaker slot is set), then `0x61f240`: in window mode 2 (`0x875820`) looks the speaker up in the character table and switches the window style |
| 230, 231, 232 | 6 each | `0x623590`, `0x623420`, `0x64bab0` | Build a tag and run it: 230 creates an element named `a3` in `0x88f73c` (freeing any earlier one), 231 adds attribute `a3` = `a4`, 232 runs it through the tag switch `0x64bab0` and frees it. The script builds only `<novel enable>`: its case (`0x64c0ac`) sets bit 0x2 of `[0x7bd640]` for anything but `'true'`; the getter `0x65f960` masks that bit off for all 8 readers, so only the save keeps it (script-fixes-4) |
| 240 | 2 | `0x64e060` | Runs `a4` as a tag |
| 250 | 9 | `0x6202e0` | Stores the label string `a4` (`0x875ba0`) and looks it up (`0x6811a0`) |

Not read: what sets window mode `0x875820` (one writer, `0x61f07e`), the arguments of the BGM start `0x6277d0`, and what
`0x51b1c0`/`0x51b1d0` change.
