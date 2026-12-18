//! A 32-bit exe that exercises every mechanism of the recorder's proxy `version.dll` once, and prints what it saw.
//! `run-smoke.sh` compares this output and the proxy's `trace.jsonl` against the expected values.

mod abi;

use std::hint::black_box;
use std::process::ExitCode;
use std::time::Duration;

const SLEEP_MS: u32 = 100;

fn main() -> ExitCode {
    // The first imported call: when MARIE_RECORDER_GATE is set, the proxy holds it until its hooks are in.
    let started = abi::time_get_time();
    let Ok(exe) = std::env::current_exe() else {
        eprintln!("current_exe failed");
        return ExitCode::FAILURE;
    };
    println!("version_info_size {}", abi::file_version_info_size(&exe));

    // Called through `black_box`ed pointers so every call reaches the symbol the proxy hooks.
    let cdecl: extern "cdecl" fn(u32) -> u32 = black_box(abi::smoke_target_cdecl);
    let stdcall: extern "stdcall" fn(u32, u32) -> u32 = black_box(abi::smoke_target_stdcall);
    for x in [10, 20, 30, 40, 50] {
        println!("cdecl {x} -> {}", cdecl(x));
    }
    for x in [10, 20, 30, 40, 50] {
        println!("stdcall {x} 3 -> {}", stdcall(x, 3));
    }

    let before = abi::time_get_time();
    std::thread::sleep(Duration::from_millis(u64::from(SLEEP_MS)));
    let after = abi::time_get_time();
    println!(
        "sleep_ms {SLEEP_MS} time_delta {}",
        after.wrapping_sub(before)
    );
    println!("total_time {}", after.wrapping_sub(started));
    ExitCode::SUCCESS
}
