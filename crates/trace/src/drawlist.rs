//! The draw-list record, in the pixels of the PC game's 1280x720 back buffer, with blends as D3D9 render states.

use std::fmt::Write as _;

use gfx::{Blend, DrawList, Filter, Program, Quad, Source, Target};

/// PC pixels per display pixel: the 960x540 picture area is the PC game's 1280x720 back buffer.
const PC_SCALE: f32 = 4.0 / 3.0;
const AREA_TOP: f32 = 2.0;
const AREA_HEIGHT: f32 = 540.0;

#[must_use]
pub fn display() -> [f64; 4] {
    let scale = f64::from(PC_SCALE);
    let top = f64::from(AREA_TOP);
    [
        0.0,
        -top * scale,
        f64::from(gfx::WIDTH) * scale,
        (f64::from(gfx::HEIGHT) - top) * scale,
    ]
}

/// `texels` is left, top, right, bottom. `empty` names the transparent cells, row-major in a grid of `pitch`-texel
/// cells.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cell {
    pub texels: [u32; 4],
    pub size: [u32; 2],
    pub pitch: u32,
    pub empty: std::sync::Arc<[u32]>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Named {
    pub texture: String,
    pub cell: Option<Cell>,
}

/// `time` is in us and is written as ms. A texture `name` does not know is written as `tex:<id>`.
pub fn write(
    out: &mut String,
    frame: u64,
    time: u64,
    list: &DrawList,
    mut name: impl FnMut(&Quad) -> Option<Named>,
) {
    let mut order = 0;
    for pass in &list.passes {
        let target = match pass.target {
            Target::Display => "display".to_owned(),
            Target::Capture(slot) => format!("capture:{}", slot.0),
        };
        let [red, green, blue, alpha] = pass.clear.map(u32::from);
        let clear = alpha << 24 | red << 16 | green << 8 | blue;
        let _ = writeln!(
            out,
            "{{\"ev\":\"dl_clear\",\"frame\":{frame},\"target\":\"{target}\",\"color\":\"0x{clear:08x}\",\"rect\":null}}"
        );
        for quad in &pass.quads {
            let named = match quad.source {
                Source::Texture(id) => name(quad).unwrap_or_else(|| Named {
                    texture: format!("tex:{}", id.0),
                    cell: None,
                }),
                Source::Capture(slot) => Named {
                    texture: format!("capture:{}", slot.0),
                    cell: None,
                },
            };
            write_quad(out, frame, order, &target, &named, quad);
            order += 1;
        }
    }
    let ms = match time % 1000 {
        0 => format!("{}", time / 1000),
        us => format!("{}.{us:03}", time / 1000),
    };
    let _ = writeln!(
        out,
        "{{\"ev\":\"dl_frame\",\"frame\":{frame},\"ms\":{ms},\"quads\":{order},\"passes\":{}}}",
        list.passes.len()
    );
}

fn write_quad(
    out: &mut String,
    frame: u64,
    order: usize,
    target: &str,
    named: &Named,
    quad: &Quad,
) {
    let corners = quad
        .corners
        .map(|[x, y]| [x * PC_SCALE, (y - AREA_TOP) * PC_SCALE]);
    let [[left, top], _, _, [right, bottom]] = corners;
    let corners = corners.map(|[x, y]| format!("[{x},{y}]")).join(",");
    let cell = named.cell.as_ref().map_or_else(String::new, |cell| {
        let [left, top, right, bottom] = cell.texels;
        let [width, height] = cell.size;
        let pitch = cell.pitch;
        let empty = cell.empty.iter().map(u32::to_string).collect::<Vec<_>>().join(",");
        format!(
            ",\"picture\":{{\"texels\":[{left},{top},{right},{bottom}],\"size\":[{width},{height}],\"pitch\":{pitch},\"empty\":[{empty}]}}"
        )
    });
    let [u0, v0, u1, v1] = quad.uv;
    let [v0, v1] = match quad.source {
        Source::Texture(_) => [v0, v1],
        Source::Capture(_) => [v0, v1].map(pc_capture_v),
    };
    let [enable, src, dest, op] = d3d_blend(quad.blend);
    let program = match quad.program {
        Program::Texture => "\"texture\"".to_owned(),
        Program::MaskWeight { sweep } => format!("[\"mask_weight\",{sweep}]"),
        Program::Mask { sweep } => format!("[\"mask\",{sweep}]"),
        Program::RedAsAlpha => "\"red_as_alpha\"".to_owned(),
        Program::Premultiplied => "\"premultiplied\"".to_owned(),
        Program::Shade => "\"shade\"".to_owned(),
        Program::Filtered {
            filter: Filter::Inv { weight },
            premultiply,
        } => format!("[\"filtered\",\"inv\",{weight},{premultiply}]"),
        Program::Filtered {
            filter: Filter::Col { weight, hls },
            premultiply,
        } => format!("[\"filtered\",\"col\",{weight},{hls:?},{premultiply}]"),
    };
    let _ = writeln!(
        out,
        "{{\"ev\":\"dl_quad\",\"frame\":{frame},\"order\":{order},\"target\":\"{target}\",\
         \"dest\":[{left},{top},{right},{bottom}],\"corners\":[{corners}]{cell},\"src\":[{u0},{v0},{u1},{v1}],\"texture\":\"{}\",\
         \"fill\":\"0x{:08x}\",\"blend\":[{enable},{src},{dest},{op}],\"program\":{program}}}",
        escape(&named.texture),
        argb(quad.colour)
    );
}

/// The PC game captures the back buffer, which is the picture area alone.
fn pc_capture_v(v: f32) -> f32 {
    #[allow(
        clippy::cast_possible_truncation,
        reason = "the row in f64 then f32, so a v of a whole row lands on it exactly"
    )]
    let row = (f64::from(v) * f64::from(gfx::HEIGHT)) as f32;
    (row - AREA_TOP) / AREA_HEIGHT
}

/// `ALPHABLENDENABLE`, `SRCBLEND`, `DESTBLEND`, `BLENDOP`.
const fn d3d_blend(blend: Blend) -> [u8; 4] {
    const ZERO: u8 = 1;
    const ONE: u8 = 2;
    const INV_SRC_COLOR: u8 = 4;
    const SRC_ALPHA: u8 = 5;
    const INV_SRC_ALPHA: u8 = 6;
    const INV_DEST_COLOR: u8 = 10;
    const ADD: u8 = 1;
    match blend {
        Blend::Alpha => [1, SRC_ALPHA, INV_SRC_ALPHA, ADD],
        Blend::ReplaceAlpha => [1, ZERO, ONE, ADD],
        Blend::Screen => [1, ONE, INV_SRC_COLOR, ADD],
        Blend::Add => [1, SRC_ALPHA, ONE, ADD],
        Blend::Fade => [1, ZERO, INV_SRC_COLOR, ADD],
        Blend::Sum | Blend::Accumulate => [1, ONE, ONE, ADD],
        Blend::Over => [1, ONE, INV_SRC_ALPHA, ADD],
        Blend::Opaque => [0, ONE, ZERO, ADD],
        Blend::Invert => [1, INV_DEST_COLOR, ZERO, ADD],
    }
}

fn argb(colour: [f32; 4]) -> u32 {
    let [red, green, blue, alpha] = colour.map(|channel| {
        let scaled = (channel.clamp(0.0, 1.0) * 255.0).round();
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "clamped to 0-255"
        )]
        let byte = scaled as u32;
        byte
    });
    alpha << 24 | red << 16 | green << 8 | blue
}

fn escape(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

#[cfg(test)]
mod tests {
    use gfx::{CaptureSlot, Pass, TextureId};

    use super::*;

    #[test]
    fn a_half_faded_fill_is_written_in_pc_pixels() {
        let quad = Quad {
            source: Source::Texture(TextureId(7)),
            uv: [0.0, 0.0, 1.0, 1.0],
            corners: [[0.0, 2.0], [0.0, 542.0], [960.0, 2.0], [960.0, 542.0]],
            colour: [1.0, 0.0, 0.0, 0.5],
            program: Program::Texture,
            blend: Blend::Alpha,
            pc_texels: None,
        };
        let capture = Quad {
            source: Source::Capture(CaptureSlot(1)),
            uv: [0.0, 2.0 / 544.0, 1.0, 542.0 / 544.0],
            program: Program::Mask { sweep: 127 },
            ..quad
        };
        let list = DrawList {
            passes: vec![Pass {
                target: Target::Display,
                clear: [0, 0, 0, 255],
                quads: vec![quad, capture],
            }],
        };
        let mut out = String::new();
        write(&mut out, 3, 100_000, &list, |quad| {
            (quad.source == Source::Texture(TextureId(7))).then(|| Named {
                texture: "fill".to_owned(),
                cell: None,
            })
        });
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(
            lines,
            [
                "{\"ev\":\"dl_clear\",\"frame\":3,\"target\":\"display\",\"color\":\"0xff000000\",\"rect\":null}",
                "{\"ev\":\"dl_quad\",\"frame\":3,\"order\":0,\"target\":\"display\",\"dest\":[0,0,1280,720],\
                 \"corners\":[[0,0],[0,720],[1280,0],[1280,720]],\
                 \"src\":[0,0,1,1],\"texture\":\"fill\",\"fill\":\"0x80ff0000\",\"blend\":[1,5,6,1],\
                 \"program\":\"texture\"}",
                "{\"ev\":\"dl_quad\",\"frame\":3,\"order\":1,\"target\":\"display\",\"dest\":[0,0,1280,720],\
                 \"corners\":[[0,0],[0,720],[1280,0],[1280,720]],\
                 \"src\":[0,0,1,1],\"texture\":\"capture:1\",\"fill\":\"0x80ff0000\",\"blend\":[1,5,6,1],\
                 \"program\":[\"mask\",127]}",
                "{\"ev\":\"dl_frame\",\"frame\":3,\"ms\":100,\"quads\":2,\"passes\":1}",
            ]
        );
    }
}
