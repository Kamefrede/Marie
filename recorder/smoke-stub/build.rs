//! Gives the stub a version resource, so `GetFileVersionInfoSizeW` on itself returns a size, not an error.

use std::path::PathBuf;
use std::process::Command;

fn main() {
    let out =
        PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR")).join("version.o");
    let status = Command::new("/usr/bin/i686-w64-mingw32-windres")
        .args(["version.rc", "-O", "coff", "-o"])
        .arg(&out)
        .status()
        .expect("i686-w64-mingw32-windres runs");
    assert!(status.success(), "windres failed on version.rc");
    println!("cargo:rustc-link-arg-bins={}", out.display());
    println!("cargo:rerun-if-changed=version.rc");
}
