//! Host-only commands for preparing and checking the Vita apps' inputs.
//!
//! `tools bench-prep <out-dir> <file>...` writes the art benchmark's inputs: each `.dzi` picture's tiles as shipped,
//! as raw RGBA, as libjpeg quality 90 and 95 JPEG and as BC1/BC3, each `.ogg` as AAC and MP3, and each `.webm` movie as H.264 MP4, with a quality report against the decoded original.
//!
//! `tools scene-frame <bench-dir> <picture.dzi> <level> <ext> <out.rgba>` writes the frame the art benchmark's `scene`
//! step should draw from those tiles, for `desktop compare-rgba`.
//!
//! `tools global-save <path>` creates the Amantes amentes global save with `g_ex = 1`, which `malie_fabula.exe` needs to
//! start. It refuses to overwrite an existing file. `--replace-own` rewrites a file only when its bytes are exactly that
//! save. `--g-pro` adds `g_pro = 1`, which makes `title.nut` show the title instead of the first-boot prologue; use it
//! only for a separate save tree (`MARIE_RECORDER_SAVE_ROOT`), never the player's own.
//!
//! `tools text-diff <a.jsonl> <b.jsonl>` compares the text layout two recorder traces logged: pages, line breaks and
//! positions. It fails when a paired page differs or no page pairs up.
//!
//! `tools vm-run <data-dir> <out.jsonl> <frames>` runs the 18+ script headless from label `main`, with stub natives
//! and auto-advanced waits, for at most `frames` frames, and writes Marie's behaviour trace.
//!
//! `tools trace-align <marie.jsonl> <reference.jsonl>` lines that trace's script calls, natives and tags up against a
//! recorder trace and reports the first mismatch.
//!
//! `tools vita-install [--every <n>] [--check] <steam-data-dir> <data4.dat> <out-dir>` writes the Vita picture packs,
//! one per DZI level, and their SHA-256 manifest; a rerun skips packs already written. `--every <n>` takes every n-th
//! DZI only. `--check` instead decodes each pack and compares it byte for byte with texpresso's decode of the source.

mod archives;
mod bench_prep;
mod global_save;
mod scene_frame;
mod tag_text;
mod text_diff;
mod trace_align;
mod vita_install;
mod vm_run;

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
        Some((command, [flags @ .., path])) if command == "global-save" => {
            match global_save::Options::parse(flags) {
                Ok(options) => global_save::run(&PathBuf::from(path), options),
                Err(error) => Err(error),
            }
        }
        Some((command, [dir, out, frames])) if command == "vm-run" => frames
            .parse()
            .map_err(|_| format!("bad frame count {frames}"))
            .and_then(|frames| vm_run::run(&PathBuf::from(dir), &PathBuf::from(out), frames)),
        Some((command, [marie, reference])) if command == "trace-align" => {
            trace_align::run(&PathBuf::from(marie), &PathBuf::from(reference))
        }
        Some((command, [flags @ .., steam, data4, out])) if command == "vita-install" => {
            vita_install::Options::parse(flags).and_then(|options| {
                vita_install::run(
                    &PathBuf::from(steam),
                    &PathBuf::from(data4),
                    &PathBuf::from(out),
                    &options,
                )
            })
        }
        Some((command, [a, b])) if command == "text-diff" => {
            text_diff::run(&PathBuf::from(a), &PathBuf::from(b))
        }
        _ => Err("usage: tools bench-prep <out-dir> <picture.dzi | audio.ogg | movie.webm>... | tools scene-frame <bench-dir> <picture.dzi> <level> <ext> <out.rgba> | tools global-save [--replace-own] [--g-pro] <path> | tools text-diff <a.jsonl> <b.jsonl> | tools vm-run <data-dir> <out.jsonl> <frames> | tools trace-align <marie.jsonl> <reference.jsonl> | tools vita-install [--every <n>] [--check] <steam-data-dir> <data4.dat> <out-dir>".to_owned()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
