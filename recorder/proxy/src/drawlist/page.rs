//! The settled page (`page` event): the next presented frame after each `_ms_page` and `_ms_pause`, folded small
//! enough to log a whole route. Rects are in 1/256 px of 1280x720.
//!
//! A page is `moving` when the frame after it folds differently, and null when another page call came first. `frame`
//! is null for a page that was never on screen. Pages pair across runs by `label`, `message` and `segment`, the page
//! calls since that message.

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

use crate::{mask, trace};

const SUBPIXEL: f64 = 256.0;
const VIEWPORT: [f64; 2] = [1280.0, 720.0];
const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0100_0000_01b3;

#[derive(Clone, PartialEq, Eq)]
pub struct Picture {
    /// The picture file's hash, a colour's for no texture, 0 for a texture no loader named.
    pub file: u64,
    pub rect: [i64; 4],
    /// The first vertex's diffuse alpha, 255 without one.
    pub alpha: u8,
    /// `D3DRS_TEXTUREFACTOR`'s alpha.
    pub factor: u8,
    /// `D3DRS_SRCBLEND`, `D3DRS_DESTBLEND`.
    pub blend: [u32; 2],
    /// The first vertex's diffuse RGB, white without one.
    pub tint: u32,
    /// The texture part shown, left, top, right, bottom in 1/256 texel. `None` without a texture.
    pub uv: Option<[i64; 4]>,
    pub turn: u8,
    /// `D3DSAMP_MAGFILTER`, `MINFILTER`, `MIPFILTER`.
    pub sampling: [u32; 3],
    /// `D3DRS_BLENDOP`, `D3DRS_ALPHATESTENABLE`, `D3DRS_COLORWRITEENABLE`, `D3DRS_ALPHAREF`, `D3DRS_ALPHAFUNC`.
    pub states: [u32; 5],
}

/// A new line starts at a glyph wholly below or above the line so far.
#[derive(Clone, PartialEq)]
pub struct GlyphLine {
    pub hash: u64,
    pub rect: [f32; 4],
    pub glyphs: u32,
}

/// 4 for a quarter turn, plus 2 when the screen's `x` runs against the texture, plus 1 when its `y` does. A quad with
/// fewer than four distinct UV corners is 0.
#[must_use]
pub fn turn(placed: &[([f64; 2], [f64; 2])]) -> u8 {
    let middle = [0, 1].map(|axis| {
        let (low, high) = placed
            .iter()
            .fold((f64::MAX, f64::MIN), |(low, high), (_, uv)| {
                (low.min(uv[axis]), high.max(uv[axis]))
            });
        f64::midpoint(low, high)
    });
    let corner = |right: bool, bottom: bool| {
        placed.iter().find_map(|(at, uv)| {
            (((uv[0] > middle[0]) == right) && ((uv[1] > middle[1]) == bottom)).then_some(*at)
        })
    };
    let (Some(top_left), Some(bottom_left), Some(top_right)) = (
        corner(false, false),
        corner(false, true),
        corner(true, false),
    ) else {
        return 0;
    };
    let across = [top_right[0] - top_left[0], top_right[1] - top_left[1]];
    let down = [bottom_left[0] - top_left[0], bottom_left[1] - top_left[1]];
    let quarter = across[0].abs() < across[1].abs();
    let (x_against, y_against) = if quarter {
        (down[0] < 0.0, across[1] < 0.0)
    } else {
        (across[0] < 0.0, down[1] < 0.0)
    };
    u8::from(quarter) * 4 + u8::from(x_against) * 2 + u8::from(y_against)
}

#[derive(Default, Clone, PartialEq)]
pub struct Fold {
    pub pictures: Vec<Picture>,
    pub glyphs: u32,
    pub glyph_box: Option<[f32; 4]>,
    pub glyph_hash: u64,
    pub glyph_lines: Vec<GlyphLine>,
    pub glyph_colours: BTreeMap<(u32, u32), u32>,
    pub clear: Option<u32>,
    pub captures: Vec<(usize, u32, [i64; 4])>,
}

impl Fold {
    fn capture(&mut self, target: usize, rect: [i64; 4]) {
        let Some((_, draws, held)) = self
            .captures
            .iter_mut()
            .find(|(known, ..)| *known == target)
        else {
            self.captures.push((target, 1, rect));
            return;
        };
        *draws += 1;
        *held = [
            held[0].min(rect[0]),
            held[1].min(rect[1]),
            held[2].max(rect[2]),
            held[3].max(rect[3]),
        ];
    }

    /// The PC draws a quad with no width for each blank glyph, and nothing shows.
    pub fn glyph(&mut self, dest: [f32; 4], fill: u32, edge: u32) {
        if dest[2] <= dest[0] {
            return;
        }
        self.glyphs += 1;
        *self.glyph_colours.entry((fill, edge)).or_default() += 1;
        self.glyph_box = Some(self.glyph_box.map_or(dest, |held| {
            [
                held[0].min(dest[0]),
                held[1].min(dest[1]),
                held[2].max(dest[2]),
                held[3].max(dest[3]),
            ]
        }));
        let bytes: Vec<u8> = dest.iter().flat_map(|value| value.to_le_bytes()).collect();
        self.glyph_hash = fnv(self.glyph_hash ^ FNV_OFFSET, &bytes);
        let same_line = self
            .glyph_lines
            .last()
            .is_some_and(|line| dest[1] < line.rect[3] && dest[3] > line.rect[1]);
        if !same_line {
            self.glyph_lines.push(GlyphLine {
                hash: 0,
                rect: dest,
                glyphs: 0,
            });
        }
        if let Some(line) = self.glyph_lines.last_mut() {
            line.hash = fnv(line.hash ^ FNV_OFFSET, &bytes);
            line.rect = [
                line.rect[0].min(dest[0]),
                line.rect[1].min(dest[1]),
                line.rect[2].max(dest[2]),
                line.rect[3].max(dest[3]),
            ];
            line.glyphs += 1;
        }
    }

    pub fn json(&self) -> String {
        let pictures: Vec<String> = self
            .pictures
            .iter()
            .map(|picture| {
                let [left, top, right, bottom] = picture.rect;
                let uv = picture.uv.map_or_else(
                    || "null".to_owned(),
                    |[left, top, right, bottom]| format!("[{left},{top},{right},{bottom}]"),
                );
                let [mag, min, mip] = picture.sampling;
                let [op, test, write, reference, function] = picture.states;
                format!(
                    "[\"{:016x}\",{left},{top},{right},{bottom},{},{},{},{},\"{:06x}\",{uv},{},[{mag},{min},{mip}],[{op},{test},{write},{reference},{function}]]",
                    picture.file,
                    picture.alpha,
                    picture.factor,
                    picture.blend[0],
                    picture.blend[1],
                    picture.tint,
                    picture.turn
                )
            })
            .collect();
        let glyph_box = self.glyph_box.map_or_else(
            || "null".to_owned(),
            |held| format!("[{},{},{},{}]", held[0], held[1], held[2], held[3]),
        );
        let glyph_colours: Vec<String> = self
            .glyph_colours
            .iter()
            .map(|((fill, edge), count)| format!("\"{fill:08x}/{edge:08x}\":{count}"))
            .collect();
        let clear = self
            .clear
            .map_or_else(|| "null".to_owned(), |colour| format!("\"{colour:08x}\""));
        let glyph_lines: Vec<String> = self
            .glyph_lines
            .iter()
            .map(|line| {
                let [left, top, right, bottom] = line.rect;
                format!(
                    "[\"{:016x}\",{left},{top},{right},{bottom},{}]",
                    line.hash, line.glyphs
                )
            })
            .collect();
        let captures: Vec<String> = self
            .captures
            .iter()
            .map(|(_, draws, [left, top, right, bottom])| {
                format!("[{draws},{left},{top},{right},{bottom}]")
            })
            .collect();
        format!(
            "\"pictures\":[{}],\"glyphs\":{},\"glyph_box\":{glyph_box},\"glyph_hash\":\"{:016x}\",\"glyph_colours\":{{{}}},\"clear\":{clear},\"glyph_lines\":[{}],\"captures\":[{}]",
            pictures.join(","),
            self.glyphs,
            self.glyph_hash,
            glyph_colours.join(","),
            glyph_lines.join(","),
            captures.join(","),
        )
    }

    /// Ignores colours and texture state, so a glyph's reveal fade under a still page leaves it still.
    fn moved(&self, after: &Self) -> bool {
        let tintless = |fold: &Self| -> Vec<Picture> {
            fold.pictures
                .iter()
                .map(|picture| Picture {
                    tint: 0,
                    uv: None,
                    turn: 0,
                    sampling: [0; 3],
                    states: [0; 5],
                    ..picture.clone()
                })
                .collect()
        };
        tintless(self) != tintless(after)
            || (self.glyphs, self.glyph_box, self.glyph_hash)
                != (after.glyphs, after.glyph_box, after.glyph_hash)
    }
}

pub fn fnv(seed: u64, bytes: &[u8]) -> u64 {
    bytes.iter().fold(seed, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(FNV_PRIME)
    })
}

/// Lowercase, `/` separators, no leading `./`, nothing from the first `@`. `picture_hash` in `tools` hashes names the
/// same way.
pub fn name_hash(name: &str) -> u64 {
    let file = name.split('@').next().unwrap_or(name);
    let file = file.replace('\\', "/").to_lowercase();
    let file = file.strip_prefix("./").unwrap_or(&file);
    fnv(FNV_OFFSET, file.as_bytes())
}

/// Row-vector matrices, to 1/256 px of the 1280x720 viewport.
pub fn project(matrices: &[[f32; 16]; 3], x: f32, y: f32, z: f32) -> (i64, i64) {
    let mut v = [f64::from(x), f64::from(y), f64::from(z), 1.0];
    for m in matrices {
        v = std::array::from_fn(|j| (0..4).map(|k| v[k] * f64::from(m[k * 4 + j])).sum());
    }
    let screen_x = f64::midpoint(v[0] / v[3], 1.0) * VIEWPORT[0];
    let screen_y = f64::midpoint(1.0, -v[1] / v[3]) * VIEWPORT[1];
    #[allow(clippy::cast_possible_truncation)]
    let snap = |value: f64| (value * SUBPIXEL).round() as i64;
    (snap(screen_x), snap(screen_y))
}

#[derive(Clone, Default)]
struct Key {
    label: Option<String>,
    message: Option<u32>,
    segment: u32,
}

impl Key {
    fn json(&self) -> String {
        let label = self
            .label
            .as_deref()
            .map_or_else(|| "null".to_owned(), trace::string);
        let message = self
            .message
            .map_or_else(|| "null".to_owned(), |message| message.to_string());
        format!(
            "\"label\":{label},\"message\":{message},\"segment\":{}",
            self.segment
        )
    }
}

/// The animators', the tweens' and the story SVGs' clocks in ms, beside the trace's own `t_us`. Under skip and through
/// loads they run apart.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Clocks {
    pub t_us: u128,
    pub animators: u32,
    pub tweens: f32,
    pub svg: u32,
}

impl Clocks {
    fn now() -> Self {
        Self {
            t_us: trace::now_us(),
            animators: mask::reveal_clock(),
            tweens: mask::tween_time(),
            svg: mask::engine_clock(),
        }
    }

    fn json(self) -> String {
        format!(
            "{{\"t_us\":{},\"animators\":{},\"tweens\":{},\"svg\":{}}}",
            self.t_us, self.animators, self.tweens, self.svg
        )
    }
}

struct State {
    /// D3D texture address to picture-file hash.
    names: HashMap<usize, u64>,
    frame: Fold,
    asked: Option<(&'static str, u32, Key, Clocks)>,
    shown: Option<Shown>,
    count: u32,
    key: Key,
}

struct Shown {
    name: &'static str,
    page: u32,
    key: Key,
    asked_at: Clocks,
    frame: u32,
    fold: Fold,
    drawn_at: Clocks,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut guard = STATE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    f(guard.get_or_insert_with(|| State {
        names: HashMap::new(),
        frame: Fold::default(),
        asked: None,
        shown: None,
        count: 0,
        key: Key::default(),
    }))
}

pub fn named(texture: usize, name: &str) {
    if texture == 0 {
        return;
    }
    let hash = if keeps_filters() {
        filtered_name_hash(name)
    } else {
        name_hash(name)
    };
    with_state(|state| state.names.insert(texture, hash));
}

/// With `MARIE_RECORDER_PAGE_FILTERS=1` a blurred copy hashes apart from its sharp file. Off by default, as our
/// engine's page hashes name the file only.
fn keeps_filters() -> bool {
    static KEEPS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *KEEPS.get_or_init(|| {
        std::env::var("MARIE_RECORDER_PAGE_FILTERS").is_ok_and(|value| value == "1")
    })
}

pub fn filtered_name_hash(name: &str) -> u64 {
    let Some((_, filter)) = name.split_once('@') else {
        return name_hash(name);
    };
    fnv(name_hash(name), format!("@{filter}").as_bytes())
}

/// A quad with no texture is a colour: its file is the hash of `colour:rrggbb`, as our engine names its fill quads.
pub fn picture(
    texture: usize,
    corners: &[[f32; 3]],
    matrices: &[[f32; 16]; 3],
    colour: u32,
    factor: u8,
    blend: [u32; 2],
    look: &Look,
) {
    let [alpha, ..] = colour.to_be_bytes();
    let mut rect = [i64::MAX, i64::MAX, i64::MIN, i64::MIN];
    let mut placed = Vec::with_capacity(corners.len());
    for (index, &[x, y, z]) in corners.iter().enumerate() {
        let (x, y) = project(matrices, x, y, z);
        if let Some(&[u, v]) = look.uvs.get(index) {
            #[allow(clippy::cast_precision_loss, reason = "subpixels of a 1280x720 screen")]
            placed.push(([x as f64, y as f64], [f64::from(u), f64::from(v)]));
        }
        rect = [
            rect[0].min(x),
            rect[1].min(y),
            rect[2].max(x),
            rect[3].max(y),
        ];
    }
    with_state(|state| {
        if look.target != 0 {
            state.frame.capture(look.target, rect);
            return;
        }
        let file = if texture == 0 {
            name_hash(&format!("colour:{:06x}", colour & 0x00ff_ffff))
        } else {
            state.names.get(&texture).copied().unwrap_or(0)
        };
        state.frame.pictures.push(Picture {
            file,
            rect,
            alpha,
            factor,
            blend,
            tint: colour & 0x00ff_ffff,
            uv: texel_box(&look.uvs, look.size),
            turn: turn(&placed),
            sampling: look.sampling,
            states: look.states,
        });
    });
}

pub struct Look {
    /// The texture the draw renders into, 0 for the back buffer.
    pub target: usize,
    pub uvs: Vec<[f32; 2]>,
    pub size: Option<[u32; 2]>,
    pub sampling: [u32; 3],
    pub states: [u32; 5],
}

fn texel_box(uvs: &[[f32; 2]], size: Option<[u32; 2]>) -> Option<[i64; 4]> {
    let size = size?;
    if uvs.is_empty() {
        return None;
    }
    let edge = |axis: usize, pick: fn(f64, f64) -> f64, start: f64| {
        let uv = uvs.iter().map(|uv| f64::from(uv[axis])).fold(start, pick);
        #[allow(clippy::cast_possible_truncation, reason = "texels times 256")]
        let snapped = (uv * f64::from(size[axis]) * SUBPIXEL).round() as i64;
        snapped
    };
    Some([
        edge(0, f64::min, f64::MAX),
        edge(1, f64::min, f64::MAX),
        edge(0, f64::max, f64::MIN),
        edge(1, f64::max, f64::MIN),
    ])
}

pub fn log_line(text: &str) {
    let Some((_, label)) = text.split_once("[MALIE_LABEL] : ") else {
        return;
    };
    with_state(|state| state.key.label = Some(label.trim().to_owned()));
}

pub fn message(index: u32) {
    with_state(|state| {
        state.key.message = Some(index);
        state.key.segment = 0;
    });
}

pub fn glyph(dest: [f32; 4], fill: u32, edge: u32) {
    with_state(|state| state.frame.glyph(dest, fill, edge));
}

pub fn clear(colour: u32) {
    with_state(|state| state.frame.clear = Some(colour));
}

pub fn call(name: &'static str) {
    let now = Clocks::now();
    with_state(|state| {
        state.count += 1;
        let count = state.count;
        if let Some(shown) = state.shown.take() {
            trace::event(&record(&shown, None));
        }
        let key = state.key.clone();
        state.key.segment += 1;
        if let Some((name, page, key, asked_at)) = state.asked.replace((name, count, key, now)) {
            trace::event(&unshown(name, page, &key, asked_at));
        }
    });
}

pub fn frame_end(frame: u32) {
    let now = Clocks::now();
    with_state(|state| {
        let fold = core::mem::take(&mut state.frame);
        if let Some(shown) = state.shown.take() {
            let moving = shown.fold.moved(&fold);
            trace::event(&record(&shown, Some(moving)));
        }
        if let Some((name, page, key, asked_at)) = state.asked.take() {
            state.shown = Some(Shown {
                name,
                page,
                key,
                asked_at,
                frame,
                fold,
                drawn_at: now,
            });
        }
    });
}

fn unshown(name: &str, page: u32, key: &Key, asked_at: Clocks) -> String {
    format!(
        "\"ev\":\"page\",\"call\":{},\"page\":{page},{},\"frame\":null,\"asked_at\":{}",
        trace::string(name),
        key.json(),
        asked_at.json()
    )
}

/// `asked_at` holds the clocks at the page call, `drawn_at` those the page's frame drew on.
fn record(shown: &Shown, moving: Option<bool>) -> String {
    let moving = moving.map_or_else(|| "null".to_owned(), |moving| moving.to_string());
    format!(
        "\"ev\":\"page\",\"call\":{},\"page\":{},{},\"frame\":{},\"moving\":{moving},\"asked_at\":{},\"drawn_at\":{},{}",
        trace::string(shown.name),
        shown.page,
        shown.key.json(),
        shown.frame,
        shown.asked_at.json(),
        shown.drawn_at.json(),
        shown.fold.json()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDENTITY: [f32; 16] = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ];

    #[test]
    fn a_page_record_carries_the_clocks_of_its_call_and_of_its_frame() {
        let shown = Shown {
            name: "_ms_page",
            page: 7,
            key: Key {
                label: Some("x_1".to_owned()),
                message: Some(3),
                segment: 1,
            },
            asked_at: Clocks {
                t_us: 5_000_000,
                animators: 1000,
                tweens: 1.5,
                svg: 900,
            },
            frame: 42,
            fold: Fold::default(),
            drawn_at: Clocks {
                t_us: 5_090_000,
                animators: 1180,
                tweens: 1.75,
                svg: 1080,
            },
        };
        let line = record(&shown, Some(false));
        assert!(line.starts_with(
            "\"ev\":\"page\",\"call\":\"_ms_page\",\"page\":7,\"label\":\"x_1\",\"message\":3,\"segment\":1,\"frame\":42,\"moving\":false,\"asked_at\":{\"t_us\":5000000,\"animators\":1000,\"tweens\":1.5,\"svg\":900},\"drawn_at\":{\"t_us\":5090000,\"animators\":1180,\"tweens\":1.75,\"svg\":1080},\"pictures\":[]"
        ));
        assert_eq!(
            unshown("_ms_page", 8, &Key::default(), shown.asked_at),
            "\"ev\":\"page\",\"call\":\"_ms_page\",\"page\":8,\"label\":null,\"message\":null,\"segment\":0,\"frame\":null,\"asked_at\":{\"t_us\":5000000,\"animators\":1000,\"tweens\":1.5,\"svg\":900}"
        );
    }

    #[test]
    fn the_viewport_corners_project_to_the_screen_corners_in_subpixels() {
        let matrices = [IDENTITY; 3];
        assert_eq!(project(&matrices, -1.0, 1.0, 0.0), (0, 0));
        assert_eq!(project(&matrices, 1.0, -1.0, 0.0), (1280 * 256, 720 * 256));
    }

    #[test]
    fn a_loader_name_hashes_as_its_archive_path() {
        let archive = name_hash("data/picture/a/b_1.dzi");
        assert_eq!(name_hash(".\\data\\picture\\a\\b_1.dzi"), archive);
        assert_eq!(name_hash("data\\picture\\A\\B_1.dzi@inv 100"), archive);
    }

    #[test]
    fn a_filtered_name_hashes_apart_from_its_file() {
        let sharp = filtered_name_hash("data\\picture\\a\\b_1.dzi");
        assert_eq!(sharp, name_hash("data/picture/a/b_1.dzi"));
        assert_ne!(
            filtered_name_hash("data\\picture\\a\\b_1.dzi@blur 8"),
            sharp
        );
        assert_ne!(
            filtered_name_hash("data\\picture\\a\\b_1.dzi@blur 8"),
            filtered_name_hash("data\\picture\\a\\b_1.dzi@blur 4")
        );
    }

    #[test]
    fn a_key_counts_segments_from_its_message() {
        let mut key = Key {
            label: Some("a0".to_owned()),
            message: Some(134),
            segment: 2,
        };
        assert_eq!(key.json(), "\"label\":\"a0\",\"message\":134,\"segment\":2");
        key.label = None;
        key.message = None;
        assert_eq!(key.json(), "\"label\":null,\"message\":null,\"segment\":2");
    }

    #[test]
    fn glyphs_fold_into_a_count_a_box_and_an_order_sensitive_hash() {
        let mut first = Fold::default();
        first.glyph([10.0, 20.0, 30.0, 40.0], 0xff00_0000, 0xffff_ffff);
        first.glyph([30.0, 20.0, 50.0, 41.0], 0xff00_0000, 0xffff_ffff);
        let mut swapped = Fold::default();
        swapped.glyph([30.0, 20.0, 50.0, 41.0], 0xff00_0000, 0xffff_ffff);
        swapped.glyph([10.0, 20.0, 30.0, 40.0], 0xff00_0000, 0xffff_ffff);
        assert_eq!(first.glyphs, 2);
        assert_eq!(first.glyph_box, Some([10.0, 20.0, 50.0, 41.0]));
        assert_eq!(first.glyph_box, swapped.glyph_box);
        assert_ne!(first.glyph_hash, swapped.glyph_hash);
        let mut blank = first.clone();
        blank.glyph([60.0, 20.0, 60.0, 21.0], 0xff00_0000, 0xffff_ffff);
        assert!(blank == first, "a glyph quad with no width is left out");
        assert!(
            first
                .json()
                .contains("\"glyph_colours\":{\"ff000000/ffffffff\":2},\"clear\":null")
        );
    }

    #[test]
    fn colours_are_recorded_and_do_not_move_a_page() {
        let mut shown = Fold::default();
        shown.glyph([10.0, 20.0, 30.0, 40.0], 0x8000_0000, 0x80ff_ffff);
        let mut after = Fold::default();
        after.glyph([10.0, 20.0, 30.0, 40.0], 0xff00_0000, 0xffff_ffff);
        after.clear = Some(0xff00_0000);
        assert!(!shown.moved(&after));
        assert!(after.json().ends_with(&format!(
            "\"glyph_colours\":{{\"ff000000/ffffffff\":1}},\"clear\":\"ff000000\",\"glyph_lines\":[[\"{:016x}\",10,20,30,40,1]],\"captures\":[]",
            after.glyph_hash
        )));
        after.glyph([30.0, 20.0, 50.0, 41.0], 0xff00_0000, 0xffff_ffff);
        assert!(shown.moved(&after));
    }

    #[test]
    fn a_picture_keeps_its_texture_part_turn_sampling_and_states() {
        let upright = [
            ([0.0, 0.0], [0.0, 0.0]),
            ([0.0, 10.0], [0.0, 1.0]),
            ([20.0, 0.0], [1.0, 0.0]),
            ([20.0, 10.0], [1.0, 1.0]),
        ];
        assert_eq!(turn(&upright), 0);
        let mirrored = upright.map(|([x, y], uv)| ([20.0 - x, y], uv));
        assert_eq!(turn(&mirrored), 2);
        let half = upright.map(|([x, y], uv)| ([20.0 - x, 10.0 - y], uv));
        assert_eq!(turn(&half), 3);
        let quarter = upright.map(|([x, y], uv)| ([10.0 - y, x], uv));
        assert_eq!(turn(&quarter), 4 + 2);
        assert_eq!(
            texel_box(&[[0.0, 0.0], [0.5, 0.25]], Some([64, 32])),
            Some([0, 0, 32 * 256, 8 * 256])
        );
        assert_eq!(texel_box(&[[0.0, 0.0]], None), None);
        let picture = Picture {
            file: 1,
            rect: [0, 0, 2, 2],
            alpha: 255,
            factor: 255,
            blend: [5, 6],
            tint: 0xff_ffff,
            uv: Some([0, 0, 512, 256]),
            turn: 2,
            sampling: [2, 2, 0],
            states: [1, 0, 15, 0, 8],
        };
        let mut fold = Fold::default();
        fold.pictures.push(picture);
        assert!(fold.json().contains(
            "[\"0000000000000001\",0,0,2,2,255,255,5,6,\"ffffff\",[0,0,512,256],2,[2,2,0],[1,0,15,0,8]]"
        ));
        let mut turned = fold.clone();
        turned.pictures[0].turn = 0;
        assert!(
            !fold.moved(&turned),
            "moving weighs the fields before moving-9"
        );
    }

    #[test]
    fn glyphs_fold_into_lines_with_a_hash_and_a_box_each() {
        let mut fold = Fold::default();
        fold.glyph([10.0, 20.0, 30.0, 40.0], 0xff00_0000, 0);
        fold.glyph([30.0, 21.0, 50.0, 41.0], 0xff00_0000, 0);
        fold.glyph([10.0, 45.0, 30.0, 65.0], 0xff00_0000, 0);
        assert_eq!(fold.glyph_lines.len(), 2);
        assert_eq!(fold.glyph_lines[0].rect, [10.0, 20.0, 50.0, 41.0]);
        assert_eq!(fold.glyph_lines[0].glyphs, 2);
        let mut alone = Fold::default();
        alone.glyph([10.0, 45.0, 30.0, 65.0], 0xff00_0000, 0);
        assert_eq!(fold.glyph_lines[1].hash, alone.glyph_lines[0].hash);
        assert!(fold.json().ends_with(&format!(
            "\"glyph_lines\":[[\"{:016x}\",10,20,50,41,2],[\"{:016x}\",10,45,30,65,1]],\"captures\":[]",
            fold.glyph_lines[0].hash, alone.glyph_lines[0].hash
        )));
    }

    #[test]
    fn draws_into_a_capture_count_apart_from_the_pictures() {
        let mut fold = Fold::default();
        fold.capture(7, [0, 0, 10, 10]);
        fold.capture(9, [5, 5, 6, 6]);
        fold.capture(7, [20, 0, 30, 5]);
        assert!(fold.pictures.is_empty());
        assert!(
            fold.json()
                .ends_with("\"captures\":[[2,0,0,30,10],[1,5,5,6,6]]")
        );
    }
}
