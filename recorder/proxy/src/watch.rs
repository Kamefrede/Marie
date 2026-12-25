//! Logs the engine's input and skip flags once a second.
#![allow(unsafe_code)]

use std::time::Duration;

use crate::{iat, input, reference, reveal, startup, trace};

const FLAGS: [(&str, usize); 19] = [
    // `ImageWnd` drops mouse and key messages while this is 0.
    ("input_on", 0x007a_eb60),
    // 1 while the movie wait can be skipped.
    ("cancel_on", 0x0089_11a8),
    // 1 lets Ctrl skip unread text without Shift.
    ("skip_unread", 0x0088_bfec),
    // 1 also lets Ctrl skip without Shift.
    ("scene_skip", 0x0088_f9a8),
    // The skip check passes while this is set.
    ("skip_run", 0x0088_f9a0),
    // Either one set makes the skip check fail.
    ("block_7c37cc", 0x007c_37cc),
    ("block_7e56f8", 0x007e_56f8),
    ("skip_mode", 0x0087_6088),
    ("gate_914288", 0x0091_4288),
    // The backlog's scroll, content height and view height.
    ("backlog_scroll", 0x008a_f70c),
    ("backlog_content", 0x008a_f728),
    ("backlog_view", 0x008a_f714),
    // The quick save refuses while `menu_lock` or `busy_7e4b60` is set, while `script_7bd348`, `window_7bd31c` or
    // `story_875b94` is clear, and in a scene replay.
    ("menu_lock", 0x0088_f978),
    ("busy_7e4b60", 0x007e_4b60),
    ("script_7bd348", 0x007b_d348),
    ("window_7bd31c", 0x007b_d31c),
    ("story_875b94", 0x0087_5b94),
    ("replay_88f3f4", 0x0088_f3f4),
    ("save_pending_88bba4", 0x0088_bba4),
];

pub fn attach() {
    let spawned = std::thread::Builder::new()
        .name("marie-recorder-watch".into())
        .spawn(run);
    if let Err(error) = spawned {
        trace::event(&format!(
            "\"ev\":\"error\",\"what\":{}",
            trace::string(&error.to_string())
        ));
    }
}

const IO_FLUSH_TICKS: u32 = 10;

fn run() {
    let base = iat::host_base();
    let mut tick: u32 = 0;
    loop {
        std::thread::sleep(Duration::from_secs(1));
        tick = tick.wrapping_add(1);
        if tick.is_multiple_of(IO_FLUSH_TICKS) {
            startup::flush_io();
        }
        let fields: Vec<String> = FLAGS
            .iter()
            .map(|&(name, va)| {
                let address = base + (va - reference::IMAGE_BASE);
                // SAFETY: the allow-listed exe maps `.data` for the whole process lifetime, and every VA above lies
                // inside it.
                let value =
                    unsafe { core::ptr::with_exposed_provenance::<u32>(address).read_volatile() };
                format!("\"{name}\":{value}")
            })
            .collect();
        trace::event(&format!(
            "\"ev\":\"watch\",\"frames\":{},{},\"active_overrides\":{},{}",
            reveal::frames(),
            reveal::progress(),
            input::active_overrides(),
            fields.join(",")
        ));
    }
}
