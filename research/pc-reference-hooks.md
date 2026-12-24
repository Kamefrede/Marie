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
| Debug log lock | `0x7c3b7c` | A `CRITICAL_SECTION` the debug log enters at `0x50096e` and leaves at `0x500b70`. Those two `push 0x7c3b7c` are its only references: no dword from `0x7c3b58` to `0x7c3b9c` appears elsewhere in the file as a base, so no initialiser exists. It lies in `.data`'s zero-filled tail, and retail never sets it up. Entering it zeroed faults in ntdll writing `DebugInfo + 0x14` (recorder slice 4, both runs). The proxy calls `InitializeCriticalSection` on it before it sets the gate. The log's other state is valid at load: the line buffer `0x7ae30c` is a `std::wstring` stored initialised (capacity 7, size 0), and the line history `0x7c3b6c` is a zeroed, so empty, `std::vector<std::wstring>`, freed by the atexit destructor `0x715100`. Nothing reads that history, so it grows by every logged line. |
| Second log `log2(fmt, ...)` | `0x699340` | The other caller of `OutputDebugStringW` (`0x69937e`); called with L"open error : %s\n" (`0x71fbf0`) by the file opener `0x6812d0`. |
| Second log gate | `0x7be13c` | `cmp [0x7be13c],0` at `0x699353`. Initial value 1. The only writer is the setter `0x6992c0` (stores its argument, returns the old value), called once, with 0, at `0x53efb2` in startup. The log formats on the stack and calls `OutputDebugStringW`; it takes no lock and reads no other state. |
| `tag` native | `0x64e060` | Registration: L"tag" (`0x767de0`, pushed at `0x63b20b`). C varargs `tag(fmt, ...)`: `_vsnwprintf(buf, 0x200, fmt, va)` (`0x6ab6fa`), parse (`0x6497d0`), then logs the string through `0x500930` with L"%s\n" (`0x71a634`). Run 8 (first boot, 60 s) never called it: all 14 tags it logged came from script functions such as `MALIE_MOVIE`, which pass the tag string as the 4th argument of `FrameLayer_SendMessage` (message 240; labels use 250). The engine log prints every tag it runs, so the recorder takes tags from log lines of the form `<name ...>`. |
| Native dispatcher | `0x6852e0` | cdecl `(funcman, id, args, argc)`. Called only by VM opcodes 3 and 4 (`0x6844c6`). Looks the entry up with `0x6991e0(funcman[1], id)`, then calls `0x685150(entry, args, argc)`. |
| Native call by kind | `0x685150` | Entry `[4]` kind, `[0xc]` function. Kind 1 calls `0x6853e0`, which pushes `argc` words in reverse and calls cdecl (caller cleans); kind 2 calls `0x685420`. The registration's `1` is the kind, so every registered native is cdecl with its VM argument words as C arguments. |
| Function entry | `0x6851e0` | Allocates 0x10 bytes: `[0]` the entry's own table index (from `0x699160`), `[4]` kind, `[8]` UTF-16 name (copied by `0x698be0`; `0x6852b0` keys the name hash with it), `[0xc]` native address or script code offset. |
| Function lookup | `0x6991e0` | cdecl `(table, index)` returns the entry or 0. Shared by natives and script functions. |
| VM step | `0x6843a0` | No arguments. Returns 0 without reading code unless the VM state `0x8af97c` has bit 0 set and bit 1 clear. Then reads `code[ip]` (`movzx eax, byte [ecx+eax]` at `0x6843bd`), increments IP, switches on opcodes `0x00`..`0x33` through the table at `0x684ae0`. IP `0x8af974`, code base `0x8af984`, VM stack pointer `0x8af970`, stack base `0x8af98c`, function manager `0x8af998`. |
| Opcode `0x2D` (script call) | `0x6846b2` | Table entry `0x2d`. Reads a u32 function index (`0x683ff0`), pushes the return IP on the VM stack, looks the entry up in `funcman[1]` and jumps to entry `[0xc]`. Opcodes 3 and 4 share `0x684486`: 3 reads a u32 native id, 4 a u8; both then read a u8 argument count. |
| `timeGetTime` | IAT `0x718510` | `WINMM.dll`, 100 call sites. |
| `GetTickCount` | IAT `0x718210` | `KERNEL32.dll`, 8 call sites. Not scaled by the recorder yet. |
| `OutputDebugStringW` | IAT `0x7181f0` | `KERNEL32.dll`. Callers: the two logs and the CRT (`0x6c2fcd`). |

## First boot skips the title

`data4`'s `title.nut`: after the logo tweens, `showLogo_onComplete` plays label `maliescenario` with flag `f` = 0 when
`g_pro` is unset, and shows the title only when it is set. Run 8 matches: no title buttons, then labels `a0`, `r_0`,
`r_0_1_pro` and a looping movie layer whose `layerwait` has cancel enabled. New Game (`newgame_btn`, x 527, y 410,
226x41 under `scale(0.8)` in `screen/title/title.svg`) sets `f` = 1 and plays the same label.

## The route-clear gate's save

The gate at `0x53f1e0` builds `%APPDATA%` (`SHGetFolderPathW` with CSIDL `0x1a`) + the string at `0x9151c0` + `TITLE`
(`GetPrivateProfileStringW(L"SYSTEM", L"TITLE", L"", buf, 0x40, L".\\malie.ini")`) + L"save\\global.dat", joined by
`0x69a2d0`, which adds the `\` separators. The string at `0x9151c0` is `[SYSTEM] BRAND` from the same ini, read at
`0x63a1a7` (default L"ブランド名") and logged as L"Brand: %s\r\n" through the debug log.

**Code page:** `malie.ini` is CP932 without a BOM, so `GetPrivateProfileStringW` decodes it through the system ANSI code
page. The gate's first title check (`0x53f214`) converts the exe's own CP932 copy through the same code page
(`MultiByteToWideChar(CP_ACP, …)`), so that check passes on any locale. The save folder's name does not: on a code page
other than 932 the two full-width tildes decode to other characters, and the gate looks in that folder.
`recorder/run-reference.sh` asks Windows for the code page and builds the path through it.

The reader at `0x53f2f7`..`0x53f39a` and the engine's string writer (`0x698f90`) fix the layout, all little-endian:

- u32 record count;
- per record: a name, written as u32 `(byte length | 0x80000000)` and that many bytes of UTF-16LE including the NUL (a
  length without the top bit means CP_ACP bytes, read by `0x698d10`); then u32 value size and the value.

The gate returns the value of the record named `g_ex` when its size is 4 and logs L"flag: %d\r\n".
`tools global-save <path>` writes exactly one such record with value 1.

## Exits before the window

Run 2 (slice 2) logged 25 lines, the last a `streaio : registerclass` line, then the process was gone. The debug log
was forced on, yet `Brand: …` never appeared; startup (`0x53e630`) reaches that log at `0x53e6b7` → `0x63b5d0` →
`0x61de30` → `0x63a170` with no branch, long before it calls the gate at `0x53e900`. So the exit comes before
`0x53e630` runs, and the gate is not the cause of that run's exit.

`WinMain`'s path from the stream classes to startup, in order:

| VA | What | Exit when |
|---|---|---|
| `0x53ef90` | `0x519030`: stream manager setup (the 25 log lines) | |
| `0x53efb2` | second-log setter called with 0 | |
| `0x53efbc` | `.\malie.exe` exists? If not, `SetCurrentDirectoryW` to the exe's folder | |
| `0x53f01e` | `0x509420(L"LIGHT_TAP")`: `CreateSemaphoreW(0, 0, 1, name)`, then `GetLastError() == 183` | another process holds the semaphore: skips `0x53e630`, straight to shutdown |
| `0x53f044` | `0x53e630`: startup, which calls the gate | |

Any running Malie exe of this family (a leftover hidden `malie_fabula.exe`, or the Steam `malie.exe`) makes a new one
exit silently. That fits both reported exits, with and without the proxy. It is a hypothesis until a run's
`semaphore` event shows the error. `run-reference.sh` refuses to launch while a `malie*.exe` runs, and the proxy's
startup diagnostics (`recorder/proxy/src/startup.rs`) log the semaphore, every file open, the gate's result, the exit
code and faults.

## The archive mount

Static reading of the same exe. Run 3 faulted inside this path: `data4.dat` opened three times, then an access violation
in a system DLL writing address `0x14`, before `data3.dat` was opened.

| VA | What |
|---|---|
| `0x69c050` | Mount loop, run once (flag `0x912b90`). For each name in the table at `0x7bedbc` (`.\data9.dat` down to `.\data1.dat`) it calls `0x69f670` and stores the result at `0x912b94 + 4*i`. A missing archive stores 0 and the loop goes on: no archive depends on another being present. |
| `0x69fb60` | Opens one archive by trying three stream classes in turn: `LFILE_I` (plain, `0x77188c`), `CFI` (`0x719ea0`), `CFI2` (`0x719ea8`). Each one opens the file, reads 16 bytes and checks `LIBP` (`0x69faf0`). The first match wins; its index (0, 1, 2) is the key selection, kept at archive `+0x118`. Three opens per archive is therefore normal. |
| `CFI` | Read `0x4fab80`, block decrypt `0x4fa430`: the Amantes amentes rotate key. |
| `CFI2` | Read `0x4fa9f0`, block decrypt `0x4fa310`: the Acta est Fabula rotate key. `data4` matches here, on the third open. Both classes share open `0x4fa8f0` (CRT `fopen(path, "rb")` into a 0x24-byte object) and read the file in 16-byte `fread` calls. |
| `0x69f670` | After the match: allocates the 0x11c-byte archive object, reads the 16-byte header, then `16 + 32*records + 4*offsets` bytes of index (for this `data4`: 69,293 records and 58,701 offsets, 2,452,196 bytes) and closes the stream. Neither allocation is checked. |

The exe holds only these two rotate keys; the HD and 4:3 keys from `research/pc-data.md` are absent, so it expects the
Acta est Fabula `data4`.

**Candidate for the `0x14` write.** On Windows 8 and later, entering a `CRITICAL_SECTION` that was never initialised
(all zero) takes the contended path, where ntdll updates the counters in `DebugInfo` (`EntryCount` at `0x10`,
`ContentionCount` at `0x14`); with a zero `DebugInfo` that is a write near null. Which counter faults first was not
checked in ntdll. The proxy's `cs_enter_bad` event tests the hypothesis. Other writers to null + `0x14` are not ruled
out.

## The display setup

Static reading of the same exe. Runs 5a and 5b (recorder slice 5) both faulted reading address 0 at `0x50fa77`, right
after the debug log's `FreeType: init` line. The null pointer is the Direct3D 9 device, not a font.

| VA | What |
|---|---|
| `0x53f036` | `0x4fe8c0`: registers the class and creates the main window (`CreateWindowExW`, ex-style `0x200`, style `0x06cb0000`, 1024x600); the handle goes to `0x91449c`. Not checked. |
| `0x53e695` | `0x4fe990`: creates the render child of `0x91449c` (style `0x44000000`, `WS_CHILD | WS_CLIPSIBLINGS`); the handle goes to `0x914288`. Not checked. |
| `0x63b5ff` | Calls the Direct3D init `0x517600` with `[0x914288]` and ignores its result. The next calls are `FreeType: init` (`0x50d560`), then the first clear. |
| `0x517600` | Logs `Direct3D: init`, calls `Direct3DCreate9(32)` (object at `0x914490`), logs the adapter identifier (`Direct3D Driver: …`), then `0x517160`. On a 0 result it releases the object and returns 0; only on success does it store the device at `0x9142f4`. |
| `0x517160` | `GetAdapterDisplayMode`; a 24-bit mode (`D3DFMT_R8G8B8`, 20) shows a message box and fails. Otherwise windowed present parameters (backbuffer from the caller, the display format, one buffer, `DISCARD`, flags `0x11`, interval one) and `CreateDevice(0, type, hwnd, flags, …)` over the eight pairs at `0x7afa98`: HAL with `0x24`, `0x44`, `0x84`, REF with `0x84`, `0x24`, `0x44`, SW with `0x84`, `0x24`. `0x24` is software vertex processing, `0x44` hardware, `0x84` mixed, each with `MULTITHREADED`. All eight failing returns 0. |
| `0x50fa70` | The first clear: `mov eax,[0x9142f4]; mov ecx,[eax]` (the faulting read), then `Clear(0, 0, D3DCLEAR_TARGET, color, 1.0, 0)` through vtable `+0xac`. |

So runs 5a and 5b reached the clear with no device: every `CreateDevice` attempt failed. The proxy's `display.rs`
logs the windows, the process's session and desktop, and `direct3d.rs` each `CreateDevice` attempt's HRESULT.

Run 6 ruled out the desktop and the windows: the process is on `WinSta0\Default` in the console session, both
windows are live, and the HAL attempts fail with `D3DERR_NOTAVAILABLE`. A plain D3D9 program launched the same way
gets a HAL device with the same present parameters. The static path holds nothing unusual:

- `0x517600` runs on the main thread: `Direct3DCreate9(32)` through the import thunk `0x614a86` (no
  `Direct3DCreate9Ex` import), `GetAdapterIdentifier(0, 0)`, then `GetSystemDirectoryW`, `PathAppendW` and a
  `VERSION.dll` version query on the driver file for the log line.
- `0x517160` calls only `GetAdapterDisplayMode(0)` (vtable `+0x20`) before the `CreateDevice` loop (vtable
  `+0x40`). No `CheckDeviceType`, `CheckDeviceFormat` or `GetDeviceCaps` comes first.
- `ChangeDisplaySettingsW` / `ExW` are called only from `0x50685a`, `0x5071fe` and `0x507239`; whether startup
  reaches them before the init is logged as `display_settings`.

One difference is the proxy itself. It is the process's `version.dll`, and slices 1 to 6 forwarded only the three
functions the exe imports. A DLL loaded later that imports any other `VERSION.dll` function binds to the proxy and
fails to load. The Direct3D user-mode driver is loaded inside `CreateDevice`. The proxy now forwards all 17
functions; a build with `MARIE_PROXY_EXPORTS=minimal` keeps the old three as the control. `modules.rs` logs every
module, every DLL loaded during the attempts, and each module's `VERSION.dll` imports with whether the proxy exports
them.

## How the exe reads input

Static reading of `malie_fabula.exe` (slice 10). Addresses are VAs at the image base `0x400000`.

- **DirectInput is for gamepads only.** `0x4e8740` calls `DirectInput8Create` (object at `0x914520`), then
  `EnumDevices(DI8DEVCLASS_GAMECTRL, 0x4e8db0, …, DIEDFL_ATTACHEDONLY)`. The callback creates the one device at
  `0x914524`. Its cooperative level is `0xa` (background, non-exclusive). No keyboard or mouse device exists, so a
  DirectInput device hook cannot carry clicks or keys.
- **Clicks and keys are window messages on `ImageWnd`.** Its class (`0x4ff9e0`) has the procedure `0x4fffa0`.
  Mouse messages `0x201`-`0x205`, `WM_KEYDOWN`, `WM_CHAR` and `0x10d`-`0x10f` go to `0x62c160`. That function drops
  every mouse and key message while the flag `0x7aeb60` is 0 (getter `0x50a980`, setter `0x50a990`, set from
  `0x64e3a0`-`0x64f639`). Otherwise a click goes to the widget under capture (`0x6211e0`) with the lParam position.
- **The `APP` window rewrites a click's position.** Its procedure handles `WM_LBUTTONDOWN` and `WM_LBUTTONUP` at
  `0x4ff543`: `GetCursorPos`, `ScreenToClient(ImageWnd)`, then `PostMessageW(ImageWnd, msg, 0, point)`. A click
  posted to `APP` lands where the real cursor is.
- **Held state needs the window to be active.** `0x509570` (mouse buttons, honouring `SM_SWAPBUTTON`) and
  `0x5095f0` (keys) return `GetAsyncKeyState` only when `0x53ebd0` holds: `GetActiveWindow() == [0x91449c]`, the
  `APP` window. The gamepad key-repeat poller `0x4ff890` has the same check. `0x53e540` (active, or the active
  window's parent is `APP`) gates `WM_ACTIVATEAPP` handling at `0x4fec20`.
- `GetForegroundWindow` is called at `0x4ff3e7` (a `WM_TIMER` handler) and `0x517d0b`. `GetFocus` at `0x4febe3`
  (`WM_ACTIVATE`).

The proxy posts to the plan's window, holds the button or key through a `GetAsyncKeyState` hook, returns the click
point from a `GetCursorPos` hook, and answers `GetActiveWindow` with `APP` when the real call returns null.

## What ends the movie wait

Static reading of `malie_fabula.exe` (slice 11). Run 10 held Return and the left button and changed nothing; this is
why.

- **The handler.** `layerwait` with `type='movie'` runs `0x65a160` (dispatched from `0x6591ba` on the tag name).
  With `cancel` other than `disable`, and either the movie already seen (`0x647ed0` on its `src`) or `s_sceneskip`
  (`0x88f9a8`) set, it waits once on `0x65b860` (the movie layer's state 3), then logs `enable cancel` (`0x65b6c0`,
  sets `0x8911a8`). In every case it then waits on `0x65b830`, then logs `disable cancel` (`0x65b690`). Run 10 logged
  `enable cancel` at 2.7 s and never `disable cancel`.
- **The wait loop** `0x53e570(predicate, layer)` pumps messages (`PeekMessageW`, `GetMessageW`, accelerators,
  `DispatchMessageW`) and idles through `0x53e200` until the predicate returns 0. Posted clicks are dispatched, but
  nothing in the predicate reads them.
- **The predicate** `0x65b830`: the movie still plays (`0x51f940`) and the skip check `0x5096f0` fails. A looping
  movie never stops, so only the skip check ends the wait.
- **The skip check** `0x5096f0` returns 1 when all of these hold:
  - the `APP` window is not minimised (`IsIconic`);
  - skip is allowed (`0x5096c0`): the skip-unread setting `0x88bfec` is 1 (menu command 40023), or `s_sceneskip`
    is set, or **Shift** is held (`0x5095f0(VK_SHIFT)`);
  - neither `0x7c37cc` nor `0x7e56f8` is set;
  - one of: **Ctrl** held (`0x5095f0(VK_CONTROL)`), gamepad button 7 (`0x4e86a0`), the skip mode `0x61ec70`, or
    the skip run flag `0x88f9a0` (set by `0x64f620`).
- Both key reads go through `0x5095f0`, which needs `GetActiveWindow() == APP`.

So the prologue's movie ends on Shift+Ctrl held (Ctrl alone once skip-unread is on, or once the page after the movie
was read in an earlier play: film-keys `ctrl-read`), never on a click, Return or Escape. The `ImageWnd` input flag `0x7aeb60` plays no part in it. Its writers: `0x64e390` clears it and `0x64e3f0`
sets it, and `0x64dae0` (play a label) calls the two around starting the label; `0x64ee60` and `0x64ee00` clear it
for the duration of a screen fade. The proxy's `watch` event logs the flag and the skip check's inputs each second.

## Booting from a save

Static reading of `malie_fabula.exe` (slice 11), the same mechanism the `malie.exe` reading found.

- `0x53eac0`, called by startup at `0x53e889`, splits `GetCommandLineW` with `CommandLineToArgvW`. `-mce` sets
  `0x7f12ec`. Any other argument whose extension (`0x69a1b0`) is not `cfg`, or that has none, is copied to the buffer
  `0x7f1328` with no length check; the last such argument wins.
- `0x53eb70`, called once at `0x53e988` after the render timer is set and before the main loop `0x53df40`: when the
  buffer is not empty, runs the script function `system_onLoad`, fades (`0x64db20(1, 0)`), loads the file through
  `0x638610`, then `0x6493c0`, `0x53e200`, and fades back in over 1000 ms.
- `0x638610` logs `loadgame : %s` through the second log, opens the path directly (`0x699620`, not the archives),
  seeks to `0x2028`, reads a `ROU1` chunk (`0x638b40`), the script state (`0x6278b0`), a `QJI1` chunk (`0x4fde70`),
  then applies the save (`0x6387d0`, `0x61fd90`, `0x61fee0(1)`, `0x64f5c0`). An unopenable path is skipped silently.

A boot save is therefore one save slot file this exe wrote: an `0x2028`-byte header (its thumbnail and slot text),
then those chunks. Any slot works, quick save included (`WM_COMMAND` 40040). Its file name and folder come from
`malie.ini` (`SaveNumFormat`, `QuickSave`) under the save folder. The route-clear gate still runs first.
`run-reference.sh` passes one with `MARIE_RECORDER_BOOT_SAVE`.

## A separate save tree

`SHGetFolderPathW` has three callers: the route-clear gate (`0x53f232`, `CSIDL_APPDATA`) and the save paths
(`0x63ad56` with `CSIDL_PERSONAL`, `0x63adaf` with `CSIDL_APPDATA`). The proxy's `saves.rs` answers both folders
inside `MARIE_RECORDER_SAVE_ROOT`, so a run can boot with a prepared `global.dat` (for example with `g_pro`, read by
`title.nut` through the global-variable lookup `0x63b480`) while the player's own save stays untouched.

## Advancing a message at normal pace

Static reading of `malie_fabula.exe` (slice 12), partial. Run 11a held Shift+Ctrl for 3 s: the skip check
`0x5096f0` then passed at every wait it met, 643 tags ran in about 3 s, and the script stopped at a later movie wait
(`cancel_on` 1 from 21 s) where the posted clicks changed nothing. So the chord suits movie waits only.

- `ImageWnd`'s dispatcher `0x62c160` passes mouse and key messages on while `0x7aeb60` is set (run 11a: set the
  whole run). A `WM_KEYDOWN` first goes to `0x51b850`, `0x501ea0` and the key-config table `0x62c870`. Then the focus
  widget (`0x6211d0`) gets it: one with flag `0x2000` takes Return, Space and `Z` (`0x5a`), all as Return
  (`0x62c2a5`).
- Mouse messages go to the captured widget (`0x6211e0`) through `0x6218e0`, with the lParam position (`0x62c37c`).
- Not traced: which widget waits for a message and which of these it accepts. Slice 12's plan clicks `ImageWnd`
  every 2 s real after one short chord. A run shows whether clicks advance; Return to `ImageWnd` is the next try.
- Run 12's chord at 5 s real came before the movie wait: "enable cancel" logged at 7.3 s real, against 2.7 s in run
  10. Startup time varies, so slice 13's plans fire on engine events instead (`on-log`, `on-tag`, `on-call` in
  `recorder/proxy/src/input.rs`).
- `on-call` fires with the draw list on and `MARIE_RECORDER_PAGES` off: the VM step hook is installed on every
  reference run (`reference.rs` `step_hook`). leftovers-28's r2 saw no `_ms_page` because `r_0_1_pro` opens with
  `MALIE_MOVIE` and its plan held Ctrl from the first `_ms_page`, so the movie played on; leftovers-29 r1 held Ctrl
  from `on-call MALIE_MOVIE` and logged 280 `_ms_page` calls beside 251,240 `dl_quad`. No recorder change.
  With `SkipSpeedHigh` FALSE that run reached only page 72 in 101 s; TRUE reached page 270 in about 55 s.
- A plan's `press` and `release` (`<ms> press <window> <x> <y>`, the same for `release`) post the left button's
  down and up apart, so a plan holds the button across a load; `click` posts both 100 ms apart (leftovers-29).
- A message wait starts at the script call `_ms_pause` (mid-page) or `_ms_page` (page end). Run 11a's calls follow
  one pattern: `_ms_message`, then `_ms_out` before each `_ms_pause` and the closing `_ms_page`, then `_ms_clear`
  (329 `_ms_pause`, 134 `_ms_page`, 134 `_ms_message`). Its debug line "[n] pause time" carries a changing number.

## Glyph rendering

FreeType is linked into the exe. `0x50d560` (`FreeType: init`) calls `FT_Init_FreeType` (`0x5c9140`) with the
library at `0x7e56a8`; the lock `0x7e5690` guards it.

| VA | Function | Anchor |
|---|---|---|
| `0x5c9d90` | `FT_Get_Char_Index(face, charcode)` | reads `face->charmap` (`+0x5c`) |
| `0x5cca80` | `FT_Set_Char_Size(face, 0, size << 6, 0, 0)` | engine calls at `0x50cc3c`, `0x50cf30`, `0x50d3c9` |
| `0x5ca5b0` | `FT_Load_Glyph(face, index, flags)` | reads `face->glyph` (`+0x54`), `face->size` (`+0x58`), `face->driver` (`+0x60`) |
| `0x5d0070` | `FT_Get_Glyph(slot, &glyph)` | |
| `0x5d0130` | `FT_Glyph_Copy` | |
| `0x5d03a0` | `FT_Glyph_Transform(glyph, &matrix, &delta)` | |
| `0x5d01d0` | `FT_Glyph_To_Bitmap(&glyph, mode, origin, destroy)` | only caller in the engine `0x50d128` |
| `0x5e7d20` | CFF driver init | stores `hinting_engine` 1 (Adobe) and `no_stem_darkening` 0, then the darkening parameters 500, 400, 1000, 275, 1667, 275, 2333, 0 |

- **Draw** (`0x50cf..`-`0x50d2f4`): per character, `FT_Get_Char_Index`, then `FT_Load_Glyph` with flags `0x2`
  (`FT_LOAD_NO_HINTING`), or `0x12` (`NO_HINTING | VERTICAL_LAYOUT`) for vertical text, whose glyph index comes from
  `0x50d930` under the lock. Then `FT_Get_Glyph`, `FT_Glyph_Copy`, `FT_Glyph_Transform` with a matrix built from
  `cos`/`sin` (`0x6a19d0`, `0x6a1810`) and a zero delta, and `FT_Glyph_To_Bitmap(&glyph, 0, 0, 1)`:
  `FT_RENDER_MODE_NORMAL`. `FT_Render_Glyph` is never called by the engine.
- **Measure** (`0x50cbf0`, `0x50d3e6`): the same loads, then advances from the slot's metrics.
- **Stem darkening.** The property names (`no-stem-darkening` `0x731454`, `hinting-engine`, `darkening-parameters`)
  are referenced only in the CFF driver's own property functions (`0x5e65a7`-`0x5e67fa`). No engine code calls
  `FT_Property_Set`, so the driver's defaults hold: darkening on for CFF fonts, if this FreeType applies it to
  unhinted loads. The proxy's `glyph_face` event reads the live driver fields to confirm.

The proxy's `glyph.rs` hooks four of these calls (`FT_Get_Char_Index`, `FT_Load_Glyph`,
`FT_Glyph_Transform`, `FT_Glyph_To_Bitmap`). It dumps each glyph the first time its key appears: face, size,
code point, glyph index, load flags, render mode and matrix.

## Text layout and glyph draws

Static reading in the text-size evidence (`0x62dd30` and its callees); `recorder/proxy/src/text.rs` hooks these, all
cdecl with a `push ebp; mov ebp,esp` prologue. `tools text-diff` compares two traces' pages.

| What | VA | Evidence |
|---|---|---|
| `RichString_Format(widget)` | `0x62dd30` | Callers `0x62e5be`, `0x62e904`. After it returns, `[widget+0x1c]` holds the rect at `+0x64`, the 0x38-byte records at `+0x84` and their count at `+0x88`. Logged as `text_page` once per text object until the records change. |
| Wrap `(text, ?, width)` | `0x671290` | Only caller `0x670e42`; `width` is the rect's width (`0x670e10`). Logged as `text_wrap`. |
| Layout font `(?, size)` | `0x671030` | Nine callers; creates the font at `cvttss2si(size × [0x7bd678])` (`0x671079`) when the size changes. Logged as `text_font` on change. |
| `TextTex` factory `(code point*, size, font, flags)` | `0x533c00` | Callers `0x53485e`, `0x58df95`, `0x62df77` (the format's per-glyph bitmap, size from the ceil at `0x62df65`). Logged as `text_tex`. |
| Glyph draw `(record*, texture, …, flags)` | `0x62eb80` | Only caller `0x62e423`, once per glyph per frame. |
| Quad draw `(dest*, src*, texture, flags)` | `0x515720` | Only caller `0x62ec60`: `dest` is the record's ink box as floats, `src` is `0, 0, texture width, height`. Logged as `text_quad` once per record until the quad, texture size or `D3DTS_WORLD` changes; view, projection and viewport as `text_camera` on change. |

## How a choice is answered

Static reading of `malie_fabula.exe` (step 4, anchors slice). Addresses are VAs at the image base `0x400000`.

- **Keys move and confirm.** The text screen installs a 26-entry accelerator table at `0x7aff90` (`push 0x1a; push
  0x7aff90; call 0x622a30` at `0x53d25e`). It matches the Android table (`research/controls.md`): Left/Up →
  `0x1f40` and Right/Down → `0x1f41` (choice cursor), Return/Z/PageDown → `0x3f1` (confirm the focused choice).
- **Held modifiers do not block them.** Every entry's flag word is 0. `GetAsyncKeyState` has four call sites: the
  mouse and key wrappers `0x509570`/`0x5095f0` (the latter called only from the skip check `0x5096f0`) and an edit
  control at `0x526ef9`/`0x527356`. None is on the accelerator path, so Down and Return work with Shift+Ctrl held.
- **The pick reaches the script as `System_GetResult`'s return.** The dispatcher `0x6852e0` calls `0x685150`, which
  returns the native's own `eax` for both calling conventions (`0x6853e0` cdecl, `0x685420` stdcall). The recorder
  logs it as `native_ret`.
- **Not settled statically:** which option has focus when the choice opens, and whether the cursor skips disabled
  options. The run's `native_ret` records the pick either way, so Marie's input log is written from it.

## When a glyph becomes visible

Static reading of the text widget's draw `0x62e030` (glyph loop `0x62e250`-`0x62e44d`), recorder slice 17. Not run yet.

- The text object (`[widget+0x1c]`) holds the visible range in record indices: records below `+0xa4` draw at full
  alpha, records at or past `+0xa8` are skipped, and records between fade by the progress float `+0xa0` (0 to 1,
  per-record threshold from the range length; `0x6600e0` supplies a softness term). The widget alpha `[ctx+0x40]`
  scales all of it. A record reaches the glyph draw `0x62eb80` only with a non-zero 8-bit alpha and a texture
  (`0x5352a0`), so its first draw is its first visible frame.
- Setters: `0x62e4b0 (widget, from, to)` writes `+0xa4`/`+0xa8`; `0x62e830 (widget, f32)` writes `+0xa0` under the
  lock `0x88c274`; `0x62e8b0 (widget, text)` sets the text, `+0xa4 = 0`, `+0xa8 = 0x69a990(text)`, then formats.
- The message window advances one segment per wait: `0x522884` sets the range from the previous wait's end to the
  next (`[obj+0xf4]` counts segments, `0x69abe0` maps a segment to its record index) and the progress to 0; the
  frame update moves the progress (`0x522c62` and others). `0x523763` shows the page through the current segment at
  once (range 0..end, progress 1).
- `recorder/proxy/src/reveal.rs` hooks both setters and counts frames by a detour on d3d9's `IDirect3DDevice9::Present`
  code; `tools text-timeline` prints and diffs the timelines. `MARIE_RECORDER_TEXT_TIMING` (subset of
  `range,fade,frame`, default all) picks the hooks; the trace's `text_timing` event names the pick.
- Recorder 17 copied the device vtable (119 public slots) instead, and the first `Clear` (`0x50fa70`, called at
  `0x63b618`) faulted inside d3d9, calling through a heap value: d3d9's vtable is longer than the public interface.
  Never replace a d3d9 object's vtable with a public-size copy.

## Running under Wine

`MARIE_RECORDER_WINE=1 run-reference.sh` runs the exe under Wine 10.0 (Ubuntu, wow64) on an Xvfb screen, so nothing
shows on the owner's screen. Three things it needs, each found by a failed run:

- `TMPDIR` unset. Ubuntu's wineserver calls `free()` on the pointer `secure_getenv("TMPDIR")` returns (wineserver
  `+0x5142b`), so with `TMPDIR` set every start aborts with `free(): invalid pointer`.
- A fresh wineserver at launch. The code-page query starts one without a display, and the game's `CreateWindowExW`
  then fails with 1400/1406, followed by a fault at `0x50fa77`.
- A sound device. With none, a worker thread faults at `0x575e8a` (esi = 44100) at 4.6 s. The run gives Wine only ALSA,
  so nothing plays. ALSA's own `type null` device took samples about 3.7 times faster than real time (leftovers-20 i3:
  a 6,331 ms voice stopped 2,000 ms after its Play), so Wine runs before leftovers-21 end voices and music early. The
  default device is now `recorder/alsa-clock`, an ALSA `ioplug` plugin that discards frames at the stream's own rate by
  `CLOCK_MONOTONIC`, never ahead of what was written. Wine 10's winealsa loads its x86_64 build (wow64). leftovers-21
  r1, refill bytes over their wall span (`scripts/ds_rate.py`): BGM id 2 0.9993, voices 0.9919-0.9981; the 6,331 ms
  voice (id 10) stopped 6,400 ms after its Play.

What matches real Windows (recorder-wine, against recorder 16's 1280 run, same input plan, 150 s):

- Text layout: `text-diff` compares 17 pages, 96 lines, 4724 records, 0 mismatches. Wine reached 17 pages to
  Windows' 20.
- Code page: Wine's ANSI code page is 1252, the same as the owner's Windows, so the save folder has the same name.

- Script trace (recorder-wine-2, `tools trace-align <marie.jsonl> <a.jsonl> <b.jsonl>`): calls, natives, tags, labels
  and messages match in order against recorder 16 (1280: 447 of 447 Wine items; 960: 442 of 442), recorder 14 (447 of
  447) and recorder 17b at clock scale 1 (101 of 101, where 17b stalled); every comparison ends with the shorter trace.
- 960×540 (`maliecfg.ini` `[DIRECT3D] BackBufferWidth=960`, read back as 960): `text-diff` against recorder 16's 960
  run, 17 pages, 4724 records, 0 mismatches; the 65 glyph captures pair by code point and ppem, all byte-identical.

What does not match: the frame rate. Wine on llvmpipe draws 25 to 29 frames per second, not 60. No GPU path is open:
the exe is 32-bit and Ubuntu's Wine runs its Unix side as i386, while WSL ships `libd3d12` and Mesa's d3d12 and dzn
drivers for x86_64 only.

Reveal timing follows the engine clock, so a lower frame rate only coarsens it (recorder-wine-2, clock scale 1, page 2
against recorder 17b, in the trace's engine `ms` from each segment's first reveal): a slow frame shows two glyphs
at once (Wine skips counts 7, 9 and 11) instead of slowing the reveal. The second segment matches within 9 ms. The
first runs 18 to 35 ms late after a 96 ms Wine frame, about one Wine frame. The segment start after the click lands
57 ms later than on Windows, which is click latency. So Wine timing holds to about one Wine frame (40 ms); frame
numbers from Wine are not Windows frame numbers.
