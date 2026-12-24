//! Embeds what a release's converter carries, by the absolute paths its build names:
//!
//! - `MARIE_ENCODER`: the folder `tools/build-encoder.sh` writes, with a folder per target;
//! - `MARIE_VPK`: the VPK `tools/vita-package.sh --release` writes;
//! - `MARIE_NOTICES`: the licences `tools/vita-notices.sh` writes for the converter.
//!
//! A developer's build names none, and the program says what it lacks.

use std::path::{Path, PathBuf};

fn main() -> Result<(), String> {
    let encoder = named("MARIE_ENCODER").map(|dir| dir.join(variable("TARGET")));
    let program = |name: &str| encoder.as_ref().map(|dir| dir.join(name));
    let mut embedded = String::new();
    for (name, path) in [
        ("FFMPEG", program("ffmpeg.gz")),
        ("FFPROBE", program("ffprobe.gz")),
        ("VPK", named("MARIE_VPK")),
        ("NOTICES", named("MARIE_NOTICES")),
    ] {
        let value = match path {
            None => "None".to_owned(),
            Some(path) => include(&path)?,
        };
        embedded += &format!("pub const {name}: Option<&[u8]> = {value};\n");
    }
    let out = PathBuf::from(variable("OUT_DIR")).join("embedded.rs");
    std::fs::write(&out, embedded).map_err(|error| format!("{}: {error}", out.display()))
}

fn include(path: &Path) -> Result<String, String> {
    if !path.is_absolute() || !path.is_file() {
        return Err(format!("{} is not a file's full path", path.display()));
    }
    println!("cargo::rerun-if-changed={}", path.display());
    Ok(format!("Some(include_bytes!({path:?}))"))
}

/// The path a build's own variable gives, if it is set.
fn named(name: &str) -> Option<PathBuf> {
    println!("cargo::rerun-if-env-changed={name}");
    std::env::var_os(name)
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
}

fn variable(name: &str) -> String {
    std::env::var(name).unwrap_or_default()
}
