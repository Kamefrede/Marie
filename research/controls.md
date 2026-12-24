# Controls: keys, touch and frame pacing in the Malie engine

This is a static read of the Android `libmalie.so` (APK v1.0.6, SHA-256 `abe830a2…3809354`), the PC data's `malie.ini` and the screen SVGs from `data3.dat` and the 18+ `data4.dat`. No story text was read into this report.

Addresses are **ELF virtual addresses**, as in `research/libmalie.md`.

## Short answers

1. **How keys reach an action.** The engine handles key-down messages only. `DispatchMessage` passes each `WM_KEYDOWN` to `Frame3DLayer_DefDialogProc`. That function first tries the **active screen's accelerator table** and then the focused dialog's key proc. The text window (class `GAME_SCREEN`) installs a 29-entry table. That table maps VKs to command numbers: `VK_RETURN`/`Z`/Space advance, `Esc`/`X`/Backspace cancel or hide, `H` hide, `B`/`PageUp`/Up backlog, `Left` menu, `Right`/`F8` skip, `A` auto, `V` voice replay, `F9`/`F10` quick save/load, `S`/`L` save/load, `T`/`E` title, and Up/Down move the choice cursor. Dialogs (menu, backlog, save, load, config) use the generic dialog keys: arrows and Tab move focus, Enter/Space/`Z` confirm, and Esc/Backspace/`X`/Numpad 0 cancel.
2. **Actions with no Android-reachable key.** Android key events only reach the VKs that `ms_engine_handle_input` translates: Esc, arrows, Return, PageUp/PageDown, A–Z and media keys. So **quick save (`F9`), quick load (`F10`), skip by `F8` and menu by `VK_APPS`** have no Android key. Their only Android key twins are the arrows, which double as focus keys inside dialogs. The engine also exports a thread-safe `PostMessage` (`0xc4598`): it takes a mutex, and hwnd 0 targets the game thread's queue. Right-click and the mouse wheel are dead on Android: `DispatchMessage` drops `0x204`, `0x205` and `0x20A`.
3. **Vita button map:** this map is the Western layout. Japanese Vita systems confirm on Circle, which `SCE_SYSTEM_PARAM_ID_ENTER_BUTTON` reports. A port should read that parameter and swap Cross and Circle. Western map: Cross advance, Circle cancel/hide, Square hide, Triangle menu, L backlog, R skip, Start auto, Select voice replay. The d-pad keeps the engine's own arrow meanings. Sticks and rear touch stay unused. The table is at the end.
4. **Touch.** The engine divides each pointer by `getScreenScale()` (visible frame width / 1280), which yields 1280×720 backbuffer pixels. It then hit-tests by unprojecting a ray through the camera, which handles the 1024×600 layout itself. The engine reads only `AInputEvent_getType`, `AMotionEvent_getPointerCount`, `getAction`, `getPointerId`, `getX` and `getY`. It never checks the event source, so any motion event becomes a touch.
5. **Frame rate.** The engine has no fixed-step render loop and never calls `eglSwapInterval`. It renders on every pass of its message loop, sleeps 1 ms, and is paced by `eglSwapBuffers`. With a vblank-synced swap the cap is **60 fps**. The global `Game_fps` is a constant **30**. Only frame accounting in `App_UpdateScreen` uses it, never as a sleep, and the value drops to 15 when the app is inactive. Animation runs on wall-clock time. A slow-frame threshold of **33 ms** (two vblanks, the engine's nominal 30 fps) fits.

## Evidence

### How a key event travels

1. **Android to Win32.** `ms_engine_handle_input` (`0x7b108`) maps keycodes to VKs and posts `WM_KEYDOWN`/`WM_KEYUP`. The table is in `research/libmalie.md` ("Input"). Unmapped keycodes, including every `KEYCODE_BUTTON_*`, return 0 and post nothing.
2. **Dispatch.** `DispatchMessage` (`0xc3cf4`) handles exactly five messages: `0x100` → `Frame3DLayer_DefDialogProc`, `0x201` → `onTouchDown`, `0x202` → `onTouchUp`, `0x20F` → `onTouchCancel` and `0x200` → `onTouchMove`. Key-up, right button and wheel fall through and do nothing.
3. **Accelerator first.** `Frame3DLayer_DefDialogProc` (`0x71550`) cancels a running wait on Return or on a left-button-up. It then calls `System_GetAccelInfo` and `FrameLayer_TranslateAccelerator` (`0x70fe4`). Each table entry is 6 bytes: `u16 flags, u16 vk, u16 command`. The flag bits require Alt, Ctrl or Shift. Those checks go through `GetAsyncKeyState`, which is a stub returning 0 (`0xc3e50`), so modifier entries can never fire. No shipped table sets a modifier flag. The first matching entry wins and becomes `Frame3DLayer_SendCommand(screen, command)`.
4. **Then the focused dialog.** When no accelerator matches, the key goes to the focused layer. Dialogs fall back to `Frame3DLayer_DefDialogKeyProc` (`0x71478`):

| VK | Dialog effect |
|---|---|
| Tab, Left, Up, Right, Down | move focus (Left/Up go back, Tab goes forward, Shift+Tab is dead because `GetAsyncKeyState` is a stub) |
| Return, Space, `Z` | command 1 (OK) on the dialog |
| Esc, Backspace, `X`, Numpad 0 (`0x60`) | command 2 (cancel) |

**Holds don't exist.** `GetAsyncKeyState` and `GetKeyState` always return 0. The PC's "hold Ctrl to skip" therefore has no Android equivalent. Skip is a toggle. Key repeats do reach the engine: `ms_engine_handle_input` posts a `WM_KEYDOWN` for every `ACTION_DOWN`, and Android repeats a held key as more `ACTION_DOWN`s ("Key repeat" below).

### The text window: `GAME_SCREEN`

`IML_Game_Create` (`0xa5468`) registers class `GAME_SCREEN` with these callbacks:

| Callback | Address | Role |
|---|---|---|
| create | `0xa49c0` | builds the cut-in layer and the `ADV_FRAME` message window |
| activate | `0xa4a64` | on message `0xB`: `System_SetAccel(self, table, 29)` when activated, `System_SetAccel(0,0,0)` when deactivated |
| touch | `0xa5254` | tap, flick, hold and multi-finger gestures |
| command | `0xa4bc0` | the reader actions below |

**Accelerator table** at `.data` `0x39d202`, 29 entries, all flags 0:

| VK | Command | VK | Command |
|---|---|---|---|
| Left `0x25` | `0x2134` menu | Space `0x20` | `0x3f1` advance |
| Right `0x27` | `0x3fe` skip toggle | Return `0x0d` | `0x3f1` advance |
| Up `0x26` | `0x1f40` cursor up / backlog | `Z` | `0x3f1` advance |
| Down `0x28` | `0x1f41` cursor down / advance | `T`, `E` | `0x409` return to title |
| `B` | `0x3ea` backlog | `F8` `0x77` | `0x3fe` skip toggle |
| `H` | `0x3ec` hide window | `V` | `0x41a` voice replay |
| `X`, Numpad 0, Esc, Backspace | `0x3f2` cancel | `F9` `0x78` | `0x3fc` quick save |
| `L` | `0x404` load | `F10` `0x79` | `0x3fb` quick load |
| `S` | `0x405` save | `C` | `0x406` (not handled, see below) |
| `F12` `0x7b` | `0x2137` (no handler) | Apps `0x5d` | `0x2134` menu |
| PageUp `0x21` | `0x3ea` backlog | `A` | `0x41b` auto toggle |
| PageDown `0x22` | `0x3f1` advance | | |

The table holds two more entries, PageUp → `0x3ea` again and PageDown → `0x3fe`. The earlier PageUp and PageDown entries shadow them, so PageDown advances.

**Commands** in the command proc (`0xa4bc0`):

| Command | Action |
|---|---|
| `0x3f1` | `0xa4ac8`, the "click" handler, which checks in this order: cancel a movie wait, confirm the focused choice (sends Return to it), stop skip, advance when paused (`0x3e9` → `MalieSystem_Next`), finish the typing message, cancel a voice wait. |
| `0x3f2` | When skip is on, stop it. When a wait runs, cancel it. When auto is on, stop it. Otherwise hide the window (`0x3ec`). |
| `0x3ec` | `pspHide_open`, the hidden-window screen. Its accelerator table (`0x39d1f0`) maps Return, Space and `H` to command 2, which brings the window back. |
| `0x3ea` | open the backlog when the log has entries (`kcsBacklog`). |
| `0x2134` | open the menu (`kcsMenu`, `screen/menu/menu.svg`), then re-dispatch the button the player picked when its command is on a list: `0x3ea`, `0x3fb`-`0x3fc`, `0x403`-`0x406`, `0x409`, `0x410`, `0x41b`, `0x44c`-`0x44d` and `0x460`. Skip (`0x3fe`) and voice replay (`0x41a`) are not on it. |
| `0x3fe` | toggle skip, when skipping is allowed. |
| `0x41b` | toggle auto mode. |
| `0x41a` | `MalieSystem_ReplayVoice`. |
| `0x3fc` / `0x3fb` | quick save / quick load the newest quick save. |
| `0x405` / `0x404` | save / load screen. |
| `0x409` | return to title. |
| `0x1f40` / `0x1f41` | During a choice, move the cursor (direction flips in vertical text mode). Otherwise Up opens the backlog and Down advances when paused. |
| `0x44c` / `0x44d` | jump to the previous / next choice. No key on the Android engine reaches these two commands. The PC has its own previous/next choice commands (`WM_COMMAND` 40071 and 40041); whether F6 or F7 reach them is unverified. |
| `0x41c` | toggle "show text during auto". No key reaches it on Android. The PC binds it to `M`. |

`C` → `0x406` and `F12` → `0x2137` reach no case in the command proc, so both keys do nothing in the text window. The config screen opens from the menu: the menu returns `0x406` and the command proc then opens config.

**Other system screens:**

| Screen | Keys |
|---|---|
| Menu, backlog, save, load, config, extras | generic dialog keys only (focus, OK, cancel) |
| Message box (`FrameLayer_MessageBox` `0xa5868`, table `0x39d2b4`) | `Y` → yes (3), `N` → no (4), plus the generic keys |
| Route select and shop (`dcsRoute` `0xe0964`, `dcsShop` `0xe170c`, tables `0x39d440`, `0x39d474`) | PageUp → `0x2714`, PageDown → `0x2713` (page), Esc/Backspace/`X`/`E`/Numpad 0 → `0x2712` (close) |

### The PC bindings, for comparison

The 18+ `screen/config/shortcut_base` image lists the PC keys:
- Enter/`Z` advance.
- Esc/Backspace/`X`/Num 0 **menu**.
- Space/`H` hide.
- PageUp backlog. PageDown reads newer backlog entries or advances.
- Ctrl skips while held (read text only). Shift+Ctrl also skips unread text.
- `V` voice replay, `B` backlog, `S`/`L` save/load, `C` config, `A` auto, `M` text during auto.
- `T`/`E` title, `F8` skip toggle, `F9`/`F10` quick save/load, `F12` the shortcut list.

The exe's own tables (6-byte entries, `malie_fabula.exe` `.data`; aa-7): the reader's `0x7aff90` (26 entries, set at `0x53d25d`), the
yes/no box's `0x7b002c` (`Y` → 3, `N` → 4, set at `0x53d707` and `0x53d7f7`, as on Android) and the window's `0x7b003c` (7 entries).
None holds `F12`.

`malie.ini` `[SHORTCUT]` binds `MouseRButtonClick=GameConfig` and leaves every number key empty.

The Android table is the PC table re-cut for Android TV. Esc became "cancel or hide" instead of "menu", the d-pad Left opens the menu, and Right toggles skip. The PC's right-click config and Ctrl hold are gone. `malie.ini` `[SHORTCUT]` has no effect on the Android build: the bindings are the compiled table above.

### Touch

`GAME_SCREEN`'s touch proc (`0xa5254`):

| Gesture | Action |
|---|---|
| tap (no flick) | `0xa4ac8`, the same as Return |
| flick left | auto toggle (`0x41b`) |
| flick right | skip toggle (`0x3fe`), which also leaves auto |
| flick up | backlog (`0x3ea`) |
| flick down | menu (`0x2134`) |
| hold about 1 s on the front panel | auto toggle (timer id 100, `0xa5424`) |
| three fingers down, then lifted | hide window (`0x3ec`) |
| touch cancel | stops skip |

The flick classifier (`0x7586c`) takes the dominant axis of the motion between down and up. It needs at least 20 px, in backbuffer pixels, which is 15 Vita pixels. The three-finger rule comes from the up handler: it compares the stored peak touch count with 3. Count that one as inferred until tested on hardware.

**Coordinates.** `ms_engine_handle_input` posts `x / scale` and `y / scale`, with `scale = getScreenScale()`, the visible frame's width over 1280. `Frame3DLayer_HitTest` (`0x753e4`) unprojects a ray through `System_getViewport` and the six cameras. That is how the 1280×720 render target maps to the 1024×600 layout, and no host-side scaling is needed.

**Pointer handling.**
- The engine posts one message per pointer for every `DOWN`, `UP`, `MOVE`, `CANCEL`, `POINTER_DOWN` and `POINTER_UP` event.
- `onTouchDown` (`0x7ad44`) ignores IDs it already tracks, so repeated downs are harmless.

### Frame pacing

- **The loop.** `App_MessageLoop` (`0xa6124`) runs `App_UpdateScreen` whenever the queue is empty. The wait loops `App_WaitTime`, `App_WaitTimer` and `MalieSystem_KeyWait` do the same.
- **`App_UpdateScreen` (`0xa5df8`).** It runs timers and tweens, then `MalieSystem_update2`. It renders the frame with `App_gameUpdate` → `swapBuffers` (`0xba760`) → `eglSwapBuffers`, then calls `usleep(1000)`. No sleep derives from the frame rate.
- **`Game_fps`** (`.data` `0x39d2c0`) is 30 at load. `App_UpdateScreen` uses it, or 15 when inactive, only for a `1000 / fps` frame-time counter. `System_SetFrameRate` writes it, and its only caller is a scenario tag inside `MalieSystem_SetTag` (`0x9f65c`, call site `0x9fd80`). This report did not resolve which tag that is.
- **The PC key is ignored.** The PC `malie.ini` says `FPS=30`, but the Android library holds no `"FPS"` string and never reads the key.
- **High skip speed.** With "skip speed high" set, or while jumping to the next choice, the screen redraws only when the next draw time has passed. That time is set 66 ms ahead while the skip key is active, so skipping draws about 15 fps and runs the script in between.
- **The swap.** The libmalie path never calls `eglSwapInterval`. On Android the default swap interval is 1, so the engine was built for 60 Hz presentation with time-based animation.

## Vita button map

| Button | Text window | In menus and dialogs | VK |
|---|---|---|---|
| Cross | advance, finish the line, pick the focused choice | confirm | `VK_RETURN` |
| Circle | stop skip or auto, otherwise hide the window | cancel, close | `VK_ESCAPE` |
| Square | hide the window, press again to bring it back; in a film `check` alone, and the story waits at its end for the next press (Circle does nothing there) | none | `'H'` |
| Triangle | system menu | none (dialogs ignore `VK_APPS`) | `VK_APPS` `0x5d` |
| L | backlog | route/shop page back | `VK_PRIOR` |
| R | skip toggle; held 0.5 s or more it skips until let go | next page | `VK_F8` |
| D-pad Up / Down | choice cursor. Otherwise Up opens the backlog and Down advances | move focus | arrows |
| D-pad Left / Right | menu / skip toggle (engine defaults) | move focus | arrows |
| Start | auto toggle | none | `'A'` |
| Select | voice replay | none | `'V'` |
| Left stick, right stick, rear touch | unused | unused | none |

Quick save and quick load stay on the menu's `qsave_btn` and `qload_btn`. Front touch keeps the engine's gestures: tap advances, flicks left, right, up and down give auto, skip, backlog and menu, a 1 s hold turns on auto, and a three-finger tap hides the window.

- **Key repeat.** A held D-pad button repeats as Android repeats a held key: `ACTION_DOWN` again with a growing repeat count, after 400 ms and then every 50 ms, until it goes up or another button goes down. The engine reads only the keycode and the action, so each repeat is one more `WM_KEYDOWN`, and the backlog, save pages and menus move their cursor on each. Android repeats every key, but the other buttons stay one press, one action: a repeating Cross would race through pages.
- **Hide, run on the PC** (reader-1 `hide1`, `r_1_1_j`, at message 0's page wait, Wine, clock 1; times in trace ms
  from each input's post). Space (`0x3ec`): `check.ogg` (kind 3, volume 40) and `setFocus 0 PSP_HIDE` at +0 ms, and
  a 300 ms tween on curve `0x63f280` fades the window out (its frame at alpha 0.70 about 90 ms in). Space again:
  `check.ogg` and a 300 ms tween on curve `0x640080`, easeOutSine (`b` 1, `c` -1, `d` 300), brings it back. A
  left click while hidden does the same and is eaten: the page turned only on the next click, 3 s later.
- **Hide, second PC run** (reader-2 `hide2`, `scripts/plan-hide2.txt`, the same place, 1.5 s apart). Hidden by Space:
  `A` (auto) and Right (skip) play nothing and log nothing; Escape plays `check.ogg` and the window comes back, so
  Escape brings it back as Space and a click do. The right click after it opened the menu (its `auto_*` options
  loaded, `check.ogg`): the window was shown by then, so the right click while hidden is still unread, as are the
  wheel (the proxy has no wheel input), a sounding voice, what hides with the window and where hiding is refused.
  By reading (fix-4): nothing in the command's own path refuses it. The frame's handler `0x650290` passes `0x3ec` on by
  `0x6217a0` to `GAME_SCREEN`'s proc `0x53c810`, whose case (`0x53cd0a`) calls `0x53d540`: that opens `PSP_HIDE`'s own
  message loop (`0x53fd90`, sound 6) at once, with no test of a film, a choice or a shown window. The cases beside it
  do test (config `0x64ebb0`, another `0x652820`). It does reach it during a film
  (last-points `hfilm2`, `hfilm4`, Wine): H or Space plays `check` and opens `PSP_HIDE`, the picture does not change and
  the film runs on; at its end the script waits (12 s) until the click that ends the hide, `check` again, and the next
  page shows its window. Escape there opens the menu over the film.
  Ours (`Input::Hide`, Square on the Vita, `hide` in an inputs file): hides at a page wait only (`at_page_wait`:
  no reveal, choice, movie, script lock or title), `check` both ways over the window's 300 ms easeOutSine; hidden,
  a hide, confirm, tap or cancel brings it back and does nothing more, every other input does nothing
  (`a_hide_at_a_page_wait_hides_the_window_and_the_next_confirm_only_brings_it_back`).
- **Hide, third PC run** (reader-3 `hide3`, `scripts/plan-hide3.txt`, the same place, 1.5 s apart). Hidden by Space,
  a right click plays `check.ogg` and the window comes back on the 300 ms easeOutSine (`b` 1, `c` -1), and no menu
  opens. Hidden again, Up plays and logs nothing. Two clicks 53 ms apart at the page wait: the first turned the page,
  the second came before the next `_ms_message`, and that message's first reveal record was its last (index 114 of
  115): the PC queues the second click and shows the next segment whole (row 38). The hide curve `0x63f280` is
  `b + c - c cos(t/d pi/2)`, easeInSine (`0x6a1810` is cos: easeOutSine `0x640080` calls `0x6a19d0`, sin). Ours
  hides on it and shows on easeOutSine; a right click (`Input::Menu`) brings the window back. Still unread: the
  wheel, a hide while auto runs or a voice sounds, and what hides with the window.
- **Hide, fourth PC run** (reader-4 `hide4`, `scripts/plan-hide4.txt`, the same place; trace ms). Click pairs 50, 150
  and 300 ms apart at a page wait: each second click came before the next `_ms_out`, and each next segment's first
  `text_reveal` was its last (indices 114/115, 153/154, 177/178): the click is held and shows the next segment whole.
  A key Space 80 ms after a page-turning click was held the same way: it hid the window at the next `_ms_out`
  (`check.ogg`, `setFocus 0 PSP_HIDE`, the 300 ms `0x63f280` tween) and that reveal ran on hidden. `A` then `H` 0.5 s
  later, during a reveal: the window hid with `check` while the reveal ran on, and with auto on no page turned in the
  7.2 s hidden. The frame's `close_btn` (normal.svg `x` 1016, `y` 679, 70x41, ImageWnd 841,583): a move onto it logs
  `OVER`, plays `mouseover.ogg` (kind 3, volume 40) 34 ms later and loads `close_o.dzi`; a click on it at the page
  wait turned the page, and at the next `_ms_out` played `check.ogg` and hid the window (`PSP_HIDE`), then logged
  `OUT`. The next click brought the window back. Ours: a hide during a reveal hides, auto waits while hidden, a click
  between segments is held. Unbuilt: a held hide, the close button. Unread: a voice, a choice, the wheel.
- **The PC's pad repeat** (reader-1, static read of `malie_fabula.exe`). The pad poller `0x4ff890` walks a 6-entry
  table at `0x7ae1c8` (12 bytes each: button, key, held flag). reader-2 read it: buttons 0 to 5 post `VK_UP`,
  `VK_LEFT`, `VK_RIGHT`, `VK_DOWN`, `VK_RETURN` and `VK_ESCAPE`. The test `0x4e86a0` reads the DirectInput
  `DIJOYSTATE` at `0x914528`: 0 is `lY < -800`, 1 `lX < -800`, 2 `lX > 800`, 3 `lY > 800` (the stick, not the
  hat), 4 and 5 `rgbButtons[0]` and `[1]`. So the PC's pad is the stick as arrows, button 1 confirm, button 2
  cancel, and nothing more: the Vita map's Triangle, Square, L, R, Start and Select have no PC pad counterpart and
  follow the keyboard's commands instead. A newly held button
  posts `WM_KEYDOWN` with its key and arms a repeat after `(SPI_GETKEYBOARDDELAY + 1) * 250` ms (500 ms when the call
  fails; Windows' default delay 1 gives 500 too). Only the button pressed last repeats: its key again every
  `(31 - SPI_GETKEYBOARDSPEED) * 367 / 31 + 33` ms, 33 ms at Windows' default speed 31. The port repeats a held D-pad
  button by these defaults (`crates/vita-app/src/repeat.rs`); the other buttons stay one press, one action.
- **Enter button.** The port reads `SCE_SYSTEM_PARAM_ID_ENTER_BUTTON` once at start (`platform_vita::circle_confirms`)
  and swaps Cross and Circle when the system confirms on Circle.
- **Skip at unread text.** Skip that reaches an unread page with skip mode 0 (read pages only) set stays on, and so does its indicator, until a key leaves it. This is the engine's behaviour on Android, and the PC's. `System_IsSkipKey` (`0x9d614`) stops passing pages when `MalieSystem_IsEnableSkip` (`0x917c4`) says the label is unread, but nothing on that path clears the flag `MalieSystem_SkipMode_isEnter` (`0x917b0`) reads. Only `MalieSystem_SetSkipMode` writes it, and `MalieSystem_Skip_update` (`0x8fe8c`) shows the indicator while it is set. The click command `0x3f1` sends `0x3fe` first while the flag is set, so the first Return only leaves skip and the second advances. The PC's `malie.exe` keeps the flag set too (its `SetSkipMode` at VA `0x0061a410` has no caller on the unread path), but its click does not touch skip, so Enter advances while skip stays on.
