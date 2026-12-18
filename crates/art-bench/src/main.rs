//! Art benchmark: times reads, thread creation and texture draws on the Vita, as `ux0:data/marie-bench/plan.txt`
//! lists them, and writes one JSON object per measurement to `results.jsonl`, then `done.txt`. The file is rewritten
//! before and after each step, so when a step kills the process its last line is that step marked `"running":true`.
//!
//! Plan lines, fields separated by spaces; blank lines and lines starting with `#` are skipped:
//!
//! - `read FILE CHUNK_BYTES TOTAL_BYTES`: positioned reads of `CHUNK_BYTES` from offset 0 on, until `TOTAL_BYTES` or
//!   the end of `FILE`.
//! - `thread AFFINITY_MASK PRIORITY`: creates, runs and deletes one thread; both numbers take a `0x` prefix.
//! - `draw FILE WIDTH HEIGHT FRAMES`: uploads FILE, raw RGBA, as a texture and draws it on a full-screen quad
//!   `FRAMES` times, then saves the last frame as `frame-STEP.ppm`, STEP being the plan step's index;
//!   `desktop compare-rgba` checks it against the 960x544 image that draw should show.
//! - `scene ARCHIVE_SET PICTURE LEVEL [BGM]`: mounts the set's archives from `ux0:data/marie-bench/` (once per set),
//!   then reads a scene change through `res` in 64 KiB chunks: the BGM streaming first when given, then every tile
//!   of the DZI `PICTURE` at `LEVEL`. Sets are named in `art_bench::scene::archive_set`.
//! - `movie FILE SECONDS`: plays the H.264 MP4 `FILE` through `SceAvPlayer` for up to `SECONDS`, reading it through
//!   file-replacement callbacks, and draws each decoded frame letterboxed through a `YVU420P2_CSC1` texture pointed
//!   at the decoder frame. Reports frames shown, late and skipped, the p50/p99 of taking a frame, of submitting its
//!   draw and of the interval between frames, and the audio frames that arrived.
//!
//! A `FILE` without a device prefix is relative to `ux0:data/marie-bench/`.

#[cfg(target_os = "vita")]
mod vita {
    use std::fmt::Write as _;
    use std::fs::File;
    use std::os::unix::fs::FileExt;

    use art_bench::movie::{Playback, letterbox};
    use art_bench::scene::{Scene, archive_set, ms, percentile, run as run_scene};
    use platform_vita::{
        Archives, Movie, Renderer, exit_process, log, probe_thread, process_time_us, wait_vblank,
    };
    use res::{DEFAULT_CHUNK, Vfs};

    const DIR: &str = "ux0:data/marie-bench";
    const VERTEX_GXP: &[u8] = include_bytes!("../../vita-app/shaders/open-shacccg/quad_v.gxp");
    const FRAGMENT_GXP: &[u8] = include_bytes!("../../vita-app/shaders/open-shacccg/quad_f.gxp");

    pub fn main() {
        let lines = match run() {
            Ok(lines) => lines,
            Err(error) => format!("{{\"kind\":\"fatal\",\"error\":{}}}\n", quote(&error)),
        };
        let written = std::fs::write(format!("{DIR}/results.jsonl"), &lines)
            .and_then(|()| std::fs::write(format!("{DIR}/done.txt"), "done\n"));
        match written {
            Ok(()) => log("art-bench: done"),
            Err(error) => log(&format!("art-bench: writing results failed: {error}")),
        }
        exit_process();
    }

    fn run() -> Result<String, String> {
        let plan = std::fs::read_to_string(format!("{DIR}/plan.txt"))
            .map_err(|error| format!("read plan.txt: {error}"))?;
        let mut renderer = None;
        let mut mounted = None;
        let mut results = String::new();
        let steps = plan
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'));
        for (index, line) in steps.enumerate() {
            log(&format!("art-bench: {line}"));
            // A step that kills the process (a fault inside a system library) leaves this line last.
            save(&format!(
                "{results}{{\"step\":{index},\"plan\":{},\"running\":true}}\n",
                quote(line)
            ));
            let fields: Vec<&str> = line.split_whitespace().collect();
            let measured = match fields.as_slice() {
                ["read", file, chunk, total] => read(file, number(chunk)?, number(total)?),
                ["thread", mask, priority] => Ok(thread(number(mask)?, number(priority)?)),
                ["draw", file, width, height, frames] => draw(
                    &mut renderer,
                    &format!("frame-{index}.ppm"),
                    file,
                    number(width)?,
                    number(height)?,
                    number(frames)?,
                ),
                ["scene", set, picture, level, bgm @ ..] if bgm.len() <= 1 => scene_step(
                    &mut mounted,
                    set,
                    picture,
                    number(level)?,
                    bgm.first().copied(),
                ),
                ["movie", file, seconds] => movie(&mut renderer, file, number(seconds)?),
                _ => Err("unknown plan line".to_owned()),
            };
            let fields = measured.unwrap_or_else(|error| format!("\"error\":{}", quote(&error)));
            let _ = writeln!(
                results,
                "{{\"step\":{index},\"plan\":{},{fields}}}",
                quote(line)
            );
            save(&results);
        }
        // GXM stays initialised until the process exits, so the last frame stays on screen.
        core::mem::forget(renderer);
        Ok(results)
    }

    /// Writes the results so far, so the steps before a crash survive it.
    fn save(results: &str) {
        if let Err(error) = std::fs::write(format!("{DIR}/results.jsonl"), results) {
            log(&format!("art-bench: writing results failed: {error}"));
        }
    }

    fn read(file: &str, chunk: u64, total: u64) -> Result<String, String> {
        let handle = File::open(path(file)).map_err(|error| format!("open: {error}"))?;
        let size = handle
            .metadata()
            .map_err(|error| format!("stat: {error}"))?
            .len();
        let end = total.min(size);
        let mut buffer = vec![0; usize::try_from(chunk).map_err(|_| "chunk too large")?];
        let mut per_read = Vec::new();
        let started = process_time_us();
        let mut offset = 0;
        while offset < end {
            let len = usize::try_from(chunk.min(end - offset)).map_err(|_| "chunk too large")?;
            let t0 = process_time_us();
            handle
                .read_exact_at(&mut buffer[..len], offset)
                .map_err(|error| format!("read at {offset}: {error}"))?;
            per_read.push(process_time_us() - t0);
            offset += chunk;
        }
        let elapsed = process_time_us() - started;
        per_read.sort_unstable();
        Ok(format!(
            "\"kind\":\"read\",\"chunk\":{chunk},\"bytes\":{end},\"reads\":{},\"total_ms\":{},\"mb_s\":{},\"p50_ms\":{},\"p99_ms\":{}",
            per_read.len(),
            ms(elapsed),
            mb_per_s(end, elapsed),
            ms(percentile(&per_read, 50)),
            ms(percentile(&per_read, 99)),
        ))
    }

    fn thread(mask: i32, priority: i32) -> String {
        let t0 = process_time_us();
        let outcome = probe_thread(mask, priority);
        let elapsed = ms(process_time_us() - t0);
        match outcome {
            Ok(()) => format!(
                "\"kind\":\"thread\",\"mask\":{mask},\"priority\":{priority},\"ok\":true,\"ms\":{elapsed}"
            ),
            Err(error) => format!(
                "\"kind\":\"thread\",\"mask\":{mask},\"priority\":{priority},\"ok\":false,\"error\":{}",
                quote(&error.to_string())
            ),
        }
    }

    fn draw(
        renderer: &mut Option<Renderer>,
        frame_ppm: &str,
        file: &str,
        width: u32,
        height: u32,
        frames: u32,
    ) -> Result<String, String> {
        let gxm = |error: platform_vita::Error| error.to_string();
        let t0 = process_time_us();
        let rgba = std::fs::read(path(file)).map_err(|error| format!("read: {error}"))?;
        let t1 = process_time_us();
        if renderer.is_none() {
            *renderer = Some(Renderer::new().map_err(gxm)?);
        }
        let Some(renderer) = renderer.as_mut() else {
            return Err("no renderer".to_owned());
        };
        let t2 = process_time_us();
        let programs = renderer.programs(VERTEX_GXP, FRAGMENT_GXP).map_err(gxm)?;
        let texture = renderer.texture(width, height, &rgba).map_err(gxm)?;
        let quad = renderer.quad(&scene::full_frame()).map_err(gxm)?;
        let t3 = process_time_us();
        for _ in 0..frames {
            renderer.frame(programs, &[(quad, texture)]).map_err(gxm)?;
        }
        let frame = renderer.finish();
        let t4 = process_time_us();
        let mut ppm = format!("P6\n{} {}\n255\n", scene::WIDTH, scene::HEIGHT).into_bytes();
        ppm.extend(
            frame
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|pixel| &pixel[..3]),
        );
        std::fs::write(path(frame_ppm), ppm)
            .map_err(|error| format!("write {frame_ppm}: {error}"))?;
        Ok(format!(
            "\"kind\":\"draw\",\"width\":{width},\"height\":{height},\"frames\":{frames},\"read_ms\":{},\"init_ms\":{},\"upload_ms\":{},\"draw_ms\":{},\"frame\":\"{frame_ppm}\"",
            ms(t1 - t0),
            ms(t2 - t1),
            ms(t3 - t2),
            ms(t4 - t3),
        ))
    }

    fn scene_step(
        mounted: &mut Option<(String, Vfs<Archives>)>,
        set: &str,
        picture: &str,
        level: usize,
        bgm: Option<&str>,
    ) -> Result<String, String> {
        let mount_us = if mounted.as_ref().is_none_or(|(name, _)| name != set) {
            let files = archive_set(set).ok_or_else(|| format!("unknown archive set {set}"))?;
            let t0 = process_time_us();
            let paths: Vec<String> = files.iter().map(|(file, _)| path(file)).collect();
            let storage = Archives::open(&paths).map_err(|error| error.to_string())?;
            let keys = files.iter().map(|&(_, key)| key).collect();
            *mounted = Some((set.to_owned(), Vfs::mount(storage, keys)?));
            process_time_us() - t0
        } else {
            0
        };
        let Some((_, vfs)) = mounted.as_ref() else {
            return Err("no archives mounted".to_owned());
        };
        let scene = Scene {
            picture,
            level,
            bgm,
            chunk: DEFAULT_CHUNK,
        };
        let report = run_scene(vfs, &scene, &process_time_us)?;
        Ok(format!(
            "{},\"chunk\":{DEFAULT_CHUNK},\"mount_ms\":{},\"files_indexed\":{}",
            report.json_fields(),
            ms(mount_us),
            vfs.index().len()
        ))
    }

    fn movie(renderer: &mut Option<Renderer>, file: &str, seconds: u64) -> Result<String, String> {
        let gxm = |error: platform_vita::Error| error.to_string();
        let full = path(file);
        let bytes = std::fs::metadata(&full)
            .map_err(|error| format!("stat: {error}"))?
            .len();
        if renderer.is_none() {
            *renderer = Some(Renderer::new().map_err(gxm)?);
        }
        let Some(renderer) = renderer.as_mut() else {
            return Err("no renderer".to_owned());
        };
        let programs = renderer.programs(VERTEX_GXP, FRAGMENT_GXP).map_err(gxm)?;
        let t0 = process_time_us();
        let storage = Archives::open(&[full]).map_err(gxm)?;
        let mut movie = Movie::open(storage, 0, 0, bytes).map_err(gxm)?;
        let opened = process_time_us();
        let end = opened + seconds * 1_000_000;
        let mut playback = Playback::default();
        let mut shown = None;
        let mut ended = "time";
        let mut error = None;
        while process_time_us() < end {
            let t1 = process_time_us();
            let frame = movie.take_video();
            let t2 = process_time_us();
            match frame {
                Some(frame) if playback.shown(t2, frame.timestamp_ms) => {
                    playback.take_us.push(t2 - t1);
                    playback.size = [frame.width, frame.height];
                    let pointed = renderer.movie_texture(shown.map(|(_, texture)| texture), &frame);
                    let quad = match shown {
                        Some((quad, _)) => Ok(quad),
                        None => renderer.quad(&letterbox(
                            [frame.width, frame.height],
                            [frame.padded_width(), frame.padded_height()],
                        )),
                    };
                    match quad.and_then(|quad| pointed.map(|texture| (quad, texture))) {
                        Ok(drawn) => shown = Some(drawn),
                        Err(failed) => {
                            error = Some(failed.to_string());
                            break;
                        }
                    }
                }
                None if !movie.is_active() => {
                    ended = "inactive";
                    break;
                }
                _ => {}
            }
            let Some(draw) = shown else {
                wait_vblank();
                continue;
            };
            let t3 = process_time_us();
            if let Err(failed) = renderer.frame(programs, &[draw]) {
                error = Some(failed.to_string());
                break;
            }
            playback.draw_us.push(process_time_us() - t3);
        }
        // The decoder takes its frames back on close, so the GPU must be done with them first.
        let _ = renderer.finish();
        let audio = movie.audio();
        let read_errors = movie.read_errors();
        let alloc_failures = movie.frame_alloc_failures();
        let t4 = process_time_us();
        drop(movie);
        let closed = process_time_us();
        let first_frame = playback
            .first_shown_us()
            .map_or_else(|| "null".to_owned(), |first| ms(first - t0));
        let audio_format = audio.first.map_or_else(
            || "null".to_owned(),
            |format| {
                format!(
                    "{{\"channels\":{},\"rate\":{},\"size\":{}}}",
                    format.channels, format.rate, format.size
                )
            },
        );
        let optional =
            |text: Option<String>| text.map_or_else(|| "null".to_owned(), |text| quote(&text));
        Ok(format!(
            "\"kind\":\"movie\",\"bytes\":{bytes},\"seconds\":{seconds},\"open_ms\":{},\"first_frame_ms\":{first_frame},{},\"ended\":\"{ended}\",\"audio_frames\":{},\"audio_format\":{audio_format},\"audio_error\":{},\"read_errors\":{read_errors},\"frame_alloc_failures\":{alloc_failures},\"close_ms\":{},\"play_error\":{}",
            ms(opened - t0),
            playback.json_fields(),
            audio.frames,
            optional(audio.error),
            ms(closed - t4),
            optional(error),
        ))
    }

    fn path(file: &str) -> String {
        if file.contains(':') {
            file.to_owned()
        } else {
            format!("{DIR}/{file}")
        }
    }

    fn number<T: TryFrom<i64>>(field: &str) -> Result<T, String> {
        let parsed = field
            .strip_prefix("0x")
            .map_or_else(|| field.parse::<i64>(), |hex| i64::from_str_radix(hex, 16));
        parsed
            .ok()
            .and_then(|value| T::try_from(value).ok())
            .ok_or_else(|| format!("bad number {field}"))
    }

    /// Bytes per microsecond is MB/s; printed with three decimals, as a JSON number.
    fn mb_per_s(bytes: u64, us: u64) -> String {
        let milli = u128::from(bytes) * 1000 / u128::from(us.max(1));
        format!("{}.{:03}", milli / 1000, milli % 1000)
    }

    fn quote(text: &str) -> String {
        let mut out = String::from("\"");
        for character in text.chars() {
            match character {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                control if control.is_control() => {
                    let _ = write!(out, "\\u{:04x}", u32::from(control));
                }
                other => out.push(other),
            }
        }
        out.push('"');
        out
    }
}

#[cfg(target_os = "vita")]
fn main() {
    vita::main();
}

#[cfg(not(target_os = "vita"))]
fn main() {
    eprintln!("art-bench runs on the Vita only");
}
