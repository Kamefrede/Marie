//! Host-only commands for preparing and checking the Vita apps' inputs.

mod all_ages;
mod archives;
mod audit_probe;
mod bench_prep;
mod chapter_sweep;
mod choice_check;
mod copy_check;
mod drawlist_diff;
mod engine_sweep;
mod extra_lists;
mod extra_save;
mod frame_compare;
mod frame_work;
mod global_save;
mod long_walk;
mod page_diff;
mod page_fold;
mod presses;
mod read_marks;
mod replay;
mod route_walk;
mod scene_frame;
mod script_assets;
mod script_sweep;
mod sound_rates;
mod story_check;
mod story_guards;
mod tag_text;
mod text_atlas;
mod text_codes;
mod text_fit;
mod text_timeline;
mod texture_compare;
mod trace_align;
mod vita_install;
mod vm_run;
mod voice_pauses;

use std::path::PathBuf;
use std::process::ExitCode;

fn frame_numbers(frames: &[String]) -> Result<Vec<u32>, String> {
    frames
        .iter()
        .map(|frame| frame.parse().map_err(|_| format!("bad frame {frame}")))
        .collect()
}

#[allow(clippy::too_many_lines, reason = "one arm per command")]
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
            global_save::Options::parse(flags)
                .and_then(|options| global_save::run(&PathBuf::from(path), &options))
        }
        Some((command, [tree])) if command == "extra-save" => extra_save::run(&PathBuf::from(tree)),
        Some((command, [dir])) if command == "extra-lists" => extra_lists::run(&PathBuf::from(dir)),
        Some((command, [dir, out, frames, inputs])) if command == "vm-run" => frames
            .parse()
            .map_err(|_| format!("bad frame count {frames}"))
            .and_then(|frames| {
                vm_run::run(
                    &PathBuf::from(dir),
                    &PathBuf::from(out),
                    frames,
                    &PathBuf::from(inputs),
                )
            }),
        Some((command, [marie, reference])) if command == "trace-align" => {
            trace_align::run(&PathBuf::from(marie), &PathBuf::from(reference))
        }
        Some((command, [marie, a, b])) if command == "trace-align" => {
            trace_align::run_references(&PathBuf::from(marie), &PathBuf::from(a), &PathBuf::from(b))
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
        Some((command, [steam, data4])) if command == "voice-pauses" => {
            voice_pauses::run(&PathBuf::from(steam), &PathBuf::from(data4))
        }
        Some((command, [data4, out, frames @ ..])) if command == "replay" => frame_numbers(frames)
            .and_then(|frames| replay::run(&PathBuf::from(data4), &PathBuf::from(out), &frames)),
        Some((command, [out, frames @ ..])) if command == "shade" => frame_numbers(frames)
            .and_then(|frames| replay::run_shade(&PathBuf::from(out), &frames)),
        Some((command, [a, b, edges @ ..])) if command == "frame-compare" && edges.len() <= 1 => {
            frame_compare::run(
                &PathBuf::from(a),
                &PathBuf::from(b),
                edges.first().map(PathBuf::from).as_deref(),
            )
        }
        Some((command, [trace, from_flag, from, to_flag, to]))
            if command == "chapter-sweep" && from_flag == "--from" && to_flag == "--to" =>
        {
            chapter_sweep::run(&PathBuf::from(trace), from, to)
        }
        Some((command, [flag, dir, seed, runs, out])) if command == "engine-sweep" && flag == "--presses" => {
            presses::run(dir.as_ref(), seed, runs, out.as_ref())
        }
        Some((command, [flag, dir, flags, labels @ ..])) if command == "engine-sweep" && flag == "--through" => {
            engine_sweep::run_through(dir.as_ref(), flags, labels)
        }
        Some((command, rest)) if command == "page-fold" => page_fold::main(rest),
        Some((command, [dir, labels @ ..])) if command == "audit-probe" => audit_probe::run(dir.as_ref(), labels),
        Some((command, [dir, only @ ..])) if command == "all-ages-check" => all_ages::run_all(dir.as_ref(), only),
        Some((command, [dir, amantes, names @ ..])) if command == "all-ages-files" => {
            all_ages::files(dir.as_ref(), amantes.as_ref(), names)
        },
        Some((command, [flag, dir, only @ ..])) if command == "read-marks-check" && flag == "--all-ages" => {
            read_marks::run(dir.as_ref(), only, true)
        }
        Some((command, [dir, only @ ..])) if command == "read-marks-check" => read_marks::run(dir.as_ref(), only, false),
        Some((command, [dir])) if command == "story-check" => story_check::run(dir.as_ref(), false),
        Some((command, [flag, dir])) if command == "story-check" && flag == "--all-ages" => {
            story_check::run(dir.as_ref(), true)
        }
        Some((command, [dir])) if command == "route-check" => story_check::run_routes(dir.as_ref(), false),
        Some((command, [flag, dir])) if command == "route-check" && flag == "--all-ages" => {
            story_check::run_routes(dir.as_ref(), true)
        }
        Some((command, [flag, dir, out])) if command == "engine-sweep" && flag == "--all-ages" => {
            engine_sweep::run(dir.as_ref(), out.as_ref(), None, true)
        }
        Some((command, [dir, out, part @ ..])) if command == "engine-sweep" && part.len() < 2 => {
            engine_sweep::run(dir.as_ref(), out.as_ref(), part.first().map(String::as_str), false)
        }
        Some((command, [dir, start, picks, labels @ ..])) if command == "route-walk" && !labels.is_empty() => {
            route_walk::run(dir.as_ref(), start, picks, labels)
        }
        Some((command, [dir, start])) if command == "route-choices" => route_walk::choices(dir.as_ref(), start),
        Some((command, [path])) if command == "global-dump" => route_walk::dump(path.as_ref()),
        Some((command, [dir, pages])) if command == "long-walk" => long_walk::run(dir.as_ref(), pages, None),
        Some((command, [dir, pages, start])) if command == "long-walk" => long_walk::run(dir.as_ref(), pages, Some(start)),
        Some((command, [dir, options @ ..])) if command == "text-fit" => text_fit::run(dir.as_ref(), options),
        Some((command, [dir, out])) if command == "script-sweep" => script_sweep::run(dir.as_ref(), out.as_ref()),
        Some((command, [steam, data4, list, out])) if command == "texture-compare" => texture_compare::run(
            &PathBuf::from(steam),
            &PathBuf::from(data4),
            &PathBuf::from(list),
            &PathBuf::from(out),
        ),
        Some((command, [dir, pages, labels @ ..])) if command == "frame-work" => {
            frame_work::run(dir.as_ref(), pages, labels)
        }
        Some((command, [dir, labels @ ..])) if command == "choice-check" => choice_check::run(dir.as_ref(), labels),
        Some((command, [dir])) if command == "text-atlas" => text_atlas::run(dir.as_ref()),
        Some((command, [dir])) if command == "text-codes" => text_codes::run(&PathBuf::from(dir)),
        Some((command, [dir, messages @ ..])) if command == "text-codes" => {
            text_codes::places(&PathBuf::from(dir), messages)
        }
        Some((command, args)) if command == "sound-rates" => sound_rates::run(args),
        Some((command, paths)) if command == "copy-check" => copy_check::run(paths),
        Some((command, [dir, path, out])) if command == "extract" => {
            archives::Archives::open(&PathBuf::from(dir))
                .and_then(|archives| archives.read(path))
                .and_then(|file| std::fs::write(out, file).map_err(|error| format!("{out}: {error}")))
        }
        Some((command, rest)) if command == "text-timeline" => text_timeline::main(rest),
        Some((command, rest)) if command == "drawlist-diff" => drawlist_diff::main(rest),
        Some((command, rest)) if command == "page-diff" => page_diff::main(rest),
        _ => Err("usage: tools bench-prep <out-dir> <picture.dzi | audio.ogg | movie.webm>... | tools extract <game-dir> <path> <out> | tools scene-frame <bench-dir> <picture.dzi> <level> <ext> <out.rgba> | tools global-save [--replace-own] [--g-pro] <path> | tools extra-save <save tree> | tools text-timeline [--frames] [--segments] <a.jsonl> [<b.jsonl>] | tools vm-run <data-dir> <out.jsonl> <frames> <inputs.jsonl> | tools trace-align <marie.jsonl> <reference.jsonl> [<reference-b.jsonl>] | tools vita-install [--every <n>] [--picture <dzi>]... [--pictures <list>] [--check] <steam-data-dir> <data4.dat> <out-dir> | tools replay <data4.dat> <out-dir> <frame>... | tools shade <out-dir> <frame>... | tools frame-compare <a.ppm> <b.ppm> [edges.pgm] | tools chapter-sweep <trace.jsonl> --from <label> --to <label> | tools script-sweep <data-dir> <out.txt> | tools engine-sweep <data-dir> <out.txt> | tools long-walk <data-dir> <pages> [<start-label>] | tools engine-sweep --through <data-dir> <flag,...|-> <label>... | tools engine-sweep --presses <data-dir> <seed> <runs> <out.txt> | tools page-fold <pages.jsonl> <out.jsonl> | tools sound-rates <game-dir> [<name>...] | tools text-codes <data-dir> [<message>...] | tools text-atlas <data-dir> | tools frame-work <data-dir> <pages> <label>... | tools choice-check <data-dir> [<label>...] | tools text-fit <data-dir> [--short-box | --ppem <n>] | tools all-ages-check <data-dir> [<label>...] | tools read-marks-check [--all-ages] <data-dir> [<label>...] | tools story-check <game-dir> | tools drawlist-diff [--times] [--trace <marie trace.jsonl>] [--offset-ms <ms>] <pc.jsonl> <marie.jsonl> | tools page-diff <pc.jsonl> <ours.jsonl>".to_owned()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
