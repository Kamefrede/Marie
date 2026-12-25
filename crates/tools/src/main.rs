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
//! `tools extra-save <save tree>` marks every entry seen in each `cgmode.dat` under a recorder save tree, keeping the
//! tree's own code, so a PC run shows Extra unlocked. Only for a separate save tree, never the player's own.
//!
//! `tools text-timeline [--frames] [--segments] <a.jsonl> [<b.jsonl>]` prints each page's reveal timeline from a
//! recorder trace (the engine ms each glyph count is reached, pauses, segments, the complete time), or diffs two traces'
//! timelines page by page within one frame of the slower trace. `--frames` counts Presents instead, with no tolerance.
//! `--segments` counts each time from its own segment's start, so the reader's click delays drop out.
//!
//! `tools vm-run <data-dir> <out.jsonl> <frames> <inputs.jsonl>` runs the 18+ script headless from label `main`, with
//! stub natives and auto-advanced waits, for at most `frames` frames, and writes Marie's behaviour trace. Choices are
//! answered from the input log, one `{"k":"choice","picked":<index>}` line per choice in order; the run stops at the
//! first choice the log does not answer.
//!
//! `tools script-sweep <data-dir> <out.txt>` counts every tag, message code and native marie's natives do not take,
//! over the whole script from every named label and over the play a player reaches by choices, with their labels, and
//! every picture, mask, movie, sound and effect name marie resolves to no file or reader, by id.
//!
//! `tools text-fit <data-dir>` lays every page of the script out as the story text and fails when one does not fit its
//! box, naming the messages by id.
//!
//! `tools route-walk <data-dir> <global.dat|fresh> <picks|-> <label>...` plays each label headless to the scenario's
//! end and prints the labels entered, each choice's options and the globals the run writes; `tools route-choices
//! <data-dir> <global.dat|fresh>` lists every choice site, its enabled options and where each leads; `tools global-dump
//! <global.dat>` prints a PC global save's set records (`route_walk`).
//!
//! `tools trace-align <marie.jsonl> <reference.jsonl> [<reference-b.jsonl>]` lines that trace's script calls, natives, tags and anchors up
//! against a recorder trace, reports per-kind matched counts, the `MALIE_WAIT` timing and the first mismatch. With a
//! second recorder trace it lines the two recorder traces up with each other instead (such as a Wine run and a Windows
//! run); Marie's trace then only supplies the `VM_DATA` offset and length that place each side's data pointers.
//!
//! `tools backlog-atlas <data-dir>` counts the most distinct glyphs any 32 messages in a row need and packs them into
//! the backlog's atlas at 512 and 1024 px.
//!
//! `tools line-breaks <data-dir> <out.txt>` writes where every message's lines start, to diff two line breakers.
//! `tools text-faces <data-dir> <out-dir>` draws made-up pages under each reader's text face as PNG.
//!
//! `tools texture-compare <steam-data-dir> <data4.dat> <pictures.txt> <out.csv>` compares candidate texture formats
//! decoded texels with each listed DZI's source, per picture (`texture_compare`).
//! `tools vita-install [--every <n>] [--picture <dzi>]... [--pictures <list>] [--check] <steam-data-dir> <data4.dat> <out-dir>` writes the folder the player copies to
//! `ux0:data/marie/dies-irae/`: `game.dat`, the one archive the Vita reads, and under `data/` the picture packs, one per DZI level,
//! and the movies; last, when nothing failed, the manifest of every file written with its SHA-256 and size, and the
//! card space the folder needs; a rerun removes the manifest first and keeps `game.dat`, packs and movies already written. `--every <n>` takes every n-th
//! DZI only; `--picture <dzi>` (repeatable) takes only those DZIs. `--estimate` prints the bytes still to write and converts nothing; a converting run first checks the disk has them free (`install::reserve`). `--check` instead decodes each pack and compares it byte for byte with the source encoded and decoded without a pack.
//!
//! `tools voice-pauses <steam-data-dir> <data4.dat>` lists where auto leaves each screen cut inside a voice: message,
//! record, the share's ms and the pause's (`voice_pauses`).
//!
//! `tools replay <data4.dat> <out-dir> <frame>...` builds the draw list of build step 3's scene change from `data4`,
//! draws it through wgpu and writes the asked frames, their edge bands and the art benchmark's data folder for the
//! same replay on the Vita (`replay` module).
//!
//! `tools shade <out-dir> <frame>...` draws `art_bench::shade` through wgpu and writes the asked frames and the art
//! benchmark's plan for the same frames on the Vita (`replay` module).
//!
//! `tools chapter-sweep <trace.jsonl> --from <label> --to <label>` counts what a `marie` run met between two script
//! labels: frames, messages, picture changes, choices, gaps not taken yet, missing pictures, late starts and the peak
//! Vita picture bytes (`chapter_sweep` module).
//!
//! `tools extract <game-dir> <path> <out>` writes one archived file, as `data/picture/event/mv_01e.webm`, to `out`.
//!
//! `tools sound-rates <game-dir>` counts the sample rates and channel counts of every BGM, SE and voice file in the
//! archives found in that directory.
//!
//! `tools drawlist-diff [--times] [--trace <marie trace.jsonl>] [--offset-ms <ms>] <pc.jsonl> <marie.jsonl>` compares the PC recorder's draw list
//! with marie's, quad by quad, per frame aligned by engine ms; `--times` prints the aligned times for marie's `--at-ms`
//! (`drawlist_diff` module).
//!
//! `tools page-fold <pages.jsonl> <out.jsonl>` folds `marie --drawlist <file> --at-pages` lists into settled-page records (`page_fold`).
//! `tools page-diff <pc.jsonl> <ours.jsonl>` compares settled pages, the recorder's `page` records against ours
//! (`page_diff` module).
//!
//! `tools frame-compare <a.ppm> <b.ppm> [edges.pgm]` compares two frames per channel and fails over 1 outside the
//! edge band.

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
