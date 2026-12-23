//! `tools text-faces <data-dir> <out-dir>`: the A1 comparison's pictures. Three made-up pages, drawn by the message
//! window in each candidate face at 960x544 on a plain ground, as `<page>-<face>.png`, and per page the faces stacked
//! with a plain A, B under each as `<page>-ab.png`. Made-up text only, nothing of the game but its fonts.

use std::path::Path;
use std::sync::Arc;

use format::exec::Exec;
use gfx::{DrawList, Pass, Renderer as _, Target};
use scene::text::{Align, Boxes, FONT, MESSAGE, Reveal, Window};

const WIDTH: usize = 960;
const HEIGHT: usize = 544;
const LABEL_HEIGHT: usize = 48;
/// The PC's face and the one Android's engine hard-codes (research/english-text.md, Q2).
const FACES: [(&str, &str); 2] = [
    ("anticcezanne", FONT),
    ("tsukugo", "data/font/tsukugopro-m.otf"),
];

/// Made-up text as the script encodes it: `07 0F`/`07 10` around italics, `07 01` base `\n` reading `\0` for ruby.
const PAGES: [(&str, &str); 3] = [
    (
        "paragraph",
        "The lamps along the quay had all been lit, one after another, by a keeper nobody ever saw; \u{201c}it is \
         always like this,\u{201d} said the ferryman, \u{201c}the light comes before the dark does, and the river \
         \u{7}\u{f}remembers\u{7}\u{10} it,\u{201d} and he pushed off without another word, the water folding behind \
         the boat like a page turned back, again and again, until the far bank was only a line of small gold points \
         against the hills.",
    ),
    (
        "dialogue",
        "Ostwin: \u{201c}Bring the lantern, we leave before the bells.\u{201d}",
    ),
    (
        "ruby",
        "Under the arch a sign read \u{7}\u{1}Old Harbour\nthe first port\0, and below it, smaller, \
         \u{7}\u{1}Salt Gate\nthe east door\0, where the carts once queued at dawn.",
    ),
];

/// 5x7 block letters for the stacked pictures' labels, one row per byte, high bit on the left.
const LETTERS: [[u8; 7]; 2] = [
    [0x70, 0x88, 0x88, 0xF8, 0x88, 0x88, 0x88],
    [0xF0, 0x88, 0x88, 0xF0, 0x88, 0x88, 0xF0],
];

pub fn run(data_dir: &str, out: &str) -> Result<(), String> {
    let archives = crate::archives::Archives::open(data_dir.as_ref())?;
    let out = Path::new(out);
    std::fs::create_dir_all(out).map_err(|error| format!("{}: {error}", out.display()))?;
    let mut renderer = render_wgpu::Renderer::headless(render_wgpu::Grid::Display)?;
    let exec = made_up_exec();
    let mut frames = vec![Vec::new(); PAGES.len()];
    for (face, path) in FACES {
        let font: Arc<[u8]> = archives.read(path)?.into();
        let mut window = Window::new(font, [0.0, scene::AREA_TOP], &mut renderer)?;
        window.colour = [1.0; 3];
        for (index, (name, _)) in PAGES.iter().enumerate() {
            let message = [u32::try_from(index).unwrap_or(0)];
            let boxes = Boxes {
                message: MESSAGE,
                name: None,
            };
            window.typeset(&exec, &message, Align::TOP, boxes, None)?;
            window.upload(&mut renderer)?;
            let mut quads = Vec::new();
            let reveal = Reveal {
                from: usize::MAX,
                to: usize::MAX,
                progress: 1.0,
            };
            window.extend(&mut quads, reveal, 1.0);
            let list = DrawList {
                passes: vec![Pass {
                    target: Target::Display,
                    clear: [30, 30, 36, 255],
                    quads,
                }],
            };
            renderer.submit(&list)?;
            let rgba = renderer.read_frame()?;
            write_png(
                &out.join(format!("{name}-{face}.png")),
                WIDTH,
                HEIGHT,
                &rgba,
            )?;
            frames[index].push(rgba);
        }
    }
    for ((name, _), faces) in PAGES.iter().zip(&frames) {
        let rgba = stacked(faces);
        let height = rgba.len() / (WIDTH * 4);
        write_png(&out.join(format!("{name}-ab.png")), WIDTH, height, &rgba)?;
    }
    println!(
        "{} pictures in {}",
        PAGES.len() * (FACES.len() + 1),
        out.display()
    );
    Ok(())
}

fn made_up_exec() -> Exec {
    let mut messages = Vec::new();
    let mut message_index = Vec::new();
    for (_, text) in PAGES {
        let start = u32::try_from(messages.len()).unwrap_or(u32::MAX);
        for unit in text.encode_utf16().chain([0]) {
            messages.extend(unit.to_le_bytes());
        }
        message_index.push(start..u32::try_from(messages.len()).unwrap_or(u32::MAX));
    }
    Exec {
        variables: Vec::new(),
        memory_size: 0,
        functions: Vec::new(),
        labels: Vec::new(),
        data: Vec::new(),
        code: Vec::new(),
        message_index,
        messages,
    }
}

/// The faces' frames one under the other, each with its letter on a strip below.
fn stacked(faces: &[Vec<u8>]) -> Vec<u8> {
    let mut rgba = Vec::new();
    for (frame, letter) in faces.iter().zip(LETTERS) {
        rgba.extend_from_slice(frame);
        let mut strip = vec![255u8; WIDTH * LABEL_HEIGHT * 4];
        let scale = 5;
        let left = WIDTH / 2 - 5 * scale / 2;
        let top = (LABEL_HEIGHT - 7 * scale) / 2;
        for (row, bits) in letter.iter().enumerate() {
            for column in 0..5 {
                if bits & (0x80 >> column) == 0 {
                    continue;
                }
                for y in 0..scale {
                    for x in 0..scale {
                        let at = ((top + row * scale + y) * WIDTH + left + column * scale + x) * 4;
                        strip[at..at + 3].fill(0);
                    }
                }
            }
        }
        rgba.extend(strip);
    }
    rgba
}

/// An RGBA PNG with stored (uncompressed) deflate blocks.
fn write_png(path: &Path, width: usize, height: usize, rgba: &[u8]) -> Result<(), String> {
    let mut raw = Vec::with_capacity((width * 4 + 1) * height);
    for row in rgba.chunks(width * 4).take(height) {
        raw.push(0);
        raw.extend_from_slice(row);
    }
    let mut zlib = vec![0x78, 0x01];
    let blocks = raw.chunks(65_535);
    let count = blocks.len();
    for (index, block) in blocks.enumerate() {
        zlib.push(u8::from(index + 1 == count));
        let len = u16::try_from(block.len()).unwrap_or(u16::MAX);
        zlib.extend(len.to_le_bytes());
        zlib.extend((!len).to_le_bytes());
        zlib.extend_from_slice(block);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in &raw {
        a = (a + u32::from(byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    zlib.extend(((b << 16) | a).to_be_bytes());
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = Vec::new();
    header.extend(u32::try_from(width).unwrap_or(0).to_be_bytes());
    header.extend(u32::try_from(height).unwrap_or(0).to_be_bytes());
    header.extend([8, 6, 0, 0, 0]);
    chunk(&mut png, *b"IHDR", &header);
    chunk(&mut png, *b"IDAT", &zlib);
    chunk(&mut png, *b"IEND", &[]);
    std::fs::write(path, png).map_err(|error| format!("{}: {error}", path.display()))
}

fn chunk(png: &mut Vec<u8>, kind: [u8; 4], data: &[u8]) {
    png.extend(u32::try_from(data.len()).unwrap_or(0).to_be_bytes());
    let start = png.len();
    png.extend_from_slice(&kind);
    png.extend_from_slice(data);
    let mut crc = !0u32;
    for &byte in &png[start..] {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    png.extend((!crc).to_be_bytes());
}
