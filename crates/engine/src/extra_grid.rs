//! Extra's grid, one for the CG and movie tabs: 20 tiles a page in 5 columns by 4 rows.
//!
//! Read in research/screens.md, "The grid, read in `exe.dis`", and placed from extra-2's unlocked run through every
//! draw's transform (extra-3's `placed.py`). Places are in the PC's 1280x720 frame.

pub const COLUMNS: usize = 5;
pub const ROWS: usize = 4;
pub const PER_PAGE: usize = COLUMNS * ROWS;

/// Tile `at`'s thumbnail on its page, x, y, w, h in the 1280×720 frame (`0x56c550`, less its page's 1280 offset).
#[must_use]
pub fn thumbnail(at: usize) -> [f32; 4] {
    let on_page = at % PER_PAGE;
    let column = on_page % COLUMNS;
    let row = on_page / COLUMNS;
    let x = u16::try_from(125 + 209 * column).unwrap_or(u16::MAX);
    let y = u16::try_from(171 + 123 * row).unwrap_or(u16::MAX);
    [f32::from(x), f32::from(y), 197.0, 111.0]
}

/// One picture the grid draws: a screen picture of `screen/extra/` or a thumbnail, at `rect` (x, y, w, h).
#[derive(Clone, Debug, PartialEq)]
pub struct Quad {
    pub picture: Picture,
    pub rect: [f32; 4],
    pub alpha: f32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Picture {
    /// `screen/extra/<name>.dzi`.
    Screen(&'static str),
    /// `picture/event/thumbnl/<name>.png`.
    Thumbnail(String),
}

/// What a tile shows: its thumbnail's name and its variant count (0 on the movie tab, which draws no dots).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub thumbnail: String,
    pub variants: usize,
    pub seen: bool,
}

const FRAME: [f32; 2] = [200.0, 116.0];
const DOT: [f32; 2] = [6.3, 8.4];
const DOT_PITCH: f32 = 7.37;
const PAGE_DOT: [f32; 2] = [24.0, 28.0];
const PAGE_DOT_SMALL: f32 = 20.0 / 24.0;
const PAGE_DOT_PITCH: f32 = 34.0;
const DIGITS: [&str; 10] = [
    "num_0", "num_1", "num_2", "num_3", "num_4", "num_5", "num_6", "num_7", "num_8", "num_9",
];

/// The percent's digits, right to left from the ones at 258 on a 22 pitch, the hundreds at 218; `1` is 12 wide and the
/// rest 24 (extra-2's `100`: 218, 236, 258, y 672). Fewer digits keep the ones' place: an assumption, unseen.
fn digits(percent: u32) -> Vec<Quad> {
    let text = percent.to_string();
    let count = text.len();
    text.bytes()
        .enumerate()
        .map(|(at, digit)| {
            let digit = usize::from(digit - b'0');
            let from_right = u16::try_from(count - 1 - at).unwrap_or(0);
            let width = if digit == 1 { 12.0 } else { 24.0 };
            let x = if from_right == 2 {
                218.0
            } else {
                22.0f32.mul_add(-f32::from(from_right), 258.0)
            };
            Quad {
                picture: Picture::Screen(DIGITS[digit]),
                rect: [x, 672.0, width, 28.0],
                alpha: 1.0,
            }
        })
        .collect()
}

/// What a press on the cursor's tile asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Locked,
    Unlocked(usize),
}

pub struct Grid {
    /// Per entry: a CG row unlocks with any variant seen (`0x647f10`), a movie when seen.
    entries: Vec<Entry>,
    pub page: usize,
    /// The cursor's tile on its page.
    pub cursor: usize,
}

impl Grid {
    #[must_use]
    pub const fn new(entries: Vec<Entry>) -> Self {
        Self {
            entries,
            page: 0,
            cursor: 0,
        }
    }

    #[must_use]
    pub fn pages(&self) -> usize {
        self.entries.len().div_ceil(PER_PAGE).max(1)
    }

    /// The entries the shown page holds.
    #[must_use]
    pub fn shown(&self) -> std::ops::Range<usize> {
        let first = self.page * PER_PAGE;
        first..(first + PER_PAGE).min(self.entries.len())
    }

    /// Turns the page by one, wrapping; the cursor stays on a tile the new page has.
    pub fn turn(&mut self, next: bool) {
        let pages = self.pages();
        self.page = if next {
            self.page + 1
        } else {
            self.page + pages - 1
        } % pages;
        self.cursor = self.cursor.min(self.shown().len().saturating_sub(1));
    }

    /// Moves the cursor by `columns` and `rows` inside the page, stopping at its edges; whether it moved.
    pub fn step(&mut self, columns: isize, rows: isize) -> bool {
        let count = self.shown().len();
        let column = (self.cursor % COLUMNS)
            .saturating_add_signed(columns)
            .min(COLUMNS - 1);
        let row = (self.cursor / COLUMNS)
            .saturating_add_signed(rows)
            .min(ROWS - 1);
        let to = row * COLUMNS + column;
        if to >= count || to == self.cursor {
            return false;
        }
        self.cursor = to;
        true
    }

    #[must_use]
    pub fn pick(&self) -> Pick {
        let at = self.page * PER_PAGE + self.cursor;
        if self.entries.get(at).is_some_and(|entry| entry.seen) {
            Pick::Unlocked(at)
        } else {
            Pick::Locked
        }
    }
}

/// A page turn under way: the page it leaves, the side the new page enters from, and how far it has come (0 to 1,
/// eased).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slide {
    pub from: usize,
    pub next: bool,
    pub progress: f32,
}

/// A page's width in the 1280x720 frame: the pages sit side by side (`0x56c550`).
const PAGE_WIDTH: f32 = 1280.0;

impl Grid {
    /// The shown page's quads in the PC's order, the cursor at `cursor_alpha` when it shows: the tiles last to first,
    /// each its frame, a seen one's thumbnail and its variant dots (one a variant); the cursor; one page dot a page,
    /// the current one full size with `p_on` over it; the percent's digits. During `slide` the page it leaves draws
    /// first, the two 1280 apart, and the dots' sizes and `p_on` move with it.
    #[must_use]
    pub fn quads(
        &self,
        percent: u32,
        cursor_alpha: Option<f32>,
        slide: Option<Slide>,
    ) -> Vec<Quad> {
        let mut quads = Vec::new();
        if let Some(slide) = slide {
            let sign = if slide.next { -1.0 } else { 1.0 };
            self.tiles(slide.from, sign * PAGE_WIDTH * slide.progress, &mut quads);
            self.tiles(
                self.page,
                -sign * PAGE_WIDTH * (1.0 - slide.progress),
                &mut quads,
            );
        } else {
            self.tiles(self.page, 0.0, &mut quads);
        }
        if let Some(alpha) = cursor_alpha {
            let [x, y, ..] = thumbnail(self.cursor);
            quads.push(Quad {
                picture: Picture::Screen("cursor"),
                rect: [x - 1.0, y - 3.0, FRAME[0], FRAME[1]],
                alpha,
            });
        }
        let (from, progress) = slide.map_or((self.page, 1.0), |slide| (slide.from, slide.progress));
        let left = |page: usize| PAGE_DOT_PITCH * f32::from(u16::try_from(page).unwrap_or(0));
        for page in 0..self.pages() {
            let grown = if page == self.page {
                progress
            } else if page == from {
                1.0 - progress
            } else {
                0.0
            };
            let small = [
                468.0 + left(page),
                670.3,
                PAGE_DOT[0] * PAGE_DOT_SMALL,
                PAGE_DOT[1] * PAGE_DOT_SMALL,
            ];
            let full = [466.0 + left(page), 668.0, PAGE_DOT[0], PAGE_DOT[1]];
            quads.push(Quad {
                picture: Picture::Screen("p_off"),
                rect: lerp(small, full, grown),
                alpha: 1.0,
            });
            if page == self.page {
                let x = (left(self.page) - left(from)).mul_add(progress, 466.0 + left(from));
                quads.push(Quad {
                    picture: Picture::Screen("p_on"),
                    rect: [x, 668.0, PAGE_DOT[0], PAGE_DOT[1]],
                    alpha: 1.0,
                });
            }
        }
        quads.extend(digits(percent));
        quads
    }

    /// Page `page`'s tiles last to first, shifted `dx` across.
    fn tiles(&self, page: usize, dx: f32, quads: &mut Vec<Quad>) {
        let first = page * PER_PAGE;
        for at in (first..(first + PER_PAGE).min(self.entries.len())).rev() {
            let [x, y, w, h] = thumbnail(at);
            let x = x + dx;
            quads.push(Quad {
                picture: Picture::Screen("close"),
                rect: [x, y, FRAME[0], FRAME[1]],
                alpha: 1.0,
            });
            let entry = &self.entries[at];
            if !entry.seen {
                continue;
            }
            quads.push(Quad {
                picture: Picture::Thumbnail(entry.thumbnail.clone()),
                rect: [x, y, w, h],
                alpha: 1.0,
            });
            for dot in 0..u16::try_from(entry.variants).unwrap_or(0) {
                quads.push(Quad {
                    picture: Picture::Screen("diff_1"),
                    rect: [
                        DOT_PITCH.mul_add(f32::from(dot), x - 0.5),
                        y + 100.5,
                        DOT[0],
                        DOT[1],
                    ],
                    alpha: 1.0,
                });
            }
        }
    }

    /// The thumbnails of page `page`'s seen entries: none past the last page.
    #[must_use]
    pub fn thumbnails(&self, page: usize) -> Vec<&str> {
        self.entries
            .iter()
            .skip(page * PER_PAGE)
            .take(PER_PAGE)
            .filter(|entry| entry.seen)
            .map(|entry| entry.thumbnail.as_str())
            .collect()
    }
}

fn lerp(from: [f32; 4], to: [f32; 4], at: f32) -> [f32; 4] {
    [0, 1, 2, 3].map(|index| (to[index] - from[index]).mul_add(at, from[index]))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 213 CG rows make 11 pages; the last holds 13 tiles, so the cursor keeps to them, and the pages wrap.
    #[test]
    fn the_pages_turn_and_the_cursor_keeps_to_the_tiles() {
        let mut entries = vec![entry(false, 1); 213];
        entries[212].seen = true;
        let mut grid = Grid::new(entries);
        assert_eq!(grid.pages(), 11);
        assert!(grid.step(4, 3));
        assert_eq!(grid.cursor, 19);
        grid.turn(false);
        assert_eq!((grid.page, grid.shown()), (10, 200..213));
        assert_eq!(grid.cursor, 12);
        assert_eq!(grid.pick(), Pick::Unlocked(212));
        assert!(grid.step(-1, 0));
        assert_eq!(grid.pick(), Pick::Locked);
        assert!(!grid.step(0, 1));
        grid.turn(true);
        assert_eq!(grid.page, 0);
    }

    fn entry(seen: bool, variants: usize) -> Entry {
        Entry {
            thumbnail: "t".to_owned(),
            variants,
            seen,
        }
    }

    /// Page 1 of 11, every row seen, as extra-2's frame at 31.76 s draws it: the first tile's 8 dots, the cursor at
    /// 124,168, 12 page dots, then `100`.
    #[test]
    fn page_one_is_drawn_as_the_pc_draws_it() {
        let mut entries = vec![entry(true, 3); 213];
        entries[0].variants = 8;
        let grid = Grid::new(entries);
        let quads = grid.quads(100, Some(0.875), None);
        assert_eq!(quads.len(), 20 * 2 + 19 * 3 + 8 + 1 + 12 + 3);
        assert_eq!(quads[0].rect, [961.0, 540.0, 200.0, 116.0]);
        let dots: Vec<f32> = quads
            .iter()
            .filter(|quad| {
                quad.picture == Picture::Screen("diff_1")
                    && quad.rect[1] > 271.0
                    && quad.rect[1] < 272.0
            })
            .map(|quad| quad.rect[0])
            .collect();
        assert_eq!(dots.len(), 3 * 4 + 8);
        let first = &dots[dots.len() - 8..];
        assert!(
            (first[0] - 124.5).abs() < 0.1 && (first[7] - 176.1).abs() < 0.1,
            "{first:?}"
        );
        let tail: Vec<[f32; 4]> = quads[quads.len() - 16..]
            .iter()
            .map(|quad| quad.rect)
            .collect();
        assert_eq!(tail[0], [124.0, 168.0, 200.0, 116.0]);
        assert_eq!(tail[1], [466.0, 668.0, 24.0, 28.0]);
        assert_eq!(tail[2], [466.0, 668.0, 24.0, 28.0]);
        assert!((tail[3][0] - 502.0).abs() < 1e-3 && (tail[12][0] - 808.0).abs() < 1e-3);
        assert_eq!(
            &tail[13..],
            [
                [218.0, 672.0, 12.0, 28.0],
                [236.0, 672.0, 24.0, 28.0],
                [258.0, 672.0, 24.0, 28.0]
            ]
        );
    }

    /// The PC's tile origins (extra-3): x 125 to 961 on a 209 pitch, y 171 to 540 on 123.
    #[test]
    fn the_tiles_sit_where_the_pc_draws_them() {
        assert_eq!(thumbnail(0), [125.0, 171.0, 197.0, 111.0]);
        assert_eq!(thumbnail(19), [961.0, 540.0, 197.0, 111.0]);
        assert_eq!(thumbnail(26), [334.0, 294.0, 197.0, 111.0]);
    }
}
