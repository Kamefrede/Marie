use vitasdk_sys::{
    SCE_COMMON_DIALOG_MAGIC_NUMBER, SCE_COMMON_DIALOG_STATUS_FINISHED, SCE_IME_DIALOG_BUTTON_ENTER,
    SCE_IME_DIALOG_DIALOG_MODE_WITH_CANCEL, SCE_IME_DIALOG_MAX_TEXT_LENGTH, SCE_IME_TYPE_DEFAULT,
    SceImeDialogParam, SceImeDialogResult, sceImeDialogAbort, sceImeDialogGetResult,
    sceImeDialogGetStatus, sceImeDialogInit, sceImeDialogTerm,
};

use crate::{Error, check};

/// The version `sceImeDialogParamInit` writes.
const SDK_VERSION: u32 = 0x0315_0021;

/// [`crate::Renderer::set_dialog`] must be on while the dialog runs.
pub struct Keyboard {
    /// Boxed, because the common dialog's magic number is its own address.
    _param: Box<SceImeDialogParam>,
    /// UTF-16 with a terminating 0. The system reads and writes both until [`Keyboard::poll`] answers.
    _initial: Box<[u16]>,
    typed: Box<[u16]>,
    ended: bool,
}

impl Keyboard {
    /// `limit` is in UTF-16 units.
    pub fn open(start: &str, limit: usize) -> Result<Self, Error> {
        let max = u32::try_from(limit)
            .unwrap_or(u32::MAX)
            .min(SCE_IME_DIALOG_MAX_TEXT_LENGTH);
        let units = usize::try_from(max).unwrap_or(0);
        let mut initial: Box<[u16]> = start.encode_utf16().take(units).chain([0]).collect();
        let mut typed = vec![0_u16; units + 1].into_boxed_slice();
        // SAFETY: the parameter is plain data, and all zero is `sceImeDialogParamInit`'s start.
        let mut param: Box<SceImeDialogParam> = Box::new(unsafe { core::mem::zeroed() });
        let common = &raw const param.commonParam;
        #[expect(
            clippy::cast_possible_truncation,
            reason = "the Vita's addresses are 32-bit, as `_sceCommonDialogSetMagicNumber` takes them"
        )]
        let address = common as usize as u32;
        param.commonParam.magic = SCE_COMMON_DIALOG_MAGIC_NUMBER.wrapping_add(address);
        param.sdkVersion = SDK_VERSION;
        param.type_ = SCE_IME_TYPE_DEFAULT;
        // The default mode has no way out but Enter.
        param.dialogMode = SCE_IME_DIALOG_DIALOG_MODE_WITH_CANCEL;
        param.maxTextLength = max;
        param.initialText = initial.as_mut_ptr();
        param.inputTextBuffer = typed.as_mut_ptr();
        // SAFETY: the parameter and both buffers live in `Self` until the dialog ends.
        check("sceImeDialogInit", unsafe {
            sceImeDialogInit(&raw const *param)
        })?;
        Ok(Self {
            _param: param,
            _initial: initial,
            typed,
            ended: false,
        })
    }

    /// The outer `None` means the keyboard is still up, the inner one that the player cancelled.
    pub fn poll(&mut self) -> Result<Option<Option<String>>, Error> {
        // SAFETY: the dialog was opened by `open`.
        if self.ended || unsafe { sceImeDialogGetStatus() } != SCE_COMMON_DIALOG_STATUS_FINISHED {
            return Ok(None);
        }
        // SAFETY: plain data; all zero is valid.
        let mut result: SceImeDialogResult = unsafe { core::mem::zeroed() };
        // SAFETY: `result` is one writable result.
        let read = check("sceImeDialogGetResult", unsafe {
            sceImeDialogGetResult(&raw mut result)
        });
        // SAFETY: the dialog has finished.
        let ended = check("sceImeDialogTerm", unsafe { sceImeDialogTerm() });
        self.ended = true;
        read?;
        ended?;
        let entered = u32::try_from(result.button) == Ok(SCE_IME_DIALOG_BUTTON_ENTER);
        let end = self
            .typed
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(self.typed.len());
        Ok(Some(
            entered.then(|| String::from_utf16_lossy(&self.typed[..end])),
        ))
    }
}

impl Drop for Keyboard {
    fn drop(&mut self) {
        if self.ended {
            return;
        }
        // SAFETY: the dialog is open; abort then term ends it before its buffers go.
        unsafe {
            sceImeDialogAbort();
            sceImeDialogTerm();
        }
    }
}
