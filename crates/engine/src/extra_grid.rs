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
/// The row's middle: its first dot sits at 466 for the CG tab's 11 pages and at 602 for the movie tab's 3 (extra-10).
const PAGE_DOTS_CENTRE: f32 = 648.0;
const DIGITS: [&str; 10] = [
    "num_0", "num_1", "num_2", "num_3", "num_4", "num_5", "num_6", "num_7", "num_8", "num_9",
];

/// The percent's digits, laid right to left from x 280: a `1` advances 18, any other 22, and a digit sits at the left of
/// its advance; `1` is 12 wide and the rest 24 (extra-2's `100`: 218, 236, 258; extra-3's locked `1` at 262 and `0` at
/// 258, y 672). The advance of 2 to 9 is the `0`'s, unseen.
fn digits(percent: u32) -> Vec<Quad> {
    let mut right = 280.0;
    let mut quads: Vec<Quad> = percent
        .to_string()
        .bytes()
        .rev()
        .map(|digit| {
            let digit = usize::from(digit - b'0');
            let (width, advance) = if digit == 1 {
                (12.0, 18.0)
            } else {
                (24.0, 22.0)
            };
            right -= advance;
            Quad {
                picture: Picture::Screen(DIGITS[digit]),
                rect: [right, 672.0, width, 28.0],
                alpha: 1.0,
            }
        })
        .collect();
    quads.reverse();
    quads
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
    /// The shown page's quads in the PC's order, the cursor at `cursor_alpha` when it shows and the pointer's tile's
    /// cursor over it at its alpha: the tiles last to first,
    /// each its frame, a seen one's thumbnail and its variant dots (one a variant); the cursor; one page dot a page,
    /// the current one full size with `p_on` over it; the percent's digits. During `slide` the page it leaves draws
    /// first, the two 1280 apart; the dot it leaves shrinks and the one it enters grows, each with its own `p_on` at
    /// its growth's alpha (extra-2 at 32.371 s: `p_on` 0x13 on a dot 0.075 grown, 0xeb on the other).
    #[must_use]
    pub fn quads(
        &self,
        percent: u32,
        cursor_alpha: Option<f32>,
        hover: Option<(usize, f32)>,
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
        let focus = cursor_alpha.map(|alpha| (self.cursor, alpha));
        for (tile, alpha) in focus.into_iter().chain(hover) {
            let [x, y, ..] = thumbnail(tile);
            quads.push(Quad {
                picture: Picture::Screen("cursor"),
                rect: [x - 1.0, y - 3.0, FRAME[0], FRAME[1]],
                alpha,
            });
        }
        quads.extend(self.page_dots(slide));
        quads.extend(digits(percent));
        quads
    }

    /// One page dot a page, none on a grid of one page (the scene tab, extra-2: no dots, no arrows).
    fn page_dots(&self, slide: Option<Slide>) -> Vec<Quad> {
        let mut quads = Vec::new();
        if self.pages() == 1 {
            return quads;
        }
        let (from, progress) = slide.map_or((self.page, 1.0), |slide| (slide.from, slide.progress));
        let count = |pages: usize| f32::from(u16::try_from(pages).unwrap_or(0));
        let first = (count(self.pages()) - 1.0).mul_add(-PAGE_DOT_PITCH / 2.0, PAGE_DOTS_CENTRE)
            - PAGE_DOT[0] / 2.0;
        let left = |page: usize| PAGE_DOT_PITCH.mul_add(count(page), first);
        for page in 0..self.pages() {
            let grown = if page == self.page {
                progress
            } else if page == from {
                1.0 - progress
            } else {
                0.0
            };
            let small = [
                2.0 + left(page),
                670.3,
                PAGE_DOT[0] * PAGE_DOT_SMALL,
                PAGE_DOT[1] * PAGE_DOT_SMALL,
            ];
            let full = [left(page), 668.0, PAGE_DOT[0], PAGE_DOT[1]];
            let rect = lerp(small, full, grown);
            quads.push(Quad {
                picture: Picture::Screen("p_off"),
                rect,
                alpha: 1.0,
            });
            if grown > 0.0 {
                quads.push(Quad {
                    picture: Picture::Screen("p_on"),
                    rect,
                    alpha: grown,
                });
            }
        }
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
        let quads = grid.quads(100, Some(0.875), None, None);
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

    /// A lone `1` and a lone `0` as extra-3's locked run draws them on its movie and CG tabs; `10` and `11` follow.
    #[test]
    fn the_percent_is_laid_from_the_right_by_each_digits_advance() {
        let places =
            |percent| -> Vec<[f32; 4]> { digits(percent).iter().map(|quad| quad.rect).collect() };
        assert_eq!(places(1), [[262.0, 672.0, 12.0, 28.0]]);
        assert_eq!(places(0), [[258.0, 672.0, 24.0, 28.0]]);
        assert_eq!(
            places(10),
            [[240.0, 672.0, 12.0, 28.0], [258.0, 672.0, 24.0, 28.0]]
        );
        assert_eq!(
            places(11),
            [[244.0, 672.0, 12.0, 28.0], [262.0, 672.0, 12.0, 28.0]]
        );
    }

    /// The PC's page count is `(rows - 1 + 20) / 20` for both tabs (`0x56755a` CG, `0x56c26a` movie), and `0x569250`
    /// draws one `p_off` a page and `p_on` over the current one only past one page: 11 and 3 pages for 213 CG and 58
    /// movie rows, none for 20 (leftovers-17).
    #[test]
    fn the_page_dots_follow_the_pcs_page_count() {
        let dots = |rows: usize| {
            let quads = Grid::new(vec![entry(true, 1); rows]).quads(0, None, None, None);
            let count = |name| {
                quads
                    .iter()
                    .filter(|quad| quad.picture == Picture::Screen(name))
                    .count()
            };
            (count("p_off"), count("p_on"))
        };
        assert_eq!(dots(213), (11, 1));
        assert_eq!(dots(58), (3, 1));
        assert_eq!(dots(21), (2, 1));
        assert_eq!(dots(20), (0, 0));
    }

    /// Mid-slide, each of the two dots wears its own `p_on` at its growth, over its `p_off` (extra-2 at 32.371 s).
    #[test]
    fn a_slide_fades_p_on_across_the_two_dots() {
        let mut grid = Grid::new(vec![entry(true, 1); 213]);
        grid.turn(true);
        let slide = Slide {
            from: 0,
            next: true,
            progress: 0.925,
        };
        let quads = grid.quads(100, None, None, Some(slide));
        let on: Vec<(f32, f32)> = quads
            .iter()
            .filter(|quad| quad.picture == Picture::Screen("p_on"))
            .map(|quad| (quad.rect[0], quad.alpha))
            .collect();
        assert_eq!(on.len(), 2);
        assert!(
            (on[0].0 - 467.85).abs() < 0.1 && (on[0].1 - 0.075).abs() < 1e-3,
            "{on:?}"
        );
        assert!(
            (on[1].0 - 500.15).abs() < 0.1 && (on[1].1 - 0.925).abs() < 1e-3,
            "{on:?}"
        );
    }

    /// The PC's tile origins (extra-3): x 125 to 961 on a 209 pitch, y 171 to 540 on 123.
    #[test]
    fn the_tiles_sit_where_the_pc_draws_them() {
        assert_eq!(thumbnail(0), [125.0, 171.0, 197.0, 111.0]);
        assert_eq!(thumbnail(19), [961.0, 540.0, 197.0, 111.0]);
        assert_eq!(thumbnail(26), [334.0, 294.0, 197.0, 111.0]);
    }

    #[test]
    fn the_page_dots_are_centred() {
        for (entries, first) in [(213, 466.0), (58, 602.0)] {
            let quads = Grid::new(vec![entry(false, 0); entries]).quads(0, None, None, None);
            let dot = quads
                .iter()
                .find(|quad| quad.picture == Picture::Screen("p_on"));
            assert_eq!(dot.map(|quad| quad.rect[0]), Some(first));
        }
    }
}
