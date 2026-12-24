//! The system's message box, `sceMsgDialog`, drawn by the common dialog over the app's own frame.

use std::ffi::CString;

use vitasdk_sys::{
    SCE_COMMON_DIALOG_MAGIC_NUMBER, SCE_COMMON_DIALOG_STATUS_FINISHED,
    SCE_MSG_DIALOG_BUTTON_TYPE_NONE, SCE_MSG_DIALOG_BUTTON_TYPE_OK, SCE_MSG_DIALOG_MODE_USER_MSG,
    SceMsgDialogParam, SceMsgDialogUserMessageParam, sceMsgDialogAbort, sceMsgDialogClose,
    sceMsgDialogGetStatus, sceMsgDialogInit, sceMsgDialogTerm,
};

use crate::{Error, check};

/// The SDK version `sceMsgDialogParamInit` writes (vitasdk's `message_dialog.h`).
const SDK_VERSION: u32 = 0x0315_0021;

/// An open message, with an OK button or none. While it runs, [`crate::Renderer::set_dialog`] must be on, so each
/// frame hands the dialog its colour surface. Dropping it closes it.
pub struct Message {
    /// Held for the system until the dialog ends; boxed, as the common dialog's magic number is its own address.
    _param: Box<SceMsgDialogParam>,
    _user: Box<SceMsgDialogUserMessageParam>,
    _text: CString,
    /// Whether `sceMsgDialogTerm` has run.
    ended: bool,
}

impl Message {
    /// Opens a message showing `text`, which must hold no NUL.
    ///
    /// # Errors
    /// When the system refuses the dialog, such as while another common dialog runs.
    pub fn open(text: &str) -> Result<Self, Error> {
        Self::with_button(text, SCE_MSG_DIALOG_BUTTON_TYPE_OK)
    }

    /// Opens a message showing `text` with no button, for the app to [`Self::close`] when its work ends.
    ///
    /// # Errors
    /// When the system refuses the dialog, such as while another common dialog runs.
    pub fn busy(text: &str) -> Result<Self, Error> {
        Self::with_button(text, SCE_MSG_DIALOG_BUTTON_TYPE_NONE)
    }

    fn with_button(text: &str, button: u32) -> Result<Self, Error> {
        let text = CString::new(text.replace('\0', " ")).unwrap_or_default();
        // SAFETY: plain data; all zero is `sceMsgDialogUserMessageParam`'s start.
        let mut user: Box<SceMsgDialogUserMessageParam> = Box::new(unsafe { core::mem::zeroed() });
        user.buttonType = i32::try_from(button).unwrap_or(0);
        user.msg = text.as_ptr().cast();
        // SAFETY: plain data; all zero is `sceMsgDialogParamInit`'s start.
        let mut param: Box<SceMsgDialogParam> = Box::new(unsafe { core::mem::zeroed() });
        let common = &raw const param.commonParam;
        #[expect(
            clippy::cast_possible_truncation,
            reason = "the Vita's addresses are 32-bit, as `_sceCommonDialogSetMagicNumber` takes them"
        )]
        let address = common as usize as u32;
        param.commonParam.magic = SCE_COMMON_DIALOG_MAGIC_NUMBER.wrapping_add(address);
        param.sdkVersion = SDK_VERSION;
        param.mode = i32::try_from(SCE_MSG_DIALOG_MODE_USER_MSG).unwrap_or(1);
        param.userMsgParam = &raw mut *user;
        // SAFETY: the parameter, the user part and the text live in `Self` until the dialog ends.
        check("sceMsgDialogInit", unsafe {
            sceMsgDialogInit(&raw const *param)
        })?;
        Ok(Self {
            _param: param,
            _user: user,
            _text: text,
            ended: false,
        })
    }

    /// Tells the message to close: it is gone once [`Self::poll`] says so, some frames later.
    ///
    /// # Errors
    /// When the system refuses, such as when the message is closing already.
    pub fn close(&mut self) -> Result<(), Error> {
        // SAFETY: the dialog was opened by `with_button` and has not ended.
        check("sceMsgDialogClose", unsafe { sceMsgDialogClose() }).map(drop)
    }

    /// Whether the message has closed, by the player or by [`Self::close`].
    ///
    /// # Errors
    /// When the dialog cannot be ended.
    pub fn poll(&mut self) -> Result<bool, Error> {
        if self.ended {
            return Ok(true);
        }
        // SAFETY: the dialog was opened by `open`.
        if unsafe { sceMsgDialogGetStatus() } != SCE_COMMON_DIALOG_STATUS_FINISHED {
            return Ok(false);
        }
        self.ended = true;
        // SAFETY: the dialog has finished.
        check("sceMsgDialogTerm", unsafe { sceMsgDialogTerm() })?;
        Ok(true)
    }
}

impl Drop for Message {
    fn drop(&mut self) {
        if self.ended {
            return;
        }
        // SAFETY: the dialog is open; abort then term ends it before its parameters go.
        unsafe {
            sceMsgDialogAbort();
            sceMsgDialogTerm();
        }
    }
}
