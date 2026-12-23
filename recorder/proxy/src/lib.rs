//! The reference recorder's proxy `version.dll`. On load it identifies the host exe by hash, scales its clock through
//! the import table, installs inline hooks from a thread of its own, and writes `trace.jsonl` next to the exe.

mod animator;
mod clock;
mod direct3d;
mod display;
mod drawlist;
mod dsound;
mod engine_log;
mod exports;
mod fault;
mod glyph;
mod grab;
mod hooks;
mod iat;
mod input;
mod label;
mod layout;
mod lookups;
mod mask;
mod message_color;
mod modules;
mod msgframe;
mod place;
mod reference;
mod reveal;
mod saves;
mod sestop;
mod shake;
mod speed;
mod startup;
mod text;
mod trace;
mod tween;
mod volume;
mod wait;
mod watch;

use std::fmt::Write as _;
use std::path::Path;

use sha2::{Digest, Sha256};

/// `malie_fabula.exe` from the official 18+ patch, built 2017-12-26.
const REFERENCE_SHA256: &str = "7f8dd40212289f08f05efe180b3c5138329980c82fe049ed7eba57d5b1732cf1";
const DEFAULT_CLOCK_SCALE: u32 = 4;

enum Host {
    Smoke(hooks::SmokeTargets),
    Reference,
}

impl Host {
    const fn name(&self) -> &'static str {
        match self {
            Self::Smoke(_) => "smoke",
            Self::Reference => "reference",
        }
    }
}

fn identify(sha256: &str) -> Option<Host> {
    if sha256 == REFERENCE_SHA256 {
        return Some(Host::Reference);
    }
    if option_env!("MARIE_SMOKE_SHA256") != Some(sha256) {
        return None;
    }
    // build.rs checks that the RVAs are set and hex whenever the hash is.
    let rva = |hex: Option<&str>| hex.and_then(|hex| u32::from_str_radix(hex, 16).ok());
    Some(Host::Smoke(hooks::SmokeTargets {
        cdecl_rva: rva(option_env!("MARIE_SMOKE_CDECL_RVA"))?,
        stdcall_rva: rva(option_env!("MARIE_SMOKE_STDCALL_RVA"))?,
    }))
}

fn sha256_hex(path: &Path) -> std::io::Result<String> {
    let digest = Sha256::digest(std::fs::read(path)?);
    Ok(digest
        .iter()
        .fold(String::with_capacity(64), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        }))
}

fn clock_scale() -> u32 {
    std::env::var("MARIE_RECORDER_CLOCK_SCALE")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(DEFAULT_CLOCK_SCALE)
}

/// Runs inside `DllMain` under the loader lock: only file reads, one import slot swap and a thread start. The inline
/// hooks suspend threads, so they go in from the new thread once the lock is released.
fn attach() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    if trace::open(&exe.with_file_name("trace.jsonl")).is_err() {
        return;
    }
    let sha256 = match sha256_hex(&exe) {
        Ok(sha256) => sha256,
        Err(error) => {
            trace::event(&format!(
                "\"ev\":\"error\",\"what\":{}",
                trace::string(&error.to_string())
            ));
            return;
        }
    };
    let host = identify(&sha256);
    let host_name = host.as_ref().map_or("unknown", Host::name);
    trace::event(&format!(
        "\"ev\":\"attach\",\"exe_sha256\":\"{sha256}\",\"host\":\"{host_name}\",\"allowed\":{}",
        host.is_some()
    ));
    let Some(host) = host else { return };

    let scale = clock_scale();
    let gate = std::env::var("MARIE_RECORDER_GATE").is_ok_and(|value| value == "1");
    let is_reference = matches!(host, Host::Reference);
    let clock_start = std::time::Instant::now();
    let patched = clock::install(scale, gate, !is_reference);
    trace::event(&format!(
        "\"ev\":\"iat\",\"import\":\"WINMM.dll!timeGetTime\",\"ok\":{patched},\"scale\":{scale},\"gate\":{gate}"
    ));
    if is_reference {
        // MARIE_RECORDER_ENGINE_LOG=0 leaves the engine's memory untouched: with MARIE_RECORDER_HOOKS=0 and a clock scale
        // of 1 the exe starts exactly as retail does, with only the import hooks logging.
        let engine_log =
            !std::env::var("MARIE_RECORDER_ENGINE_LOG").is_ok_and(|value| value == "0");
        let routed = reference::attach(iat::host_base(), engine_log);
        trace::event(&format!(
            "\"ev\":\"iat\",\"import\":\"KERNEL32.dll!OutputDebugStringW\",\"ok\":{routed}"
        ));
        startup::attach();
        lookups::attach();
        display::attach();
        direct3d::attach();
        dsound::attach(&exe);
        input::attach(&exe, clock_start, scale);
        saves::attach();
        glyph::attach(&exe);
        watch::attach();
    }

    // MARIE_RECORDER_HOOKS=0 leaves the inline hooks out: it tells a fault the proxy's thread suspension causes from
    // one the engine causes on its own.
    if std::env::var("MARIE_RECORDER_HOOKS").is_ok_and(|value| value == "0") {
        trace::event("\"ev\":\"hooks_skipped\"");
        if is_reference {
            startup::end_mount("hooks_skipped");
        }
        clock::mark_ready();
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("marie-recorder-hooks".into())
        .spawn(move || install_hooks(&host));
    if let Err(error) = spawned {
        trace::event(&format!(
            "\"ev\":\"error\",\"what\":{}",
            trace::string(&error.to_string())
        ));
        if is_reference {
            startup::end_mount("hooks_failed");
        }
        clock::mark_ready();
    }
}

fn install_hooks(host: &Host) {
    fault::mark_hooks_thread();
    let result = match host {
        Host::Smoke(targets) => hooks::install_smoke(iat::host_base(), *targets),
        Host::Reference => reference::install(),
    };
    let failed = result.is_err();
    let error = result.err().map_or_else(
        || "null".to_owned(),
        |error| trace::string(&error.to_string()),
    );
    trace::event(&format!("\"ev\":\"hooks_ready\",\"error\":{error}"));
    if failed && matches!(host, Host::Reference) {
        startup::end_mount("hooks_failed");
    }
    clock::mark_ready();
}
