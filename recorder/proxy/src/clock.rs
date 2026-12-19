//! The scaled `timeGetTime`: the host's clock runs `scale` times faster from the moment the patch goes in, so scripted
//! waits finish sooner. Optionally its first call also holds the host until the inline hooks are in.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use crate::{iat, trace};

const GATE_TIMEOUT: Duration = Duration::from_secs(5);

struct Clock {
    original: iat::TimeFn,
    base: u32,
    scale: u32,
    gate: bool,
    log_calls: bool,
}

static CLOCK: OnceLock<Clock> = OnceLock::new();
static READY: AtomicBool = AtomicBool::new(false);
static READY_LOCK: Mutex<bool> = Mutex::new(false);
static READY_SIGNAL: Condvar = Condvar::new();

/// Patches the host's `WINMM.dll!timeGetTime`. Called from `DllMain`, before any host code runs, so no call can reach
/// `scaled_time` between the slot swap and `CLOCK` being set.
/// `log_calls` writes a `time` event per call: right for the smoke stub, a flood for the engine's 100 call sites.
pub fn install(scale: u32, gate: bool, log_calls: bool) -> bool {
    let Some(original) = iat::patch_time_import(c"WINMM.dll", c"timeGetTime", scaled_time) else {
        return false;
    };
    let base = original();
    CLOCK.get_or_init(|| Clock {
        original,
        base,
        scale,
        gate,
        log_calls,
    });
    true
}

pub fn mark_ready() {
    *READY_LOCK.lock().unwrap_or_else(PoisonError::into_inner) = true;
    READY.store(true, Ordering::Release);
    READY_SIGNAL.notify_all();
}

fn wait_ready() {
    if READY.load(Ordering::Acquire) {
        return;
    }
    let timed_out = READY_SIGNAL
        .wait_timeout_while(
            READY_LOCK.lock().unwrap_or_else(PoisonError::into_inner),
            GATE_TIMEOUT,
            |ready| !*ready,
        )
        .unwrap_or_else(PoisonError::into_inner)
        .1
        .timed_out();
    trace::event(&format!("\"ev\":\"gate\",\"timed_out\":{timed_out}"));
}

impl Clock {
    const fn scaled(&self, real: u32) -> u32 {
        self.base
            .wrapping_add(real.wrapping_sub(self.base).wrapping_mul(self.scale))
    }
}

/// The engine's `timeGetTime` now, without the gate or a `time` event; 0 before the patch.
pub fn engine_ms() -> u32 {
    CLOCK
        .get()
        .map_or(0, |clock| clock.scaled((clock.original)()))
}

extern "system" fn scaled_time() -> u32 {
    let clock = CLOCK.get().expect("CLOCK is set before host code runs");
    if clock.gate {
        wait_ready();
    }
    let real = (clock.original)();
    let scaled = clock.scaled(real);
    if clock.log_calls {
        trace::event(&format!(
            "\"ev\":\"time\",\"real\":{real},\"scaled\":{scaled}"
        ));
    }
    scaled
}
