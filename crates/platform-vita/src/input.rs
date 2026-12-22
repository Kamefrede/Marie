//! The buttons and the front touch panel (`sceCtrl`, `sceTouch`), sampled once per frame.

use vitasdk_sys::{
    SCE_CTRL_CIRCLE, SCE_CTRL_CROSS, SCE_CTRL_DOWN, SCE_CTRL_LEFT, SCE_CTRL_LTRIGGER,
    SCE_CTRL_MODE_DIGITAL, SCE_CTRL_RIGHT, SCE_CTRL_RTRIGGER, SCE_CTRL_TRIANGLE, SCE_CTRL_UP,
    SCE_TOUCH_PORT_FRONT, SCE_TOUCH_SAMPLING_STATE_START, SceCtrlData, SceTouchData,
    sceCtrlPeekBufferPositive, sceCtrlSetSamplingMode, sceTouchPeek, sceTouchSetSamplingState,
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
    pub const UP: Self = Self(SCE_CTRL_UP);
    pub const DOWN: Self = Self(SCE_CTRL_DOWN);
    pub const LEFT: Self = Self(SCE_CTRL_LEFT);
    pub const RIGHT: Self = Self(SCE_CTRL_RIGHT);
    /// The R shoulder button.
    pub const R: Self = Self(SCE_CTRL_RTRIGGER);
    /// The L shoulder button.
    pub const L: Self = Self(SCE_CTRL_LTRIGGER);

    /// Whether every button of `buttons` is in this set.
    #[must_use]
    pub const fn has(self, buttons: Self) -> bool {
        self.0 & buttons.0 == buttons.0
    }

    /// The buttons held now that `before` did not hold.
    #[must_use]
    pub const fn pressed_since(self, before: Self) -> Self {
        Self(self.0 & !before.0)
    }
}

/// One sample: the held buttons and the first finger on the front panel, in display pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sample {
    pub buttons: Buttons,
    pub touch: Option<[f32; 2]>,
}

/// The pad and the front touch panel, sampling.
pub struct Controls;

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
        Ok(Self)
    }

    /// The latest sample, without waiting.
    ///
    /// # Errors
    /// When either peek fails.
    pub fn sample(&self) -> Result<Sample, Error> {
        // SAFETY: SceCtrlData is plain data; all zero is a valid value.
        let mut pad: SceCtrlData = unsafe { core::mem::zeroed() };
        // SAFETY: `pad` is one writable SceCtrlData, matching the count of 1.
        check("sceCtrlPeekBufferPositive", unsafe {
            sceCtrlPeekBufferPositive(0, &raw mut pad, 1)
        })?;
        // SAFETY: SceTouchData is plain data; all zero is a valid value.
        let mut touch: SceTouchData = unsafe { core::mem::zeroed() };
        // SAFETY: `touch` is one writable SceTouchData, matching the count of 1.
        check("sceTouchPeek", unsafe {
            sceTouchPeek(SCE_TOUCH_PORT_FRONT, &raw mut touch, 1)
        })?;
        let touch = (touch.reportNum > 0).then(|| {
            let report = touch.report[0];
            [
                f32::from(report.x) / TOUCH_PER_PIXEL,
                f32::from(report.y) / TOUCH_PER_PIXEL,
            ]
        });
        Ok(Sample {
            buttons: Buttons(pad.buttons),
            touch,
        })
    }
}
