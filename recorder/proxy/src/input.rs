//! Scripted input for the reference exe: `input-plan.txt` next to the exe lists mouse clicks and key presses, each at
//! a time on the engine's scaled clock. A thread of the proxy's own posts them to the named window with
//! `PostMessageW` and logs each as an `input` event. No plan file, no thread.
//!
//! Plan lines, `#` starts a comment:
//!
//! ```text
//! <scaled ms> click <window class> <x> <y>   x, y in the engine's 1024x600 logical screen
//! <scaled ms> key <window class> <return|escape|space|up|down|left|right>
//! ```
//!
//! The window is the process's top-level `APP` window, or a child of it with that class (`ImageWnd` covers its client
//! area, so a real click lands there). Logical coordinates are scaled to the target's client size at post time.
#![allow(unsafe_code)]

use std::path::Path;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::System::SystemServices::MK_LBUTTON;
use windows_sys::Win32::System::Threading::GetCurrentProcessId;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GetClientRect, GetWindowThreadProcessId, PostMessageW, WM_KEYDOWN, WM_KEYUP,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
};

use crate::trace;

const PLAN_FILE: &str = "input-plan.txt";
const TOP_CLASS: &str = "APP";
const LOGICAL_WIDTH: i32 = 1024;
const LOGICAL_HEIGHT: i32 = 600;
/// `WM_KEYUP`'s lParam high-word flags: previous key state down (bit 30) and transition up (bit 31).
const KEY_UP_FLAGS: u16 = 0xc000;

enum Action {
    Click { x: i32, y: i32 },
    Key { name: String, vk: u16, scan: u16 },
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
        "space" => (0x20, 0x39),
        "left" => (0x25, 0x4b),
        "up" => (0x26, 0x48),
        "right" => (0x27, 0x4d),
        "down" => (0x28, 0x50),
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
        [time, "click", window, x, y] => (
            time,
            window,
            Action::Click {
                x: number(x)?,
                y: number(y)?,
            },
        ),
        [time, "key", window, name] => {
            let (vk, scan) = key(name).ok_or_else(|| format!("unknown key: {name}"))?;
            (
                time,
                window,
                Action::Key {
                    name: (*name).to_owned(),
                    vk,
                    scan,
                },
            )
        }
        _ => {
            return Err(
                "expected `<ms> click <class> <x> <y>` or `<ms> key <class> <name>`".to_owned(),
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

/// The whole plan, or the first bad line: a plan that half runs would make the trace lie about what was sent.
fn parse(text: &str) -> Result<Vec<Input>, String> {
    let mut inputs = Vec::new();
    for (number, line) in (1..).zip(text.lines()) {
        let line = line.split('#').next().unwrap_or_default().trim();
        if line.is_empty() {
            continue;
        }
        inputs.push(parse_line(line).map_err(|error| format!("line {number}: {error}"))?);
    }
    inputs.sort_by_key(|input| input.scaled_ms);
    Ok(inputs)
}

/// Runs in `DllMain`: reads the plan and starts the thread that posts it. `start` is when the clock scaling began.
pub fn attach(exe: &Path, start: Instant, scale: u32) {
    let path = exe.with_file_name(PLAN_FILE);
    let Ok(text) = std::fs::read_to_string(&path) else {
        trace::event("\"ev\":\"input_plan\",\"found\":false");
        return;
    };
    let inputs = match parse(&text) {
        Ok(inputs) => inputs,
        Err(error) => {
            trace::event(&format!(
                "\"ev\":\"input_plan\",\"found\":true,\"error\":{}",
                trace::string(&error)
            ));
            return;
        }
    };
    trace::event(&format!(
        "\"ev\":\"input_plan\",\"found\":true,\"inputs\":{},\"scale\":{scale}",
        inputs.len()
    ));
    let spawned = std::thread::Builder::new()
        .name("marie-recorder-input".into())
        .spawn(move || run(&inputs, start, scale.max(1)));
    if let Err(error) = spawned {
        trace::event(&format!(
            "\"ev\":\"error\",\"what\":{}",
            trace::string(&error.to_string())
        ));
    }
}

fn run(inputs: &[Input], start: Instant, scale: u32) {
    for input in inputs {
        let due = start + Duration::from_millis(input.scaled_ms / u64::from(scale));
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        post(input);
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
    let top = top_window();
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

fn send(window: HWND, message: u32, wparam: usize, lparam: isize) -> bool {
    // SAFETY: posting to a window takes no pointers; a stale handle only makes the call fail.
    unsafe { PostMessageW(window, message, wparam, lparam) != 0 }
}

fn post(input: &Input) {
    let window = target(&input.window);
    let head = format!(
        "\"ev\":\"input\",\"scaled_ms\":{},\"window\":{},\"hwnd\":\"{:#x}\"",
        input.scaled_ms,
        trace::string(&input.window),
        window.expose_provenance()
    );
    if window.is_null() {
        trace::event(&format!("{head},\"ok\":false"));
        return;
    }
    match &input.action {
        Action::Click { x, y } => {
            let (width, height) = client_size(window);
            let px = x * width / LOGICAL_WIDTH;
            let py = y * height / LOGICAL_HEIGHT;
            let position = lparam(
                u16::try_from(px).unwrap_or(0),
                u16::try_from(py).unwrap_or(0),
            );
            let ok = send(window, WM_MOUSEMOVE, 0, position)
                & send(
                    window,
                    WM_LBUTTONDOWN,
                    usize::try_from(MK_LBUTTON).unwrap_or(1),
                    position,
                )
                & send(window, WM_LBUTTONUP, 0, position);
            trace::event(&format!(
                "{head},\"action\":\"click\",\"x\":{x},\"y\":{y},\"client\":[{width},{height}],\"px\":[{px},{py}],\"ok\":{ok}"
            ));
        }
        Action::Key { name, vk, scan } => {
            let ok = send(window, WM_KEYDOWN, usize::from(*vk), lparam(1, *scan))
                & send(
                    window,
                    WM_KEYUP,
                    usize::from(*vk),
                    lparam(1, *scan | KEY_UP_FLAGS),
                );
            trace::event(&format!(
                "{head},\"action\":\"key\",\"key\":{},\"ok\":{ok}",
                trace::string(name)
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_parses_sorted_and_rejects_a_bad_line_whole() {
        let plan = "# comment\n9000 key APP return\n\n4000 click ImageWnd 512 300  # cancel\n";
        let inputs = parse(plan).expect("valid plan");
        let times: Vec<u64> = inputs.iter().map(|input| input.scaled_ms).collect();
        assert_eq!(times, [4000, 9000]);
        assert!(matches!(inputs[0].action, Action::Click { x: 512, y: 300 }));
        assert_eq!(inputs[0].window, "ImageWnd");
        assert!(matches!(
            inputs[1].action,
            Action::Key {
                vk: 0x0d,
                scan: 0x1c,
                ..
            }
        ));

        let error = parse("1000 click APP 1 1\n2000 key APP f13\n").err();
        assert_eq!(error.as_deref(), Some("line 2: unknown key: f13"));
    }

    #[test]
    fn lparam_packs_low_and_high_words() {
        assert_eq!(lparam(512, 300), 300 << 16 | 512);
        assert_eq!(lparam(1, 0x1c | KEY_UP_FLAGS).cast_unsigned(), 0xc01c_0001);
    }
}
