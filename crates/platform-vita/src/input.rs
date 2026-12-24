//! The buttons and the front touch panel (`sceCtrl`, `sceTouch`), every sample since the last frame's.

use vitasdk_sys::{
    SCE_CTRL_CIRCLE, SCE_CTRL_CROSS, SCE_CTRL_DOWN, SCE_CTRL_LEFT, SCE_CTRL_LTRIGGER,
    SCE_CTRL_MODE_DIGITAL, SCE_CTRL_RIGHT, SCE_CTRL_RTRIGGER, SCE_CTRL_SELECT, SCE_CTRL_SQUARE,
    SCE_CTRL_START, SCE_CTRL_TRIANGLE, SCE_CTRL_UP, SCE_SYSTEM_PARAM_ENTER_BUTTON_CIRCLE,
    SCE_SYSTEM_PARAM_ID_ENTER_BUTTON, SCE_SYSTEM_PARAM_ID_LANG, SCE_TOUCH_PORT_FRONT,
    SCE_TOUCH_SAMPLING_STATE_START, SceAppUtilBootParam, SceAppUtilInitParam,
    SceCommonDialogConfigParam, SceCtrlData, SceTouchData, sceAppUtilInit,
    sceAppUtilSystemParamGetInt, sceCommonDialogSetConfigParam, sceCtrlPeekBufferPositive,
    sceCtrlReadBufferPositive, sceCtrlSetSamplingMode, sceTouchPeek, sceTouchRead,
    sceTouchSetSamplingState,
};

use crate::{Error, check};

/// The front panel reports points at twice the display's resolution (1920x1088 for 960x544).
const TOUCH_PER_PIXEL: f32 = 2.0;

/// A set of held buttons, as `sceCtrl` reports them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Buttons(pub u32);

impl Buttons {
    pub const CROSS: Self = Self(SCE_CTRL_CROSS);
    pub const CIRCLE: Self = Self(SCE_CTRL_CIRCLE);
    pub const TRIANGLE: Self = Self(SCE_CTRL_TRIANGLE);
    pub const SQUARE: Self = Self(SCE_CTRL_SQUARE);
    pub const UP: Self = Self(SCE_CTRL_UP);
    pub const DOWN: Self = Self(SCE_CTRL_DOWN);
    pub const LEFT: Self = Self(SCE_CTRL_LEFT);
    pub const RIGHT: Self = Self(SCE_CTRL_RIGHT);
    /// The R shoulder button.
    pub const R: Self = Self(SCE_CTRL_RTRIGGER);
    /// The L shoulder button.
    pub const L: Self = Self(SCE_CTRL_LTRIGGER);
    pub const START: Self = Self(SCE_CTRL_START);
    pub const SELECT: Self = Self(SCE_CTRL_SELECT);

    /// Whether every button of `buttons` is in this set.
    #[must_use]
    pub const fn has(self, buttons: Self) -> bool {
        self.0 & buttons.0 == buttons.0
    }
}

/// One sample of the front panel: the first finger on it, in display pixels, and how many are.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Touch {
    pub first: Option<[f32; 2]>,
    pub fingers: u32,
}

/// The most samples either device keeps, about a second of them: both calls take up to 64.
const BUFFERS: usize = 64;
const BUFFERS_U32: u32 = 64;
const BUFFERS_INT: i32 = 64;

/// The pad and the front touch panel, sampling.
pub struct Controls {
    /// The time stamps of the last samples read.
    pad_at: u64,
    touch_at: u64,
}

impl Controls {
    /// Starts digital pad sampling and the front panel.
    ///
    /// # Errors
    /// When either sampling cannot start.
    pub fn start() -> Result<Self, Error> {
        // SAFETY: plain mode setters with valid constants.
        check("sceCtrlSetSamplingMode", unsafe {
            sceCtrlSetSamplingMode(SCE_CTRL_MODE_DIGITAL)
        })?;
        // SAFETY: as above.
        check("sceTouchSetSamplingState", unsafe {
            sceTouchSetSamplingState(SCE_TOUCH_PORT_FRONT, SCE_TOUCH_SAMPLING_STATE_START)
        })?;
        Ok(Self {
            pad_at: 0,
            touch_at: 0,
        })
    }

    /// The held buttons at each sample since the last call, oldest first; none when there is no new one. A read waits for
    /// a new sample, so a peek asks for one first: a frame that catches up must not wait for the pad.
    ///
    /// # Errors
    /// When the peek or the read fails.
    pub fn buttons(&mut self) -> Result<Vec<Buttons>, Error> {
        // SAFETY: SceCtrlData is plain data; all zero is a valid value.
        let mut samples: [SceCtrlData; BUFFERS] = unsafe { core::mem::zeroed() };
        // SAFETY: `samples` has room for the one SceCtrlData asked for.
        check("sceCtrlPeekBufferPositive", unsafe {
            sceCtrlPeekBufferPositive(0, samples.as_mut_ptr(), 1)
        })?;
        if samples[0].timeStamp <= self.pad_at {
            return Ok(Vec::new());
        }
        // SAFETY: `samples` is BUFFERS writable SceCtrlData, the count passed.
        let count = check("sceCtrlReadBufferPositive", unsafe {
            sceCtrlReadBufferPositive(0, samples.as_mut_ptr(), BUFFERS_INT)
        })?;
        let read = &mut samples[..filled(count)];
        read.sort_by_key(|sample| sample.timeStamp);
        let new: Vec<Buttons> = read
            .iter()
            .filter(|sample| sample.timeStamp > self.pad_at)
            .map(|sample| Buttons(sample.buttons))
            .collect();
        self.pad_at = read.last().map_or(self.pad_at, |sample| sample.timeStamp);
        Ok(new)
    }

    /// The front panel at each sample since the last call, as [`Controls::buttons`].
    ///
    /// # Errors
    /// When the peek or the read fails.
    pub fn touches(&mut self) -> Result<Vec<Touch>, Error> {
        // SAFETY: SceTouchData is plain data; all zero is a valid value.
        let mut samples: [SceTouchData; BUFFERS] = unsafe { core::mem::zeroed() };
        // SAFETY: `samples` has room for the one SceTouchData asked for.
        check("sceTouchPeek", unsafe {
            sceTouchPeek(SCE_TOUCH_PORT_FRONT, samples.as_mut_ptr(), 1)
        })?;
        if samples[0].timeStamp <= self.touch_at {
            return Ok(Vec::new());
        }
        // SAFETY: `samples` is BUFFERS writable SceTouchData, the count passed.
        let count = check("sceTouchRead", unsafe {
            sceTouchRead(SCE_TOUCH_PORT_FRONT, samples.as_mut_ptr(), BUFFERS_U32)
        })?;
        let read = &mut samples[..filled(count)];
        read.sort_by_key(|sample| sample.timeStamp);
        let new: Vec<Touch> = read
            .iter()
            .filter(|sample| sample.timeStamp > self.touch_at)
            .map(|sample| Touch {
                first: (sample.reportNum > 0).then(|| {
                    let report = sample.report[0];
                    [
                        f32::from(report.x) / TOUCH_PER_PIXEL,
                        f32::from(report.y) / TOUCH_PER_PIXEL,
                    ]
                }),
                fingers: sample.reportNum,
            })
            .collect();
        self.touch_at = read.last().map_or(self.touch_at, |sample| sample.timeStamp);
        Ok(new)
    }
}

/// The buffers a read that returned `count` filled.
fn filled(count: i32) -> usize {
    usize::try_from(count).map_or(0, |count| count.min(BUFFERS))
}

/// Whether the system confirms on Circle, as Japanese systems do (`SCE_SYSTEM_PARAM_ID_ENTER_BUTTON`): the port swaps
/// Cross and Circle then (research/controls.md).
///
/// It starts `AppUtil`, once for the app, and gives the common dialogs, such as [`crate::Keyboard`], the system's
/// language and enter button.
///
/// # Errors
/// When `AppUtil` cannot start, a parameter cannot be read, or the dialogs refuse the config.
pub fn circle_confirms() -> Result<bool, Error> {
    // SAFETY: both are plain data; all zero is a valid value.
    let mut init: SceAppUtilInitParam = unsafe { core::mem::zeroed() };
    // SAFETY: as above.
    let mut boot: SceAppUtilBootParam = unsafe { core::mem::zeroed() };
    // SAFETY: each pointer is one writable struct of the type the call takes.
    check("sceAppUtilInit", unsafe {
        sceAppUtilInit(&raw mut init, &raw mut boot)
    })?;
    let mut value = 0;
    // SAFETY: `value` is one writable int.
    check("sceAppUtilSystemParamGetInt", unsafe {
        sceAppUtilSystemParamGetInt(SCE_SYSTEM_PARAM_ID_ENTER_BUTTON, &raw mut value)
    })?;
    let mut language = 0;
    // SAFETY: `language` is one writable int.
    check("sceAppUtilSystemParamGetInt", unsafe {
        sceAppUtilSystemParamGetInt(SCE_SYSTEM_PARAM_ID_LANG, &raw mut language)
    })?;
    // SAFETY: plain data; all zero is valid, and the reserved bytes must be zero.
    let mut config: SceCommonDialogConfigParam = unsafe { core::mem::zeroed() };
    config.sdkVersion = COMMON_DIALOG_SDK_VERSION;
    config.language = language.cast_unsigned();
    config.enterButtonAssign = value.cast_unsigned();
    // SAFETY: `config` is one filled config.
    check("sceCommonDialogSetConfigParam", unsafe {
        sceCommonDialogSetConfigParam(&raw const config)
    })?;
    Ok(u32::try_from(value) == Ok(SCE_SYSTEM_PARAM_ENTER_BUTTON_CIRCLE))
}

/// The SDK version `sceCommonDialogConfigParamInit` writes (vitasdk's `common_dialog.h`).
const COMMON_DIALOG_SDK_VERSION: u32 = 0x0315_0021;
