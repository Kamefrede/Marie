//! Scripted input for the reference exe: `input-plan.txt` next to the exe lists mouse clicks and key presses, each at
//! a time on the engine's scaled clock or on an engine event. A thread of the proxy's own posts them to the named
//! window with `PostMessageW` and logs each as an `input` event. No plan file, no input.
//!
//! Plan lines, `#` starts a comment:
//!
//! ```text
//! <scaled ms> click <window class> <x> <y>   x, y in the engine's 1024x600 logical screen
//!                                                `rclick` in its place presses the right button
//! <scaled ms> move <window class> <x> <y>    the pointer moves there, no button
//! <scaled ms> drag <window class> <x0> <y0> <x1> <y1>   the left button pressed at the first point, released at the second
//! <scaled ms> key <window class> <key>[+<key>...] [hold real ms]
//! <scaled ms> chars <window class> <text>
//! <scaled ms> command <window class> <menu command id>
//! every <period scaled ms> <first scaled ms> <last scaled ms> <click or key line without its time>
//! on-log "<engine log line>" [options] <click or key line without its time>
//! on-tag <tag kind> [options] <click or key line without its time>
//! on-call <script function> [options] <click or key line without its time>
//! on-message <code> [options] <click or key line without its time>
//! on-hook <hook event> [options] <click or key line without its time>
//! ```
//!
//! `every` repeats one input from the first time to the last at the period. `command` posts the `WM_COMMAND` a menu
//! item sends, such as quick save (40040, `research/pc-reference-hooks.md`, "Booting from a save"). Quick load (40039)
//! opens the confirm box `screen/messagebox/mb_yesno.svg` and waits there: click Yes at `384 273` (its art box
//! 324,292 312x72 is in 1280x720 screen pixels, centre 480,328) about 2 s later (recorder-wine-11). The quick save
//! slots live in the save tree's `documents/My Games/light/<title>/save/`, not under `appdata`.
//!
//! The `on-` lines fire each time their event happens, so they follow the engine whatever its startup time (run 10
//! logged "enable cancel" at 2.7 s real, run 12 at 7.3 s). `on-log` matches a whole debug-log line exactly, `on-tag`
//! a logged tag's kind (`layerwait` for `<layerwait ...>`), `on-call` a script function the VM calls, `on-message` a `FrameLayer_SendMessage` the script sends, by its code
//! (the second argument: `117` shows a choice), `on-hook` an event the proxy's own hooks log, by its `ev` name
//! (`wait_start`, `wait_cancel`, `wait_end`, `sestop_slot`, `sestop_kind`, `shake_build`, `message_color`, `msgframe_visible`, `msgframe_show`, `name_show`, `play_label`, `voice_play` (a `sound_play` of a voice), `dl_movie` with the draw list on): in-story
//! `wait`, `shake` and `sestop` tags never reach the debug log (recorder-wine-8), so `on-tag` cannot see them. Options:
//! - `after <real ms>`: the delay from the event to the input (default 0).
//! - `max <n>`: ignore every event after the nth.
//! - `from <n>`: ignore the events before the nth. Both count events, not firings: `from 2 max 2` fires on the second
//!   event only, and a `max` below `from`, which could never fire, is refused.
//! - `until "<engine log line>" [<n>]` or `until-call <function> [<n>]`: a key input stays held until that line is
//!   logged, or the VM calls that script function, the nth time since the input fired (default 1), its hold time being
//!   the cap. Under skip each `_ms_page` is still called, so `until-call _ms_page 48` releases skip at the 48th page.
//! - `repeat <real ms>`: a click repeats at that period until the script moves on, a `_ms_*` call or a new page. A
//!   message wait ignores a click for an unknown time after it starts (recorder 20: 1.5 s ignored, 2.5 s taken), so
//!   the plan clicks until one lands. Each click is an `input` event with its `repeat` number; a click due after the
//!   script moved on is not sent.
//! - `revealed`: each click (each repeat too) first waits until the message text's current segment has faded in whole
//!   (`reveal.rs`: its `text_fade` reached 1), so no click ends a reveal early. The `input` event's `revealed_ms` is
//!   that wait. Recorder runs logged every `_ms_pause` and `_ms_page` call after its segment's fade reached 1, and the
//!   click that ends a wait is followed by an `_ms_out` call before the next segment's range, so a click gated on the
//!   segment's fade on the step that fired it lands inside the wait.
//! - `stall <real ms>`: a click that repeats only after that long without the script moving on (no `_ms_*` call and
//!   no new page; a new segment's reveal always follows `_ms_out`). Each repeat is first logged as an `input_stall`
//!   event. Under Wine the window stays active, so a click is never ignored, only taken 80-760 ms late (recorder-wine
//!   3, 4); a short `repeat` queues a second click that shows the next segment whole, and `stall 5000` does not.
//!   Excludes `repeat`.
//!
//! Each event an `on-` line matches is an `input_trigger` event, `"fires":false` once past `max`.
//!
//! Message waits are the script calls `_ms_pause` (mid-page) and `_ms_page` (page end). Run 11a called them in a
//! fixed pattern, `_ms_message`, then `_ms_out` before each `_ms_pause` and the closing `_ms_page`, then `_ms_clear`.
//! The engine's own "pause time" log line carries a changing number, so `on-log` cannot match it.
//!
//! Holding Shift+Ctrl runs the skip check (`0x5096f0`) through every message wait it meets (run 11a: 643 tags in 3 s),
//! so the chord suits movie waits only: `on-log "enable cancel" ... until "disable cancel"`.
//!
//! A choice takes keys: the text screen's accelerator table (`0x7aff90`, set at `0x53d25e`) maps Up/Left to `0x1f40`
//! and Down/Right to `0x1f41` (move the choice cursor) and Return/Z to `0x3f1` (confirm the focused choice). Its
//! entries carry no modifier flags and the exe reads no modifier for them, so they work with Shift+Ctrl held.
//!
//! Keys: `return`, `escape`, `space`, `up`, `down`, `left`, `right`, `shift`, `control`. A `+` chord holds its keys
//! together, pressed in order and released in reverse, for the hold time (default `HOLD`).
//!
//! The movie `layerwait` with cancel enabled (`0x65a160`) ends only when the movie stops or the skip check `0x5096f0`
//! passes, and that check reads held keys alone: Ctrl, with Shift held or the skip-unread setting on. Clicks and
//! Return never end it (`research/pc-reference-hooks.md`, "What ends the movie wait"), so `shift+control` does.
//!
//! The window is the process's top-level `APP` window, or a child of it with that class (`ImageWnd` covers its client
//! area, so a real click lands there). Logical coordinates are scaled to the target's client size at post time.
//!
//! Posted messages alone do not reach every reader (`research/pc-reference-hooks.md`, "How the exe reads input"):
//! - The `APP` window's procedure (`0x4ff543`) forwards a button message to `ImageWnd` with the position from
//!   `GetCursorPos`, not the message's lParam.
//! - Held-button and held-key checks go through `GetAsyncKeyState` (wrappers `0x509570`, `0x5095f0`). Both return 0
//!   unless `GetActiveWindow()` is the `APP` window (`0x53ebd0`), so a background window reads nothing held.
//!
//! So with a plan, the proxy also patches the exe's `USER32` imports: `GetAsyncKeyState` ORs in the plan's held
//! buttons and keys, `GetCursorPos` returns the plan's last click point, and `GetActiveWindow` returns the `APP`
//! window unless the real answer is `APP` or one of its own windows (parent `APP`, such as a dialog). Real input
//! passes through. Each injected change is an `input_state` event, each change of the real answer an `active_real`.
//!
//! The engine also paces frames on `GetActiveWindow`: its tick `0x53e200` renders at 15 fps instead of the `FPS`
//! setting unless `0x53e540` (active is `APP` or a child of it) holds. Recorder 18 ran at 15 fps from 4 s on, with the
//! old null-only override, so the real answer was another window; the trace now names it.
#![allow(unsafe_code)]

use core::ffi::CStr;
use core::fmt::Write as _;
use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
use windows_sys::Win32::System::Power::{
    ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
};
use windows_sys::Win32::System::SystemServices::{MK_LBUTTON, MK_RBUTTON};
use windows_sys::Win32::System::Threading::GetCurrentProcessId;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GetClassNameW, GetClientRect, GetParent, GetWindowThreadProcessId, PostMessageW,
    WM_CHAR, WM_CLOSE, WM_COMMAND, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_RBUTTONUP,
};

use crate::{iat, reveal, trace};

const PLAN_FILE: &str = "input-plan.txt";
const TOP_CLASS: &str = "APP";
const LOGICAL_WIDTH: i32 = 1024;
const LOGICAL_HEIGHT: i32 = 600;
/// `WM_KEYUP`'s lParam high-word flags: previous key state down (bit 30) and transition up (bit 31).
const KEY_UP_FLAGS: u16 = 0xc000;
const VK_LBUTTON: u16 = 0x01;
const VK_RBUTTON: u16 = 0x02;
/// How long a click's button or a key stays held: several engine frames at any clock scale.
const HOLD: Duration = Duration::from_millis(100);
/// Pointer moves between a drag's press and release, one each `HOLD`.
const DRAG_STEPS: i32 = 8;
/// How often a hold with `until` checks for its log line: well under one engine frame.
const UNTIL_POLL: Duration = Duration::from_millis(1);
/// `GetAsyncKeyState`'s "down now" bit.
const KEY_DOWN_BIT: i16 = i16::MIN;

type GetAsyncKeyState = extern "system" fn(i32) -> i16;
type GetCursorPos = extern "system" fn(*mut POINT) -> i32;
type GetActiveWindow = extern "system" fn() -> HWND;

static GET_ASYNC_KEY_STATE: OnceLock<GetAsyncKeyState> = OnceLock::new();
static GET_CURSOR_POS: OnceLock<GetCursorPos> = OnceLock::new();
static GET_ACTIVE_WINDOW: OnceLock<GetActiveWindow> = OnceLock::new();
/// Per virtual key, how many of the plan's inputs hold it down now. A count, not a bit: holds overlap (a short movie-skip
/// chord inside a long skip hold), and the first release must not end the other hold (recorder-wine-12's skip stopped so).
static HELD: [AtomicU32; 256] = [const { AtomicU32::new(0) }; 256];
static CURSOR_SET: AtomicBool = AtomicBool::new(false);
static CURSOR_X: AtomicI32 = AtomicI32::new(0);
static CURSOR_Y: AtomicI32 = AtomicI32::new(0);
/// The `APP` window once found, as an address; 0 until then.
static APP_WINDOW: AtomicUsize = AtomicUsize::new(0);
static ACTIVE_OVERRIDES: AtomicU32 = AtomicU32::new(0);
/// The last real `GetActiveWindow` answer, as an address.
static ACTIVE_REAL: AtomicUsize = AtomicUsize::new(0);
/// Counts the script's steps past a wait: `_ms_*` calls and new pages. A `repeat` click stops when it changes.
static SCRIPT_STEP: AtomicU32 = AtomicU32::new(0);

enum Action {
    Click {
        x: i32,
        y: i32,
        /// `rclick`: at a page wait it opens the menu.
        right: bool,
    },
    /// The left button pressed at the first point, moved in steps to the second, released there: a slider's knob.
    Drag {
        from: (i32, i32),
        to: (i32, i32),
    },
    /// `press` or `release`: the left button goes down (`down`) or up there alone, so a plan holds it across
    /// events, such as a load.
    Button {
        x: i32,
        y: i32,
        down: bool,
    },
    /// The pointer moves there with no button pressed: the title's buttons show their hover state.
    Move {
        x: i32,
        y: i32,
    },
    Keys {
        name: String,
        keys: Vec<(u16, u16)>,
        hold: Duration,
    },
    Command(u16),
    /// `WM_CLOSE`, the window's close box: the exe's own exit path.
    Close,
    /// `WM_CHAR` for each character, as `TranslateMessage` makes them from typed letters.
    Chars(String),
    /// The pointer moves there, then `WM_MOUSEWHEEL` turns the wheel by `notches` (positive away from the user).
    Wheel {
        x: i32,
        y: i32,
        notches: i16,
    },
}

struct Input {
    scaled_ms: u64,
    window: String,
    action: Action,
}

/// Virtual-key code and set-1 scan code per key name.
fn key(name: &str) -> Option<(u16, u16)> {
    Some(match name {
        "return" => (0x0d, 0x1c),
        "escape" => (0x1b, 0x01),
        "tab" => (0x09, 0x0f),
        "space" => (0x20, 0x39),
        "left" => (0x25, 0x4b),
        "up" => (0x26, 0x48),
        "right" => (0x27, 0x4d),
        "down" => (0x28, 0x50),
        "pageup" => (0x21, 0x49),
        "pagedown" => (0x22, 0x51),
        "home" => (0x24, 0x47),
        "end" => (0x23, 0x4f),
        "j" => (0x4a, 0x24),
        "a" => (0x41, 0x1e),
        "h" => (0x48, 0x23),
        "v" => (0x56, 0x2f),
        "shift" => (0x10, 0x2a),
        "control" => (0x11, 0x1d),
        "s" => (0x53, 0x1f),
        "l" => (0x4c, 0x26),
        "c" => (0x43, 0x2e),
        "t" => (0x54, 0x14),
        "e" => (0x45, 0x12),
        "f8" => (0x77, 0x42),
        "f9" => (0x78, 0x43),
        "f10" => (0x79, 0x44),
        _ => return None,
    })
}

fn parse_line(line: &str) -> Result<Input, String> {
    let words: Vec<&str> = line.split_whitespace().collect();
    let number = |word: &str| {
        word.parse::<i32>()
            .map_err(|_| format!("not a number: {word}"))
    };
    let (scaled_ms, window, action) = match words.as_slice() {
        [time, button @ ("click" | "rclick"), window, x, y] => (
            time,
            window,
            Action::Click {
                x: number(x)?,
                y: number(y)?,
                right: *button == "rclick",
            },
        ),
        [time, edge @ ("press" | "release"), window, x, y] => (
            time,
            window,
            Action::Button {
                x: number(x)?,
                y: number(y)?,
                down: *edge == "press",
            },
        ),
        [time, "drag", window, x0, y0, x1, y1] => (
            time,
            window,
            Action::Drag {
                from: (number(x0)?, number(y0)?),
                to: (number(x1)?, number(y1)?),
            },
        ),
        [time, "move", window, x, y] => (
            time,
            window,
            Action::Move {
                x: number(x)?,
                y: number(y)?,
            },
        ),
        [time, "key", window, name, hold @ ..] if hold.len() <= 1 => {
            let keys = name
                .split('+')
                .map(|part| key(part).ok_or_else(|| format!("unknown key: {part}")))
                .collect::<Result<Vec<_>, _>>()?;
            let hold = match hold {
                [ms] => {
                    Duration::from_millis(ms.parse().map_err(|_| format!("not a hold time: {ms}"))?)
                }
                _ => HOLD,
            };
            (
                time,
                window,
                Action::Keys {
                    name: (*name).to_owned(),
                    keys,
                    hold,
                },
            )
        }
        [time, "close", window] => (time, window, Action::Close),
        [time, "wheel", window, x, y, notches] => (
            time,
            window,
            Action::Wheel {
                x: number(x)?,
                y: number(y)?,
                notches: notches
                    .parse()
                    .map_err(|_| format!("not a notch count: {notches}"))?,
            },
        ),
        [time, "chars", window, text] => (time, window, Action::Chars((*text).to_owned())),
        [time, "command", window, id] => (
            time,
            window,
            Action::Command(id.parse().map_err(|_| format!("not a command id: {id}"))?),
        ),
        _ => {
            return Err(
                "expected `<ms> click|rclick <class> <x> <y>`, `<ms> move <class> <x> <y>`, `<ms> drag <class> <x0> <y0> <x1> <y1>`, `<ms> key <class> <key>[+<key>...] [hold ms]`, `<ms> chars <class> <text>` `<ms> command <class> <id>`, `<ms> wheel <class> <x> <y> <notches>` or `<ms> close <class>`"
                    .to_owned(),
            );
        }
    };
    Ok(Input {
        scaled_ms: scaled_ms
            .parse()
            .map_err(|_| format!("not a time: {scaled_ms}"))?,
        window: (*window).to_owned(),
        action,
    })
}

/// One plan line: a single input, or an `every` line's repeats.
fn parse_entry(line: &str) -> Result<Vec<Input>, String> {
    let Some(rest) = line.strip_prefix("every ") else {
        return parse_line(line).map(|input| vec![input]);
    };
    let words: Vec<&str> = rest.split_whitespace().collect();
    let [period, first, last, input @ ..] = words.as_slice() else {
        return Err("expected `every <period> <first> <last> <click or key ...>`".to_owned());
    };
    let time = |word: &str| {
        word.parse::<u64>()
            .map_err(|_| format!("not a time: {word}"))
    };
    let (period, first, last) = (time(period)?, time(first)?, time(last)?);
    if period == 0 || last < first {
        return Err("`every` needs a period above 0 and first <= last".to_owned());
    }
    let input = input.join(" ");
    (first..=last)
        .step_by(usize::try_from(period).map_err(|_| "period too large".to_owned())?)
        .map(|at| parse_line(&format!("{at} {input}")))
        .collect()
}

/// What starts a trigger line's input.
#[derive(Debug, PartialEq, Eq)]
enum On {
    /// An engine debug-log line, whole and exact.
    Log(String),
    /// A tag the engine logs, by its kind: `layerwait` for `<layerwait ...>`.
    Tag(String),
    /// A script function the VM calls, by name: `_ms_pause`.
    Call(String),
    /// A `FrameLayer_SendMessage` the script sends, by its code.
    Message(u32),
    /// An event a proxy hook logs, by its `ev` name: `wait_start`.
    Hook(String),
}

/// The nth log line or script call that ends a key hold.
#[derive(Debug, PartialEq)]
struct Until {
    /// `On::Log` or `On::Call`.
    on: On,
    count: u32,
}

/// A plan line that fires on an engine event instead of at a time.
struct Trigger {
    line: usize,
    on: On,
    /// Real time from the event to the input.
    after: Duration,
    max: Option<u32>,
    /// The first event count that fires.
    from: u32,
    /// The event that ends a key hold early; the key's hold time is then its cap.
    until: Option<Until>,
    /// `until` events seen since the trigger last fired.
    until_seen: AtomicU32,
    /// A click's period while the script stays on the step that fired it.
    repeat: Option<Duration>,
    /// Each click waits for the current segment to finish fading in.
    revealed: bool,
    /// `repeat` came from `stall`: each repeat is a stall, logged as one.
    stall: bool,
    window: String,
    action: Action,
    fired: AtomicU32,
    released: AtomicBool,
}

#[derive(Default)]
struct Plan {
    timed: Vec<Input>,
    triggers: Vec<Trigger>,
}

/// Splits a line into words, a `"..."` run being one word without its quotes.
fn words(line: &str) -> Result<Vec<String>, String> {
    let mut words = Vec::new();
    let mut rest = line.trim_start();
    while !rest.is_empty() {
        if let Some(quoted) = rest.strip_prefix('"') {
            let end = quoted.find('"').ok_or("unclosed quote")?;
            words.push(quoted[..end].to_owned());
            rest = quoted[end + 1..].trim_start();
        } else {
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            words.push(rest[..end].to_owned());
            rest = rest[end..].trim_start();
        }
    }
    Ok(words)
}

/// `until "<log line>" [<n>]` or `until-call <function> [<n>]`, and the words after it.
fn parse_until<'a>(
    option: &str,
    value: &str,
    tail: &'a [String],
) -> Result<(Until, &'a [String]), String> {
    let on = if option == "until" {
        On::Log(value.to_owned())
    } else {
        On::Call(value.to_owned())
    };
    let (count, tail) = match tail {
        [count, after @ ..] if count.bytes().all(|byte| byte.is_ascii_digit()) => (
            count.parse().map_err(|_| format!("not a count: {count}"))?,
            after,
        ),
        _ => (1, tail),
    };
    if count == 0 {
        return Err(format!("`{option}` needs a count above 0"));
    }
    Ok((Until { on, count }, tail))
}

fn parse_trigger(line: usize, text: &str) -> Result<Trigger, String> {
    const USAGE: &str = "expected `on-log \"<text>\"`, `on-tag <kind>`, `on-call <function>`, `on-message <code>` or `on-hook <event>`, then \
                         [after <real ms>] [max <n>] [from <n>] [until \"<log text>\" [<n>] | until-call <function> [<n>]] [repeat <real ms> | stall <real ms>] [revealed] and a click or key input";
    let words = words(text)?;
    let [kind, subject, rest @ ..] = words.as_slice() else {
        return Err(USAGE.to_owned());
    };
    let on = match kind.as_str() {
        "on-log" => On::Log(subject.clone()),
        "on-tag" => On::Tag(subject.clone()),
        "on-call" => On::Call(subject.clone()),
        "on-hook" => On::Hook(subject.clone()),
        "on-message" => On::Message(
            subject
                .parse()
                .map_err(|_| format!("not a message code: {subject}"))?,
        ),
        _ => return Err(USAGE.to_owned()),
    };
    let (mut after, mut max, mut until, mut repeat) = (Duration::ZERO, None, None, None);
    let mut from = 1;
    let (mut revealed, mut stall) = (false, false);
    let mut rest = rest;
    loop {
        match rest {
            [option, value, tail @ ..] if option == "after" => {
                after = Duration::from_millis(
                    value.parse().map_err(|_| format!("not a delay: {value}"))?,
                );
                rest = tail;
            }
            [option, value, tail @ ..] if option == "max" => {
                max = Some(value.parse().map_err(|_| format!("not a count: {value}"))?);
                rest = tail;
            }
            [option, value, tail @ ..] if option == "from" => {
                from = value.parse().map_err(|_| format!("not a count: {value}"))?;
                rest = tail;
            }
            [option, value, tail @ ..] if option == "until" || option == "until-call" => {
                if until.is_some() {
                    return Err("one `until` per line".to_owned());
                }
                let (parsed, tail) = parse_until(option, value, tail)?;
                until = Some(parsed);
                rest = tail;
            }
            [option, value, tail @ ..] if option == "repeat" || option == "stall" => {
                let period: u64 = value
                    .parse()
                    .map_err(|_| format!("not a period: {value}"))?;
                if period == 0 {
                    return Err(format!("`{option}` needs a period above 0"));
                }
                if repeat.is_some() {
                    return Err("`repeat` and `stall` exclude each other".to_owned());
                }
                repeat = Some(Duration::from_millis(period));
                stall = option == "stall";
                rest = tail;
            }
            [option, tail @ ..] if option == "revealed" => {
                revealed = true;
                rest = tail;
            }
            _ => break,
        }
    }
    let input = parse_line(&format!("0 {}", rest.join(" ")))?;
    if until.is_some() && !matches!(input.action, Action::Keys { .. }) {
        return Err("`until` needs a key input".to_owned());
    }
    let click = matches!(input.action, Action::Click { .. });
    if repeat.is_some() && !click {
        let option = if stall { "stall" } else { "repeat" };
        return Err(format!("`{option}` needs a click input"));
    }
    if let Some(max) = max.filter(|max| *max < from) {
        return Err(format!(
            "`from {from} max {max}` never fires: both count events, so event {from} alone is `from {from} max {from}`"
        ));
    }
    if revealed && !click {
        return Err("`revealed` needs a click input".to_owned());
    }
    Ok(Trigger {
        line,
        on,
        after,
        max,
        from,
        until,
        until_seen: AtomicU32::new(0),
        repeat,
        revealed,
        stall,
        window: input.window,
        action: input.action,
        fired: AtomicU32::new(0),
        released: AtomicBool::new(false),
    })
}

/// The whole plan, or the first bad line: a plan that half runs would make the trace lie about what was sent.
fn parse(text: &str) -> Result<Plan, String> {
    let mut plan = Plan::default();
    for (number, line) in (1..).zip(text.lines()) {
        let line = line.split('#').next().unwrap_or_default().trim();
        if line.is_empty() {
            continue;
        }
        let at = |error| format!("line {number}: {error}");
        if line.starts_with("on-") {
            plan.triggers.push(parse_trigger(number, line).map_err(at)?);
        } else {
            plan.timed.extend(parse_entry(line).map_err(at)?);
        }
    }
    plan.timed.sort_by_key(|input| input.scaled_ms);
    Ok(plan)
}

static TRIGGERS: OnceLock<Vec<Trigger>> = OnceLock::new();

/// An unattended run must not idle the display off: recorder 17b's engine stopped taking clicks 25 s in, when its
/// render loop jumped from 60 to about 500 ticks a second, the pattern of a lost or occluded device. The flags hold
/// while the calling thread, the exe's main thread, lives; `display_on` logs whether the call took.
fn keep_display_on() {
    // SAFETY: SetThreadExecutionState takes flags only.
    let previous = unsafe {
        SetThreadExecutionState(ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED)
    };
    trace::event(&format!("\"ev\":\"display_on\",\"ok\":{}", previous != 0));
}

/// Runs in `DllMain`: reads the plan, arms its triggers and starts the thread that posts its timed inputs. `start` is
/// when the clock scaling began.
pub fn attach(exe: &Path, start: Instant, scale: u32) {
    let path = exe.with_file_name(PLAN_FILE);
    let Ok(text) = std::fs::read_to_string(&path) else {
        trace::event("\"ev\":\"input_plan\",\"found\":false");
        return;
    };
    let plan = match parse(&text) {
        Ok(plan) => plan,
        Err(error) => {
            trace::event(&format!(
                "\"ev\":\"input_plan\",\"found\":true,\"error\":{}",
                trace::string(&error)
            ));
            // A run without its inputs shows nothing: end it now. From a thread, as this one holds the loader's lock.
            spawn(|| std::process::exit(2));
            return;
        }
    };
    trace::event(&format!(
        "\"ev\":\"input_plan\",\"found\":true,\"inputs\":{},\"triggers\":{},\"scale\":{scale}",
        plan.timed.len(),
        plan.triggers.len()
    ));
    patch_imports();
    keep_display_on();
    if !plan.triggers.is_empty() {
        TRIGGERS.get_or_init(|| plan.triggers);
    }
    if plan.timed.is_empty() {
        return;
    }
    let timed = plan.timed;
    spawn(move || run(&timed, start, scale.max(1)));
}

fn spawn(work: impl FnOnce() + Send + 'static) {
    let spawned = std::thread::Builder::new()
        .name("marie-recorder-input".into())
        .spawn(work);
    if let Err(error) = spawned {
        trace::event(&format!(
            "\"ev\":\"error\",\"what\":{}",
            trace::string(&error.to_string())
        ));
    }
}

/// An engine debug-log line: fires `on-log` triggers, `on-tag` triggers when the line is a tag, and ends `until` holds.
pub fn on_log(text: &str, tag_kind: Option<&str>) {
    let Some(triggers) = TRIGGERS.get() else {
        return;
    };
    for trigger in triggers {
        if matches!(&trigger.until, Some(Until { on: On::Log(line), .. }) if line == text) {
            count_until(trigger);
        }
        let hit = match &trigger.on {
            On::Log(line) => line == text,
            On::Tag(kind) => tag_kind == Some(kind.as_str()),
            On::Call(_) | On::Message(_) | On::Hook(_) => false,
        };
        if hit {
            fire(trigger, text);
        }
    }
}

/// A script function call the VM is about to run: fires `on-call` triggers. A `_ms_*` call ends `repeat` clicks
/// before any trigger fires, so a click fired on it repeats until the next one.
pub fn on_call(name: &str) {
    let Some(triggers) = TRIGGERS.get() else {
        return;
    };
    if name.starts_with("_ms_") {
        SCRIPT_STEP.fetch_add(1, Ordering::Relaxed);
    }
    for trigger in triggers {
        if matches!(&trigger.until, Some(Until { on: On::Call(function), .. }) if function == name)
        {
            count_until(trigger);
        }
        if matches!(&trigger.on, On::Call(function) if function == name) {
            fire(trigger, name);
        }
    }
}

/// One more `until` event: releases the hold at its count.
fn count_until(trigger: &Trigger) {
    let seen = trigger.until_seen.fetch_add(1, Ordering::Relaxed) + 1;
    if trigger
        .until
        .as_ref()
        .is_some_and(|until| seen >= until.count)
    {
        trigger.released.store(true, Ordering::Relaxed);
    }
}

/// A new text page started: ends `repeat` clicks.
pub fn on_page() {
    SCRIPT_STEP.fetch_add(1, Ordering::Relaxed);
}

/// A `FrameLayer_SendMessage` the script is about to send: fires `on-message` triggers.
pub fn on_message(code: u32) {
    let Some(triggers) = TRIGGERS.get() else {
        return;
    };
    for trigger in triggers {
        if trigger.on == On::Message(code) {
            fire(trigger, &code.to_string());
        }
    }
}

/// An event one of the proxy's hooks just logged, by its `ev` name: fires `on-hook` triggers.
pub fn on_hook(event: &str) {
    let Some(triggers) = TRIGGERS.get() else {
        return;
    };
    for trigger in triggers {
        if matches!(&trigger.on, On::Hook(name) if name == event) {
            fire(trigger, event);
        }
    }
}

/// Logs an `input_trigger` event and posts the trigger's input on a thread of its own after its delay. Runs on the
/// engine's thread, so it never waits.
fn fire(trigger: &'static Trigger, event: &str) {
    let count = trigger.fired.fetch_add(1, Ordering::Relaxed) + 1;
    let within = count >= trigger.from && trigger.max.is_none_or(|max| count <= max);
    trace::event(&format!(
        "\"ev\":\"input_trigger\",\"line\":{},\"event\":{},\"count\":{count},\"after_ms\":{},\"fires\":{within}",
        trigger.line,
        trace::string(event),
        trigger.after.as_millis()
    ));
    if !within {
        return;
    }
    trigger.until_seen.store(0, Ordering::Relaxed);
    trigger.released.store(false, Ordering::Relaxed);
    let step = SCRIPT_STEP.load(Ordering::Relaxed);
    spawn(move || {
        std::thread::sleep(trigger.after);
        let head = format!("\"trigger\":{},\"count\":{count}", trigger.line);
        let Some(period) = trigger.repeat else {
            let mut head = head;
            if trigger.revealed {
                let waited = wait_revealed(None);
                let _ = write!(head, ",\"revealed_ms\":{}", waited.as_millis());
            }
            let until = trigger.until.as_ref().map(|_| &trigger.released);
            post(&trigger.window, &trigger.action, &head, until);
            return;
        };
        let mut repeat: u32 = 1;
        while SCRIPT_STEP.load(Ordering::Relaxed) == step {
            if trigger.stall && repeat > 1 {
                trace::event(&format!(
                    "\"ev\":\"input_stall\",{head},\"repeat\":{repeat},\"stalled_ms\":{}",
                    period.as_millis()
                ));
            }
            let mut label = format!("{head},\"repeat\":{repeat}");
            if trigger.revealed {
                let waited = wait_revealed(Some(step));
                if SCRIPT_STEP.load(Ordering::Relaxed) != step {
                    return;
                }
                let _ = write!(label, ",\"revealed_ms\":{}", waited.as_millis());
            }
            post(&trigger.window, &trigger.action, &label, None);
            repeat += 1;
            std::thread::sleep(period);
        }
    });
}

/// Waits until the current segment has faded in whole, or the script leaves `step`; returns the time waited.
fn wait_revealed(step: Option<u32>) -> Duration {
    let start = Instant::now();
    while !reveal::segment_shown()
        && step.is_none_or(|step| SCRIPT_STEP.load(Ordering::Relaxed) == step)
    {
        std::thread::sleep(UNTIL_POLL);
    }
    start.elapsed()
}

/// Points the exe's `USER32` input imports at the hooks below and logs one `iat` event per import.
fn patch_imports() {
    let patch = |function: &CStr, replacement: usize| {
        let previous = iat::patch_address(c"USER32.dll", function, replacement);
        trace::event(&format!(
            "\"ev\":\"iat\",\"import\":{},\"ok\":{}",
            trace::string(&format!("USER32.dll!{}", function.to_string_lossy())),
            previous.is_some()
        ));
        previous
    };
    // Each transmute turns the slot's old value, the loader-bound address of that import, back into its signature.
    let key_state = async_key_state_hook as GetAsyncKeyState as usize;
    if let Some(previous) = patch(c"GetAsyncKeyState", key_state) {
        // SAFETY: see above.
        let original = unsafe { core::mem::transmute::<usize, GetAsyncKeyState>(previous) };
        GET_ASYNC_KEY_STATE.get_or_init(|| original);
    }
    if let Some(previous) = patch(c"GetCursorPos", cursor_pos_hook as GetCursorPos as usize) {
        // SAFETY: see above.
        let original = unsafe { core::mem::transmute::<usize, GetCursorPos>(previous) };
        GET_CURSOR_POS.get_or_init(|| original);
    }
    let active = active_window_hook as GetActiveWindow as usize;
    if let Some(previous) = patch(c"GetActiveWindow", active) {
        // SAFETY: see above.
        let original = unsafe { core::mem::transmute::<usize, GetActiveWindow>(previous) };
        GET_ACTIVE_WINDOW.get_or_init(|| original);
    }
}

fn is_held(vk: u16) -> bool {
    HELD.get(usize::from(vk))
        .is_some_and(|holds| holds.load(Ordering::Relaxed) > 0)
}

fn set_held(vk: u16, down: bool) {
    let Some(holds) = HELD.get(usize::from(vk)) else {
        return;
    };
    let holds = if down {
        holds.fetch_add(1, Ordering::Relaxed) + 1
    } else {
        holds
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1))
            .map_or(0, |n| n - 1)
    };
    trace::event(&format!(
        "\"ev\":\"input_state\",\"vk\":{vk},\"down\":{down},\"holds\":{holds}"
    ));
}

fn set_cursor(x: i32, y: i32) {
    CURSOR_X.store(x, Ordering::Relaxed);
    CURSOR_Y.store(y, Ordering::Relaxed);
    CURSOR_SET.store(true, Ordering::Relaxed);
    trace::event(&format!("\"ev\":\"input_state\",\"cursor\":[{x},{y}]"));
}

extern "system" fn async_key_state_hook(vk: i32) -> i16 {
    let original = GET_ASYNC_KEY_STATE
        .get()
        .expect("the original is stored before the slot is swapped");
    let real = original(vk);
    let held = u16::try_from(vk).is_ok_and(is_held);
    if held { real | KEY_DOWN_BIT } else { real }
}

extern "system" fn cursor_pos_hook(point: *mut POINT) -> i32 {
    let original = GET_CURSOR_POS
        .get()
        .expect("the original is stored before the slot is swapped");
    if !CURSOR_SET.load(Ordering::Relaxed) || point.is_null() {
        return original(point);
    }
    // SAFETY: GetCursorPos's contract: a non-null `point` is writable.
    unsafe {
        point.write(POINT {
            x: CURSOR_X.load(Ordering::Relaxed),
            y: CURSOR_Y.load(Ordering::Relaxed),
        });
    }
    1
}

/// The real active window when it is `APP` or one of its own windows, else the `APP` window: the engine reads held
/// input and renders at its full frame rate only while it believes it is active.
extern "system" fn active_window_hook() -> HWND {
    let original = GET_ACTIVE_WINDOW
        .get()
        .expect("the original is stored before the slot is swapped");
    let real = original();
    let app = app_window();
    if ACTIVE_REAL.swap(real.expose_provenance(), Ordering::Relaxed) != real.expose_provenance() {
        log_active_real(real, app);
    }
    if app.is_null() || real == app {
        return real;
    }
    // SAFETY: GetParent accepts any handle, null or stale included, and returns null for those.
    if !real.is_null() && unsafe { GetParent(real) } == app {
        return real;
    }
    if ACTIVE_OVERRIDES.fetch_add(1, Ordering::Relaxed) == 0 {
        trace::event(&format!(
            "\"ev\":\"input_state\",\"active_override\":\"{:#x}\"",
            app.expose_provenance()
        ));
    }
    app
}

fn log_active_real(real: HWND, app: HWND) {
    let mut class = [0u16; 64];
    let mut process = 0;
    let (length, parent) = if real.is_null() {
        (0, core::ptr::null_mut())
    } else {
        // SAFETY: `class` is writable for its stated length; a stale handle makes these calls fail, not fault.
        unsafe {
            GetWindowThreadProcessId(real, &raw mut process);
            (GetClassNameW(real, class.as_mut_ptr(), 64), GetParent(real))
        }
    };
    let class = String::from_utf16_lossy(&class[..usize::try_from(length).unwrap_or(0)]);
    // SAFETY: no preconditions.
    let own = process == unsafe { GetCurrentProcessId() };
    trace::event(&format!(
        "\"ev\":\"active_real\",\"hwnd\":\"{:#x}\",\"class\":{},\"own_process\":{own},\"parent\":\"{:#x}\",\"app\":\"{:#x}\"",
        real.expose_provenance(),
        trace::string(&class),
        parent.expose_provenance(),
        app.expose_provenance()
    ));
}

/// Overrides of the real `GetActiveWindow` answer so far.
pub fn active_overrides() -> u32 {
    ACTIVE_OVERRIDES.load(Ordering::Relaxed)
}

/// The `APP` window, found once and cached.
fn app_window() -> HWND {
    let cached = APP_WINDOW.load(Ordering::Relaxed);
    if cached != 0 {
        return core::ptr::with_exposed_provenance_mut(cached);
    }
    let found = top_window();
    APP_WINDOW.store(found.expose_provenance(), Ordering::Relaxed);
    found
}

fn run(inputs: &[Input], start: Instant, scale: u32) {
    for input in inputs {
        let due = start + Duration::from_millis(input.scaled_ms / u64::from(scale));
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        let head = format!("\"scaled_ms\":{}", input.scaled_ms);
        post(&input.window, &input.action, &head, None);
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// This process's top-level `APP` window, or null.
fn top_window() -> HWND {
    let class = wide(TOP_CLASS);
    let mut after: HWND = core::ptr::null_mut();
    loop {
        // SAFETY: a null parent searches top-level windows; `class` is NUL-terminated and outlives the call.
        let window = unsafe {
            FindWindowExW(
                core::ptr::null_mut(),
                after,
                class.as_ptr(),
                core::ptr::null(),
            )
        };
        if window.is_null() {
            return window;
        }
        let mut process = 0;
        // SAFETY: `window` came from FindWindowExW; `process` receives its owner's id.
        unsafe { GetWindowThreadProcessId(window, &raw mut process) };
        // SAFETY: no preconditions.
        if process == unsafe { GetCurrentProcessId() } {
            return window;
        }
        after = window;
    }
}

fn target(class: &str) -> HWND {
    let top = app_window();
    if class == TOP_CLASS || top.is_null() {
        return top;
    }
    let class = wide(class);
    // SAFETY: `top` is a live window of this process; `class` is NUL-terminated and outlives the call.
    unsafe {
        FindWindowExW(
            top,
            core::ptr::null_mut(),
            class.as_ptr(),
            core::ptr::null(),
        )
    }
}

fn client_size(window: HWND) -> (i32, i32) {
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: `window` is a live window; `rect` receives its client rectangle.
    unsafe { GetClientRect(window, &raw mut rect) };
    (rect.right - rect.left, rect.bottom - rect.top)
}

/// A message's lParam from its low and high words.
fn lparam(low: u16, high: u16) -> isize {
    let word = u32::from(high) << 16 | u32::from(low);
    isize::from_ne_bytes(word.to_ne_bytes())
}

/// Moves the pointer to the logical point, then turns the wheel there by `notches`, and logs it after `head`.
fn wheel(window: HWND, head: &str, x: i32, y: i32, notches: i16) {
    let (position, place) = point_at(window, x, y);
    let moved = send(window, WM_MOUSEMOVE, 0, position);
    let delta = notches.saturating_mul(WHEEL_DELTA);
    let wparam = usize::from(u16::from_ne_bytes(delta.to_ne_bytes())) << 16;
    let ok = moved & send(window, WM_MOUSEWHEEL, wparam, screen_lparam(window, x, y));
    trace::event(&format!(
        "{head},\"action\":\"wheel\",\"notches\":{notches},{place},\"ok\":{ok}"
    ));
}

/// One wheel notch, `WHEEL_DELTA`.
const WHEEL_DELTA: i16 = 120;

/// `WM_MOUSEWHEEL`'s lParam: the logical point in screen pixels, as the message carries it.
fn screen_lparam(window: HWND, x: i32, y: i32) -> isize {
    let (width, height) = client_size(window);
    let mut screen = POINT {
        x: x * width / LOGICAL_WIDTH,
        y: y * height / LOGICAL_HEIGHT,
    };
    // SAFETY: `window` is a live window; `screen` holds a client point and receives the screen point.
    unsafe { ClientToScreen(window, &raw mut screen) };
    let word = |value: i32| u16::from_ne_bytes(i16::try_from(value).unwrap_or(0).to_ne_bytes());
    lparam(word(screen.x), word(screen.y))
}

fn send(window: HWND, message: u32, wparam: usize, lparam: isize) -> bool {
    // SAFETY: posting to a window takes no pointers; a stale handle only makes the call fail.
    unsafe { PostMessageW(window, message, wparam, lparam) != 0 }
}

/// Holds for `hold`, or until `released` turns true when given. Returns whether `released` ended it.
fn hold_keys(hold: Duration, released: Option<&AtomicBool>) -> bool {
    let Some(released) = released else {
        std::thread::sleep(hold);
        return false;
    };
    let end = Instant::now() + hold;
    while Instant::now() < end {
        if released.load(Ordering::Relaxed) {
            return true;
        }
        std::thread::sleep(UNTIL_POLL);
    }
    false
}

/// Puts the cursor at the page point (`x`, `y`) of `window`; returns the mouse messages' lParam and the place's trace fields.
fn point_at(window: HWND, x: i32, y: i32) -> (isize, String) {
    let (width, height) = client_size(window);
    let px = x * width / LOGICAL_WIDTH;
    let py = y * height / LOGICAL_HEIGHT;
    let mut screen = POINT { x: px, y: py };
    // SAFETY: `window` is a live window; `screen` holds a client point and receives the screen point.
    unsafe { ClientToScreen(window, &raw mut screen) };
    set_cursor(screen.x, screen.y);
    let position = lparam(
        u16::try_from(px).unwrap_or(0),
        u16::try_from(py).unwrap_or(0),
    );
    let place = format!(
        "\"x\":{x},\"y\":{y},\"client\":[{width},{height}],\"px\":[{px},{py}],\"screen\":[{},{}]",
        screen.x, screen.y
    );
    (position, place)
}

/// The pointer at `x`, `y`: a move with no button (`None`), or the left button alone down or up there, traced after
/// `head`.
fn pointer(window: HWND, x: i32, y: i32, button: Option<bool>, head: &str) {
    let (position, place) = point_at(window, x, y);
    let (name, ok) = match button {
        None => ("move", send(window, WM_MOUSEMOVE, 0, position)),
        Some(true) => {
            set_held(VK_LBUTTON, true);
            let flag = usize::try_from(MK_LBUTTON).unwrap_or(1);
            let ok = send(window, WM_MOUSEMOVE, 0, position)
                & send(window, WM_LBUTTONDOWN, flag, position);
            ("press", ok)
        }
        Some(false) => {
            let ok = send(window, WM_LBUTTONUP, 0, position);
            set_held(VK_LBUTTON, false);
            ("release", ok)
        }
    };
    trace::event(&format!("{head},\"action\":\"{name}\",{place},\"ok\":{ok}"));
}

/// Presses the left button at `from`, moves it to `to` in [`DRAG_STEPS`] and releases it there; returns the end's trace
/// fields and whether every message was posted.
fn drag(window: HWND, from: (i32, i32), to: (i32, i32)) -> (String, bool) {
    let held = usize::try_from(MK_LBUTTON).unwrap_or(1);
    let (mut position, mut place) = point_at(window, from.0, from.1);
    set_held(VK_LBUTTON, true);
    let mut ok =
        send(window, WM_MOUSEMOVE, 0, position) & send(window, WM_LBUTTONDOWN, held, position);
    for step in 1..=DRAG_STEPS {
        std::thread::sleep(HOLD);
        let x = from.0 + (to.0 - from.0) * step / DRAG_STEPS;
        let y = from.1 + (to.1 - from.1) * step / DRAG_STEPS;
        (position, place) = point_at(window, x, y);
        ok &= send(window, WM_MOUSEMOVE, held, position);
    }
    std::thread::sleep(HOLD);
    ok &= send(window, WM_LBUTTONUP, 0, position);
    set_held(VK_LBUTTON, false);
    (place, ok)
}

/// Posts one input and logs it as an `input` event that starts with `label` (its time or its trigger). A key input with
/// `released` holds until that flag turns true, its hold time being the cap.
fn post(class: &str, action: &Action, label: &str, released: Option<&AtomicBool>) {
    let window = target(class);
    let head = format!(
        "\"ev\":\"input\",{label},\"window\":{},\"hwnd\":\"{:#x}\"",
        trace::string(class),
        window.expose_provenance()
    );
    if window.is_null() {
        trace::event(&format!("{head},\"ok\":false"));
        return;
    }
    match action {
        Action::Click { x, y, right } => {
            let (name, button, flag, down, up) = if *right {
                (
                    "rclick",
                    VK_RBUTTON,
                    MK_RBUTTON,
                    WM_RBUTTONDOWN,
                    WM_RBUTTONUP,
                )
            } else {
                (
                    "click",
                    VK_LBUTTON,
                    MK_LBUTTON,
                    WM_LBUTTONDOWN,
                    WM_LBUTTONUP,
                )
            };
            let (position, place) = point_at(window, *x, *y);
            set_held(button, true);
            let pressed = send(window, WM_MOUSEMOVE, 0, position)
                & send(window, down, usize::try_from(flag).unwrap_or(1), position);
            std::thread::sleep(HOLD);
            let ok = pressed & send(window, up, 0, position);
            set_held(button, false);
            crate::grab::clicked(*right, crate::reveal::frames());
            trace::event(&format!("{head},\"action\":\"{name}\",{place},\"ok\":{ok}"));
        }
        Action::Button { x, y, down } => pointer(window, *x, *y, Some(*down), &head),
        Action::Drag { from, to } => {
            let (place, ok) = drag(window, *from, *to);
            trace::event(&format!(
                "{head},\"action\":\"drag\",\"from\":[{},{}],{place},\"ok\":{ok}",
                from.0, from.1
            ));
        }
        Action::Move { x, y } => pointer(window, *x, *y, None, &head),
        Action::Keys { name, keys, hold } => {
            let mut ok = true;
            for &(vk, scan) in keys {
                set_held(vk, true);
                ok &= send(window, WM_KEYDOWN, usize::from(vk), lparam(1, scan));
            }
            let held_from = Instant::now();
            let ended_by = if hold_keys(*hold, released) {
                "until"
            } else {
                "hold"
            };
            let held_ms = held_from.elapsed().as_millis();
            for &(vk, scan) in keys.iter().rev() {
                ok &= send(
                    window,
                    WM_KEYUP,
                    usize::from(vk),
                    lparam(1, scan | KEY_UP_FLAGS),
                );
                set_held(vk, false);
            }
            trace::event(&format!(
                "{head},\"action\":\"key\",\"key\":{},\"hold_ms\":{},\"held_ms\":{held_ms},\"ended_by\":\"{ended_by}\",\"ok\":{ok}",
                trace::string(name),
                hold.as_millis()
            ));
        }
        Action::Command(id) => {
            let ok = send(window, WM_COMMAND, usize::from(*id), 0);
            trace::event(&format!(
                "{head},\"action\":\"command\",\"id\":{id},\"ok\":{ok}"
            ));
        }
        Action::Wheel { x, y, notches } => wheel(window, &head, *x, *y, *notches),
        Action::Close => {
            let ok = send(window, WM_CLOSE, 0, 0);
            trace::event(&format!("{head},\"action\":\"close\",\"ok\":{ok}"));
        }
        Action::Chars(text) => {
            let ok = text
                .encode_utf16()
                .all(|unit| send(window, WM_CHAR, usize::from(unit), 1));
            trace::event(&format!(
                "{head},\"action\":\"chars\",\"count\":{},\"ok\":{ok}",
                text.chars().count()
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn press_and_release_parse_apart() {
        let inputs = parse("1000 press ImageWnd 302 197\n5000 release ImageWnd 302 197\n")
            .expect("valid plan")
            .timed;
        assert!(matches!(
            inputs[0].action,
            Action::Button {
                x: 302,
                y: 197,
                down: true
            }
        ));
        assert!(matches!(
            inputs[1].action,
            Action::Button { down: false, .. }
        ));
    }

    #[test]
    fn plan_parses_sorted_and_rejects_a_bad_line_whole() {
        let plan = "# comment\n9000 key APP return\n\n4000 click ImageWnd 512 300  # cancel\n12000 key APP shift+control 2000\n";
        let inputs = parse(plan).expect("valid plan").timed;
        let times: Vec<u64> = inputs.iter().map(|input| input.scaled_ms).collect();
        assert_eq!(times, [4000, 9000, 12000]);
        assert!(matches!(
            inputs[0].action,
            Action::Click {
                x: 512,
                y: 300,
                right: false
            }
        ));
        assert_eq!(inputs[0].window, "ImageWnd");
        let Action::Keys { keys, hold, .. } = &inputs[1].action else {
            panic!("a key input")
        };
        assert_eq!((keys.as_slice(), *hold), ([(0x0d, 0x1c)].as_slice(), HOLD));
        let Action::Keys { keys, hold, .. } = &inputs[2].action else {
            panic!("a chord input")
        };
        assert_eq!(
            (keys.as_slice(), *hold),
            (
                [(0x10, 0x2a), (0x11, 0x1d)].as_slice(),
                Duration::from_secs(2)
            )
        );

        let command = parse("5000 command APP 40040\n").expect("valid plan").timed;
        assert!(matches!(command[0].action, Action::Command(40040)));

        let wheel = parse("5000 wheel ImageWnd 512 300 -1\n")
            .expect("valid plan")
            .timed;
        assert!(matches!(
            wheel[0].action,
            Action::Wheel {
                x: 512,
                y: 300,
                notches: -1
            }
        ));

        let error = parse("1000 click APP 1 1\n2000 key APP shift+f13\n").err();
        assert_eq!(error.as_deref(), Some("line 2: unknown key: f13"));
    }

    #[test]
    fn an_every_line_repeats_its_input_from_first_to_last() {
        let plan =
            "20000 key APP shift+control 500\nevery 8000 28000 52000 click ImageWnd 512 300\n";
        let inputs = parse(plan).expect("valid plan").timed;
        let times: Vec<u64> = inputs.iter().map(|input| input.scaled_ms).collect();
        assert_eq!(times, [20000, 28000, 36000, 44000, 52000]);
        assert!(matches!(
            inputs[4].action,
            Action::Click {
                x: 512,
                y: 300,
                right: false
            }
        ));

        let error = parse("every 0 1000 2000 click APP 1 1\n").err();
        assert_eq!(
            error.as_deref(),
            Some("line 1: `every` needs a period above 0 and first <= last")
        );
    }

    #[test]
    fn on_lines_parse_their_event_options_and_input() {
        let plan = concat!(
            "on-log \"enable cancel\" max 3 until \"disable cancel\" key APP shift+control 20000\n",
            "1000 click APP 1 1\n",
            "on-call _ms_pause after 1500 click ImageWnd 512 300 # advance\n",
            "on-tag layerwait key ImageWnd return\n",
            "on-message 117 after 2000 key ImageWnd down\n",
            "on-call _ms_page after 500 repeat 1000 click ImageWnd 512 300\n",
            "on-call _ms_pause revealed repeat 500 click ImageWnd 512 300\n",
        );
        let plan = parse(plan).expect("valid plan");
        assert_eq!(plan.timed.len(), 1);
        let [chord, pause, tag, choice, page, gated] = plan.triggers.as_slice() else {
            panic!("six triggers")
        };
        assert!(!gated.stall);
        assert_eq!(
            (gated.revealed, gated.repeat, page.revealed),
            (true, Some(Duration::from_millis(500)), false)
        );
        assert_eq!(
            (page.after, page.repeat, pause.repeat),
            (
                Duration::from_millis(500),
                Some(Duration::from_secs(1)),
                None
            )
        );
        assert_eq!(
            (&chord.on, chord.line, chord.max, chord.until.as_ref()),
            (
                &On::Log("enable cancel".to_owned()),
                1,
                Some(3),
                Some(&Until {
                    on: On::Log("disable cancel".to_owned()),
                    count: 1
                })
            )
        );
        assert!(
            matches!(&chord.action, Action::Keys { name, hold, .. } if name == "shift+control" && *hold == Duration::from_secs(20))
        );
        assert_eq!(
            (&pause.on, pause.after, pause.window.as_str()),
            (
                &On::Call("_ms_pause".to_owned()),
                Duration::from_millis(1500),
                "ImageWnd"
            )
        );
        assert!(matches!(
            pause.action,
            Action::Click {
                x: 512,
                y: 300,
                right: false
            }
        ));
        assert_eq!(
            (&tag.on, tag.after, tag.max),
            (&On::Tag("layerwait".to_owned()), Duration::ZERO, None)
        );
        assert_eq!(
            (&choice.on, choice.after),
            (&On::Message(117), Duration::from_secs(2))
        );
        assert!(matches!(&choice.action, Action::Keys { name, .. } if name == "down"));

        let error = parse("on-log \"enable cancel\" until \"x\" click APP 1 1\n").err();
        assert_eq!(error.as_deref(), Some("line 1: `until` needs a key input"));
        let error = parse("on-call _ms_pause repeat 1000 key APP return\n").err();
        assert_eq!(
            error.as_deref(),
            Some("line 1: `repeat` needs a click input")
        );
        let error = parse("on-call _ms_pause revealed key APP return\n").err();
        assert_eq!(
            error.as_deref(),
            Some("line 1: `revealed` needs a click input")
        );
        let error = parse("on-call _ms_pause repeat 0 click APP 1 1\n").err();
        assert_eq!(
            error.as_deref(),
            Some("line 1: `repeat` needs a period above 0")
        );
        let error = parse("on-log \"enable cancel key APP return\n").err();
        assert_eq!(error.as_deref(), Some("line 1: unclosed quote"));
        let error = parse("on-message show key APP return\n").err();
        assert_eq!(error.as_deref(), Some("line 1: not a message code: show"));
    }

    #[test]
    fn a_stall_line_clicks_once_and_repeats_only_after_its_period() {
        let plan = parse("on-call _ms_page after 300 revealed stall 5000 click ImageWnd 512 300\n")
            .expect("valid plan");
        let [stalled] = plan.triggers.as_slice() else {
            panic!("one trigger")
        };
        assert_eq!(
            (
                stalled.after,
                stalled.revealed,
                stalled.repeat,
                stalled.stall
            ),
            (
                Duration::from_millis(300),
                true,
                Some(Duration::from_secs(5)),
                true
            )
        );

        let error = parse("on-call _ms_pause stall 5000 key APP return\n").err();
        assert_eq!(
            error.as_deref(),
            Some("line 1: `stall` needs a click input")
        );
        let error = parse("on-call _ms_pause repeat 500 stall 5000 click APP 1 1\n").err();
        assert_eq!(
            error.as_deref(),
            Some("line 1: `repeat` and `stall` exclude each other")
        );
        let error = parse("on-call _ms_pause stall 0 click APP 1 1\n").err();
        assert_eq!(
            error.as_deref(),
            Some("line 1: `stall` needs a period above 0")
        );
    }

    #[test]
    fn from_and_max_pick_one_event() {
        let plan = parse("on-call _ms_page after 400 from 3 max 3 click ImageWnd 531 30\non-call _ms_page key ImageWnd escape\n")
            .expect("valid plan");
        let [third, every] = plan.triggers.as_slice() else {
            panic!("two triggers")
        };
        assert_eq!((third.from, third.max), (3, Some(3)));
        assert_eq!((every.from, every.max), (1, None));
        assert!(parse("on-call _ms_page from x click ImageWnd 1 1\n").is_err());

        let never = parse("on-call _ms_page from 2 max 1 click ImageWnd 531 30\n");
        assert!(
            never.is_err_and(|error| error.contains("never fires")),
            "`max` counts events, so it cannot be below `from`"
        );
    }

    #[test]
    fn an_on_hook_line_names_a_hook_event() {
        let plan = parse("on-hook wait_start after 300 max 2 click ImageWnd 512 300\non-hook shake_build key APP return\n")
            .expect("valid plan");
        let [wait, shake] = plan.triggers.as_slice() else {
            panic!("two triggers")
        };
        assert_eq!(
            (&wait.on, wait.after, wait.max),
            (
                &On::Hook("wait_start".to_owned()),
                Duration::from_millis(300),
                Some(2)
            )
        );
        assert!(matches!(
            wait.action,
            Action::Click {
                x: 512,
                y: 300,
                right: false
            }
        ));
        assert_eq!(shake.on, On::Hook("shake_build".to_owned()));

        let error = parse("on-hook\n").err();
        assert!(error.is_some_and(|error| error.starts_with("line 1: expected")));
    }

    #[test]
    fn a_hold_with_until_ends_when_released() {
        let released = AtomicBool::new(true);
        assert!(hold_keys(Duration::from_secs(5), Some(&released)));
        released.store(false, Ordering::Relaxed);
        assert!(!hold_keys(Duration::from_millis(5), Some(&released)));
    }

    #[test]
    fn an_until_count_releases_at_the_nth_event_since_the_trigger_fired() {
        let plan = parse("on-call _ms_pause until-call _ms_page 3 key APP control 1000\n")
            .expect("valid plan");
        let trigger = &plan.triggers[0];
        assert_eq!(
            trigger.until,
            Some(Until {
                on: On::Call("_ms_page".to_owned()),
                count: 3
            })
        );
        count_until(trigger);
        count_until(trigger);
        assert!(!trigger.released.load(Ordering::Relaxed));
        count_until(trigger);
        assert!(trigger.released.load(Ordering::Relaxed));

        let error = parse("on-call _ms_pause until-call _ms_page 0 key APP control 1000\n").err();
        assert_eq!(
            error.as_deref(),
            Some("line 1: `until-call` needs a count above 0")
        );
    }

    #[test]
    fn lparam_packs_low_and_high_words() {
        assert_eq!(lparam(512, 300), 300 << 16 | 512);
        assert_eq!(lparam(1, 0x1c | KEY_UP_FLAGS).cast_unsigned(), 0xc01c_0001);
    }

    #[test]
    fn held_keys_set_and_clear_their_own_bit() {
        set_held(0x0d, true);
        set_held(0xa2, true);
        assert!(is_held(0x0d) && is_held(0xa2) && !is_held(0x0e));
        set_held(0x0d, false);
        assert!(!is_held(0x0d) && is_held(0xa2));
        set_held(0xa2, false);
    }

    #[test]
    fn an_overlapping_hold_keeps_the_key_down_until_its_own_release() {
        set_held(0x11, true);
        set_held(0x11, true);
        set_held(0x11, false);
        assert!(is_held(0x11));
        set_held(0x11, false);
        assert!(!is_held(0x11));
        set_held(0x11, false);
        assert!(!is_held(0x11));
    }
}
