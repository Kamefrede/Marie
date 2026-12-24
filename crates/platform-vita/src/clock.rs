//! The player's local clock, by the zone and summer time of the system's settings.

use vitasdk_sys::{SceDateTime, sceRtcGetCurrentClockLocalTime, sceRtcGetTime64_t};

use crate::{Error, check, log};

/// The local time in seconds since 1970, or 0 with a line in the log when the system gives none.
#[must_use]
pub fn local_seconds() -> u64 {
    read().unwrap_or_else(|error| {
        log(&format!("clock: {error}"));
        0
    })
}

fn read() -> Result<u64, Error> {
    let mut date = SceDateTime {
        year: 0,
        month: 0,
        day: 0,
        hour: 0,
        minute: 0,
        second: 0,
        microsecond: 0,
    };
    // SAFETY: `date` is a live SceDateTime the call fills.
    check("sceRtcGetCurrentClockLocalTime", unsafe {
        sceRtcGetCurrentClockLocalTime(&raw mut date)
    })?;
    let mut seconds = 0;
    // SAFETY: `date` was filled above and `seconds` is a live u64 the call fills.
    check("sceRtcGetTime64_t", unsafe {
        sceRtcGetTime64_t(&raw const date, &raw mut seconds)
    })?;
    Ok(seconds)
}
