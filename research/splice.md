# exec.dat VM: the Amantes amentes extras against the 18+ script

How the five Amantes amentes extra stories and `re_13_2` sit in `data3`'s `exec.dat`, and what the 18+ `data4` script shares with it. The extras are self-contained, and the VM's relocation surface is small.

All facts come from structure, counts and hashes. No story text was read into this report.

## Short answers

- **Q1, the five extras:** each one is a contiguous, self-contained block inside `maliescenario`. No jump leaves any block. Each block ends in `MALIE_END`. Outside itself, a block uses two variables that both scripts have (`malie`, `result`), library functions with identical ids in both scripts, a contiguous range of message strings, and VM_DATA string constants. Every asset name it uses resolves to a file in `data1`–`data4`.
- **Q2, `re_13_2`:** `re_13_13_q` jumps to `re_13_13_z`, then to `re_13_2`, when `ru_flug == 0` and `makina == 2`. Two choices increment `makina`, one in `re_10_test` and one in `re_13_13_p`. `data4` rewrote both scenes without those choices and has no `makina` variable. The `re_13_2` block itself is self-contained.
- **Q3, relocation:** code offsets appear only in the 3 jump opcodes (`0x00`, `0x01`, `0x02`), the function table and the label table. Message strings are referenced by index, pushed just before `call _ms_message`. VM_DATA strings are referenced by byte offset through `0x09`/`0x0A`/`0x0C`. Variables are referenced by byte address: `push addr` then `0x06` to load or `0x07` to store. Functions are referenced by id, and the ids match in both files.
- **Q4, community tools:** none inserts code or relinks labels. Every tool found either swaps text in place or handles archives. Two readers are useful as cross-checks: crskycode's `Malie_Script_Tool` (a full reader and writer) and chinesize's `MalieVM`.
- **Q5, shared-scene text:** the two scripts are not identical. Of 33,449 strings under the 421 labels both scripts share, 31,066 (92.9%) match byte for byte. Another 160 match once voice tags, ruby readings and control codes are stripped. The remaining 2,223 (6.6%) differ in visible text. Only 94 of the 421 shared labels have identical string sequences.

## Inputs

| File | SHA-256 | Bytes |
|---|---|---|
| `data3.dat` → `data/system/exec.dat` | `1887acb482a0793460e972a78b0501ae16c69298ecae1d72df8df51f9b021a1e` | 15,452,166 |
| `data4.dat` (r18 patch) → `data/system/exec.dat` | `a2f352d393e6164ae10d6b6518d4b35375e4936aa90f5d41e8f478ef7808b0e9` | 13,814,427 |

## VM facts

These facts extend the `exec.dat` section of `research/pc-data.md`.

**Operand sizes.** The opcode table in chinesize's `Malie_VMParse.cpp` is right except for one opcode. `0x32` takes no operand: it is `LEAVE_FUNC`, as crskycode's `Script.cs` names it. With that fix, a linear sweep decodes both `VM_CODE` sections with no unknown opcodes. Every label and function offset lands on an instruction boundary (899,913 instructions in `data3`, 808,242 in `data4`).

| Operand | Opcodes |
|---|---|
| 4 bytes | `0x00` jmp, `0x01` jnz, `0x02` jz, `0x0D` push, `0x0C` push VM_DATA offset, `0x2D` call id (plus one argc byte under calling convention 1), `0x31` enter function |
| 5 bytes | `0x03` call (id, argc) |
| 2 bytes | `0x04` call (id u8, argc u8), `0x0A` push VM_DATA offset |
| 1 byte | `0x09` push VM_DATA offset, `0x11` push, `0x33` return |
| none | everything else up to `0x33`, `0x08` included |

`0x08` takes no operand either. It occurs once in each script, in a helper function at `0xe7a`. Read with a 4-byte operand, it swallows a `push 0x14` and part of the next call. The sweep then decodes `00 00 00 0e 0f` as a `jmp` to `0x0f0e0000` and falls back in step 5 bytes later, so a check of label offsets alone misses it. A sweep should check every jump target too.

**Execution.** Read from `malie_fabula.exe`'s step function (`0x6843a0`, handler table `0x684ae0`) and implemented in
`crates/vm`. The VM stack is byte addressed, grows down and holds 32-bit values. A binary operator pops its right
operand and replaces the left one. Division, comparisons and `0x28` are signed. `0x07` pops the address and leaves the
value on the stack. `0x06`/`0x07` address variable memory, and `0x2E`/`0x2F` address the stack relative to the frame
pointer. `0x12` duplicates the top and `0x29`/`0x2A` add or subtract 1 from it. `0x09`/`0x0A`/`0x0C` push a host
pointer into `VM_DATA`, and `0x2B`/`0x30` turn an offset into a host pointer. A native call passes a pointer to the
stack top, so its first argument is the one pushed last. The native's result replaces its arguments. `0x2D` pushes the
return IP and jumps. `0x31 n` pushes the frame pointer and reserves `n` bytes. `0x33 n` returns, drops `n` argument
bytes and leaves the result in their place. `0x32` does the same but reads `n` from the byte after the caller's `0x2D`.
That byte is the extra argc byte of calling convention 1. `0x08` runs the `0x0D` handler and reads 4 operand bytes. That
disagrees with the sweep's no-operand reading. Whether any run reaches the one `0x08` per script is untested. `0x05`
stops the VM. The PC skips `0x0B`, `0x10` and opcodes over `0x33` as no-ops, and `0x2C` dumps state for debugging.
Marie stops with an error on all four, since valid code holds none of them.

**Code offsets.** Jumps are absolute `VM_CODE` offsets. Nothing else in the code carries a code offset. Calls go through function ids, and no push immediate is used as a code pointer in the regions checked. `data4` has only 425 jump instructions.

**Variables.** The variable table is a symbol table. Its 4 trailing `u32`s are class, reserved, address and a fourth field. That field is usually 1 but not always (`music_mode` holds 2), so a map must not skip rows on it. Class 0 is a scenario variable, class 3 a global flag, and class 4 a native function. Scenario and global variables have byte addresses in one variable memory block. The "unexplained `u32`" after the table in `research/pc-data.md` is that block's size: `0x5e8` in `data3` and `0x5c8` in `data4`.

The addresses shift between the editions. `malie` is `0x4c4` in `data3` and `0x4a4` in `data4`, and `result` is `0x55c` and `0x53c`. The variables only in `data3` are `route`, `g_amanti`, `g_morgen`, `makina`, `g_amor`, `g_wolf`, `g_ru`, `g_segen` and `g_re_13_2`. The only variable unique to `data4` is `flug01`.

**Functions.** Both function tables are identical: 107 entries with the same names and ids. After normalising variable addresses and VM_DATA strings, every helper function matches between the two files except `calender` and `BG_day`. The extras call neither of them.

**Messages.** `push N; call _ms_message` shows message N. N indexes the string index, whose entries are byte offset and byte length into the string table, with a 2-byte terminator after each string. When N < 256, the push uses `0x11`. Otherwise it uses `0x0D`.

**Entry.** Scenes are entered by label name, not by fall-through. `libmalie.so` has `dcsStory_open`, `MalieSystem_ExtraStory_play`, `ScenarioProcessor_FindLabelInfo` and `MalieSystem_RunLabel`. It also carries both `story.csv` and `scene.csv`. The PC `malie.exe` has the same `dcsStory` dialog, `story\story.svg` and `ANOTHERSTORY` strings. `data3` also has a jump table after `a0_honpen` (`jmp a0, r_we, r_mor, r_ver, ma_ed, re_ed`, then `MALIE_END`), but code never reaches it because an unconditional jump precedes it.

**Label prologue.** Each `data4` label opens with `pstr <name>; callxs out_debug 1; pop`. That sequence is 9 bytes at 466 of `data4`'s labels, 7 bytes at 38, and 6 bytes at 3.

## Q1: the five extras

`extra/story.csv` has 5 rows of `label,flag`: `r_we,g_wolf`, `r_mor,g_morgen`, `r_ver,g_segen`, `ma_ed,g_amor` and `re_ed,g_amanti`. The engine's story dialog lists a label once its global flag is set, then runs it by name.

In `data3`, the five blocks sit back to back between the prologue (`r_0_1_pro`) and `r_1`.

| Extra | `VM_CODE` range | Bytes | Labels | Messages (index range) | Distinct VM_DATA refs |
|---|---|---|---|---|---|
| `r_we` | `0x3ebd`–`0xeb9a` | 44,253 | 10 | 512 (135–646) | 1,145 |
| `r_mor` | `0xeb9a`–`0x1b36a` | 51,152 | 13 | 886 (647–1532) | 917 |
| `r_ver` | `0x1b36a`–`0x3525c` | 106,226 | 21 | 1,495 (1533–3027) | 2,117 |
| `ma_ed` | `0x3525c`–`0x3dfeb` | 36,239 | 4 | 726 (3028–3753) | 691 |
| `re_ed` | `0x3dfeb`–`0x43ed2` | 24,295 | 9 | 479 (3754–4232) | 368 |
| **Total** | | **262,165** | **57** | **4,098 (1,015,296 B UTF-16)** | **4,997 (192,760 B)** |

What each block touches outside itself:

- **Jumps:** none leave any block. The only jumps into a block come from the dead table in `a0_honpen`. Only `re_ed` has internal jumps, 6 of them, for its one choice.
- **Variables:** all five load `malie`. `re_ed` also loads and stores `result`. Both variables exist in `data4`. No extra writes a flag.
- **Functions:** 17–21 distinct functions per block, all from the shared table: `_ms_*`, `MALIE_*` helpers, `tag`, `out_debug`, `FrameLayer_SendMessage`. `re_ed` also calls `System_GetResult` and `qj_flag`.
- **Messages:** contiguous index ranges. Only 30 of the 4,098 strings also occur anywhere in `data4`.
- **VM_DATA:** 4,538 of the 4,997 constants (159,206 B) are absent from `data4`'s VM_DATA.
- **Assets:** 3,871 tokens in the blocks' VM_DATA constants match file names. 3,664 live only in `data1`–`data3`. 194 match paths that `data4` overrides, mostly `bg_*`, so in 18+ mode those draw the 4:3 version through its `.tf` framing. No voice, movie, BG or event name is missing.

**Unlock flags.** Each flag is set once in `data3`. Most are set at a route ending, but `g_wolf` and `g_morgen` are set at common-route labels:

| Flag | Set in |
|---|---|
| `g_wolf` | `r_1_1_j` |
| `g_morgen` | `r_6_6_r`, `r_6_6_t` |
| `g_segen` | `ke_13_ke_13u` |
| `g_amor` | `ma_13_13_ed` |
| `g_amanti` | `re_13_13_ed` (and `re_13_2_tr5`) |

All six labels exist in `data4`, but `data4` sets none of these flags. It sets `g_ex` at `ka_13_13_x`, `ke_13_ke_13u` and `ma_13_13_ed`, and `g_ma` at `ma_13_13_ed`. `g_ma` matches `g_amor`'s point. The other four have no equivalent in `data4`.

**UI.** `extra/story.csv` and `screen/story/story.svg` already resolve in 18+ mode: `data4` does not override `story.csv`, and its `story.svg` is byte-identical. The title screen is the gap. `data4`'s `screen/title/title.nut` drops `"story"` from its `buttons` list, and its `title.svg` has no story element (0 matches, against 18 in `data3`). `data4` still ships `story_n.dzi` and `story_o.dzi`.

## Q2: `re_13_2`

The branch in `data3` works like this:

1. `re_10_test` and `re_13_13_p` each hold a choice. One answer in each runs `re_10_z2` or `re_13_z2`, which does `makina += 1`.
2. At the end of `re_13_13_q`, the script tests `ru_flug == 0` and `makina == 2`. When both hold, it jumps to `re_13_13_z`, which jumps to `re_13_2`. Otherwise it falls through to `re_13_13_d`, the normal path.
3. On the normal path, `re_13_13_ed` sets `g_ru` and, unless `g_amanti` is already set or `g_re_13_2` is clear, sets `g_amanti`. `re_13_re_13end` then sets `g_ex`.
4. `re_13_2` runs `0x25d394`–`0x274f8a`: 97,270 bytes, 16 labels, and 1,354 messages (indexes 38591–39944, 404,906 B). No jump leaves it. It loads `g_amanti`, `g_ru` and `malie`, stores `g_amanti`, `g_ex` and `g_re_13_2`, and ends in `MALIE_END`.

`data4` lacks every hook:

- `re_13_13_q` falls straight into `re_13_13_d`.
- There are no `re_10_z*` or `re_13_z*` labels, and no `makina`, `g_ru`, `g_amanti` or `g_re_13_2` variable.
- `data3` has 25 `System_GetResult` choices and `data4` has 23. The two missing ones are exactly `re_10_test` and `re_13_13_p`. In `data4` those scenes have different message counts (50 vs 41 and 34 vs 28), so they were rewritten, not trimmed.
- `data4` sets no completion flag at all on the `re` route (`g_ex` is never written there).

So a true graft means putting two choices back into rewritten `data4` scenes and picking which edition's version of those scenes wins. That is authoring, not splicing.

## Q4: community tools

| Tool | What it does | Relink or insert code? |
|---|---|---|
| [regomne/chinesize `Malie/MalieVM`](https://github.com/regomne/chinesize/tree/master/Malie/MalieVM) | C++ reader, disassembler, text export | No. Opcode `0x32` operand is wrong for this build |
| [crskycode/Malie_Script_Tool](https://github.com/crskycode/Malie_Script_Tool) (2026-03) | C# reader and writer, disassembly, message and VM_DATA string import | No. String import keeps operand widths and throws when a new offset would not fit |
| [raavqs/malie-tool](https://github.com/raavqs/malie-tool) (v0.1.0, 2026-10) | Windows binary, no source. Archives plus EXEC text export and import as JSON | No, text only |
| [masagrator/NXGameScripts `Dies Irae`](https://github.com/masagrator/NXGameScripts/tree/main/Dies%20Irae) | Python. Moves PC English text into the Switch `exec.dat` | No. `Pack.py` rewrites the message table at a hard-coded offset, with a fixed string count |
| [marcussacana/LigthStringEditor](https://github.com/marcussacana/LigthStringEditor) (archived) | C# string editor library for Dies irae `exec.dat` | No, strings only |

crskycode's reader confirms the section order (message index before message table). It also shows that a name length without the `0x80000000` bit is a Shift-JIS string. That matters because the Android `exec.dat` is Shift-JIS (`research/libmalie.md`). Neither crskycode's repo nor NXGameScripts carries a license file, so treat both as references, not code to vendor.

## Q5: shared-scene text

The comparison hashes each message string (SHA-1 of its UTF-16LE bytes). Strings are grouped under the nearest preceding named label.

| | `data3` | `data4` |
|---|---|---|
| Strings in table | 39,945 | 36,526 |
| Strings referenced from code | 39,944 | 36,525 |
| Distinct string hashes | 38,576 | 35,217 |
| Hashes in both | 31,226 | 31,226 |
| Labels with text | 482 | 443 |

- **Shared labels:** 421. Of these, 94 have identical string sequences and 327 differ.
- **Strings under shared labels:** 33,449 in `data3`. 31,066 match a `data4` string under the same label byte for byte. 160 more match once voice tags, ruby readings and control codes are stripped. 2,223 still differ in visible text.
- **Where the differences sit:** spread thin across every route. Most differing labels change 1–5 strings out of tens or hundreds. A few labels were restructured, for example `ka_8_ka_08b` (203 vs 6 strings) and `ke_10_h12` (3 vs 420).
- **Labels with text only in `data3`:** 61. That is 46 extras labels, 10 `re_13_2*` labels, and `ma_7_ma_7c`, `r_3`, `r_ru_ru_b`, `re_10_z4` and `re_13_z4`.
- **Labels with text only in `data4`:** 22. They are the 18+ scenes (`*_h*`) and their sub-labels, plus `r_3_3_a`, `r_3v2_3_x`, `ka_8_ka_08_01` and `re_8_8_j`.

The extras' text is in `data3` alone, so nothing collides. But the extras were written against the Amantes amentes edition of the main text, which differs from `data4`'s in about 1 string in 15.

## As built

`crates/format/src/splice.rs`, called by `install::script`. Two facts came up in the building.

- **Which label a page belongs to:** the engine takes the last label before the instruction pointer, for read marks and a save's title. Code appended without a label of its own therefore counts as the block copied before it. The `re_13_13_e2` tail carries a second row of that name for this reason.
- **Left out:** 14 of the 79 `data3`-only labels, which only `data3`'s own shared scenes lead to: `a0_honpen`, six route ends (`*end`), `r_6_n1`, `re_10_z2`-`re_10_z4`, `re_13_z2`, `re_13_z4` and `re_13_13_z`.
