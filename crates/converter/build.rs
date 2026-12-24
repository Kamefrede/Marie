//! Embeds what a release's converter carries, by the absolute paths its build names:
//!
//! - `MARIE_ENCODER`: the folder `tools/build-encoder.sh` writes, with a folder per target;
//! - `MARIE_VPK`: the VPK `tools/vita-package.sh --release` writes;
//! - `MARIE_NOTICES`: the licences `tools/notices.sh` writes for the converter.
//!
//! A developer's build names none, and the program says what it lacks.

use std::fmt::Write as _;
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
        writeln!(embedded, "pub const {name}: Option<&[u8]> = {value};")
            .map_err(|error| error.to_string())?;
    }
    let out = PathBuf::from(variable("OUT_DIR")).join("embedded.rs");
    std::fs::write(&out, embedded).map_err(|error| format!("{}: {error}", out.display()))
}

fn include(path: &Path) -> Result<String, String> {
    let text = path
        .to_str()
        .filter(|_| path.is_absolute() && path.is_file())
        .ok_or_else(|| format!("{} is not a file's full path", path.display()))?;
    println!("cargo::rerun-if-changed={text}");
    Ok(format!("Some(include_bytes!({text:?}))"))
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
