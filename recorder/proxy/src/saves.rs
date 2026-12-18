//! A separate save tree for a run: with `MARIE_RECORDER_SAVE_ROOT=<Windows folder>`, the exe's `SHGetFolderPathW`
//! import answers `CSIDL_APPDATA` (0x1a) with `<root>\appdata` and `CSIDL_PERSONAL` (5) with `<root>\documents`. The
//! route-clear gate (`0x53f232`) and the save paths (`0x63ad56`, `0x63adaf`) are its only callers, so the run reads
//! and writes no file of the player's own save. Each answered call is a `save_folder` event.
#![allow(unsafe_code)]

use core::ffi::c_void;
use std::sync::OnceLock;

use crate::{iat, trace};

const CSIDL_PERSONAL: i32 = 0x05;
const CSIDL_APPDATA: i32 = 0x1a;
/// The low byte is the folder; the high bits are flags such as `CSIDL_FLAG_CREATE`.
const CSIDL_FOLDER_MASK: i32 = 0xff;
/// `SHGetFolderPathW`'s buffer holds `MAX_PATH` units.
const MAX_PATH: usize = 260;
const S_OK: i32 = 0;
const E_FAIL: i32 = 0x8000_4005_u32.cast_signed();

type GetFolderPath = extern "system" fn(*mut c_void, i32, *mut c_void, u32, *mut u16) -> i32;

static ORIGINAL: OnceLock<GetFolderPath> = OnceLock::new();
static ROOT: OnceLock<String> = OnceLock::new();

/// Runs in `DllMain`. Without the variable, nothing is patched and no event is written.
pub fn attach() {
    let Ok(root) = std::env::var("MARIE_RECORDER_SAVE_ROOT") else {
        return;
    };
    let root = ROOT.get_or_init(|| root.trim_end_matches('\\').to_owned());
    let hook = folder_path_hook as GetFolderPath as usize;
    let previous = iat::patch_address(c"SHELL32.dll", c"SHGetFolderPathW", hook);
    if let Some(previous) = previous {
        // SAFETY: the slot's old value is the loader-bound address of SHGetFolderPathW, whose signature this is.
        let original = unsafe { core::mem::transmute::<usize, GetFolderPath>(previous) };
        ORIGINAL.get_or_init(|| original);
    }
    trace::event(&format!(
        "\"ev\":\"iat\",\"import\":\"SHELL32.dll!SHGetFolderPathW\",\"ok\":{},\"save_root\":{}",
        previous.is_some(),
        trace::string(root)
    ));
}

fn redirect(csidl: i32) -> Option<String> {
    let root = ROOT.get()?;
    match csidl & CSIDL_FOLDER_MASK {
        CSIDL_APPDATA => Some(format!("{root}\\appdata")),
        CSIDL_PERSONAL => Some(format!("{root}\\documents")),
        _ => None,
    }
}

extern "system" fn folder_path_hook(
    owner: *mut c_void,
    csidl: i32,
    token: *mut c_void,
    flags: u32,
    path: *mut u16,
) -> i32 {
    let original = ORIGINAL
        .get()
        .expect("the original is stored before the slot is swapped");
    let Some(folder) = redirect(csidl) else {
        return original(owner, csidl, token, flags, path);
    };
    let units: Vec<u16> = folder.encode_utf16().chain([0]).collect();
    let fits = units.len() <= MAX_PATH && !path.is_null();
    if fits {
        // SAFETY: SHGetFolderPathW's contract: a non-null `path` holds MAX_PATH units, and `units` fits in it.
        unsafe { core::ptr::copy_nonoverlapping(units.as_ptr(), path, units.len()) };
    }
    trace::event(&format!(
        "\"ev\":\"save_folder\",\"csidl\":{csidl},\"path\":{},\"ok\":{fits}",
        trace::string(&folder)
    ));
    if fits { S_OK } else { E_FAIL }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_appdata_and_documents_move_under_the_root() {
        ROOT.get_or_init(|| "D:\\MarieRef\\fabula\\saves".to_owned());
        assert_eq!(
            redirect(CSIDL_APPDATA | 0x8000).as_deref(),
            Some("D:\\MarieRef\\fabula\\saves\\appdata")
        );
        assert_eq!(
            redirect(CSIDL_PERSONAL).as_deref(),
            Some("D:\\MarieRef\\fabula\\saves\\documents")
        );
        assert_eq!(redirect(0x1c), None);
    }
}
