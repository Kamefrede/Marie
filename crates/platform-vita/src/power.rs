//! Hearing the player leave the app and the device come back from a suspend, by a power callback served by a thread of its
//! own, and keeping it awake.

use core::ffi::{c_int, c_void};
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use vitasdk_sys::{
    SCE_KERNEL_POWER_TICK_DEFAULT, SCE_POWER_CB_APP_RESUME, SCE_POWER_CB_APP_SUSPEND,
    SCE_POWER_CB_BUTTON_POWER_PRESS, SCE_POWER_CB_BUTTON_PS_PRESS, SCE_POWER_CB_SYSTEM_RESUME,
    SCE_POWER_CB_SYSTEM_SUSPEND, SceSize, sceKernelCreateCallback, sceKernelCreateThread,
    sceKernelDelayThreadCB, sceKernelPowerTick, sceKernelStartThread, scePowerRegisterCallback,
};

use crate::{Error, check, log, process_time_us, vcount};

static RESUMED: AtomicBool = AtomicBool::new(false);
/// Resumes heard: each may have killed the files opened before it.
static WAKES: AtomicU32 = AtomicU32::new(0);
static LEFT: AtomicBool = AtomicBool::new(false);

/// A resume from sleep (the power button) or from the PS button's home screen.
const RESUMES: c_int = (SCE_POWER_CB_SYSTEM_RESUME | SCE_POWER_CB_APP_RESUME).cast_signed();
/// The app goes to the background or the device to standby, from the button's press on: the frames before the suspend
/// are the last sure to run.
const LEAVES: c_int = (SCE_POWER_CB_BUTTON_PS_PRESS
    | SCE_POWER_CB_BUTTON_POWER_PRESS
    | SCE_POWER_CB_APP_SUSPEND
    | SCE_POWER_CB_SYSTEM_SUSPEND)
    .cast_signed();
/// The app stops running soon: a film's player is paused here, as the frame thread may not run again before it.
const SUSPENDS: c_int = (SCE_POWER_CB_APP_SUSPEND | SCE_POWER_CB_SYSTEM_SUSPEND).cast_signed();
const STACK_SIZE: u32 = 32 * 1024;
/// The highest user priority, as the mixer: the callback is short and the clock needs it before the next frame.
const PRIORITY: c_int = 64;
/// Any core.
const AFFINITY: c_int = 0;

unsafe extern "C" fn on_power(
    _id: c_int,
    _count: c_int,
    kinds: c_int,
    _user: *mut c_void,
) -> c_int {
    log(&format!(
        "power: kinds {kinds:#x} at process time {} us, vblank {}",
        process_time_us(),
        vcount()
    ));
    if kinds & SUSPENDS != 0 {
        crate::movie::hold();
    }
    if kinds & RESUMES != 0 {
        WAKES.fetch_add(1, Ordering::Release);
        RESUMED.store(true, Ordering::Release);
    }
    if kinds & LEAVES != 0 {
        LEFT.store(true, Ordering::Release);
    }
    0
}

/// Callbacks run only on the thread that created them, while it waits in a `CB` call.
unsafe extern "C" fn listen(_args: SceSize, _argp: *mut c_void) -> c_int {
    // SAFETY: the name is a NUL-terminated literal, `on_power` matches SceKernelCallbackFunction and reads no user data.
    let callback = unsafe {
        sceKernelCreateCallback(
            c"marie power".as_ptr(),
            0,
            Some(on_power),
            core::ptr::null_mut(),
        )
    };
    let registered = check("sceKernelCreateCallback", callback).and_then(|callback| {
        // SAFETY: `callback` is a live callback id that is never deleted.
        check("scePowerRegisterCallback", unsafe {
            scePowerRegisterCallback(callback)
        })
    });
    if let Err(error) = registered {
        log(&format!("power: {error}; resumes go unheard"));
        return 0;
    }
    loop {
        // SAFETY: no preconditions; it serves this thread's callbacks while it waits.
        unsafe { sceKernelDelayThreadCB(u32::MAX) };
    }
}

/// Starts the thread that hears resumes and leaves; [`take_resumed`] and [`take_left`] report them.
///
/// # Errors
/// The thread could not be created or started.
pub fn listen_for_resumes() -> Result<(), Error> {
    // SAFETY: the name is a NUL-terminated literal, the entry matches SceKernelThreadEntry, and a null option
    // pointer means "no options".
    let thread = check("sceKernelCreateThread", unsafe {
        sceKernelCreateThread(
            c"marie power".as_ptr(),
            Some(listen),
            PRIORITY,
            STACK_SIZE,
            0,
            AFFINITY,
            core::ptr::null(),
        )
    })?;
    // SAFETY: `thread` is a live thread id; the entry reads no arguments.
    check("sceKernelStartThread", unsafe {
        sceKernelStartThread(thread, 0, core::ptr::null_mut())
    })
    .map(drop)
}

/// How many resumes the app has heard.
pub fn wakes() -> u32 {
    WAKES.load(Ordering::Acquire)
}

/// Whether the device resumed since the last call.
#[must_use]
pub fn take_resumed() -> bool {
    RESUMED.swap(false, Ordering::AcqRel)
}

/// Whether the player began to leave the app or put the device in standby after the last call.
#[must_use]
pub fn take_left() -> bool {
    LEFT.swap(false, Ordering::AcqRel)
}

/// Starts the system's idle timers over, as a button press does.
///
/// They are the screen's dimming, the screen's turning off and the standby (`SCE_KERNEL_POWER_TICK_DEFAULT`, "cancel all timers"; the other kinds each cancel one).
///
/// # Errors
/// The system refused the tick.
pub fn keep_awake() -> Result<(), Error> {
    // SAFETY: a plain value, no preconditions.
    check("sceKernelPowerTick", unsafe {
        sceKernelPowerTick(SCE_KERNEL_POWER_TICK_DEFAULT)
    })
    .map(drop)
}
