# Hook points in the reference `malie_fabula.exe`

Static reading only (objdump of the 18+ patch exe, SHA-256 `7f8dd40212289f08f05efe180b3c5138329980c82fe049ed7eba57d5b1732cf1`).
Nothing was run. The exe has no `DYNAMIC_BASE` flag (DllCharacteristics `0x8100`), so it loads at its image base `0x400000`
and the VAs below are runtime addresses. The recorder's `recorder/proxy/src/reference.rs` uses them.

Each row gives the anchor that re-finds the point in another build. "Registration" means the native table built at
`0x63b1d0`..`0x63b3d0`, a run of `push fn; push 1; push L"name"; push esi; call 0x6812b0` (register native).

| What | VA | Anchor and evidence |
|---|---|---|
| Debug log `log(fmt, ...)` | `0x500930` | Registration: `out_debug` (L"out_debug" at `0x76802c`, pushed at `0x63b3bb`) is `0x500930`. Formats into a 0x400-unit buffer, then `OutputDebugStringW` (IAT `0x7181f0`) at `0x50097b`. |
| Debug log gate | `0x7c3b64` | `cmp [0x7c3b64],0` at `0x500943`, the function's first test. No instruction writes it; it is in `.data`'s zero-filled tail (section virtual size `0x168aa8`). |
| Second log `log2(fmt, ...)` | `0x699340` | The other caller of `OutputDebugStringW` (`0x69937e`); called with L"open error : %s\n" (`0x71fbf0`) by the file opener `0x6812d0`. |
| Second log gate | `0x7be13c` | `cmp [0x7be13c],0` at `0x699353`. Initial value 1. The only writer is the setter `0x6992c0` (stores its argument, returns the old value), called once, with 0, at `0x53efb2` in startup. |
| `tag` native | `0x64e060` | Registration: L"tag" (`0x767de0`, pushed at `0x63b20b`). C varargs `tag(fmt, ...)`: `_vsnwprintf(buf, 0x200, fmt, va)` (`0x6ab6fa`), parse (`0x6497d0`), then logs the string through `0x500930` with L"%s\n" (`0x71a634`). |
| Native dispatcher | `0x6852e0` | cdecl `(funcman, id, args, argc)`. Called only by VM opcodes 3 and 4 (`0x6844c6`). Looks the entry up with `0x6991e0(funcman[1], id)`, then calls `0x685150(entry, args, argc)`. |
| Native call by kind | `0x685150` | Entry `[0]` UTF-16 name, `[4]` kind, `[0xc]` function. Kind 1 calls `0x6853e0`, which pushes `argc` words in reverse and calls cdecl (caller cleans); kind 2 calls `0x685420`. The registration's `1` is the kind, so every registered native is cdecl with its VM argument words as C arguments. |
| Function lookup | `0x6991e0` | cdecl `(table, index)` returns the entry or 0. Shared by natives and script functions. |
| VM step | `0x6843a0` | No arguments. Reads `code[ip]` (`movzx eax, byte [ecx+eax]` at `0x6843bd`), increments IP, switches on opcodes `0x00`..`0x33` through the table at `0x684ae0`. IP `0x8af974`, code base `0x8af984`, VM stack pointer `0x8af970`, stack base `0x8af98c`, function manager `0x8af998`. |
| Opcode `0x2D` (script call) | `0x6846b2` | Table entry `0x2d`. Reads a u32 function index (`0x683ff0`), pushes the return IP on the VM stack, looks the entry up in `funcman[1]` and jumps to entry `[0xc]`. Opcodes 3 and 4 share `0x684486`: 3 reads a u32 native id, 4 a u8; both then read a u8 argument count. |
| `timeGetTime` | IAT `0x718510` | `WINMM.dll`, 100 call sites. |
| `GetTickCount` | IAT `0x718210` | `KERNEL32.dll`, 8 call sites. Not scaled by the recorder yet. |
| `OutputDebugStringW` | IAT `0x7181f0` | `KERNEL32.dll`. Callers: the two logs and the CRT (`0x6c2fcd`). |

## The route-clear gate's save

The gate at `0x53f1e0` builds `%APPDATA%` (`SHGetFolderPathW` with CSIDL `0x1a`) + the string at `0x9151c0` + `TITLE`
(`GetPrivateProfileStringW(L"SYSTEM", L"TITLE", L"", buf, 0x40, L".\\malie.ini")`) + L"save\\global.dat". The string at
`0x9151c0` is built at run time and was not traced; research/pc-data.md gives it as the brand, `light`.

The reader at `0x53f2f7`..`0x53f39a` and the engine's string writer (`0x698f90`) fix the layout, all little-endian:

- u32 record count;
- per record: a name, written as u32 `(byte length | 0x80000000)` and that many bytes of UTF-16LE including the NUL (a
  length without the top bit means CP_ACP bytes, read by `0x698d10`); then u32 value size and the value.

The gate returns the value of the record named `g_ex` when its size is 4 and logs L"flag: %d\r\n".
`tools global-save <path>` writes exactly one such record with value 1.
