//! DZI picture descriptors: a CRLF text file giving the full size and, per level from full size down, the tile grid
//! and each tile's name.

use crate::TextError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dzi<'a> {
    pub width: u32,
    pub height: u32,
    /// Full size first; each further level halves the size.
    pub levels: Vec<Level<'a>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Level<'a> {
    pub cols: u32,
    pub rows: u32,
    /// Row-major, `cols * rows` slots. A name is `<picture>\<level>\<NN>`; a repeated name reuses one file. `None` is
    /// a fully transparent tile with no file.
    pub tiles: Vec<Option<&'a str>>,
}

impl<'a> Dzi<'a> {
    /// # Errors
    /// When `bytes` is not a well-formed DZI.
    pub fn parse(bytes: &'a [u8]) -> Result<Self, TextError> {
        let mut lines = crate::lines(bytes)?;
        let mut next = |what| lines.next().ok_or(TextError { line: 0, what });
        let (line, magic) = next("missing the DZI magic")?;
        if magic != "DZI" {
            return Err(TextError {
                line,
                what: "not a DZI",
            });
        }
        let (width, height) = pair(next("missing the size")?)?;
        let (line, count) = next("missing the level count")?;
        let count: usize = count.parse().map_err(|_| TextError {
            line,
            what: "bad level count",
        })?;
        let mut levels = Vec::new();
        for _ in 0..count {
            let (cols, rows) = pair(next("missing a level grid")?)?;
            let mut tiles = Vec::new();
            for _ in 0..rows {
                let (line, row) = next("missing a tile row")?;
                let before = tiles.len();
                tiles.extend(
                    row.split(',')
                        .map(|name| Some(name).filter(|name| !name.is_empty())),
                );
                if tiles.len() - before != cols as usize {
                    return Err(TextError {
                        line,
                        what: "tile row length differs from the grid",
                    });
                }
            }
            levels.push(Level { cols, rows, tiles });
        }
        Ok(Self {
            width,
            height,
            levels,
        })
    }
}

fn pair((line, text): (usize, &str)) -> Result<(u32, u32), TextError> {
    let bad = TextError {
        line,
        what: "expected two numbers",
    };
    let (a, b) = text.split_once(',').ok_or(bad)?;
    Ok((a.parse().map_err(|_| bad)?, b.parse().map_err(|_| bad)?))
}

/// The archive path of a tile without its extension: `tex/` beside the DZI, then the name with `/` separators.
#[must_use]
pub fn tile_stem(dzi_path: &str, name: &str) -> String {
    let dir = dzi_path.rsplit_once('/').map_or("", |(dir, _)| dir);
    let name = name.replace('\\', "/");
    if dir.is_empty() {
        format!("tex/{name}")
    } else {
        format!("{dir}/tex/{name}")
    }
}
