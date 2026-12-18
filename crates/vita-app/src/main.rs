//! Vita probe: draws the scene's frame with GXM, then keeps it on screen.
//!
//! The shaders are the GXP files open-shacccg built on the host (`tools/build-shaders.sh`), embedded in the binary.
//! The drawn frame is saved as a PPM in `ux0:data/gxm-triangle/` for comparison with the desktop frame.

#[cfg(target_os = "vita")]
mod vita {
    use std::time::Instant;

    use platform_vita::{ProgramsId, QuadId, Renderer, TextureId, log, wait_vblank};
    use scene::{CLEAR, HEIGHT, TEXTURE_SIZE, WIDTH};

    const DIR: &str = "ux0:data/gxm-triangle";
    const FRAME_PPM: &str = "ux0:data/gxm-triangle/frame.ppm";
    const VERTEX_GXP: &[u8] = include_bytes!("../shaders/open-shacccg/quad_v.gxp");
    const FRAGMENT_GXP: &[u8] = include_bytes!("../shaders/open-shacccg/quad_f.gxp");
    /// More frames than buffers, so both buffers are drawn and flipped at least twice.
    const FRAMES: u32 = 4;
    const CLEAR_TEXTURE_SIZE: u32 = 8;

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
        let mut renderer = Renderer::new().map_err(|error| error.to_string())?;
        let programs = renderer
            .programs(VERTEX_GXP, FRAGMENT_GXP)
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
        draw_and_save(&mut renderer, programs, &draws)?;
        // The renderer stays alive so the last frame stays on screen.
        core::mem::forget(renderer);
        Ok(())
    }

    fn draw_and_save(
        renderer: &mut Renderer,
        programs: ProgramsId,
        draws: &[(QuadId, TextureId)],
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
        match std::fs::create_dir(DIR) {
            Err(error) if error.kind() != std::io::ErrorKind::AlreadyExists => {
                return Err(format!("mkdir {DIR}: {error}"));
            }
            _ => {}
        }
        std::fs::write(FRAME_PPM, ppm).map_err(|error| format!("write {FRAME_PPM}: {error}"))?;
        log(&format!("gxm-triangle: wrote {FRAME_PPM}"));
        Ok(())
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
