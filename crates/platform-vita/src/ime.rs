//! The system's on-screen keyboard, `sceImeDialog`, drawn by the common dialog over the app's own frame.

use vitasdk_sys::{
    SCE_COMMON_DIALOG_MAGIC_NUMBER, SCE_COMMON_DIALOG_STATUS_FINISHED, SCE_IME_DIALOG_BUTTON_ENTER,
    SCE_IME_DIALOG_DIALOG_MODE_WITH_CANCEL, SCE_IME_DIALOG_MAX_TEXT_LENGTH, SCE_IME_TYPE_DEFAULT,
    SceImeDialogParam, SceImeDialogResult, sceImeDialogAbort, sceImeDialogGetResult,
    sceImeDialogGetStatus, sceImeDialogInit, sceImeDialogTerm,
};

use crate::{Error, check};

/// The SDK version `sceImeDialogParamInit` writes (vitasdk's `ime_dialog.h`).
const SDK_VERSION: u32 = 0x0315_0021;

/// An open keyboard. While it runs, [`crate::Renderer::set_dialog`] must be on, so each frame hands the dialog its
/// colour surface; the app's own frame goes on under it.
pub struct Keyboard {
    /// Held for the system until the dialog ends; boxed, as the common dialog's magic number is its own address.
    _param: Box<SceImeDialogParam>,
    /// The start text and the typed text, UTF-16 with a terminating 0; the system reads and writes them until
    /// [`Keyboard::poll`] answers.
    _initial: Box<[u16]>,
    typed: Box<[u16]>,
    /// Whether `sceImeDialogTerm` has run.
    ended: bool,
}

impl Keyboard {
    /// Opens the keyboard on `start`, taking at most `limit` UTF-16 units.
    ///
    /// # Errors
    /// When the system refuses the dialog, such as while another common dialog runs.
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

    /// `None` while the keyboard is up; once it closed, the text on Enter, or `None` when the player closed it.
    ///
    /// # Errors
    /// When the result cannot be read.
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
