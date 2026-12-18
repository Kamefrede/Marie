//! The `fault` event and the stack scan it shares with the startup hooks. A fault names the module that holds the
//! faulting address, the faulting thread and its registers, and the return addresses into the exe's code found on
//! that thread's stack: the call chain that led into a system DLL.
#![allow(unsafe_code)]

use std::sync::atomic::{AtomicU32, Ordering};

use windows_sys::Win32::System::Diagnostics::Debug::{CONTEXT, EXCEPTION_POINTERS};
use windows_sys::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
    GetModuleFileNameW, GetModuleHandleExW,
};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;

use crate::{iat, reference, trace};

/// `EXCEPTION_CONTINUE_SEARCH`: the fault handler only watches.
const CONTINUE_SEARCH: i32 = 0;
const FATAL_CODES: [u32; 3] = [0xC000_0005, 0xC000_001D, 0xC000_00FD];
/// First-chance faults the engine may handle itself; past this many the handler stops logging.
const MAX_FAULTS: u32 = 16;
pub const MAX_RETURNS: usize = 32;
/// Stack words scanned at most, so a corrupt stack pointer cannot keep the handler walking.
const MAX_STACK_WORDS: usize = 0x4000;
const PATH_UNITS: u32 = 260;

static FAULTS: AtomicU32 = AtomicU32::new(0);
static MAIN_THREAD: AtomicU32 = AtomicU32::new(0);
static HOOKS_THREAD: AtomicU32 = AtomicU32::new(0);

/// Records the calling thread as the host's main thread: `DllMain` runs on the thread that loads the exe.
pub fn mark_main_thread() {
    MAIN_THREAD.store(current_thread(), Ordering::Relaxed);
}

pub fn mark_hooks_thread() {
    HOOKS_THREAD.store(current_thread(), Ordering::Relaxed);
}

fn current_thread() -> u32 {
    // SAFETY: no preconditions.
    unsafe { GetCurrentThreadId() }
}

/// `"tid":…,"thread":"main"|"hooks"|"other"` for the calling thread.
pub fn thread_fields() -> String {
    let id = current_thread();
    let role = if id == MAIN_THREAD.load(Ordering::Relaxed) {
        "main"
    } else if id == HOOKS_THREAD.load(Ordering::Relaxed) {
        "hooks"
    } else {
        "other"
    };
    format!("\"tid\":{id},\"thread\":\"{role}\"")
}

pub fn install() -> bool {
    // SAFETY: the handler is a plain function that lives as long as the DLL, which is never unloaded.
    let handler = unsafe {
        windows_sys::Win32::System::Diagnostics::Debug::AddVectoredExceptionHandler(
            1,
            Some(handler),
        )
    };
    !handler.is_null()
}

/// `"module":…,"module_base":…,"offset":…` for the module that maps `address`, or a null module.
pub fn module_fields(address: usize) -> String {
    let mut module = core::ptr::null_mut();
    // SAFETY: FROM_ADDRESS takes any address and fails cleanly when no module maps it; UNCHANGED_REFCOUNT leaves the
    // module's load count alone, so nothing needs releasing.
    let found = unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            core::ptr::with_exposed_provenance(address),
            &raw mut module,
        )
    } != 0;
    if !found {
        return "\"module\":null".to_owned();
    }
    let mut path = [0u16; PATH_UNITS as usize];
    // SAFETY: the buffer holds PATH_UNITS units; the call writes at most that many.
    let length = unsafe { GetModuleFileNameW(module, path.as_mut_ptr(), PATH_UNITS) } as usize;
    let path = String::from_utf16_lossy(&path[..length.min(path.len())]);
    let name = path.rsplit('\\').next().unwrap_or_default();
    let base = module.expose_provenance();
    format!(
        "\"module\":{},\"module_base\":\"{base:#010x}\",\"offset\":\"{:#x}\"",
        trace::string(name),
        address - base
    )
}

/// Values on the stack from `stack` up to the thread's stack base that fall inside the exe's `.text`, as image VAs,
/// first `limit` only. Each is a likely return address; a stale one can show up too.
///
/// # Safety
/// Must run on the thread that owns `stack`, and `stack` must be within that thread's stack.
pub unsafe fn exe_returns(stack: usize, limit: usize) -> Vec<usize> {
    let top = stack_base();
    let base = iat::host_base();
    let text = base + reference::TEXT_RVA..base + reference::TEXT_RVA + reference::TEXT_SIZE;
    if stack == 0 || stack >= top {
        return Vec::new();
    }
    let words = ((top - stack) / size_of::<u32>()).min(MAX_STACK_WORDS);
    let mut found = Vec::new();
    for index in 0..words {
        // SAFETY: stack..top is this thread's committed stack, from the stack pointer up to the TEB's stack base.
        let value = unsafe {
            core::ptr::with_exposed_provenance::<u32>(stack + index * size_of::<u32>())
                .read_unaligned()
        } as usize;
        if text.contains(&value) {
            found.push(value - base + reference::IMAGE_BASE);
            if found.len() == limit {
                break;
            }
        }
    }
    found
}

/// The calling thread's stack pointer, for scans from inside a hook.
pub fn stack_pointer() -> usize {
    let esp: usize;
    // SAFETY: reads a register.
    unsafe {
        core::arch::asm!("mov {}, esp", out(reg) esp, options(nomem, nostack, preserves_flags));
    };
    esp
}

fn stack_base() -> usize {
    let base: usize;
    // SAFETY: on x86 Windows, fs points at the thread's TEB; its NT_TIB holds StackBase at offset 4.
    unsafe {
        core::arch::asm!("mov {}, dword ptr fs:[4]", out(reg) base, options(nostack, readonly, preserves_flags));
    }
    base
}

pub fn hex_list(values: &[usize]) -> String {
    values
        .iter()
        .map(|value| format!("\"{value:#x}\""))
        .collect::<Vec<_>>()
        .join(",")
}

fn registers(context: &CONTEXT) -> String {
    format!(
        "\"eip\":\"{:#010x}\",\"esp\":\"{:#010x}\",\"ebp\":\"{:#010x}\",\"eax\":\"{:#010x}\",\"ebx\":\"{:#010x}\",\"ecx\":\"{:#010x}\",\"edx\":\"{:#010x}\",\"esi\":\"{:#010x}\",\"edi\":\"{:#010x}\"",
        context.Eip,
        context.Esp,
        context.Ebp,
        context.Eax,
        context.Ebx,
        context.Ecx,
        context.Edx,
        context.Esi,
        context.Edi
    )
}

unsafe extern "system" fn handler(pointers: *mut EXCEPTION_POINTERS) -> i32 {
    // SAFETY: the system passes valid exception pointers to a vectored handler.
    let Some(pointers) = (unsafe { pointers.as_ref() }) else {
        return CONTINUE_SEARCH;
    };
    // SAFETY: as above.
    let Some(record) = (unsafe { pointers.ExceptionRecord.as_ref() }) else {
        return CONTINUE_SEARCH;
    };
    let code = record.ExceptionCode.cast_unsigned();
    if !FATAL_CODES.contains(&code) || FAULTS.fetch_add(1, Ordering::Relaxed) >= MAX_FAULTS {
        return CONTINUE_SEARCH;
    }
    let address = record.ExceptionAddress.expose_provenance();
    let detail = record.ExceptionInformation;
    // SAFETY: as above; the system always passes the faulting thread's context.
    let Some(context) = (unsafe { pointers.ContextRecord.as_ref() }) else {
        return CONTINUE_SEARCH;
    };
    // SAFETY: the handler runs on the faulting thread, and its ESP is within that thread's stack.
    let returns = unsafe { exe_returns(context.Esp as usize, MAX_RETURNS) };
    let registers = registers(context);
    trace::event(&format!(
        "\"ev\":\"fault\",\"code\":\"{code:#010x}\",\"address\":\"{address:#010x}\",\"info\":[{},\"{:#010x}\"],{},{},{registers},\"exe_returns\":[{}]",
        detail[0],
        detail[1],
        module_fields(address),
        thread_fields(),
        hex_list(&returns)
    ));
    CONTINUE_SEARCH
}
