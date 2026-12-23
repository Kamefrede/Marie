//! `story_page <symbols-font> <out.ppm>`: a made-up sentence as the story text is drawn, on a plain ground, to compare with
//! the picture the look was agreed on.

use scene::story::{Column, Fonts, Page, Style};
use scene::text::{Align, Item};

const WIDTH: usize = 700;
const HEIGHT: usize = 133;
const GROUND: [f32; 3] = [30.0, 30.0, 36.0];
const COLUMN: Column = Column {
    left: 20.0,
    top: 13,
    width: 651.0,
    height: 105,
};

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [font, out] = args.as_slice() else {
        return Err("usage: story_page <symbols-font> <out.ppm>".to_owned());
    };
    let symbols: std::sync::Arc<[u8]> = std::fs::read(font).map_err(|e| e.to_string())?.into();
    let mut fonts = Fonts::new(symbols, std::sync::Arc::new([])).map_err(|e| e.to_string())?;
    let mut items = Vec::new();
    for (text, italic) in [
        (
            "\u{201c}All day the lily lay by the valley wall,\u{201d} she said. ",
            false,
        ),
        ("Finally, a really lovely day, they say. ", true),
        ("Nobody replied; only the bells did.", false),
    ] {
        items.push(Item::Italic(italic));
        items.extend(text.chars().map(|c| Item::Char(c.into())));
    }
    let page = Page::new(&items);
    let placed = fonts.place(&page, 0..page.len(), COLUMN, Style::new(None), Align::TOP);
    let mut picture = vec![GROUND; WIDTH * HEIGHT];
    for (shadow, colour) in [(true, 0.0), (false, 255.0)] {
        for glyph in &placed {
            let baked = fonts.bake(glyph.key).map_err(|e| e.to_string())?;
            let bitmap = if shadow { &baked.shadow } else { &baked.letter };
            let columns = (bitmap.width as usize).max(1);
            for (index, &texel) in bitmap.buffer.iter().enumerate() {
                let x = glyph.origin[0] + bitmap.left + i32::try_from(index % columns).unwrap_or(0);
                let y = glyph.origin[1] - bitmap.top + i32::try_from(index / columns).unwrap_or(0);
                let (Ok(x), Ok(y)) = (usize::try_from(x), usize::try_from(y)) else {
                    continue;
                };
                if x < WIDTH && y < HEIGHT {
                    let alpha = f32::from(texel) / 255.0;
                    for channel in &mut picture[y * WIDTH + x] {
                        *channel = (colour - *channel).mul_add(alpha, *channel);
                    }
                }
            }
        }
    }
    let mut bytes = format!("P6 {WIDTH} {HEIGHT} 255\n").into_bytes();
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "0 to 255"
    )]
    bytes.extend(picture.iter().flatten().map(|value| (value + 0.5) as u8));
    std::fs::write(out, bytes).map_err(|e| format!("{out}: {e}"))
}
