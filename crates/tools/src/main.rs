//! Host-only commands for preparing and checking the Vita apps' inputs.
//!
//! `tools bench-prep <out-dir> <file>...` writes the art benchmark's inputs: each `.dzi` picture's tiles as shipped,
//! as raw RGBA and as JPEG, each `.ogg` as AAC and MP3, and each `.webm` movie as H.264 MP4, with a quality report against the decoded original.
//!
//! `tools scene-frame <bench-dir> <picture.dzi> <level> <ext> <out.rgba>` writes the frame the art benchmark's `scene`
//! step should draw from those tiles, for `desktop compare-rgba`.
//!
//! `tools global-save <path>` creates the Amantes amentes global save with `g_ex = 1`, which `malie_fabula.exe` needs to
//! start. It refuses to overwrite an existing file. `--replace-own` rewrites a file only when its bytes are exactly that
//! save.

mod bench_prep;
mod global_save;
mod scene_frame;

use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.split_first() {
        Some((command, rest)) if command == "bench-prep" && rest.len() >= 2 => bench_prep::run(
            &PathBuf::from(&rest[0]),
            &rest[1..].iter().map(PathBuf::from).collect::<Vec<_>>(),
        ),
        Some((command, [bench, dzi, level, ext, out])) if command == "scene-frame" => level
            .parse()
            .map_err(|_| format!("bad level {level}"))
            .and_then(|level| {
                scene_frame::run(
                    &PathBuf::from(bench),
                    &PathBuf::from(dzi),
                    level,
                    ext,
                    &PathBuf::from(out),
                )
            }),
        Some((command, [path])) if command == "global-save" => global_save::run(&PathBuf::from(path), false),
        Some((command, [flag, path])) if command == "global-save" && flag == "--replace-own" => {
            global_save::run(&PathBuf::from(path), true)
        }
        _ => Err("usage: tools bench-prep <out-dir> <picture.dzi | audio.ogg | movie.webm>... | tools scene-frame <bench-dir> <picture.dzi> <level> <ext> <out.rgba> | tools global-save [--replace-own] <path>".to_owned()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
