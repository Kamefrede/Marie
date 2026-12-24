//! `story_page <symbols-font> <out dir>`: made-up pages as [`Story`] draws them, 960x544 on a plain ground, to look at.

use std::path::Path;
use std::sync::Arc;

use format::exec::Exec;
use gfx::{DrawList, Pass, Quad, Source, Target, TextureId};
use scene::page::{Logged, Shown, Story};
use scene::story::{Column, Fonts, Page, SHORT, Style, TALL};
use scene::text::{Align, Labels, Reveal, items};
use scene::{Mark, Text};

const WIDTH: usize = 960;
const HEIGHT: usize = 544;
const GROUND: [f32; 3] = [30.0, 30.0, 36.0];
const READ: [f32; 3] = [174.0 / 255.0, 29.0 / 255.0, 172.0 / 255.0];

const MESSAGES: [&str; 6] = [
    "\u{201c}All day the lily lay by the valley wall,\u{201d} she said. \u{7}\u{f}Finally, a really lovely day, they say.\u{7}\u{10} \
     Nobody replied; only the bells did.",
    "The harbour was quiet. A lamp swung over the last boat, and the tide went on counting the steps of the stair.\n\
     Someone had left a \u{7}\u{1}lantern\nlight\0 on the wall. It burned low, it burned blue, and nobody came for it.\n\
     \u{7}\u{f}Come back before the rain,\u{7}\u{10} the note said. The rain was here already.\n\
     So they waited, the two of them, and spoke of bread and rope and the price of salt.",
    "We walked by the \u{7}\u{1}old river\nstill water\0 until the evening bell. \u{7}\u{f}Listen,\u{7}\u{10} she said.",
    "The first train left at six and the second at seven. Nobody took either of them. The clerk swept the platform, \
     wound the clock, and wrote the weather in his book. It had been fair all week. It would be fair tomorrow. He \
     closed the book, put the pen back in its cup, and looked down the line for a long while.",
    "\u{201c}Is there tea?\u{201d}",
    "\u{201c}There is always tea. Sit down, mind the cat, and tell me what the sea was like this morning.\u{201d}",
];

/// The sheet's texels, and nothing else: [`compose`] draws.
#[derive(Default)]
struct Sheets(Vec<(usize, Vec<u8>)>);

impl gfx::Renderer for Sheets {
    type Error = String;

    fn upload(&mut self, width: u32, _: u32, rgba: &[u8]) -> Result<TextureId, String> {
        self.0.push((width as usize, rgba.to_vec()));
        u32::try_from(self.0.len() - 1)
            .map(TextureId)
            .map_err(|error| error.to_string())
    }

    fn update(&mut self, _: TextureId, _: &[u8]) -> Result<(), String> {
        Ok(())
    }

    fn write(
        &mut self,
        texture: TextureId,
        [left, top]: [u32; 2],
        [width, _]: [u32; 2],
        rgba: &[u8],
    ) -> Result<(), String> {
        let (side, texels) = &mut self.0[texture.0 as usize];
        for (row, line) in rgba.chunks_exact(width as usize * 4).enumerate() {
            let at = ((top as usize + row) * *side + left as usize) * 4;
            texels[at..at + line.len()].copy_from_slice(line);
        }
        Ok(())
    }

    fn bake_ahead(&mut self, _: TextureId, _: gfx::Filter) -> Result<(), String> {
        Ok(())
    }

    fn submit(&mut self, _: &DrawList) -> Result<(), String> {
        Ok(())
    }

    fn read_frame(&mut self) -> Result<Vec<u8>, String> {
        Ok(Vec::new())
    }
}

/// `quads` on the ground, each one texel to a pixel.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "places on the display and its sheet"
)]
fn compose(sheets: &Sheets, quads: &[Quad]) -> Vec<u8> {
    let mut picture = vec![GROUND; WIDTH * HEIGHT];
    for quad in quads {
        let Source::Texture(texture) = quad.source else {
            continue;
        };
        let (side, texels) = &sheets.0[texture.0 as usize];
        let [left, top] = quad.corners[0].map(|place| place as i32);
        let [right, bottom] = quad.corners[3].map(|place| place as i32);
        let [from_x, from_y] = [quad.uv[0], quad.uv[1]].map(|part| (part * *side as f32) as usize);
        for (row, y) in (top..bottom).enumerate() {
            for (column, x) in (left..right).enumerate() {
                let (Ok(x), Ok(y)) = (usize::try_from(x), usize::try_from(y)) else {
                    continue;
                };
                if x >= WIDTH || y >= HEIGHT {
                    continue;
                }
                let texel = texels[((from_y + row) * side + from_x + column) * 4 + 3];
                let alpha = f32::from(texel) / 255.0 * quad.colour[3];
                for (channel, fill) in picture[y * WIDTH + x].iter_mut().zip(quad.colour) {
                    *channel = fill.mul_add(255.0, -*channel).mul_add(alpha, *channel);
                }
            }
        }
    }
    picture
        .iter()
        .flatten()
        .map(|value| (value + 0.5) as u8)
        .collect()
}

fn exec() -> Result<Exec, String> {
    let mut messages = Vec::new();
    let mut message_index = Vec::new();
    for message in MESSAGES {
        let start = u32::try_from(messages.len()).map_err(|error| error.to_string())?;
        messages.extend(message.encode_utf16().flat_map(u16::to_le_bytes));
        let end = u32::try_from(messages.len()).map_err(|error| error.to_string())?;
        message_index.push(start..end);
    }
    Ok(Exec {
        variables: Vec::new(),
        memory_size: 0,
        functions: Vec::new(),
        labels: Vec::new(),
        data: Vec::new(),
        code: Vec::new(),
        message_index,
        messages,
    })
}

struct Studio<'a> {
    exec: Exec,
    sheets: Sheets,
    story: Story,
    labels: Labels,
    out: &'a Path,
}

impl Studio<'_> {
    fn page(
        &mut self,
        file: &str,
        message: u32,
        column: Column,
        name: Option<&str>,
        letters: std::ops::Range<usize>,
    ) -> Result<(), String> {
        let shown = Shown {
            messages: vec![message],
            column,
            style: Style::new(None),
            align: Align::TOP,
            name: name.map(str::to_owned),
        };
        self.story.show(&self.exec, &shown, letters)?;
        self.draw(file, Text::Page)
    }

    fn draw(&mut self, file: &str, text: Text) -> Result<(), String> {
        let mut list = DrawList {
            passes: vec![Pass {
                target: Target::Display,
                clear: [0; 4],
                quads: Vec::new(),
            }],
        };
        let marks = [Mark {
            pass: 0,
            index: 0,
            text,
        }];
        let whole = Reveal {
            from: 0,
            to: usize::MAX,
            progress: 1.0,
        };
        self.story.draw(
            &mut list,
            &marks,
            (whole, 1.0),
            &mut self.labels,
            &mut self.sheets,
        )?;
        let mut bytes = format!("P6 {WIDTH} {HEIGHT} 255\n").into_bytes();
        bytes.extend(compose(&self.sheets, &list.passes[0].quads));
        let path = self.out.join(format!("{file}.ppm"));
        std::fs::write(&path, bytes).map_err(|error| format!("{}: {error}", path.display()))
    }
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [font, out] = args.as_slice() else {
        return Err("usage: story_page <symbols-font> <out dir>".to_owned());
    };
    let symbols: Arc<[u8]> = std::fs::read(font)
        .map_err(|error| format!("{font}: {error}"))?
        .into();
    let mut sheets = Sheets::default();
    let mut studio = Studio {
        exec: exec()?,
        story: Story::new(Arc::clone(&symbols), Arc::new([]), &mut sheets)?,
        labels: Labels::new(Arc::clone(&symbols), &mut sheets)
            .map_err(|error| error.to_string())?,
        sheets,
        out: Path::new(out),
    };
    let all = 0..usize::MAX;
    studio.page("short", 0, SHORT, None, all.clone())?;
    studio.page("tall", 1, TALL, None, all.clone())?;
    studio.page("name-ruby-italic", 2, SHORT, Some("Anna"), all.clone())?;

    let mut fonts = Fonts::new(symbols, Arc::new([])).map_err(|error| error.to_string())?;
    let units = studio.exec.message_utf16(3).ok_or("no such message")?;
    let page = Page::new(&items(&units).0);
    for (number, screen) in fonts
        .split(&page, SHORT, Style::new(None))
        .into_iter()
        .enumerate()
    {
        studio.page(&format!("split-{number}"), 3, SHORT, None, screen.letters)?;
    }

    studio.story.colour = READ;
    studio.page("read", 0, SHORT, None, all.clone())?;
    studio.story.colour = [1.0; 3];
    studio.story.open_face = false;
    studio.page("open-face-off", 0, SHORT, None, all)?;
    studio.story.open_face = true;

    let entries = [(4, Some("Anna")), (5, Some("Old Marten"))].map(|(message, name)| Logged {
        messages: vec![message],
        name: name.map(str::to_owned),
        flags: 0,
    });
    studio.story.open_log(&studio.exec, entries.into_iter())?;
    studio.draw(
        "backlog",
        Text::Backlog {
            entries: 0..2,
            shift: 200.0,
            alpha: 1.0,
        },
    )
}
