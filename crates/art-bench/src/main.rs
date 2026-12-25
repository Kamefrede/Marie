//! Art benchmark: times reads, thread creation and texture draws on the Vita, as `ux0:data/marie-bench/plan.txt`
//! lists them, and writes one JSON object per measurement to `out/results.jsonl`, then `out/done.txt`; frames go to
//! `out/` too, so a session script can archive and pull the outputs without touching the inputs. The file is rewritten
//! before and after each step, so when a step kills the process its last line is that step marked `"running":true`.
//!
//! Plan lines, fields separated by spaces; blank lines and lines starting with `#` are skipped:
//!
//! - `read FILE CHUNK_BYTES TOTAL_BYTES`: positioned reads of `CHUNK_BYTES` from offset 0 on, until `TOTAL_BYTES` or
//!   the end of `FILE`.
//! - `draw-probe`: draws 72 copies of a small white quad as one frame under each of a fixed list of draw-state
//!   variants (`probe_variants`), each changing one thing from the renderer's own setup, and reports each
//!   variant's outcome, `ok` or the failing call and its code. A failing variant does not stop the next one.
//! - `thread AFFINITY_MASK PRIORITY`: creates, runs and deletes one thread; both numbers take a `0x` prefix.
//! - `draw FILE WIDTH HEIGHT FRAMES`: uploads FILE, raw RGBA, as a texture and draws it on a full-screen quad
//!   `FRAMES` times, then saves the last frame as `frame-STEP.ppm`, STEP being the plan step's index;
//!   `desktop compare-rgba` checks it against the 960x544 image that draw should show.
//! - `scene ARCHIVE_SET PICTURE LEVEL DECODER [BGM]`: mounts the set's archives from `ux0:data/marie-bench/` (once
//!   per set), then runs a scene change through `res` in 64 KiB chunks: the BGM streaming first when given, then
//!   every tile file of the DZI `PICTURE` at `LEVEL` as one urgent batch. The I/O thread runs on core 1 at priority
//!   140; decode workers on cores 1 and 2 at priority 160 decode each file into its texture's memory. Then every
//!   tile is drawn once at 1:1 over black, from the frame's top-left, and the frame is saved as `frame-STEP.ppm`.
//!   `DECODER` is `rust-webp`, `rust-webp-scratch` (decodes into cached memory, then copies) or `c-webp` for the
//!   archive's tiles, or, for `tools bench-prep` files under
//!   `pictures/`, `raw` (`.rgba`), `hw-jpeg-q90` or `hw-jpeg-q95` (`.q90.jpg`, `.q95.jpg` through sceJpeg, one
//!   worker: the library is one unit) or `gpu-bc` (`.bc`: BC1 or BC3 blocks copied as they are, the GPU samples them).
//!   Sets are named in `art_bench::scene::archive_set`.
//! - `audio FILE DECODER`: decodes a whole file, `symphonia` for an archive path in the mounted set, or
//!   `sceaudiodec-aac` / `sceaudiodec-mp3` for a `tools bench-prep` file, and reports the speed as x realtime. Both
//!   decode frame by frame and count the samples without keeping them, as streamed music would.
//! - `film VARIANT FILE SECONDS`: plays the MP4 `FILE` at 30 frames a second by the product's take rule
//!   ([`scene::take_movie_frames`]) and writes `film-STEP-VARIANT.csv`, a row a frame from the resume. `VARIANT` says who
//!   holds the BGM port, where the film's sound goes and when frames are taken (`art_bench::film::Variant`).
//! - `movie FILE SECONDS`: plays the H.264 MP4 `FILE` through `SceAvPlayer` for up to `SECONDS`, reading it through
//!   file-replacement callbacks, and draws each decoded frame letterboxed through a `YVU420P2_CSC1` texture pointed
//!   at the decoder frame. Reports frames shown, late and skipped, the p50/p99 of taking a frame, of submitting its
//!   draw and of the interval between frames, and the audio frames that arrived.
//!
//! - `glyphs FONT TRACE DIR`: loads every glyph the PC recorder trace `TRACE` captured from the font file `FONT`,
//!   renders it, and compares it with the PC's PGM in `DIR` (`art_bench::glyphs`). Reports the glyph count, box,
//!   advance and coverage mismatches, and the time to load and render them all.
//!
//! - `jpeg-probe FILE`: calls `sceJpegGetOutputInfo` on the JPEG `FILE` with the input in each memory type
//!   (`platform_vita::ProbeMemory`) at offsets 256 and 4096 into its block, and the output-info struct on the stack
//!   or in its own physically contiguous block; where that passes, decodes to YCbCr too. Logs and reports every
//!   placement's return codes.
//!
//! - `shacccg MODULE SOURCE STAGE OUTPUT [precise]`: loads Sony's runtime Cg compiler from the `.suprx` `MODULE`,
//!   compiles the Cg file `SOURCE` (entry `main`) for `STAGE`, `vertex` or `fragment`, with fast math and fast
//!   precision off when `precise` is given, writes the GXP to `out/OUTPUT`, and unloads the compiler. Reports the program size and the load and compile times. `tools/build-shaders-vita3k.sh`
//!   runs these steps in `Vita3K` for the shaders open-shacccg cannot compile.
//!
//! - `shade FRAME...`: draws `art_bench::shade`'s shade over made-up pictures, frames 0 to the last `FRAME`, and
//!   writes each `FRAME` as `out/shade-FRAME.ppm`, with the submit times.
//! - `replay DIR FRAME...`: builds build step 3's scene change (`art_bench::replay`) from the archive files under
//!   `DIR`, by archive path, as `tools replay` writes them, draws frames 0 to the last `FRAME` through the
//!   `gfx::Renderer` draw list, and saves each listed frame as `frame-FRAME.ppm` for `tools frame-compare`.
//!
//! - `pack SET CHUNK_BYTES BGM FILE...`: a picture change from Vita picture packs (`tools vita-install`): reads every
//!   pack `FILE` through `res` as one urgent batch, each in one pass of `CHUNK_BYTES` reads, LZ4-inflating each tile
//!   through a cached tile buffer into texture memory as its block arrives (`art_bench::pack`). `BGM` is `-`, or an archive path in the set `SET`,
//!   mounted as for `scene`, streamed from before the packs are queued. Reports when each pack is read and ready to
//!   draw; the first pack's tiles are drawn at 1:1 over black and saved as `frame-STEP.ppm`.
//! - `inflate VARIANT SET CHUNK_BYTES BGM FILE...`: the `pack` step with the tiles inflated as `VARIANT` says
//!   (`art_bench::pack::Inflate`): `tile` (as `pack`), `direct` (in place, the old product path), `staged`, `cached`, `direct-N` or `staged-N` (N workers).
//!
//! - `mips VARIANT LAYERS FRAMES [FORMAT]`: the PC's picture softening at minification under each design (row 74): a
//!   generated 1600x1200 picture in 256-texel BC1 tiles (`art_bench::mips`) drawn `LAYERS` deep, alpha-blended, at
//!   960/1600 for `FRAMES` frames from an idle GPU each. `VARIANT` is `bilinear` (today), `trilinear` (design B,
//!   the stored box level), `taps` (design C, five taps in the shader) or `levels` (B over a red level 0 and a
//!   green level 1). `FORMAT` is the tiles' texels, `bc1` (when absent), `bc3` or `rgba8` (swizzled; row 100's exact
//!   texels): the colours are the same in each, so the frames must be too. Reports the p50 and p99 of recording a
//!   frame and of then waiting for the GPU to finish it, and saves the last frame as `frame-STEP.ppm`.
//! - `frame FILE VARIANT FORMAT FRAMES`: the same tiles drawn as a real frame's picture quads, taken in turn, from
//!   `FILE` (`art_bench::mips::parse_quads`: a frame of marie's draw list, its draw count, coverage and scales).
//!
//! - `crossfade CHARACTERS fading|still FRAMES`: a generated full scene (`art_bench::fade`), a background and 1 to 3
//!   characters, each halfway through a picture crossfade (one capture pass per character) or drawn still, submitted
//!   as a draw list `FRAMES` times from an idle GPU. Reports the p50 of recording the draws and the p50 and p99 of the
//!   GPU's frame, from the first draw call to the GPU finishing, and saves the last frame as `frame-STEP.ppm`.
//! - `picture plain|inv|col FRAMES`: the same for the background alone, full screen, drawn plain or through the
//!   `inv` or `col` picture filter.
//!
//! A `FILE` without a device prefix is relative to `ux0:data/marie-bench/`.

#[cfg(target_os = "vita")]
mod vita {
    use std::fmt::Write as _;
    use std::fs::File;

    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicBool, Ordering};

    use art_bench::film::{Hold, Out, Variant};
    use art_bench::movie::{Playback, letterbox};
    use art_bench::pack::Inflate;
    use art_bench::scene::{
        Platform, Role, Scene, TILE, TILE_BYTES, Texels, TileStore, archive_set, ms, percentile,
        run as run_scene, run_observed,
    };
    use art_bench::{bc1, exact, fade, grain, mips};
    use format::libp::Entry;
    use format::pack::BlockFormat;
    use platform_vita::{
        Archives, AudioCodec, AudioDecoder, AudioOut, DrawProbe, Filter, Mjpeg, Movie, ProbeMemory,
        ProgramsId, QuadId, Renderer, SceIo, ShaderCompiler, SoundRoute, Stage, TexelFormat,
        TextureId, TextureMemory, VideoFrame, decode_webp_into, exit_process, log,
        place_current_thread, probe_jpeg, probe_thread, process_time_us, vcount, wait_vblank,
    };
    use res::pack::Plain;
    use res::{DEFAULT_CHUNK, Source, Storage, Vfs};
    use scene::Content;

    const DIR: &str = "ux0:data/marie-bench";
    /// Everything the app writes; `tools/hw-session.sh` archives and pulls only this folder, so inputs stay put.
    const OUT: &str = "ux0:data/marie-bench/out";
    const VERTEX_GXP: &[u8] = include_bytes!("../../vita-app/shaders/open-shacccg/quad_v.gxp");
    const FRAGMENT_GXP: &[u8] = include_bytes!("../../vita-app/shaders/open-shacccg/quad_f.gxp");
    const MIPS_VERTEX_GXP: &[u8] = include_bytes!("../../vita-app/shaders/shacccg/mips_v.gxp");
    const MIPS_GXP: &[u8] = include_bytes!("../../vita-app/shaders/shacccg/mips_f.gxp");
    const MIPS_TAPS_GXP: &[u8] = include_bytes!("../../vita-app/shaders/shacccg/mips_taps_f.gxp");
    /// Texture memory for this many tile files per scene step; a 1600x2400 event picture has 70 at level 0.
    const MAX_TILE_FILES: usize = 80;
    /// How long the exact step draws beside its job before it fails rather than hang.
    const BESIDE_CAP_US: u64 = 30_000_000;
    /// Bench-prep files take archive numbers from here up, after the mounted archives.
    const BENCH_ARCHIVE: u8 = 128;
    const CORE_0: i32 = 0x10000;
    const CORE_1: i32 = 0x20000;
    const CORE_2: i32 = 0x40000;
    const IO_PRIORITY: i32 = 140;
    const DECODER_PRIORITY: i32 = 160;
    /// Above the decoders and I/O: the lane must answer the port every grain.
    const AUDIO_PRIORITY: i32 = 64;
    const MAX_JPEG_BYTES: usize = 256 * 1024;

    pub fn main() {
        if let Err(error) = std::fs::create_dir_all(OUT) {
            log(&format!("art-bench: creating {OUT} failed: {error}"));
        }
        let lines = match run() {
            Ok(lines) => lines,
            Err(error) => format!("{{\"kind\":\"fatal\",\"error\":{}}}\n", quote(&error)),
        };
        let written = std::fs::write(format!("{OUT}/results.jsonl"), &lines)
            .and_then(|()| std::fs::write(format!("{OUT}/done.txt"), "done\n"));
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
            let measured = step(&fields, index, &mut renderer, &mut mounted);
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

    /// Runs one plan line's step, split into `fields`; `index` names its frame files.
    fn step(
        fields: &[&str],
        index: usize,
        renderer: &mut Option<(Renderer, ProgramsId)>,
        mounted: &mut Option<(String, Vfs<Archives>)>,
    ) -> Result<String, String> {
        match fields {
            ["read", file, chunk, total] => read(file, number(chunk)?, number(total)?),
            ["draw-probe"] => draw_probe(renderer),
            ["thread", mask, priority] => Ok(thread(number(mask)?, number(priority)?)),
            ["draw", file, width, height, frames] => draw(
                renderer,
                &format!("frame-{index}.ppm"),
                file,
                number(width)?,
                number(height)?,
                number(frames)?,
            ),
            ["scene", set, picture, level, decoder, bgm @ ..] if bgm.len() <= 1 => scene_step(
                renderer,
                mounted,
                &format!("frame-{index}.ppm"),
                set,
                picture,
                number(level)?,
                decoder,
                bgm.first().copied(),
            ),
            ["pack", set, chunk, bgm, files @ ..] if !files.is_empty() => pack_step(
                renderer,
                mounted,
                &format!("frame-{index}.ppm"),
                (set, number(chunk)?, bgm),
                Inflate::Tile,
                files,
            ),
            ["inflate", variant, set, chunk, bgm, files @ ..] if !files.is_empty() => pack_step(
                renderer,
                mounted,
                &format!("frame-{index}.ppm"),
                (set, number(chunk)?, bgm),
                Inflate::parse(variant)?,
                files,
            ),
            ["mips", variant, layers, frames, format @ ..] if format.len() <= 1 => mips_step(
                renderer,
                &format!("frame-{index}.ppm"),
                mips::Variant::parse(variant)?,
                format
                    .first()
                    .map_or(Ok(mips::Format::Bc1), |name| mips::Format::parse(name))?,
                Draws::Layers(number(layers)?),
                number(frames)?,
            ),
            ["frame", file, variant, format, frames] => mips_step(
                renderer,
                &format!("frame-{index}.ppm"),
                mips::Variant::parse(variant)?,
                mips::Format::parse(format)?,
                Draws::Quads(mips::parse_quads(
                    &std::fs::read_to_string(path(file))
                        .map_err(|error| format!("{file}: {error}"))?,
                )?),
                number(frames)?,
            ),
            ["exact", ..] => exact_step(renderer, mounted, &fields[1..]),
            ["crossfade", characters, fading, frames] => match *fading {
                "fading" | "still" => fade_step(
                    renderer,
                    &format!("frame-{index}.ppm"),
                    |renderer| fade::characters(renderer, number(characters)?, *fading == "fading"),
                    number(frames)?,
                ),
                _ => Err("crossfade's third field is fading or still".to_owned()),
            },
            ["picture", variant, frames] => fade_step(
                renderer,
                &format!("frame-{index}.ppm"),
                |renderer| fade::background(renderer, fade::Variant::parse(variant)?),
                number(frames)?,
            ),
            ["bc1", frames] => bc1_step(renderer, &format!("frame-{index}.ppm"), number(frames)?),
            ["movie", file, seconds] => movie(renderer, file, number(seconds)?),
            ["film", variant, file, seconds] => {
                film_step(renderer, index, variant, file, number(seconds)?)
            }
            ["audio", file, decoder] => audio(mounted.as_ref(), file, decoder),
            ["grain", set, file, load, grains] => grain_step(
                mounted,
                set,
                file,
                grain::Load::parse(load)?,
                number(grains)?,
            ),
            ["glyphs", font, trace, dir] => glyphs(font, trace, dir),
            ["jpeg-probe", file] => jpeg_probe(file),
            ["replay", dir, frames @ ..] if !frames.is_empty() => replay(renderer, dir, frames),
            ["shade", frames @ ..] if !frames.is_empty() => shade(renderer, frames),
            ["shacccg", module, source, stage, output] => {
                shacccg(module, source, stage, output, false)
            }
            ["shacccg", module, source, stage, output, "precise"] => {
                shacccg(module, source, stage, output, true)
            }
            _ => Err("unknown plan line".to_owned()),
        }
    }

    /// Writes the results so far, so the steps before a crash survive it.
    fn save(results: &str) {
        if let Err(error) = std::fs::write(format!("{OUT}/results.jsonl"), results) {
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
            res::file::read_exact_at(&handle, &mut buffer[..len], offset)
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

    fn replay(
        renderer: &mut Option<(Renderer, ProgramsId)>,
        dir: &str,
        frames: &[&str],
    ) -> Result<String, String> {
        let frames = frames
            .iter()
            .map(|frame| number(frame))
            .collect::<Result<Vec<u32>, String>>()?;
        let last_frame = frames.iter().copied().max().unwrap_or(0);
        let gxm = |error: platform_vita::Error| error.to_string();
        let read = |file: &str| {
            std::fs::read(format!("{}/{file}", path(dir)))
                .map_err(|error| format!("{file}: {error}"))
        };
        let (renderer, _) = gpu(renderer).map_err(gxm)?;
        let t0 = process_time_us();
        let scene = art_bench::replay::scene(renderer, &read)?;
        let t1 = process_time_us();
        let mut submit_us = Vec::new();
        for frame in 0..=last_frame {
            let list = scene.frame(art_bench::replay::frame_time(frame));
            let t2 = process_time_us();
            gfx::Renderer::submit(renderer, &list).map_err(gxm)?;
            submit_us.push(process_time_us() - t2);
            if frames.contains(&frame) {
                let rgba = gfx::Renderer::read_frame(renderer).map_err(gxm)?;
                write_ppm(&format!("frame-{frame}.ppm"), &rgba)?;
            }
        }
        submit_us.sort_unstable();
        Ok(format!(
            "\"kind\":\"replay\",\"frames\":{},\"setup_ms\":{},\"submit_p50_ms\":{},\"submit_max_ms\":{}",
            last_frame + 1,
            ms(t1 - t0),
            ms(percentile(&submit_us, 50)),
            ms(submit_us.last().copied().unwrap_or(0)),
        ))
    }

    fn shade(
        renderer: &mut Option<(Renderer, ProgramsId)>,
        frames: &[&str],
    ) -> Result<String, String> {
        let frames = frames
            .iter()
            .map(|frame| number(frame))
            .collect::<Result<Vec<u32>, String>>()?;
        let last_frame = frames.iter().copied().max().unwrap_or(0);
        let gxm = |error: platform_vita::Error| error.to_string();
        let (renderer, _) = gpu(renderer).map_err(gxm)?;
        let scene = art_bench::shade::scene(renderer).map_err(gxm)?;
        let mut submit_us = Vec::new();
        for frame in 0..=last_frame {
            let list = scene.frame(art_bench::shade::frame_time(frame));
            let t0 = process_time_us();
            gfx::Renderer::submit(renderer, &list).map_err(gxm)?;
            submit_us.push(process_time_us() - t0);
            if frames.contains(&frame) {
                let rgba = gfx::Renderer::read_frame(renderer).map_err(gxm)?;
                write_ppm(&format!("shade-{frame}.ppm"), &rgba)?;
            }
        }
        submit_us.sort_unstable();
        Ok(format!(
            "\"kind\":\"shade\",\"frames\":{},\"submit_p50_ms\":{},\"submit_max_ms\":{}",
            last_frame + 1,
            ms(percentile(&submit_us, 50)),
            ms(submit_us.last().copied().unwrap_or(0)),
        ))
    }

    /// What `mips_step` draws with its tiles.
    enum Draws {
        /// The whole picture this many times, one layer over another.
        Layers(usize),
        /// A real frame's picture quads, the tiles taken in turn.
        Quads(Vec<[[f32; 4]; 4]>),
    }

    fn mips_step(
        renderer: &mut Option<(Renderer, ProgramsId)>,
        frame_ppm: &str,
        variant: mips::Variant,
        format: mips::Format,
        draws: Draws,
        frames: u32,
    ) -> Result<String, String> {
        let gxm = |error: platform_vita::Error| error.to_string();
        let (renderer, _) = gpu(renderer).map_err(gxm)?;
        let fragment = if variant == mips::Variant::Taps {
            MIPS_TAPS_GXP
        } else {
            MIPS_GXP
        };
        let programs = renderer.programs(MIPS_VERTEX_GXP, fragment).map_err(gxm)?;
        let mut memory = TextureMemory::new(mips::TILES * format.tile_bytes()).map_err(gxm)?;
        let tiles = mips::build(variant, format, memory.bytes())?;
        let texels = match format {
            mips::Format::Bc1 => TexelFormat::Bc1,
            mips::Format::Bc3 => TexelFormat::Bc3,
            mips::Format::Rgba8 => TexelFormat::A8B8G8R8Swizzled,
        };
        let layouts: Vec<(usize, u32, u32, TexelFormat)> = tiles
            .iter()
            .map(|tile| (tile.offset, mips::TILE, mips::TILE, texels))
            .collect();
        let textures = renderer.textures_in(memory, &layouts).map_err(gxm)?;
        for &texture in &textures {
            renderer
                .sample(texture, Filter::Linear, variant.levels())
                .map_err(gxm)?;
        }
        let (layers, draws) = match draws {
            Draws::Layers(layers) => {
                let mut layer = Vec::with_capacity(tiles.len());
                for (tile, &texture) in tiles.iter().zip(&textures) {
                    layer.push((renderer.quad(&tile.vertices).map_err(gxm)?, texture));
                }
                (layers, layer.repeat(layers))
            }
            Draws::Quads(quads) => {
                let mut draws = Vec::with_capacity(quads.len());
                for (quad, &texture) in quads.iter().zip(textures.iter().cycle()) {
                    draws.push((renderer.quad(quad).map_err(gxm)?, texture));
                }
                (0, draws)
            }
        };
        let mut record_us = Vec::new();
        let mut gpu_us = Vec::new();
        for _ in 0..frames {
            let (record, gpu) = renderer.timed_frame(programs, &draws).map_err(gxm)?;
            record_us.push(record);
            gpu_us.push(gpu);
        }
        let frame = renderer.finish();
        renderer.release();
        write_ppm(frame_ppm, &frame)?;
        record_us.sort_unstable();
        gpu_us.sort_unstable();
        Ok(format!(
            "\"kind\":\"mips\",\"format\":\"{format:?}\",\"layers\":{layers},\"quads\":{},\"frames\":{frames},\"record_p50_ms\":{},\"gpu_p50_ms\":{},\"gpu_p99_ms\":{},\"frame\":\"{frame_ppm}\"",
            draws.len(),
            ms(percentile(&record_us, 50)),
            ms(percentile(&gpu_us, 50)),
            ms(percentile(&gpu_us, 99)),
        ))
    }

    /// Builds a [`fade`] scene and submits its frame `frames` times from an idle GPU, then frees its textures. Reports
    /// the p50 and p99 of the submit's draw recording and of the GPU's whole frame: from the first draw call to the
    /// GPU finishing, as `mips` times it.
    fn fade_step(
        renderer: &mut Option<(Renderer, ProgramsId)>,
        frame_ppm: &str,
        build: impl FnOnce(&mut Renderer) -> Result<scene::Scene, String>,
        frames: u32,
    ) -> Result<String, String> {
        let gxm = |error: platform_vita::Error| error.to_string();
        let (renderer, _) = gpu(renderer).map_err(gxm)?;
        let scene = build(renderer)?;
        let list = scene.frame(0);
        let mut record_us = Vec::new();
        let mut gpu_us = Vec::new();
        for _ in 0..frames {
            gfx::Renderer::submit(renderer, &list).map_err(gxm)?;
            let after = renderer.wait_gpu_us();
            record_us.push(renderer.submits.draw);
            gpu_us.push(renderer.submits.draw + after);
        }
        let frame = gfx::Renderer::read_frame(renderer).map_err(gxm)?;
        let mut textures = vec![scene.white];
        for layer in &scene.layers {
            let pictures = match &layer.content {
                Content::Crossfade(crossfade) => [&crossfade.old[..], &crossfade.new[..]].concat(),
                _ => vec![layer.clone()],
            };
            for picture in &pictures {
                if let Content::Picture(tiles) = &picture.content {
                    textures.extend(tiles.iter().map(|tile| tile.texture));
                }
            }
        }
        for texture in textures {
            renderer.free(texture).map_err(gxm)?;
        }
        write_ppm(frame_ppm, &frame)?;
        record_us.sort_unstable();
        gpu_us.sort_unstable();
        Ok(format!(
            "\"kind\":\"fade\",\"passes\":{},\"quads\":{},\"frames\":{frames},\"record_p50_ms\":{},\"gpu_p50_ms\":{},\"gpu_p99_ms\":{},\"frame\":\"{frame_ppm}\"",
            list.passes.len(),
            list.passes
                .iter()
                .map(|pass| pass.quads.len())
                .sum::<usize>(),
            ms(percentile(&record_us, 50)),
            ms(percentile(&gpu_us, 50)),
            ms(percentile(&gpu_us, 99)),
        ))
    }

    /// Draws [`bc1`]'s texture 1:1 with point sampling for `frames` frames and writes the last as `frame_ppm`, whose
    /// top-left 256x256 pixels are the GPU's decode of every texel.
    fn bc1_step(
        renderer: &mut Option<(Renderer, ProgramsId)>,
        frame_ppm: &str,
        frames: u32,
    ) -> Result<String, String> {
        let gxm = |error: platform_vita::Error| error.to_string();
        let (renderer, _) = gpu(renderer).map_err(gxm)?;
        let programs = renderer.programs(MIPS_VERTEX_GXP, MIPS_GXP).map_err(gxm)?;
        let mut memory = TextureMemory::new(bc1::BYTES).map_err(gxm)?;
        bc1::build(memory.bytes())?;
        let textures = renderer
            .textures_in(memory, &[(0, bc1::SIDE, bc1::SIDE, TexelFormat::Bc1)])
            .map_err(gxm)?;
        let texture = textures[0];
        renderer.sample(texture, Filter::Point, 1).map_err(gxm)?;
        let draws = [(renderer.quad(&bc1::quad()).map_err(gxm)?, texture)];
        for _ in 0..frames {
            renderer.timed_frame(programs, &draws).map_err(gxm)?;
        }
        let frame = renderer.finish();
        renderer.release();
        write_ppm(frame_ppm, &frame)?;
        Ok(format!(
            "\"kind\":\"bc1\",\"frames\":{frames},\"frame\":\"{frame_ppm}\""
        ))
    }

    fn shacccg(
        module: &str,
        source: &str,
        stage: &str,
        output: &str,
        precise: bool,
    ) -> Result<String, String> {
        let stage = match stage {
            "vertex" => Stage::Vertex,
            "fragment" => Stage::Fragment,
            _ => return Err(format!("unknown stage {stage}")),
        };
        let text = std::fs::read_to_string(path(source))
            .map_err(|error| format!("read source: {error}"))?;
        let module = std::ffi::CString::new(path(module)).map_err(|_| "module path holds a NUL")?;
        let t0 = process_time_us();
        let compiler = ShaderCompiler::load(&module).map_err(|error| error.to_string())?;
        let t1 = process_time_us();
        let result = compiler.compile(&text, stage, precise);
        let t2 = process_time_us();
        let version = compiler.version();
        compiler.unload().map_err(|error| error.to_string())?;
        let program = result.map_err(|error| error.to_string())?;
        std::fs::write(format!("{OUT}/{output}"), &program)
            .map_err(|error| format!("write: {error}"))?;
        Ok(format!(
            "\"kind\":\"shacccg\",\"version\":{},\"precise\":{precise},\"bytes\":{},\"load_ms\":{},\"compile_ms\":{}",
            quote(&version),
            program.len(),
            ms(t1 - t0),
            ms(t2 - t1),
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
        renderer: &mut Option<(Renderer, ProgramsId)>,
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
        let (renderer, programs) = gpu(renderer).map_err(gxm)?;
        let t2 = process_time_us();
        let texture = renderer.texture(width, height, &rgba).map_err(gxm)?;
        let quad = renderer.quad(&scene::probe::full_frame()).map_err(gxm)?;
        let t3 = process_time_us();
        for _ in 0..frames {
            renderer.frame(*programs, &[(quad, texture)]).map_err(gxm)?;
        }
        let frame = renderer.finish();
        let t4 = process_time_us();
        renderer.release();
        write_ppm(frame_ppm, &frame)?;
        Ok(format!(
            "\"kind\":\"draw\",\"width\":{width},\"height\":{height},\"frames\":{frames},\"read_ms\":{},\"init_ms\":{},\"upload_ms\":{},\"draw_ms\":{},\"frame\":\"{frame_ppm}\"",
            ms(t1 - t0),
            ms(t2 - t1),
            ms(t3 - t2),
            ms(t4 - t3),
        ))
    }

    /// The renderer's own draw state, then one change to it per variant, then libvita2d's whole setup as a control.
    const fn probe_variants() -> [(&'static str, DrawProbe); 7] {
        let own = DrawProbe {
            mip_count: 0,
            depth_stencil: true,
            shared_vertices: true,
            filter: Filter::Point,
            vita2d_texture: false,
        };
        [
            ("own", own),
            (
                "mip-count-1",
                DrawProbe {
                    mip_count: 1,
                    ..own
                },
            ),
            (
                "no-depth-stencil",
                DrawProbe {
                    depth_stencil: false,
                    ..own
                },
            ),
            (
                "block-per-quad",
                DrawProbe {
                    shared_vertices: false,
                    ..own
                },
            ),
            (
                "linear-filter",
                DrawProbe {
                    filter: Filter::Linear,
                    ..own
                },
            ),
            (
                "before-audit",
                DrawProbe {
                    depth_stencil: false,
                    shared_vertices: false,
                    ..own
                },
            ),
            (
                "vita2d",
                DrawProbe {
                    vita2d_texture: true,
                    ..own
                },
            ),
        ]
    }

    fn draw_probe(renderer: &mut Option<(Renderer, ProgramsId)>) -> Result<String, String> {
        let (renderer, programs) = gpu(renderer).map_err(|error| error.to_string())?;
        let outcomes: Vec<String> = probe_variants()
            .iter()
            .map(|(name, probe)| {
                let outcome = match renderer.draw_probe(*programs, probe) {
                    Ok(()) => "ok".to_owned(),
                    Err(error) => error.to_string(),
                };
                log(&format!("art-bench: draw-probe {name}: {outcome}"));
                format!("{}:{}", quote(name), quote(&outcome))
            })
            .collect();
        Ok(format!(
            "\"kind\":\"draw-probe\",\"variants\":{{{}}}",
            outcomes.join(",")
        ))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one plan line's fields plus the state steps share"
    )]
    fn scene_step(
        renderer: &mut Option<(Renderer, ProgramsId)>,
        mounted: &mut Option<(String, Vfs<Archives>)>,
        frame_ppm: &str,
        set: &str,
        picture: &str,
        level: usize,
        decoder: &str,
        bgm: Option<&str>,
    ) -> Result<String, String> {
        let gxm = |error: platform_vita::Error| error.to_string();
        let mount_us = mount(mounted, set)?;
        let Some((_, vfs)) = mounted.as_ref() else {
            return Err("no archives mounted".to_owned());
        };
        let (renderer, programs) = gpu(renderer).map_err(gxm)?;
        let mut memory = TextureMemory::new(MAX_TILE_FILES * TILE_BYTES).map_err(gxm)?;
        let scene = Scene {
            picture,
            level,
            bgm,
            chunk: DEFAULT_CHUNK,
            decoders: if decoder.starts_with("hw-jpeg") { 1 } else { 2 },
        };
        let report = match decoder {
            "rust-webp" => run_scene(vfs, &scene, &platform(&|| Ok(rust_webp)), memory.bytes()),
            "rust-webp-scratch" => {
                let scratch = || {
                    let mut cached = vec![0; TILE_BYTES];
                    Ok(move |file: &[u8], texels: &mut [u8]| {
                        rust_webp_scratch(&mut cached, file, texels)
                    })
                };
                run_scene(vfs, &scene, &platform(&scratch), memory.bytes())
            }
            "c-webp" => run_scene(vfs, &scene, &platform(&|| Ok(c_webp)), memory.bytes()),
            "raw" => {
                let store = BenchStore::new(vfs, "rgba");
                run_scene(&store, &scene, &platform(&|| Ok(raw)), memory.bytes())
            }
            "gpu-bc" => {
                let store = BenchStore::new(vfs, "bc");
                run_scene(&store, &scene, &platform(&|| Ok(gpu_bc)), memory.bytes())
            }
            "hw-jpeg-q90" | "hw-jpeg-q95" => {
                let store = BenchStore::new(
                    vfs,
                    if decoder.ends_with("90") {
                        "q90.jpg"
                    } else {
                        "q95.jpg"
                    },
                );
                let jpeg = || {
                    let mut mjpeg = Mjpeg::new(MAX_JPEG_BYTES, TILE, TILE)
                        .map_err(|error| error.to_string())?;
                    Ok(move |file: &[u8], texels: &mut [u8]| hw_jpeg(&mut mjpeg, file, texels))
                };
                run_scene(&store, &scene, &platform(&jpeg), memory.bytes())
            }
            _ => return Err(format!("unknown decoder {decoder}")),
        }?;

        let draw_started = process_time_us();
        let layouts: Vec<(usize, u32, u32, TexelFormat)> = report
            .decoded
            .iter()
            .map(|file| {
                let format = match file.texels {
                    Texels::Rgba8 => TexelFormat::A8B8G8R8,
                    Texels::Bc1 => TexelFormat::Bc1,
                    Texels::Bc3 => TexelFormat::Bc3,
                };
                (file.offset, file.width, file.height, format)
            })
            .collect();
        let drawn = draw_tiles(
            renderer,
            *programs,
            memory,
            &layouts,
            &report.cells,
            report.cols,
        );
        let drawn_at = process_time_us();
        renderer.release();
        let frame = drawn.map_err(gxm)?;
        write_ppm(frame_ppm, &frame)?;
        Ok(format!(
            "{},\"decoder\":\"{decoder}\",\"chunk\":{DEFAULT_CHUNK},\"draw_ms\":{},\"drawn_ms\":{},\"mount_ms\":{},\"files_indexed\":{},\"frame\":\"{frame_ppm}\"",
            report.json_fields(),
            ms(drawn_at - draw_started),
            ms(drawn_at - report.tiles_queued_at),
            ms(mount_us),
            vfs.index().len()
        ))
    }

    fn pack_step(
        renderer: &mut Option<(Renderer, ProgramsId)>,
        mounted: &mut Option<(String, Vfs<Archives>)>,
        frame_ppm: &str,
        (set, chunk, bgm): (&str, u32, &str),
        inflate: Inflate,
        files: &[&str],
    ) -> Result<String, String> {
        let gxm = |error: platform_vita::Error| error.to_string();
        let bgm = if bgm == "-" {
            None
        } else {
            mount(mounted, set)?;
            let vfs = mounted
                .as_ref()
                .map(|(_, vfs)| vfs)
                .ok_or("no archives mounted")?;
            Some(
                vfs.lookup(bgm)
                    .ok_or_else(|| format!("{bgm} is not in the archives"))?,
            )
        };
        let paths: Vec<String> = files.iter().map(|file| path(file)).collect();
        let mut packs = Vec::new();
        for (archive, path) in (BENCH_ARCHIVE..).zip(&paths) {
            let len = std::fs::metadata(path)
                .map_err(|error| format!("{path}: {error}"))?
                .len();
            let size = u32::try_from(len).map_err(|_| format!("{path} is over 4 GiB"))?;
            packs.push(Entry {
                archive,
                offset: 0,
                size,
            });
        }
        let source = PackSource {
            vfs: mounted.as_ref().map(|(_, vfs)| vfs),
            packs: Plain(Archives::open(SceIo, &paths).map_err(gxm)?),
        };
        let (renderer, programs) = gpu(renderer).map_err(gxm)?;
        let mut memory = TextureMemory::new(MAX_TILE_FILES * TILE_BYTES).map_err(gxm)?;
        let report = art_bench::pack::run(
            &source,
            chunk,
            &packs,
            bgm,
            inflate,
            &place,
            &process_time_us,
            memory.bytes(),
        )?;

        let (pack, placed) = report.loads.first().ok_or("no pack")?;
        let layouts: Vec<(usize, u32, u32, TexelFormat)> = placed
            .iter()
            .map(|placed| {
                let format = match placed.tile.format {
                    BlockFormat::Bc1 => TexelFormat::Bc1,
                    BlockFormat::Bc3 => TexelFormat::Bc3,
                    BlockFormat::Rgba8 => TexelFormat::A8B8G8R8Swizzled,
                };
                let tile = placed.tile;
                (
                    placed.offset,
                    u32::from(tile.width),
                    u32::from(tile.height),
                    format,
                )
            })
            .collect();
        let cells: Vec<Option<usize>> = pack
            .grid
            .iter()
            .map(|&slot| (slot != format::pack::EMPTY).then_some(usize::from(slot)))
            .collect();
        let drawn = draw_tiles(
            renderer,
            *programs,
            memory,
            &layouts,
            &cells,
            u32::from(pack.cols),
        );
        renderer.release();
        write_ppm(frame_ppm, &drawn.map_err(gxm)?)?;
        Ok(format!(
            "{},\"chunk\":{chunk},\"bgm\":{},\"frame\":\"{frame_ppm}\"",
            report.json_fields(),
            bgm.is_some()
        ))
    }

    /// Pack files by `BENCH_ARCHIVE` numbers, read as they are; the mounted archives for the rest.
    struct PackSource<'a> {
        vfs: Option<&'a Vfs<Archives>>,
        packs: Plain<Archives>,
    }

    impl Source for PackSource<'_> {
        fn read(&self, entry: Entry, start: u64, len: usize) -> Result<Vec<u8>, String> {
            match entry.archive.checked_sub(BENCH_ARCHIVE) {
                Some(file) => self.packs.read(
                    Entry {
                        archive: file,
                        ..entry
                    },
                    start,
                    len,
                ),
                None => self
                    .vfs
                    .ok_or("no archives mounted")?
                    .read(entry, start, len),
            }
        }
    }

    fn movie(
        renderer: &mut Option<(Renderer, ProgramsId)>,
        file: &str,
        seconds: u64,
    ) -> Result<String, String> {
        let gxm = |error: platform_vita::Error| error.to_string();
        let full = path(file);
        let bytes = std::fs::metadata(&full)
            .map_err(|error| format!("stat: {error}"))?
            .len();
        let (renderer, programs) = gpu(renderer).map_err(gxm)?;
        let programs = *programs;
        let t0 = process_time_us();
        let storage = Archives::open(SceIo, &[full]).map_err(gxm)?;
        let mut movie = Movie::open(storage, 0, 0, bytes, 1.0).map_err(gxm)?;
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
        renderer.release();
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

    /// The mixer's port as the product holds it, fed silence.
    fn hold_mixer_port(stop: &AtomicBool) -> Result<(), String> {
        const GRAIN: usize = 512;
        let port = AudioOut::open(GRAIN, 44_100).map_err(|error| error.to_string())?;
        let silence = [0; GRAIN * 2];
        while !stop.load(Ordering::Relaxed) {
            port.output(&silence).map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    fn film_step(
        renderer: &mut Option<(Renderer, ProgramsId)>,
        index: usize,
        name: &str,
        file: &str,
        seconds: u64,
    ) -> Result<String, String> {
        let variant = Variant::parse(name)?;
        let stop = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let mixer = variant
                .is_mixer_on
                .then(|| scope.spawn(|| hold_mixer_port(&stop)));
            // The mixer's port is open before the film asks for one, as in the product.
            for _ in 0..10 {
                wait_vblank();
            }
            let played = film(renderer, &variant, file, seconds);
            stop.store(true, Ordering::Relaxed);
            let mixer = mixer.map_or(Ok(()), |mixer| {
                mixer.join().map_err(|_| "the mixer thread died")?
            });
            let (rows, fields) = played?;
            std::fs::write(format!("{OUT}/film-{index}-{name}.csv"), rows)
                .map_err(|error| error.to_string())?;
            Ok(format!(
                "\"kind\":\"film\",\"variant\":{},{fields},\"mixer_error\":{}",
                quote(name),
                mixer
                    .err()
                    .map_or_else(|| "null".to_owned(), |error| quote(&error))
            ))
        })
    }

    /// A film paused on its first frame.
    struct Opened {
        movie: Movie,
        first: VideoFrame,
        packets: Vec<u64>,
        length: u64,
        took_us: u64,
    }

    fn open_film(variant: &Variant, file: &str) -> Result<Opened, String> {
        let gxm = |error: platform_vita::Error| error.to_string();
        let full = path(file);
        let bytes = std::fs::read(&full).map_err(|error| format!("{full}: {error}"))?;
        let packets = format::mp4::video_packet_times(&bytes).ok_or("no sample times")?;
        let length = format::mp4::video_length(&bytes).ok_or("no length")?;
        let len = bytes.len() as u64;
        drop(bytes);
        let route = match variant.out {
            Out::Main => SoundRoute::FILM,
            Out::SecondBgm => SoundRoute::SECOND_BGM,
            Out::Unplayed => SoundRoute::NO_PORT,
        };
        let storage = Archives::open(SceIo, &[full]).map_err(gxm)?;
        let asked = process_time_us();
        let mut movie = Movie::open_on(route, storage, 0, 0, len, variant.gain).map_err(gxm)?;
        let first = loop {
            if let Some(first) = movie.take_video() {
                break first;
            }
            if process_time_us() - asked > 5_000_000 {
                return Err("no first frame in 5 s".to_owned());
            }
            wait_vblank();
        };
        let took_us = process_time_us() - asked;
        movie.pause().map_err(gxm)?;
        Ok(Opened {
            movie,
            first,
            packets,
            length,
            took_us,
        })
    }

    /// Plays `file` for `seconds` from its resume. Returns the rows and the step's JSON fields.
    fn film(
        renderer: &mut Option<(Renderer, ProgramsId)>,
        variant: &Variant,
        file: &str,
        seconds: u64,
    ) -> Result<(String, String), String> {
        let gxm = |error: platform_vita::Error| error.to_string();
        let (renderer, programs) = gpu(renderer).map_err(gxm)?;
        let Opened {
            mut movie,
            first,
            packets,
            length,
            took_us,
        } = open_film(variant, file)?;
        let first_ms = first.timestamp_ms;
        let texture = renderer.movie_texture(None, &first).map_err(gxm)?;
        let quad = renderer
            .quad(&letterbox(
                [first.width, first.height],
                [first.padded_width(), first.padded_height()],
            ))
            .map_err(gxm)?;
        for _ in 0..4 {
            renderer.frame(*programs, &[(quad, texture)]).map_err(gxm)?;
        }
        movie.resume().map_err(gxm)?;
        let started = process_time_us();
        let mut rows = art_bench::film::HEADER.to_owned();
        let (mut shown, mut empty_gap, mut last_us) = (0, 0, 0);
        let mut hold = Hold::default();
        let mut waiting = None;
        let mut audio_error = None;
        let mut vblank = vcount();
        while process_time_us() - started < seconds * 1_000_000 {
            let clock = process_time_us() - started;
            let count = scene::movie_packet(&packets, length, clock, true);
            let asked = variant.holds.then(|| hold.frame(last_us, clock)).flatten();
            let act = match asked {
                Some(true) => movie.pause().map(|()| "pause"),
                Some(false) => movie.resume().map(|()| "resume"),
                None => Ok(""),
            }
            .map_err(gxm)?;
            let (mut video_ms, mut takes) = (None, 0);
            if variant.takes_every_vblank {
                if let Some(frame) = movie.take_video() {
                    takes = 1;
                    video_ms = Some(frame.timestamp_ms);
                    last_us = frame.timestamp_ms.saturating_sub(first_ms) * 1000;
                    waiting = Some((scene::movie_shown(&packets, shown, last_us), frame));
                }
                if let Some((packet, frame)) = waiting.take_if(|(packet, _)| *packet <= count) {
                    shown = packet;
                    renderer.movie_texture(Some(texture), &frame).map_err(gxm)?;
                }
            } else {
                let trail = u64::from(movie.audio().frames == 0);
                takes = scene::take_movie_frames::<String>(
                    &packets,
                    count,
                    &mut shown,
                    &mut empty_gap,
                    trail,
                    |second| {
                        if second {
                            let _ = renderer.wait_gpu_us();
                        }
                        let Some(frame) = movie.take_video() else {
                            return Ok(None);
                        };
                        renderer.movie_texture(Some(texture), &frame).map_err(gxm)?;
                        video_ms = Some(frame.timestamp_ms);
                        last_us = frame.timestamp_ms.saturating_sub(first_ms) * 1000;
                        Ok(Some(last_us))
                    },
                )?;
            }
            let audio = movie.audio();
            audio_error = audio_error.or_else(|| movie.take_audio_error());
            let _ = writeln!(
                rows,
                "{clock},{count},{shown},{},{},{},{},{takes},{act}",
                video_ms.map_or_else(String::new, |ms| ms.to_string()),
                movie.time_ms(),
                audio.frames,
                audio.samples,
            );
            renderer.frame(*programs, &[(quad, texture)]).map_err(gxm)?;
            let step = if variant.takes_every_vblank { 1 } else { 2 };
            while vcount() - vblank < step {
                wait_vblank();
            }
            vblank = vcount();
        }
        // The decoder takes its frames back on close, so the GPU must be done with them first.
        renderer.release();
        Ok((
            rows,
            format!(
                "\"first_frame_ms\":{},\"audio_error\":{},\"read_errors\":{},\"frame_alloc_failures\":{}",
                ms(took_us),
                audio_error.map_or_else(|| "null".to_owned(), |error| quote(&error)),
                movie.read_errors(),
                movie.frame_alloc_failures(),
            ),
        ))
    }

    type Placer = fn(Role) -> Result<(i32, i32), String>;
    type Clock = fn() -> u64;

    const PLACE: Placer = place;
    const NOW: Clock = process_time_us;
    fn platform<M>(decoder: &M) -> Platform<'_, Placer, M, Clock> {
        Platform {
            place: &PLACE,
            decoder,
            now: &NOW,
        }
    }

    fn place(role: Role) -> Result<(i32, i32), String> {
        let (mask, priority) = match role {
            Role::Io => (CORE_1, IO_PRIORITY),
            Role::Decoder(0) => (CORE_1, DECODER_PRIORITY),
            Role::Decoder(_) => (CORE_2, DECODER_PRIORITY),
        };
        place_current_thread(mask, priority).map_err(|error| format!("{role:?}: {error}"))
    }

    fn rust_webp(file: &[u8], texels: &mut [u8]) -> Result<(u32, u32, Texels), String> {
        codec::decode_webp_into(file, texels)
            .map(|image| (image.width, image.height, Texels::Rgba8))
            .map_err(|error| error.to_string())
    }

    /// Decodes into cached memory, then copies into the uncached texture: image-webp reads back what it wrote when it
    /// expands RGB to RGBA, and uncached reads are slow.
    fn rust_webp_scratch(
        cached: &mut [u8],
        file: &[u8],
        texels: &mut [u8],
    ) -> Result<(u32, u32, Texels), String> {
        let (width, height, _) = rust_webp(file, cached)?;
        let bytes = width as usize * height as usize * 4;
        let texture = texels
            .get_mut(..bytes)
            .ok_or_else(|| format!("webp tile {width}x{height} larger than its texture"))?;
        texture.copy_from_slice(&cached[..bytes]);
        Ok((width, height, Texels::Rgba8))
    }

    fn c_webp(file: &[u8], texels: &mut [u8]) -> Result<(u32, u32, Texels), String> {
        decode_webp_into(file, texels)
            .map(|(width, height)| (width, height, Texels::Rgba8))
            .map_err(|error| error.to_string())
    }

    /// A bench-prep `.rgba` tile has no header: it is a full `TILE`-wide tile, as every picture tile is.
    fn raw(file: &[u8], texels: &mut [u8]) -> Result<(u32, u32, Texels), String> {
        let row = TILE as usize * 4;
        if file.len() > texels.len() || !file.len().is_multiple_of(row) {
            return Err(format!("raw tile of {} bytes", file.len()));
        }
        texels[..file.len()].copy_from_slice(file);
        let height = u32::try_from(file.len() / row).map_err(|_| "raw tile too tall")?;
        Ok((TILE, height, Texels::Rgba8))
    }

    /// A bench-prep `.bc` tile: width and height as little-endian u16s, then the swizzled BC1 or BC3 blocks of its
    /// [`TexelFormat::stored_size`] texture, told apart by their size. The blocks are copied into the texture as
    /// they are.
    fn gpu_bc(file: &[u8], texels: &mut [u8]) -> Result<(u32, u32, Texels), String> {
        let (size, blocks) = file.split_at_checked(4).ok_or("bc tile without its size")?;
        let width = u32::from(u16::from_le_bytes([size[0], size[1]]));
        let height = u32::from(u16::from_le_bytes([size[2], size[3]]));
        let (_, layout) = [
            (TexelFormat::Bc1, Texels::Bc1),
            (TexelFormat::Bc3, Texels::Bc3),
        ]
        .into_iter()
        .find(|(format, _)| {
            let (stored_width, stored_height) = format.stored_size(width, height);
            format.bytes(stored_width, stored_height) == blocks.len()
        })
        .ok_or_else(|| format!("bc tile {width}x{height} of {} bytes", blocks.len()))?;
        texels
            .get_mut(..blocks.len())
            .ok_or_else(|| format!("bc tile {width}x{height} larger than its texture"))?
            .copy_from_slice(blocks);
        Ok((width, height, layout))
    }

    /// Decodes through sceJpeg and copies into the texture with alpha forced opaque: JPEG has none, and the CSC's
    /// alpha byte is not documented.
    fn hw_jpeg(
        mjpeg: &mut Mjpeg,
        file: &[u8],
        texels: &mut [u8],
    ) -> Result<(u32, u32, Texels), String> {
        let (width, height, rgba) = mjpeg.decode(file).map_err(|error| error.to_string())?;
        if rgba.len() > texels.len() {
            return Err(format!(
                "jpeg tile {width}x{height} larger than its texture"
            ));
        }
        for (to, from) in texels
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(rgba.as_chunks::<4>().0)
        {
            *to = [from[0], from[1], from[2], 255];
        }
        Ok((width, height, Texels::Rgba8))
    }

    /// The renderer and its one program pair, made on first use: GXM allows one renderer per process, and
    /// registering the programs again each step would fill the patcher's memory.
    fn gpu(
        renderer: &mut Option<(Renderer, ProgramsId)>,
    ) -> Result<&mut (Renderer, ProgramsId), platform_vita::Error> {
        if renderer.is_none() {
            let mut made = Renderer::new()?;
            let programs = made.programs(VERTEX_GXP, FRAGMENT_GXP)?;
            *renderer = Some((made, programs));
        }
        renderer
            .as_mut()
            .ok_or(platform_vita::Error::Invalid("no renderer"))
    }

    /// Draws black over the whole frame, then every grid cell's tile at 1:1 from the top-left corner.
    fn draw_tiles(
        renderer: &mut Renderer,
        programs: ProgramsId,
        memory: TextureMemory,
        layouts: &[(usize, u32, u32, TexelFormat)],
        cells: &[Option<usize>],
        cols: u32,
    ) -> Result<Vec<u8>, platform_vita::Error> {
        let black = renderer.texture(8, 8, &[0, 0, 0, 255].repeat(64))?;
        let textures = renderer.textures_in(memory, layouts)?;
        let mut draws = vec![(renderer.quad(&scene::probe::full_frame())?, black)];
        for (cell, file) in (0..).zip(cells) {
            let Some(file) = *file else {
                continue;
            };
            let (_, width, height, format) = layouts[file];
            let (x, y) = ((cell % cols) * TILE, (cell / cols) * TILE);
            let quad = renderer.quad(&strip(x, y, width, height, format))?;
            draws.push((quad, textures[file]));
        }
        renderer.frame(programs, &draws)?;
        Ok(renderer.finish())
    }

    /// A pixel rectangle as the triangle strip `Renderer::quad` takes, in normalised device coordinates, sampling
    /// the `width` x `height` image at the top-left of its `format` texture.
    #[expect(
        clippy::cast_precision_loss,
        reason = "pixel coordinates stay far below 2^24"
    )]
    fn strip(x: u32, y: u32, width: u32, height: u32, format: TexelFormat) -> [[f32; 4]; 4] {
        let ndc_x = |x: u32| x as f32 / (scene::probe::WIDTH / 2) as f32 - 1.0;
        let ndc_y = |y: u32| 1.0 - y as f32 / (scene::probe::HEIGHT / 2) as f32;
        let (left, right) = (ndc_x(x), ndc_x(x + width));
        let (top, bottom) = (ndc_y(y), ndc_y(y + height));
        let (stored_width, stored_height) = format.stored_size(width, height);
        let u = width as f32 / stored_width as f32;
        let v = height as f32 / stored_height as f32;
        [
            [left, top, 0.0, 0.0],
            [left, bottom, 0.0, v],
            [right, top, u, 0.0],
            [right, bottom, u, v],
        ]
    }

    /// The archives plus `tools bench-prep` tile files: `pictures/<picture>/<level>/<NN>.<ext>`.
    ///
    /// Each read opens its tile file and closes it again: an event picture's level has up to 70 tile files, more
    /// than the descriptors a Vita process may hold open at once (sceIoOpen then fails with EMFILE, 0x80010018).
    struct BenchStore<'a> {
        vfs: &'a Vfs<Archives>,
        ext: &'static str,
        paths: OnceLock<Vec<String>>,
    }

    impl<'a> BenchStore<'a> {
        const fn new(vfs: &'a Vfs<Archives>, ext: &'static str) -> Self {
            Self {
                vfs,
                ext,
                paths: OnceLock::new(),
            }
        }
    }

    impl Source for BenchStore<'_> {
        fn read(&self, entry: Entry, start: u64, len: usize) -> Result<Vec<u8>, String> {
            let Some(file) = entry.archive.checked_sub(BENCH_ARCHIVE) else {
                return self.vfs.read(entry, start, len);
            };
            let path = self
                .paths
                .get()
                .and_then(|paths| paths.get(usize::from(file)))
                .ok_or("bench file not looked up")?;
            let end = u64::from(entry.size).min(start + len as u64);
            let mut bytes = vec![0; usize::try_from(end.saturating_sub(start)).unwrap_or(0)];
            let opened = Archives::open(SceIo, core::slice::from_ref(path))
                .map_err(|error| error.to_string())?;
            opened.read_at(0, start, &mut bytes)?;
            Ok(bytes)
        }
    }

    impl TileStore for BenchStore<'_> {
        fn lookup(&self, path: &str) -> Option<Entry> {
            self.vfs.lookup(path)
        }

        fn entries(&self, stems: &[String]) -> Result<Vec<Entry>, String> {
            let paths = stems
                .iter()
                .map(|stem| {
                    let (_, tile) = stem
                        .split_once("/tex/")
                        .ok_or_else(|| format!("{stem} is not a tile path"))?;
                    Ok(path(&format!("pictures/{tile}.{}", self.ext)))
                })
                .collect::<Result<Vec<String>, String>>()?;
            let sizes = paths
                .iter()
                .map(|path| {
                    let len = std::fs::metadata(path)
                        .map_err(|error| format!("{path}: {error}"))?
                        .len();
                    u32::try_from(len).map_err(|_| format!("{path} is over 4 GiB"))
                })
                .collect::<Result<Vec<u32>, String>>()?;
            if paths.len() > usize::from(u8::MAX - BENCH_ARCHIVE) {
                return Err(format!("{} bench files in one step", paths.len()));
            }
            let entries = (BENCH_ARCHIVE..)
                .zip(sizes)
                .map(|(archive, size)| Entry {
                    archive,
                    offset: 0,
                    size,
                })
                .collect();
            self.paths
                .set(paths)
                .map_err(|_| "bench files looked up twice")?;
            Ok(entries)
        }
    }

    fn mount(mounted: &mut Option<(String, Vfs<Archives>)>, set: &str) -> Result<u64, String> {
        if mounted.as_ref().is_some_and(|(name, _)| name == set) {
            return Ok(0);
        }
        let files = archive_set(set).ok_or_else(|| format!("unknown archive set {set}"))?;
        let t0 = process_time_us();
        let paths: Vec<String> = files.iter().map(|(file, _)| path(file)).collect();
        let storage = Archives::open(SceIo, &paths).map_err(|error| error.to_string())?;
        let keys: Vec<_> = files.iter().map(|&(_, key)| key).collect();
        *mounted = Some((set.to_owned(), Vfs::mount(storage, keys)?));
        Ok(process_time_us() - t0)
    }

    /// Row 102's background decode. Draws `quads` (a frame's picture tile quads, RGBA8 trilinear) at the display's
    /// pace `frames` times alone, then again while `picture`'s level-0 tile files are read from the archives, decoded
    /// with libwebp on cores 1 and 2 into cached memory and cut into exact RGBA8 tiles in texture memory; `bgm` plays
    /// on a music lane through both. Reports each part's ms, start to last tile ready, both runs' frame intervals and
    /// the lane's underruns.
    fn exact_step(
        renderer: &mut Option<(Renderer, ProgramsId)>,
        mounted: &mut Option<(String, Vfs<Archives>)>,
        fields: &[&str],
    ) -> Result<String, String> {
        let [set, picture, file, bgm, frames] = fields else {
            return Err("exact takes SET PICTURE QUADS BGM FRAMES".to_owned());
        };
        let frames: usize = number(frames)?;
        let gxm = |error: platform_vita::Error| error.to_string();
        mount(mounted, set)?;
        let (_, vfs) = mounted.as_ref().ok_or("no archive mounted")?;
        let ogg = archive_file(vfs, bgm)?;
        let (renderer, _) = gpu(renderer).map_err(gxm)?;
        let (programs, draws) = rgba8_frame(renderer, file)?;

        let mut exact_memory =
            TextureMemory::new(MAX_TILE_FILES * exact::TILE_BYTES).map_err(gxm)?;
        let mut decoded = vec![0; MAX_TILE_FILES * TILE_BYTES];
        let scene = Scene {
            picture,
            level: 0,
            bgm: None,
            chunk: DEFAULT_CHUNK,
            decoders: 2,
        };
        let playing = AtomicBool::new(true);
        let job_ended = AtomicBool::new(false);
        let (measured, lane) = std::thread::scope(|scope| {
            let job_ended = &job_ended;
            let playing = &playing;
            let lane = scope.spawn(move || music_lane(&ogg, playing));
            // Draws until `ended` returns true; returns the frame intervals and the vblanks the run spanned.
            let mut draw = |ended: &dyn Fn(usize) -> bool| -> Result<(Vec<u64>, i32), String> {
                let mut intervals = Vec::with_capacity(frames);
                let (start, vblanks) = (process_time_us(), vcount());
                let mut last = start;
                while !ended(intervals.len()) {
                    if last - start > BESIDE_CAP_US {
                        return Err(format!(
                            "the exact job ran past {} s",
                            BESIDE_CAP_US / 1_000_000
                        ));
                    }
                    renderer.frame(programs, &draws).map_err(gxm)?;
                    let now = process_time_us();
                    intervals.push(now - last);
                    last = now;
                }
                Ok((intervals, vcount().wrapping_sub(vblanks)))
            };
            let measured = draw(&|drawn| drawn == frames).and_then(|alone| {
                let job = scope.spawn(|| {
                    let job = exact_job(vfs, &scene, &mut decoded, exact_memory.bytes());
                    job_ended.store(true, Ordering::Release);
                    job
                });
                let beside = draw(&|_| job_ended.load(Ordering::Acquire));
                let job = job
                    .join()
                    .map_err(|_| "the exact job panicked".to_owned())
                    .and_then(|job| job);
                Ok((alone, beside?, job?))
            });
            playing.store(false, Ordering::Relaxed);
            let lane = lane
                .join()
                .map_err(|_| "the music lane panicked".to_owned())
                .and_then(|lane| lane);
            (measured, lane)
        });
        renderer.release();
        let ((mut alone, alone_vblanks), (mut beside, beside_vblanks), job) = measured?;
        let beside_frames = beside.len();
        let lane = lane?;
        alone.sort_unstable();
        beside.sort_unstable();
        let sum = |values: &[u64]| ms(values.iter().sum());
        let mut decode = job.scene.decode_us.clone();
        decode.sort_unstable();
        Ok(format!(
            "\"kind\":\"exact\",\"picture\":\"{picture}\",\"files\":{},\"tiles\":{},\"read_ms\":{},\"decode_sum_ms\":{},\"decode_p50_ms\":{},\"cut_sum_ms\":{},\"cut_max_ms\":{},\"copy_sum_ms\":{},\"copy_max_ms\":{},\"decoded_ms\":{},\"queued_ms\":{},\"first_booked_ms\":{},\"first_tile_ms\":{},\"last_tile_ms\":{},\"peak_held\":{},\"frames\":{frames},\"alone_vblanks\":{alone_vblanks},\"alone_p50_ms\":{},\"alone_p99_ms\":{},\"beside_frames\":{beside_frames},\"beside_vblanks\":{beside_vblanks},\"beside_p50_ms\":{},\"beside_p99_ms\":{},\"grains\":{},\"late_grains\":{},\"underruns\":{}",
            job.scene.files,
            job.cut_us.len(),
            ms(job.scene.all_read_us),
            sum(&job.scene.decode_us),
            ms(percentile(&decode, 50)),
            sum(&job.cut_us),
            ms(job.cut_us.iter().copied().max().unwrap_or(0)),
            sum(&job.copy_us),
            ms(job.copy_us.iter().copied().max().unwrap_or(0)),
            ms(job.scene.all_decoded_us),
            ms(job.queued_us),
            ms(job.first_booked_us),
            ms(job.first_tile_us),
            ms(job.last_tile_us),
            job.peak_held,
            ms(percentile(&alone, 50)),
            ms(percentile(&alone, 99)),
            ms(percentile(&beside, 50)),
            ms(percentile(&beside, 99)),
            lane.grains,
            lane.late,
            lane.underruns,
        ))
    }

    /// `file`'s bytes from the mounted archives.
    fn archive_file(vfs: &Vfs<Archives>, file: &str) -> Result<Vec<u8>, String> {
        let entry = vfs
            .lookup(file)
            .ok_or_else(|| format!("{file} is not in the archives"))?;
        let mut bytes = vfs.read(
            entry,
            0,
            usize::try_from(entry.read_len()).map_err(|_| "file too large")?,
        )?;
        bytes.truncate(usize::try_from(entry.size).map_err(|_| "file too large")?);
        Ok(bytes)
    }

    /// The draws of a frame's picture tile quads read from `file`, over `mips`' tiles in swizzled RGBA8 with both
    /// levels, sampled trilinear.
    fn rgba8_frame(
        renderer: &mut Renderer,
        file: &str,
    ) -> Result<(ProgramsId, Vec<(QuadId, TextureId)>), String> {
        let gxm = |error: platform_vita::Error| error.to_string();
        let quads = mips::parse_quads(
            &std::fs::read_to_string(path(file)).map_err(|error| format!("{file}: {error}"))?,
        )?;
        let format = mips::Format::Rgba8;
        let programs = renderer.programs(MIPS_VERTEX_GXP, MIPS_GXP).map_err(gxm)?;
        let mut memory = TextureMemory::new(mips::TILES * format.tile_bytes()).map_err(gxm)?;
        let tiles = mips::build(mips::Variant::Trilinear, format, memory.bytes())?;
        let layouts: Vec<(usize, u32, u32, TexelFormat)> = tiles
            .iter()
            .map(|tile| {
                (
                    tile.offset,
                    mips::TILE,
                    mips::TILE,
                    TexelFormat::A8B8G8R8Swizzled,
                )
            })
            .collect();
        let textures = renderer.textures_in(memory, &layouts).map_err(gxm)?;
        for &texture in &textures {
            renderer
                .sample(texture, Filter::Linear, mips::Variant::Trilinear.levels())
                .map_err(gxm)?;
        }
        let mut draws = Vec::with_capacity(quads.len());
        for (quad, &texture) in quads.iter().zip(textures.iter().cycle()) {
            draws.push((renderer.quad(quad).map_err(gxm)?, texture));
        }
        Ok((programs, draws))
    }

    struct Job {
        scene: art_bench::scene::Report,
        cut_us: Vec<u64>,
        copy_us: Vec<u64>,
        /// From the start to the tile files queued, to the first decode booked, and to the first and the last tile copied.
        queued_us: u64,
        first_booked_us: u64,
        first_tile_us: u64,
        last_tile_us: u64,
        /// The most decoded source tiles held at once that a tile not yet cut still needs: the slots a decode into a
        /// pool would need.
        peak_held: usize,
    }

    /// Reads and decodes `scene`'s tile files into `decoded` and cuts each exact tile into `texture` as soon as its
    /// source tiles are in. The cut runs on this thread, placed on core 2 beside a decoder.
    fn exact_job(
        vfs: &Vfs<Archives>,
        scene: &Scene,
        decoded: &mut [u8],
        texture: &mut [u8],
    ) -> Result<Job, String> {
        place_current_thread(CORE_2, DECODER_PRIORITY).map_err(|error| error.to_string())?;
        let started = process_time_us();
        let (slots, _) = texture.as_chunks_mut::<{ exact::TILE_BYTES }>();
        let mut files: Vec<Option<&[u8]>> = Vec::new();
        let mut uncut: Option<exact::Uncut> = None;
        let mut scratch = exact::Scratch::default();
        let (mut cut_us, mut copy_us) = (Vec::new(), Vec::new());
        let (mut first_booked_us, mut first_tile_us, mut peak_held) = (None, None, 0);
        let report = run_observed(
            vfs,
            scene,
            &platform(&|| Ok(c_webp)),
            decoded,
            |report, file, texels| {
                first_booked_us.get_or_insert_with(|| process_time_us() - started);
                let size = (report.decoded[file].width, report.decoded[file].height);
                if size != (exact::SOURCE, exact::SOURCE) {
                    return Err(format!("a tile file is {}x{}, not 256x256", size.0, size.1));
                }
                files.resize(report.files, None);
                files[file] = Some(&texels[..exact::SOURCE_BYTES]);
                let sources = exact::Sources {
                    width: report.width,
                    height: report.height,
                    cols: report.cols,
                    tiles: report
                        .cells
                        .iter()
                        .map(|cell| cell.and_then(|file| files[file]))
                        .collect(),
                };
                let uncut =
                    uncut.get_or_insert_with(|| exact::Uncut::new(report.width, report.height));
                if uncut.len() > slots.len() {
                    return Err(format!(
                        "{} exact tiles, room for {}",
                        uncut.len(),
                        slots.len()
                    ));
                }
                let landed =
                    |cell: usize| report.cells[cell].is_none_or(|file| files[file].is_some());
                let (ready, held) = uncut.take_ready(&sources, landed);
                for (slot, (x, y)) in ready {
                    let t0 = process_time_us();
                    let tile = exact::cut_tile(&sources, x, y, &mut scratch);
                    let t1 = process_time_us();
                    slots[slot].copy_from_slice(tile);
                    let t2 = process_time_us();
                    cut_us.push(t1 - t0);
                    copy_us.push(t2 - t1);
                    first_tile_us.get_or_insert(t2 - started);
                }
                peak_held = peak_held.max(held);
                Ok(())
            },
        )?;
        let uncut = uncut.map_or(0, |uncut| uncut.len());
        if uncut > 0 {
            return Err(format!("{uncut} exact tiles never had their source tiles"));
        }
        Ok(Job {
            queued_us: report.tiles_queued_at - started,
            scene: report,
            cut_us,
            copy_us,
            first_booked_us: first_booked_us.unwrap_or(0),
            first_tile_us: first_tile_us.unwrap_or(0),
            last_tile_us: process_time_us() - started,
            peak_held,
        })
    }

    struct Lane {
        grains: u64,
        /// Grains whose decoding and mixing took longer than the grain plays.
        late: u64,
        underruns: u64,
    }

    /// Plays `ogg` on one music lane through the BGM port on core 0 until `playing` clears.
    fn music_lane(ogg: &[u8], playing: &AtomicBool) -> Result<Lane, String> {
        place_current_thread(CORE_0, AUDIO_PRIORITY).map_err(|error| error.to_string())?;
        let port = AudioOut::open(grain::GRAIN, grain::RATE).map_err(|error| error.to_string())?;
        let mut lanes = grain::Grains::new(ogg, grain::Load::Music)?;
        let grain_us = grain::GRAIN as u64 * 1_000_000 / u64::from(grain::RATE);
        let (mut grains, mut late) = (0, 0);
        while playing.load(Ordering::Relaxed) {
            let cost = lanes.grain(process_time_us)?;
            grains += 1;
            if cost.decode_us + cost.mix_us > grain_us {
                late += 1;
            }
            port.output(lanes.samples())
                .map_err(|error| error.to_string())?;
        }
        Ok(Lane {
            grains,
            late,
            underruns: lanes.underruns(),
        })
    }

    /// Times `grains` mixer grains of `load` with their decoding, each lane playing `file` from archive set `set`.
    fn grain_step(
        mounted: &mut Option<(String, Vfs<Archives>)>,
        set: &str,
        file: &str,
        load: grain::Load,
        grains: usize,
    ) -> Result<String, String> {
        mount(mounted, set)?;
        let (_, vfs) = mounted.as_ref().ok_or("no archive mounted")?;
        let ogg = archive_file(vfs, file)?;
        let mut lanes = grain::Grains::new(&ogg, load)?;
        let mut decode = Vec::with_capacity(grains);
        let mut mix = Vec::with_capacity(grains);
        let mut whole = Vec::with_capacity(grains);
        for _ in 0..grains {
            let cost = lanes.grain(process_time_us)?;
            decode.push(cost.decode_us);
            mix.push(cost.mix_us);
            whole.push(cost.decode_us + cost.mix_us);
        }
        let mean_ms = |values: &[u64]| ms(values.iter().sum::<u64>() / values.len().max(1) as u64);
        let means = [mean_ms(&decode), mean_ms(&mix), mean_ms(&whole)];
        for values in [&mut decode, &mut mix, &mut whole] {
            values.sort_unstable();
        }
        Ok(format!(
            "\"kind\":\"grain\",\"grains\":{grains},\"grain_ms\":{},\"decode_mean_ms\":{},\"decode_p99_ms\":{},\"mix_mean_ms\":{},\"mix_p99_ms\":{},\"total_mean_ms\":{},\"total_p50_ms\":{},\"total_p99_ms\":{},\"total_max_ms\":{},\"underruns\":{}",
            ms(grain::GRAIN as u64 * 1_000_000 / u64::from(grain::RATE)),
            means[0],
            ms(percentile(&decode, 99)),
            means[1],
            ms(percentile(&mix, 99)),
            means[2],
            ms(percentile(&whole, 50)),
            ms(percentile(&whole, 99)),
            ms(whole.last().copied().unwrap_or_default()),
            lanes.underruns(),
        ))
    }

    fn audio(
        mounted: Option<&(String, Vfs<Archives>)>,
        file: &str,
        decoder: &str,
    ) -> Result<String, String> {
        let platform_error = |error: platform_vita::Error| error.to_string();
        let t0 = process_time_us();
        let bytes = if decoder == "symphonia" {
            let (_, vfs) = mounted.ok_or("audio from the archive needs a scene step first")?;
            let entry = vfs
                .lookup(file)
                .ok_or_else(|| format!("{file} is not in the archives"))?;
            vfs.read(
                entry,
                0,
                usize::try_from(entry.read_len()).map_err(|_| "file too large")?,
            )?
        } else {
            std::fs::read(path(file)).map_err(|error| format!("read: {error}"))?
        };
        let t1 = process_time_us();
        let mut samples = 0_u64;
        let (rate, channels) = match decoder {
            "symphonia" => {
                let format =
                    codec::decode_vorbis(&bytes, 44_100, |packet| samples += packet.len() as u64)
                        .map_err(|error| error.to_string())?;
                (format.rate, u32::from(format.channels))
            }
            "sceaudiodec-aac" | "sceaudiodec-mp3" => {
                let codec = if decoder.ends_with("aac") {
                    AudioCodec::AacAdts
                } else {
                    AudioCodec::Mp3
                };
                AudioDecoder::new(codec)
                    .and_then(|mut decoder| {
                        decoder.decode(&bytes, |frame| samples += frame.len() as u64)
                    })
                    .map_err(platform_error)?
            }
            _ => return Err(format!("unknown audio decoder {decoder}")),
        };
        let t2 = process_time_us();
        let frames = samples / u64::from(channels.max(1));
        let decode_us = t2 - t1;
        // Audio seconds per decode second, in thousandths.
        let realtime_milli = frames * 1_000_000_000 / u64::from(rate.max(1)) / decode_us.max(1);
        Ok(format!(
            "\"kind\":\"audio\",\"decoder\":\"{decoder}\",\"bytes\":{},\"rate\":{rate},\"channels\":{channels},\"frames\":{frames},\"read_ms\":{},\"decode_ms\":{},\"x_realtime\":{}.{:03}",
            bytes.len(),
            ms(t1 - t0),
            ms(decode_us),
            realtime_milli / 1000,
            realtime_milli % 1000,
        ))
    }

    fn jpeg_probe(file: &str) -> Result<String, String> {
        let bytes = std::fs::read(path(file)).map_err(|error| format!("read: {error}"))?;
        let mut outcomes = Vec::new();
        for memory in ProbeMemory::ALL {
            for info_in_phycont in [false, true] {
                for input_offset in [256, 4096] {
                    let placement = format!(
                        "\"input\":\"{}\",\"info\":\"{}\",\"align\":{input_offset}",
                        memory.name(),
                        if info_in_phycont {
                            "phycont-nc"
                        } else {
                            "stack"
                        },
                    );
                    log(&format!("art-bench: jpeg-probe {placement}"));
                    let outcome = match probe_jpeg(&bytes, memory, info_in_phycont, input_offset) {
                        Ok(outcome) => format!(
                            "{placement},\"output_info\":\"{}\",\"width\":{},\"height\":{},\"output_size\":{},\"decode\":{},\"ycbcr_nonzero\":{}",
                            hex(outcome.output_info),
                            outcome.width,
                            outcome.height,
                            outcome.output_size,
                            outcome.decode.map_or_else(
                                || "null".to_owned(),
                                |code| format!("\"{}\"", hex(code))
                            ),
                            outcome.ycbcr_nonzero,
                        ),
                        Err(error) => {
                            format!("{placement},\"error\":{}", quote(&error.to_string()))
                        }
                    };
                    log(&format!("art-bench: jpeg-probe {outcome}"));
                    outcomes.push(format!("{{{outcome}}}"));
                }
            }
        }
        Ok(format!(
            "\"kind\":\"jpeg-probe\",\"bytes\":{},\"outcomes\":[{}]",
            bytes.len(),
            outcomes.join(",")
        ))
    }

    fn hex(code: i32) -> String {
        format!("{:#010x}", code.cast_unsigned())
    }

    fn write_ppm(frame_ppm: &str, frame: &[u8]) -> Result<(), String> {
        let mut ppm = format!(
            "P6\n{} {}\n255\n",
            scene::probe::WIDTH,
            scene::probe::HEIGHT
        )
        .into_bytes();
        ppm.extend(
            frame
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|pixel| &pixel[..3]),
        );
        std::fs::write(format!("{OUT}/{frame_ppm}"), ppm)
            .map_err(|error| format!("write {frame_ppm}: {error}"))
    }

    fn glyphs(font: &str, trace: &str, dir: &str) -> Result<String, String> {
        let font = std::fs::read(path(font)).map_err(|error| format!("read font: {error}"))?;
        let trace =
            std::fs::read_to_string(path(trace)).map_err(|error| format!("read trace: {error}"))?;
        let t0 = process_time_us();
        let report = art_bench::glyphs::compare(font, &trace, |file| {
            std::fs::read(path(&format!("{dir}/{file}")))
                .map_err(|error| format!("{file}: {error}"))
        })?;
        let elapsed = process_time_us() - t0;
        Ok(format!(
            "\"kind\":\"glyphs\",\"glyphs\":{},\"exact\":{},\"box_mismatches\":{},\"advance_mismatches\":{},\"over_one\":{},\"max_delta\":{},\"delta_sum\":{},\"pixels\":{},\"total_ms\":{}",
            report.glyphs,
            report.exact(),
            report.box_mismatches,
            report.advance_mismatches,
            report.over_one,
            report.max_delta,
            report.delta_sum,
            report.pixels,
            ms(elapsed),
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
