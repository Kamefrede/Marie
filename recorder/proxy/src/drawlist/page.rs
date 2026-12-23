//! The settled page (`page` event): at each `_ms_page` and `_ms_pause` the next presented frame, folded small enough
//! that a whole route's 30,000 pages fit in a few MB. Each picture quad (`Sprite3D` textured draw outside the glyph
//! path) is its file's FNV-1a hash ([`name_hash`]), its projected rect in 1280x720 px to 1/256 px, its vertex alpha, its
//! blend and its vertex RGB; the glyphs are a count, their box (window units, as `dl_quad.dest`), a hash of every
//! glyph's rect and a count per fill and edge ARGB pair; `clear` is the frame clear's ARGB (moving-9).
//!
//! A page is `moving` when the frame after it folds differently: a `<layer>` pan or an animated picture that skip does
//! not end at once. A second page call before that frame leaves `moving` null; a page call followed by another before
//! any frame was presented is a record with `frame` null: that page was never on screen.
//!
//! Each record carries its key, so pages pair by name across runs: `label`, the last `[MALIE_LABEL]` log line's name
//! (null before the first); `message`, the last `FrameLayer_SendMessage` 224's message index (`_ms_message`); and
//! `segment`, the page calls since that message, from 0.

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

use crate::trace;

const SUBPIXEL: f64 = 256.0;
const VIEWPORT: [f64; 2] = [1280.0, 720.0];
const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0100_0000_01b3;

/// One picture quad as the page keeps it.
#[derive(Clone, PartialEq, Eq)]
pub struct Picture {
    /// The picture file's hash, a colour's for no texture; 0 for a texture no loader named (capture, blank).
    pub file: u64,
    /// Left, top, right, bottom in 1/256 px.
    pub rect: [i64; 4],
    /// The first vertex's diffuse alpha, 255 without one.
    pub alpha: u8,
    /// `D3DRS_TEXTUREFACTOR`'s alpha.
    pub factor: u8,
    /// `D3DRS_SRCBLEND`, `D3DRS_DESTBLEND`.
    pub blend: [u32; 2],
    /// The first vertex's diffuse RGB, white without one.
    pub tint: u32,
}

#[derive(Default, Clone, PartialEq)]
pub struct Fold {
    pub pictures: Vec<Picture>,
    pub glyphs: u32,
    /// Left, top, right, bottom of every glyph rect.
    pub glyph_box: Option<[f32; 4]>,
    pub glyph_hash: u64,
    /// Each glyph's fill and edge ARGB pair, with its count.
    pub glyph_colours: BTreeMap<(u32, u32), u32>,
    /// The frame clear's (`0x517106`) ARGB.
    pub clear: Option<u32>,
}

impl Fold {
    /// A glyph quad with no width is left out: the PC draws a 0x1 px quad for each blank glyph, and nothing shows.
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
    }

    pub fn json(&self) -> String {
        let pictures: Vec<String> = self
            .pictures
            .iter()
            .map(|picture| {
                let [left, top, right, bottom] = picture.rect;
                format!(
                    "[\"{:016x}\",{left},{top},{right},{bottom},{},{},{},{},\"{:06x}\"]",
                    picture.file,
                    picture.alpha,
                    picture.factor,
                    picture.blend[0],
                    picture.blend[1],
                    picture.tint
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
        format!(
            "\"pictures\":[{}],\"glyphs\":{},\"glyph_box\":{glyph_box},\"glyph_hash\":\"{:016x}\",\"glyph_colours\":{{{}}},\"clear\":{clear}",
            pictures.join(","),
            self.glyphs,
            self.glyph_hash,
            glyph_colours.join(","),
        )
    }

    /// `moving` weighs what moved before moving-9 added the colours and the clear, so a glyph's reveal fade under a
    /// still page leaves it still, as the records before it.
    fn moved(&self, after: &Self) -> bool {
        let tintless = |fold: &Self| -> Vec<Picture> {
            fold.pictures
                .iter()
                .map(|picture| Picture {
                    tint: 0,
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

/// A loader name's hash in the form our engine names the same file (`tools` `engine_pages::picture_hash`): lowercase,
/// `/` separators, no leading `./`, nothing from the first `@`.
pub fn name_hash(name: &str) -> u64 {
    let file = name.split('@').next().unwrap_or(name);
    let file = file.replace('\\', "/").to_lowercase();
    let file = file.strip_prefix("./").unwrap_or(&file);
    fnv(FNV_OFFSET, file.as_bytes())
}

/// An `XYZ` vertex through row-vector world, view and projection matrices to 1/256 px of the 1280x720 viewport.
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

/// Where a page call stands in the script.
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

struct State {
    /// D3D texture address to picture-file hash, from the loader's `dl_picture`.
    names: HashMap<usize, u64>,
    frame: Fold,
    /// The page call waiting for its frame: name, the page's ordinal and key.
    asked: Option<(&'static str, u32, Key)>,
    /// The page's frame, waiting for the frame after it.
    shown: Option<(&'static str, u32, Key, u32, Fold)>,
    count: u32,
    key: Key,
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
    with_state(|state| state.names.insert(texture, name_hash(name)));
}

/// A picture quad: `corners` are its untransformed `XYZ` vertices, `colour` its first vertex's ARGB diffuse (white
/// without one) and `factor` `D3DRS_TEXTUREFACTOR`'s alpha. A quad with no texture is a colour: its file is the hash of
/// `colour:rrggbb`, as our engine names its fill quads (pages-5: every file-0 quad of the route's pages was an untextured
/// black `Sprite3D`).
pub fn picture(
    texture: usize,
    corners: &[[f32; 3]],
    matrices: &[[f32; 16]; 3],
    colour: u32,
    factor: u8,
    blend: [u32; 2],
) {
    let [alpha, ..] = colour.to_be_bytes();
    let mut rect = [i64::MAX, i64::MAX, i64::MIN, i64::MIN];
    for &[x, y, z] in corners {
        let (x, y) = project(matrices, x, y, z);
        rect = [
            rect[0].min(x),
            rect[1].min(y),
            rect[2].max(x),
            rect[3].max(y),
        ];
    }
    with_state(|state| {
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
        });
    });
}

/// An engine log line: a label's start names the pages after it.
pub fn log_line(text: &str) {
    let Some((_, label)) = text.split_once("[MALIE_LABEL] : ") else {
        return;
    };
    with_state(|state| state.key.label = Some(label.trim().to_owned()));
}

/// A `FrameLayer_SendMessage` 224: the script starts message `index`.
pub fn message(index: u32) {
    with_state(|state| {
        state.key.message = Some(index);
        state.key.segment = 0;
    });
}

pub fn glyph(dest: [f32; 4], fill: u32, edge: u32) {
    with_state(|state| state.frame.glyph(dest, fill, edge));
}

/// The frame clear `0x517106` cleared the back buffer to `colour`.
pub fn clear(colour: u32) {
    with_state(|state| state.frame.clear = Some(colour));
}

/// The VM is about to call `name`: a page wait asks for the next frame.
pub fn call(name: &'static str) {
    with_state(|state| {
        state.count += 1;
        let count = state.count;
        if let Some((name, page, key, frame, fold)) = state.shown.take() {
            emit(name, page, &key, frame, &fold, None);
        }
        let key = state.key.clone();
        state.key.segment += 1;
        if let Some((name, page, key)) = state.asked.replace((name, count, key)) {
            trace::event(&format!(
                "\"ev\":\"page\",\"call\":{},\"page\":{page},{},\"frame\":null",
                trace::string(name),
                key.json()
            ));
        }
    });
}

/// A frame was presented: `frame` is its number.
pub fn frame_end(frame: u32) {
    with_state(|state| {
        let fold = core::mem::take(&mut state.frame);
        if let Some((name, page, key, at, shown)) = state.shown.take() {
            let moving = shown.moved(&fold);
            emit(name, page, &key, at, &shown, Some(moving));
        }
        if let Some((name, page, key)) = state.asked.take() {
            state.shown = Some((name, page, key, frame, fold));
        }
    });
}

fn emit(name: &str, page: u32, key: &Key, frame: u32, fold: &Fold, moving: Option<bool>) {
    let moving = moving.map_or_else(|| "null".to_owned(), |moving| moving.to_string());
    trace::event(&format!(
        "\"ev\":\"page\",\"call\":{},\"page\":{page},{},\"frame\":{frame},\"moving\":{moving},{}",
        trace::string(name),
        key.json(),
        fold.json()
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDENTITY: [f32; 16] = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ];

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

    /// A glyph fading in and a clear's colour are recorded but leave a page still, as `moving` read before moving-9.
    #[test]
    fn colours_are_recorded_and_do_not_move_a_page() {
        let mut shown = Fold::default();
        shown.glyph([10.0, 20.0, 30.0, 40.0], 0x8000_0000, 0x80ff_ffff);
        let mut after = Fold::default();
        after.glyph([10.0, 20.0, 30.0, 40.0], 0xff00_0000, 0xffff_ffff);
        after.clear = Some(0xff00_0000);
        assert!(!shown.moved(&after));
        assert!(
            after
                .json()
                .ends_with("\"glyph_colours\":{\"ff000000/ffffffff\":1},\"clear\":\"ff000000\"")
        );
        after.glyph([30.0, 20.0, 50.0, 41.0], 0xff00_0000, 0xffff_ffff);
        assert!(shown.moved(&after));
    }
}
