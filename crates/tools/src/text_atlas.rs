//! `tools text-atlas <data-dir>`: how many glyphs the story text bakes and how big their atlas must be, counted over the
//! script in the order the walk plays it. Counts and sizes only, never game text.
//!
//! Every page is placed as the game places it, a screen at a time, with its speaker's name and its backlog entry.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

use format::exec::Exec;
use scene::story::{
    BACKLOG, BACKLOG_NAME, BACKLOG_NAME_STYLE, Fonts, Key, NAME, Page, SHORT, Style, TALL,
};
use scene::text::{Align, items};

use crate::script_sweep::Shown;

/// The entries the backlog holds.
const WINDOW: usize = 32;
/// The atlas sides tried, in texels.
const SIDES: [u32; 3] = [512, 1024, 2048];

/// What a page bakes: its screens' and its name's glyphs, and its backlog entry's.
struct Bakes {
    page: Vec<Key>,
    entry: Vec<Key>,
}

pub fn run(data_dir: &Path) -> Result<(), String> {
    let archives = crate::archives::Archives::open(data_dir)?;
    let exec =
        Exec::parse(&archives.read("data/system/exec.dat")?).map_err(|error| error.to_string())?;
    let symbols: Arc<[u8]> = archives.read(scene::text::FONT)?.into();
    let pictures = scene::text::pictures(|path| {
        let file = archives.read(&format!("data/{path}")).ok()?;
        let mut rgba = Vec::new();
        let image = codec::decode_png(&file, &mut rgba).ok()?;
        Some(scene::text::picture(image.width, image.height, &rgba))
    });
    let mut fonts = Fonts::new(symbols, pictures).map_err(|error| error.to_string())?;
    let [_, play] = crate::script_sweep::pages(&exec)?;
    let bakes = play
        .iter()
        .map(|shown| bakes(&mut fonts, &exec, shown))
        .collect::<Result<Vec<_>, _>>()?;

    let mut seen = HashSet::new();
    let new: Vec<usize> = bakes
        .iter()
        .map(|page| page.page.iter().filter(|&&key| seen.insert(key)).count())
        .collect();
    println!("pages {}, distinct glyphs {}", bakes.len(), seen.len());
    let on_a_page = bakes.iter().map(|page| distinct(&page.page)).collect();
    spread("distinct on a page", on_a_page);
    spread("first met on a page", new);
    let windows = |keys: fn(&Bakes) -> &Vec<Key>| {
        bakes
            .windows(WINDOW)
            .map(|pages| distinct(pages.iter().flat_map(keys)))
            .collect()
    };
    spread("distinct over 32 pages", windows(|page| &page.page));
    spread(
        "distinct over 32 backlog entries",
        windows(|page| &page.entry),
    );

    let mut all: HashSet<Key> = seen;
    all.extend(bakes.iter().flat_map(|page| page.entry.iter().copied()));
    let mut sizes = Vec::new();
    for &key in &all {
        let glyph = fonts.bake(key).map_err(|error| error.to_string())?;
        let texels = [&glyph.letter, &glyph.shadow].map(|bitmap| bitmap.buffer.len());
        sizes.push(texels.iter().sum());
    }
    println!(
        "distinct glyphs with the backlog's {}, their texels {}",
        all.len(),
        sizes.iter().sum::<usize>()
    );
    spread("texels a letter and its shadow take", sizes);
    for side in SIDES {
        let clears = clears(side, &bakes, &mut fonts)?;
        println!(
            "atlas {side}: {} bytes, cleared {clears} times",
            side * side * 4
        );
    }
    Ok(())
}

/// How often a `side` x `side` atlas fills up and is cleared as the pages and their entries go by.
fn clears(side: u32, bakes: &[Bakes], fonts: &mut Fonts) -> Result<usize, String> {
    let mut sheet = (glyph::Shelves::new(side), HashSet::new());
    let mut clears = 0;
    for keys in bakes.iter().flat_map(|page| [&page.page, &page.entry]) {
        if fill(&mut sheet, fonts, keys)? {
            continue;
        }
        clears += 1;
        sheet = (glyph::Shelves::new(side), HashSet::new());
        if !fill(&mut sheet, fonts, keys)? {
            return Err(format!("a page overflows a {side} atlas"));
        }
    }
    Ok(clears)
}

fn fill(
    (shelves, held): &mut (glyph::Shelves, HashSet<Key>),
    fonts: &mut Fonts,
    keys: &[Key],
) -> Result<bool, String> {
    for &key in keys {
        if !held.insert(key) {
            continue;
        }
        let glyph = fonts.bake(key).map_err(|error| error.to_string())?;
        for bitmap in [&glyph.shadow, &glyph.letter] {
            if shelves.insert([bitmap.width, bitmap.rows]).is_none() {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

fn bakes(fonts: &mut Fonts, exec: &Exec, shown: &Shown) -> Result<Bakes, String> {
    let mut page = Vec::new();
    for &index in &shown.messages {
        let units = exec
            .message_utf16(index)
            .ok_or_else(|| format!("message {index} is not in the table"))?;
        page.extend(items(&units).0);
    }
    let page = Page::new(&page);
    let style = Style::new(shown.font_size);
    let align = Align::from_flags(shown.flags);
    let column = match shown.frame.as_deref() {
        Some("novel") => TALL,
        _ => SHORT,
    };
    let mut keys = Vec::new();
    for screen in fonts.split(&page, column, style) {
        let placed = fonts.place(&page, screen.letters, column, style, align);
        keys.extend(placed.iter().map(|one| one.key));
    }
    let line = Align::from_flags(shown.flags & 0xf);
    let placed = fonts.place(&page, 0..page.len(), BACKLOG, Style::new(None), line);
    let mut entry: Vec<Key> = placed.iter().map(|one| one.key).collect();
    if let Some(name) = &shown.speaker {
        let name = Page::line(name);
        let plate = fonts.place(&name, 0..name.len(), NAME, Style::new(None), Align::CENTRED);
        keys.extend(plate.iter().map(|one| one.key));
        let small = fonts.place(
            &name,
            0..name.len(),
            BACKLOG_NAME,
            BACKLOG_NAME_STYLE,
            Align::TOP,
        );
        entry.extend(small.iter().map(|one| one.key));
    }
    Ok(Bakes { page: keys, entry })
}

fn distinct<'a>(keys: impl IntoIterator<Item = &'a Key>) -> usize {
    keys.into_iter().collect::<HashSet<_>>().len()
}

fn spread(what: &str, mut counts: Vec<usize>) {
    counts.sort_unstable();
    let last = counts.len().saturating_sub(1);
    let at = |per_mille: usize| counts.get(last * per_mille / 1000).copied().unwrap_or(0);
    println!(
        "{what}: median {}, 99% {}, most {}",
        at(500),
        at(990),
        at(1000)
    );
}
