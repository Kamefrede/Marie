//! Inline hooks with `detour`: each target's prologue is patched to jump to a logging hook that calls the original.
#![allow(unsafe_code)]

use std::sync::OnceLock;

use detour::{Threads, Transaction, TypedDetour};

use crate::trace;

type Cdecl = extern "cdecl" fn(u32) -> u32;
type Stdcall = extern "stdcall" fn(u32, u32) -> u32;

static CDECL: OnceLock<TypedDetour<Cdecl>> = OnceLock::new();
static STDCALL: OnceLock<TypedDetour<Stdcall>> = OnceLock::new();

/// Where the smoke stub's two targets sit, relative to the exe's base. Read from its symbol table at build time.
#[derive(Clone, Copy)]
pub struct SmokeTargets {
    pub cdecl_rva: u32,
    pub stdcall_rva: u32,
}

extern "cdecl" fn cdecl_hook(x: u32) -> u32 {
    let detour = CDECL
        .get()
        .expect("the detour is stored before it is enabled");
    let result = detour.original().call(x);
    trace::call("smoke_target_cdecl", &[x], result);
    result
}

extern "stdcall" fn stdcall_hook(a: u32, b: u32) -> u32 {
    let detour = STDCALL
        .get()
        .expect("the detour is stored before it is enabled");
    let result = detour.original().call(a, b);
    trace::call("smoke_target_stdcall", &[a, b], result);
    result
}

pub fn install_smoke(base: usize, targets: SmokeTargets) -> Result<(), detour::Error> {
    // SAFETY: the allow-listed exe's symbol table puts a non-inlined function of this signature at this RVA.
    let cdecl_target =
        unsafe { core::mem::transmute::<usize, Cdecl>(base + targets.cdecl_rva as usize) };
    // SAFETY: as above, for the stdcall target.
    let stdcall_target =
        unsafe { core::mem::transmute::<usize, Stdcall>(base + targets.stdcall_rva as usize) };
    // SAFETY: target and hook share the signature, and every caller passes all arguments.
    let cdecl = unsafe { TypedDetour::new(cdecl_target, cdecl_hook as Cdecl) }?;
    // SAFETY: as above.
    let stdcall = unsafe { TypedDetour::new(stdcall_target, stdcall_hook as Stdcall) }?;
    let mut transaction = Transaction::new();
    transaction
        .enable(CDECL.get_or_init(|| cdecl))
        .enable(STDCALL.get_or_init(|| stdcall));
    // SAFETY: the transaction suspends every other thread and moves any instruction pointer out of patched bytes.
    unsafe { transaction.commit(Threads::All) }
}
