//! The reader's text faces (scoreboard A1): three made-up pages laid out under each, every line inside the window, and
//! `pc` laid out as a typesetter that was never given a face. Needs the game's font, kept out of git:
//! `MARIE_GLYPH_FONT` names it, `MARIE_TSUKUGO_FONT` the Android face (`tsukugo-28` lays out on the first without it);
//! the test skips without the first.

use std::sync::Arc;

use scene::text::{
    ATLAS_SIZE, Align, DRAW_PPEM, Item, LAYOUT_PPEM, MESSAGE, Record, TextFace, Typesetter,
};

/// Made-up text: `*` toggles italics, `[base|reading]` is a ruby group.
const PAGES: [&str; 3] = [
    "The lamps along the quay had all been lit, one after another, by a keeper nobody ever saw; \
     \u{201c}it is always like this,\u{201d} said the ferryman, \u{201c}the light comes before the dark \
     does, and the river *remembers* it,\u{201d} and he pushed off without another word, the water \
     folding behind the boat like a page turned back, again and again, until the far bank was only a \
     line of small gold points against the hills.",
    "Ostwin: \u{201c}Bring the lantern, we leave before the bells.\u{201d}",
    "Under the arch a sign read [Old Harbour|the first port], and below it, smaller, [Salt Gate|the east \
     door], where the carts once queued at dawn.",
];

fn items(page: &str) -> Vec<Item> {
    let mut items = Vec::new();
    let mut italic = false;
    let mut reading = false;
    for c in page.chars() {
        match c {
            '*' => {
                italic = !italic;
                items.push(Item::Italic(italic));
            }
            '[' => items.push(Item::Ruby),
            '|' => reading = true,
            ']' => reading = false,
            c if reading => items.push(Item::Reading(u32::from(c))),
            c => items.push(Item::Char(u32::from(c))),
        }
    }
    items
}

fn font(var: &str) -> Option<Arc<[u8]>> {
    let path = std::env::var_os(var)?;
    Some(std::fs::read(path).expect("the font reads").into())
}

fn typesetter(font: Arc<[u8]>, face: Option<TextFace>) -> Typesetter {
    let mut typesetter =
        Typesetter::new(font, LAYOUT_PPEM, DRAW_PPEM, ATLAS_SIZE).expect("the font opens");
    if let Some(face) = face {
        typesetter.set_face(face);
    }
    typesetter
}

fn page(typesetter: &mut Typesetter, page: &str) -> Vec<Record> {
    typesetter
        .page(&items(page), MESSAGE, Align::TOP)
        .expect("a page")
}

#[test]
fn every_face_keeps_the_made_up_pages_inside_the_window_and_pc_lays_out_as_before() {
    let Some(anticcezanne) = font("MARIE_GLYPH_FONT") else {
        eprintln!("skipped: set MARIE_GLYPH_FONT to lay the faces out");
        return;
    };
    let tsukugo = font("MARIE_TSUKUGO_FONT").unwrap_or_else(|| Arc::clone(&anticcezanne));
    let right = MESSAGE.left + MESSAGE.wrap;
    let bottom = MESSAGE.top + MESSAGE.height;
    for face in TextFace::ALL {
        let font = if face == TextFace::TsukuGo28 {
            Arc::clone(&tsukugo)
        } else {
            Arc::clone(&anticcezanne)
        };
        let mut faced = typesetter(Arc::clone(&font), Some(face));
        let mut before = typesetter(font, None);
        for (n, text) in PAGES.iter().enumerate() {
            let records = page(&mut faced, text);
            assert!(
                records.iter().any(|record| !record.italic),
                "{face:?} page {n}"
            );
            for record in records
                .iter()
                .filter(|record| record.code != u32::from(' '))
            {
                // A hanging mark may pass the wrap, as on the PC; no glyph starts past it.
                let [left, top, _, pen_bottom] = record.pen;
                assert!(
                    left >= MESSAGE.left && left < right,
                    "{face:?} page {n}: {record:?} leaves the wrap"
                );
                assert!(
                    top >= MESSAGE.top - LAYOUT_PPEM.cast_signed() && pen_bottom <= bottom,
                    "{face:?} page {n}: {record:?} leaves the window"
                );
            }
            if face == TextFace::Pc {
                assert_eq!(records, page(&mut before, text), "pc page {n}");
            } else {
                assert!(
                    records.iter().any(|record| record.draw_ppem == 28),
                    "{face:?} page {n} draws at 28 px"
                );
            }
        }
    }
}
