//! Vita probe: draws the scene's frame with GXM, then keeps it on screen.
//!
//! Shaders come from saved GXP files in `ux0:data/gxm-triangle/` when both exist (no compiler loaded).
//! Otherwise libshacccg compiles them, they are saved, the compiler is unloaded, and the saved files are
//! read back, so the draw always runs on GXP loaded from disk. Then the same frame is drawn with the GXP
//! open-shacccg built on the host (route c), and finally with the first programs again.
//! Each drawing is saved as a PPM in that folder for comparison with the desktop frame.

#[cfg(target_os = "vita")]
mod vita {
    use std::time::Instant;

    use platform_vita::{
        ProgramsId, QuadId, Renderer, ShaderCompiler, Stage, TextureId, log, wait_vblank,
    };
    use scene::{CLEAR, HEIGHT, TEXTURE_SIZE, WIDTH};

    const DIR: &str = "ux0:data/gxm-triangle";
    const VERTEX_GXP: &str = "ux0:data/gxm-triangle/quad_v.gxp";
    const FRAGMENT_GXP: &str = "ux0:data/gxm-triangle/quad_f.gxp";
    const FRAME_PPM: &str = "ux0:data/gxm-triangle/frame.ppm";
    const OPEN_FRAME_PPM: &str = "ux0:data/gxm-triangle/frame_open_shacccg.ppm";
    const FINAL_PPM: &str = "ux0:data/gxm-triangle/frame_final.ppm";
    /// Route (c): the same Cg compiled on the host by open-shacccg (MIT), see shaders/open-shacccg/README.md.
    const OPEN_VERTEX_GXP: &[u8] = include_bytes!("../shaders/open-shacccg/quad_v.gxp");
    const OPEN_FRAGMENT_GXP: &[u8] = include_bytes!("../shaders/open-shacccg/quad_f.gxp");
    const SHACCCG: &core::ffi::CStr = c"ur0:data/libshacccg.suprx";
    /// More frames than buffers, so both buffers are drawn and flipped at least twice.
    const FRAMES: u32 = 4;
    const CLEAR_TEXTURE_SIZE: u32 = 8;

    const VERTEX_CG: &str = include_str!("../shaders/quad_v.cg");
    const FRAGMENT_CG: &str = include_str!("../shaders/quad_f.cg");

    pub fn main() {
        match run() {
            Ok(()) => log("gxm-triangle: end ok"),
            Err(error) => log(&format!("gxm-triangle: end fatal {error}")),
        }
        loop {
            wait_vblank();
        }
    }

    fn run() -> Result<(), String> {
        let (vertex, fragment) = shaders()?;
        let mut renderer = Renderer::new().map_err(|error| error.to_string())?;
        let sony = renderer
            .programs(&vertex, &fragment)
            .map_err(|error| error.to_string())?;
        let clear_texels = CLEAR.repeat((CLEAR_TEXTURE_SIZE * CLEAR_TEXTURE_SIZE) as usize);
        let clear = renderer
            .texture(CLEAR_TEXTURE_SIZE, CLEAR_TEXTURE_SIZE, &clear_texels)
            .map_err(|error| error.to_string())?;
        let image = renderer
            .texture(TEXTURE_SIZE, TEXTURE_SIZE, &scene::texture())
            .map_err(|error| error.to_string())?;
        let full_frame = renderer
            .quad(&scene::full_frame())
            .map_err(|error| error.to_string())?;
        let quad = renderer
            .quad(&scene::quad())
            .map_err(|error| error.to_string())?;
        let draws = [(full_frame, clear), (quad, image)];
        draw_and_save(&mut renderer, sony, &draws, FRAME_PPM)?;
        // Route (c) runs after the main frame is saved, so its failure costs nothing else.
        match renderer.programs(OPEN_VERTEX_GXP, OPEN_FRAGMENT_GXP) {
            Ok(open) => {
                log("gxm-triangle: route c open-shacccg GXP registered and patched");
                if let Err(error) = draw_and_save(&mut renderer, open, &draws, OPEN_FRAME_PPM) {
                    log(&format!("gxm-triangle: route c draw failed, {error}"));
                }
            }
            Err(error) => log(&format!("gxm-triangle: route c rejected, {error}")),
        }
        // End on the route (b) frame, the one the screenshot should show.
        draw_and_save(&mut renderer, sony, &draws, FINAL_PPM)?;
        // The renderer stays alive so the last frame stays on screen.
        core::mem::forget(renderer);
        Ok(())
    }

    fn draw_and_save(
        renderer: &mut Renderer,
        programs: ProgramsId,
        draws: &[(QuadId, TextureId)],
        path: &str,
    ) -> Result<(), String> {
        let started = Instant::now();
        for _ in 0..FRAMES {
            renderer
                .frame(programs, draws)
                .map_err(|error| error.to_string())?;
        }
        let rgba = renderer.finish();
        log(&format!(
            "gxm-triangle: {FRAMES} frames drawn and flipped in {} ms",
            started.elapsed().as_millis()
        ));
        let mut ppm = format!("P6\n{WIDTH} {HEIGHT}\n255\n").into_bytes();
        ppm.extend(rgba.as_chunks::<4>().0.iter().flat_map(|pixel| &pixel[..3]));
        std::fs::write(path, ppm).map_err(|error| format!("write {path}: {error}"))?;
        log(&format!("gxm-triangle: wrote {path}"));
        Ok(())
    }

    /// Route (b) when both saved GXP files exist. Otherwise route (a) compiles, saves and unloads, then
    /// route (b) reads the saved files back; a failed save or read falls back to the programs in memory.
    fn shaders() -> Result<(Vec<u8>, Vec<u8>), String> {
        let saved = std::fs::exists(VERTEX_GXP).unwrap_or(false)
            && std::fs::exists(FRAGMENT_GXP).unwrap_or(false);
        if saved {
            log("gxm-triangle: saved GXP found, libshacccg not loaded");
            return read_saved();
        }
        let compiled = compile()?;
        if let Err(error) = save(&compiled) {
            log(&format!(
                "gxm-triangle: route b unavailable, {error}; drawing with route a"
            ));
            return Ok(compiled);
        }
        match read_saved() {
            Ok(loaded) if loaded == compiled => Ok(loaded),
            Ok(_) => Err("saved GXP read back differently".to_owned()),
            Err(error) => {
                log(&format!(
                    "gxm-triangle: route b unavailable, {error}; drawing with route a"
                ));
                Ok(compiled)
            }
        }
    }

    fn read_saved() -> Result<(Vec<u8>, Vec<u8>), String> {
        let read =
            |path: &str| std::fs::read(path).map_err(|error| format!("read {path}: {error}"));
        let (vertex, fragment) = (read(VERTEX_GXP)?, read(FRAGMENT_GXP)?);
        log(&format!(
            "gxm-triangle: route b loaded {VERTEX_GXP} ({} B, fnv1a {:08x}) and {FRAGMENT_GXP} ({} B, fnv1a {:08x})",
            vertex.len(),
            fnv1a(&vertex),
            fragment.len(),
            fnv1a(&fragment)
        ));
        Ok((vertex, fragment))
    }

    fn compile() -> Result<(Vec<u8>, Vec<u8>), String> {
        let started = Instant::now();
        let compiler = ShaderCompiler::load(SHACCCG).map_err(|error| error.to_string())?;
        log(&format!(
            "gxm-triangle: route a loaded libshacccg '{}' in {} ms",
            compiler.version(),
            started.elapsed().as_millis()
        ));
        let timed_compile = |name: &str, source: &str, stage: Stage| {
            let started = Instant::now();
            let program = compiler
                .compile(source, stage)
                .map_err(|error| format!("{name}: {error}"))?;
            log(&format!(
                "gxm-triangle: route a compiled {name} to {} B in {} ms",
                program.len(),
                started.elapsed().as_millis()
            ));
            Ok::<_, String>(program)
        };
        let vertex = timed_compile("vertex", VERTEX_CG, Stage::Vertex)?;
        let fragment = timed_compile("fragment", FRAGMENT_CG, Stage::Fragment)?;
        match compiler.unload() {
            Ok(()) => log("gxm-triangle: libshacccg released and unloaded"),
            Err(error) => log(&format!("gxm-triangle: libshacccg unload failed, {error}")),
        }
        Ok((vertex, fragment))
    }

    fn save((vertex, fragment): &(Vec<u8>, Vec<u8>)) -> Result<(), String> {
        match std::fs::create_dir(DIR) {
            Err(error) if error.kind() != std::io::ErrorKind::AlreadyExists => {
                return Err(format!("mkdir {DIR}: {error}"));
            }
            _ => {}
        }
        for (path, program) in [(VERTEX_GXP, vertex), (FRAGMENT_GXP, fragment)] {
            std::fs::write(path, program).map_err(|error| format!("write {path}: {error}"))?;
        }
        Ok(())
    }

    /// A short content hash for the log, so the saved files can be matched to the run that wrote them.
    fn fnv1a(bytes: &[u8]) -> u32 {
        bytes.iter().fold(0x811C_9DC5, |hash, byte| {
            (hash ^ u32::from(*byte)).wrapping_mul(0x0100_0193)
        })
    }
}

#[cfg(target_os = "vita")]
fn main() {
    vita::main();
}

#[cfg(not(target_os = "vita"))]
fn main() {
    eprintln!("vita-app runs on the Vita only");
}
