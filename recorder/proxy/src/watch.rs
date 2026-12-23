//! Once a second (real time), one `watch` event with the engine flags that decide whether the prologue's movie wait
//! ends (`research/pc-reference-hooks.md`, "What ends the movie wait"). Reads only; a thread of the proxy's own.
//! It also carries `frames`, the Presents so far, and the last started page with its glyphs revealed (`reveal.rs`),
//! so a stalled reveal or a 15 fps engine shows without a timeline; `active_overrides` counts `GetActiveWindow`
//! answers the input plan replaced (`input.rs`).
//! Every tenth tick it also flushes the archives' `io_file` summaries (`startup::flush_io`).
#![allow(unsafe_code)]

use std::time::Duration;

use crate::{iat, input, reference, reveal, startup, trace};

/// Name and VA of each watched `u32`, all in `.data` (VA `0x7ae000`, virtual size `0x168aa8`).
const FLAGS: [(&str, usize); 19] = [
    // `ImageWnd`'s dispatcher `0x62c160` drops mouse and key messages while this is 0.
    ("input_on", 0x007a_eb60),
    // Set to 1 by "enable cancel" (`0x65b6c0`) when the movie wait starts waiting on the skip check.
    ("cancel_on", 0x0089_11a8),
    // 1 lets Ctrl skip unread text without Shift (menu command 40023 sets it through `0x629730`).
    ("skip_unread", 0x0088_bfec),
    // `s_sceneskip`, set by `0x64f600`; also lets Ctrl skip without Shift.
    ("scene_skip", 0x0088_f9a8),
    // Set by `0x64f620` with a start time; the skip check passes while it is set.
    ("skip_run", 0x0088_f9a0),
    // Either one set makes the skip check fail.
    ("block_7c37cc", 0x007c_37cc),
    ("block_7e56f8", 0x007e_56f8),
    // The skip mode `0x61ec70` reads first.
    ("skip_mode", 0x0087_6088),
    // `0x62c160` returns early unless this is non-zero (recorder 20): a candidate gate on the message wait's click.
    ("gate_914288", 0x0091_4288),
    // The backlog's scroll, content height and view height, ints `BacklogLayer_UpdateLog` (`0x673270`) reads.
    ("backlog_scroll", 0x008a_f70c),
    ("backlog_content", 0x008a_f728),
    ("backlog_view", 0x008a_f714),
    // The quick save gate `0x64ed00`'s inputs (saves-6): it refuses while `menu_lock` or `busy_7e4b60` is set or
    // `script_7bd348`, `window_7bd31c` or `story_875b94` is clear, and in a scene replay (`replay_88f3f4`);
    // `save_pending_88bba4` above 0 drops the save itself.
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

/// How many `watch` ticks between `io_file` flushes.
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
                // SAFETY: the allow-listed exe maps `.data` read-write for the whole process lifetime, and every VA
                // above lies inside it. A torn read of an aligned u32 cannot happen on x86.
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
