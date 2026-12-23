//! `tools page-diff <pc.jsonl> <ours.jsonl>`: compares settled pages, the recorder's `page` records
//! (`recorder/proxy/src/drawlist/page.rs`) against the same records from our engine.
//!
//! A page is paired by its label, message id and segment when both records carry them, else by its ordinal among
//! the shown pages (records with a `frame`) of each run: both runs start at one place and take the same picks.
//! Pictures pair by file hash, in order within one file. A rect edge 1 px or less apart and an alpha 1 of 255 or
//! less apart pass. Alpha compares as the vertex alpha times the texture-factor alpha: our engine has one colour
//! alpha and writes a factor of 255. A record whose `glyphs` is null (ours, before glyphs are laid out) has no glyph
//! findings. Our pages in labels the PC never reached, or past its last page, are counted, not findings: the PC's run
//! stops earlier. A key
//! ours records more than once is its own finding. Findings are counted by kind; each kind lists its labels and its
//! first three pages, the pages the PC marks still first: on a page the PC marks `moving` a fade or pan runs under it,
//! so what stays there is a tween's phase within a PC frame or two.
//!
//! Pictures also compare by order: two that overlap and that both pages draw, in the other order, are a `picture
//! order` finding ([`reordered`]). A glyph page whose count and box agree compares its rect hash (`glyph rects`). The
//! fields moving-9 added, each picture's tint, the glyph fill and edge colours and the display clear, compare where
//! both records carry them, so older records still read.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;

use serde_json::Value;

/// Rects are in 1/256 px.
const PIXEL: i64 = 256;
const ALPHA_TOLERANCE: i64 = 1;
const SHOWN: usize = 3;
/// Pictures pair for their order by their top-left to 2 px (512 in 1/256 px).
const ORDER_GRID: i64 = 512;

/// A picture's file, its top-left on the order grid and its count there.
type OrderKey = (String, i64, i64, usize);

#[derive(Debug, Clone, PartialEq, Eq)]
struct Picture {
    file: String,
    rect: [i64; 4],
    alpha: i64,
    factor: i64,
    blend: [i64; 2],
    /// The vertex RGB, `rrggbb`; `None` in records before moving-9.
    tint: Option<String>,
    /// From moving-10 on, `None` before and where a side does not know it: the texture part shown in texels to
    /// 1/256, the turn and mirror (0 upright), stage 0's sampling and the blend op, alpha test, colour write, alpha reference and alpha function.
    uv: Option<[i64; 4]>,
    turn: Option<i64>,
    sampling: Option<[i64; 3]>,
    states: Option<[i64; 5]>,
}

/// One line of glyphs: its rects' hash, its box and its glyph count.
type GlyphLine = (String, [f64; 4], i64);

#[derive(Debug, Clone, PartialEq)]
struct Page {
    /// Label, message id and segment, when the record carries them.
    key: Option<(String, i64, i64)>,
    ordinal: usize,
    pictures: Vec<Picture>,
    /// `None` where the record lays out no glyphs.
    glyphs: Option<i64>,
    glyph_box: Option<[f64; 4]>,
    /// A hash of every glyph rect in draw order.
    glyph_hash: Option<String>,
    /// A count per glyph fill and edge ARGB pair; `None` in records before moving-9.
    glyph_colours: Option<BTreeMap<String, i64>>,
    /// The display clear's ARGB; `None` in records before moving-9 and where no clear ran.
    clear: Option<String>,
    /// `None` in records before moving-10.
    glyph_lines: Option<Vec<GlyphLine>>,
    /// Each capture target drawn into: its draw count and their box. Ours counts tiles where the PC draws one quad
    /// per picture, so only the targets and their boxes compare. `None` before moving-10.
    captures: Option<Vec<[i64; 5]>>,
    /// The PC's record marks the frame after it folded differently: a fade or pan was running under the page.
    moving: bool,
    /// The frame the record folded.
    frame: Option<i64>,
}

impl Page {
    fn place(&self) -> String {
        self.key.as_ref().map_or_else(
            || format!("page {}", self.ordinal),
            |(label, message, segment)| format!("{label} message {message} segment {segment}"),
        )
    }

    fn label(&self) -> String {
        self.key
            .as_ref()
            .map_or_else(|| "?".to_owned(), |(label, _, _)| label.clone())
    }
}

/// The recorder's names of an untextured quad, `colour:rrggbb` (FNV-1a 64): black, white and red. Ours draws one
/// clipped to the display, the PC a page-size quad, so both clip before a place compares (pages-10's `causes.py`).
const COLOURS: [&str; 3] = ["8ac7b3f360f0ee5d", "4cc02a2422b9b97d", "372f24a74887663d"];
const DISPLAY: [i64; 2] = [1280 * PIXEL, 720 * PIXEL];

/// A picture wholly outside the display shows nothing: the PC draws some (moving-11: `r_6_6_h` 8423-8425 past the
/// left edge, `ka_9_ka_09_d` 16799.1 past the right), ours culls them.
fn on_display(picture: &Picture) -> bool {
    let [left, top, right, bottom] = picture.rect;
    left.min(right) < DISPLAY[0]
        && left.max(right) > 0
        && top.min(bottom) < DISPLAY[1]
        && top.max(bottom) > 0
}

fn picture(value: &Value) -> Option<Picture> {
    let list = value.as_array()?;
    let number = |at: usize| list.get(at).and_then(Value::as_i64);
    let file = list.first()?.as_str()?.to_owned();
    let mut rect = [number(1)?, number(2)?, number(3)?, number(4)?];
    if COLOURS.contains(&file.as_str()) {
        rect = [
            rect[0].clamp(0, DISPLAY[0]),
            rect[1].clamp(0, DISPLAY[1]),
            rect[2].clamp(0, DISPLAY[0]),
            rect[3].clamp(0, DISPLAY[1]),
        ];
    }
    Some(Picture {
        file,
        rect,
        alpha: number(5)?,
        factor: number(6)?,
        blend: [number(7)?, number(8)?],
        tint: list.get(9).and_then(Value::as_str).map(str::to_owned),
        uv: numbers(list.get(10)),
        turn: list.get(11).and_then(Value::as_i64),
        sampling: numbers(list.get(12)),
        states: numbers(list.get(13)),
    })
}

fn numbers<const N: usize>(value: Option<&Value>) -> Option<[i64; N]> {
    let list: Vec<i64> = value?
        .as_array()?
        .iter()
        .map(Value::as_i64)
        .collect::<Option<_>>()?;
    list.try_into().ok()
}

fn glyph_line(value: &Value) -> Option<GlyphLine> {
    let list = value.as_array()?;
    let edges: Vec<f64> = list
        .get(1..5)?
        .iter()
        .map(Value::as_f64)
        .collect::<Option<_>>()?;
    Some((
        list.first()?.as_str()?.to_owned(),
        edges.try_into().ok()?,
        list.get(5)?.as_i64()?,
    ))
}

fn page(event: &Value, ordinal: usize) -> Option<Page> {
    let key = match (
        event["label"].as_str(),
        event["message"].as_i64(),
        event["segment"].as_i64(),
    ) {
        (Some(label), Some(message), Some(segment)) => Some((label.to_owned(), message, segment)),
        _ => None,
    };
    let pictures = event["pictures"]
        .as_array()?
        .iter()
        .map(picture)
        .collect::<Option<Vec<_>>>()?
        .into_iter()
        .filter(on_display)
        .collect();
    let glyph_box = event["glyph_box"].as_array().and_then(|list| {
        let numbers: Vec<f64> = list.iter().filter_map(Value::as_f64).collect();
        <[f64; 4]>::try_from(numbers).ok()
    });
    Some(Page {
        key,
        ordinal,
        pictures,
        glyphs: event["glyphs"].as_i64(),
        glyph_box,
        glyph_hash: event["glyph_hash"].as_str().map(str::to_owned),
        glyph_colours: event["glyph_colours"].as_object().map(|counts| {
            counts
                .iter()
                .map(|(colours, count)| (colours.clone(), count.as_i64().unwrap_or(0)))
                .collect()
        }),
        clear: event["clear"].as_str().map(str::to_owned),
        captures: event["captures"]
            .as_array()
            .and_then(|targets| targets.iter().map(|target| numbers(Some(target))).collect()),
        glyph_lines: event["glyph_lines"]
            .as_array()
            .and_then(|lines| lines.iter().map(glyph_line).collect()),
        moving: event["moving"] == true,
        frame: event["frame"].as_i64(),
    })
}

fn parse(text: &str) -> Vec<Page> {
    text.lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|event| event["ev"] == "page" && !event["frame"].is_null())
        .enumerate()
        .filter_map(|(ordinal, event)| page(&event, ordinal))
        .collect()
}

/// One of ours' frames, `tools page-fold --frames`'s `frame` record: its number, time in ms and pictures.
struct Frame {
    number: i64,
    ms: f64,
    pictures: Vec<Picture>,
}

fn frames(text: &str) -> Vec<Frame> {
    text.lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|event| event["ev"] == "frame")
        .filter_map(|event| {
            Some(Frame {
                number: event["frame"].as_i64()?,
                ms: event["ms"].as_f64()?,
                pictures: event["pictures"]
                    .as_array()?
                    .iter()
                    .map(picture)
                    .collect::<Option<Vec<_>>>()?
                    .into_iter()
                    .filter(on_display)
                    .collect(),
            })
        })
        .collect()
}

/// What a picture finding holds for the clock to test: the PC's picture, or the PC's count of a file's copies.
#[derive(Debug, Clone)]
enum Probe {
    Value(Box<Picture>),
    Count(String, usize),
}

/// One finding: its kind, the page it was found on, and for a picture finding its probe and ours' page frame.
type Finding = (&'static str, Page, Option<(Probe, Option<i64>)>);

/// A PC frame at 60 Hz and the PC's largest load (pages-12 item 3, 999 ms), in ms.
const PC_FRAME_MS: f64 = 17.0;
const LOAD_MS: f64 = 1000.0;

/// moving-1's clock (`classify.py`, moved here in moving-11): a picture finding is the clock when ours' own frames
/// hold the PC's value at a time d from ours' page with -17 <= d <= 1000 ms, the PC's phase later by its load. A
/// place or alpha may lie between two of ours' frames, at one fraction for every edge that moves.
fn is_clock(kind: &str, probe: &Probe, page_frame: i64, frames: &[Frame]) -> bool {
    let Some(at) = frames.iter().position(|frame| frame.number == page_frame) else {
        return false;
    };
    let start = frames[at].ms;
    let within = |ms: f64| (-PC_FRAME_MS..=LOAD_MS).contains(&(ms - start));
    let window: Vec<&Frame> = frames
        .iter()
        .filter(|frame| (-LOAD_MS..=LOAD_MS + 100.0).contains(&(frame.ms - start)))
        .collect();
    let copies = |frame: &Frame, file: &str| -> Vec<Picture> {
        frame
            .pictures
            .iter()
            .filter(|picture| picture.file == file)
            .cloned()
            .collect()
    };
    match probe {
        Probe::Count(file, count) => window.iter().any(|frame| {
            let shown = copies(frame, file).len();
            within(frame.ms)
                && if kind == "picture only on the PC" {
                    shown >= *count
                } else {
                    shown <= *count
                }
        }),
        Probe::Value(pc) if kind == "picture turn" => {
            let turns = |frame: &Frame| -> Vec<Option<i64>> {
                copies(frame, &pc.file)
                    .iter()
                    .map(|picture| picture.turn)
                    .collect()
            };
            let shown = window
                .iter()
                .any(|frame| within(frame.ms) && turns(frame).contains(&pc.turn));
            // A cycling SVG's cell shorter than ours' frame passes between two of ours' frames, as a place or an
            // alpha does (main-27: the `noise` SVG's flip 1 lasts under one of ours' 33 ms frames, so ours draws
            // it on 8 of 91 frames and the PC on 4 of 11 pages): the turn is the clock when ours' turn changes
            // between two frames there and the PC's turn is one ours draws.
            let cycling = window.windows(2).any(|pair| {
                let (from, to) = (turns(pair[0]), turns(pair[1]));
                (within(pair[0].ms) || within(pair[1].ms))
                    && !from.is_empty()
                    && !to.is_empty()
                    && from != to
            });
            shown || cycling && frames.iter().any(|frame| turns(frame).contains(&pc.turn))
        }
        Probe::Value(pc) => {
            let values = |picture: &Picture| -> Vec<i64> {
                if kind == "picture alpha" {
                    vec![picture.alpha * picture.factor / 255]
                } else {
                    picture.rect.to_vec()
                }
            };
            let tolerance = if kind == "picture alpha" {
                ALPHA_TOLERANCE
            } else {
                PIXEL
            };
            // A fade's copies pair across frames by rect too: when copies come and go between frames, the n-th
            // copy of one frame is not the n-th of the next (moving-11: a white quad's staggered fade, 13 to 22).
            let near = |a: &Picture, b: &Picture| {
                a.rect
                    .iter()
                    .zip(&b.rect)
                    .all(|(x, y)| (x - y).abs() <= PIXEL)
            };
            window.windows(2).any(|pair| {
                let (a, b) = (pair[0], pair[1]);
                let (from, to) = (copies(a, &pc.file), copies(b, &pc.file));
                let by_index = from.iter().zip(&to);
                let by_rect = from.iter().flat_map(|qa| {
                    to.iter()
                        .filter(move |qb| kind == "picture alpha" && near(qa, pc) && near(qb, pc))
                        .map(move |qb| (qa, qb))
                });
                by_index.chain(by_rect).any(|(qa, qb)| {
                    on_segment(&values(pc), &values(qa), &values(qb), tolerance)
                        .is_some_and(|fraction| within(fraction.mul_add(b.ms - a.ms, a.ms)))
                })
            })
        }
    }
}

/// The fraction of the way from `a` to `b` at which every value of `p` lies, within `tolerance`; `None` when a value
/// lies outside or the edges that move disagree by over a quarter.
#[allow(
    clippy::cast_precision_loss,
    reason = "rects in 1/256 px and alphas are far below 2^52"
)]
fn on_segment(p: &[i64], a: &[i64], b: &[i64], tolerance: i64) -> Option<f64> {
    let mut fractions = Vec::new();
    for ((&x, &y), &z) in a.iter().zip(b).zip(p) {
        if z < x.min(y) - tolerance || z > x.max(y) + tolerance {
            return None;
        }
        if (y - x).abs() > tolerance {
            fractions.push((z - x) as f64 / (y - x) as f64);
        }
    }
    if fractions.is_empty() {
        return Some(0.0);
    }
    let low = fractions.iter().copied().fold(f64::INFINITY, f64::min);
    let high = fractions.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    if high - low > 0.25 {
        return None;
    }
    Some((fractions.iter().sum::<f64>() / fractions.len() as f64).clamp(0.0, 1.0))
}

/// Pairs each file's copies by place and judges every field both records carry.
fn compare_pictures(pc: &Page, ours: &Page, found: &mut impl FnMut(&'static str, Option<Probe>)) {
    let mut by_file: BTreeMap<&str, (Vec<&Picture>, Vec<&Picture>)> = BTreeMap::new();
    for picture in &pc.pictures {
        by_file.entry(&picture.file).or_default().0.push(picture);
    }
    for picture in &ours.pictures {
        by_file.entry(&picture.file).or_default().1.push(picture);
    }
    for (theirs, mine) in by_file.values() {
        let file = theirs
            .first()
            .or_else(|| mine.first())
            .map_or(String::new(), |picture| picture.file.clone());
        if theirs.len() > mine.len() {
            found(
                "picture only on the PC",
                Some(Probe::Count(file.clone(), theirs.len())),
            );
        }
        if mine.len() > theirs.len() {
            found(
                "picture only in ours",
                Some(Probe::Count(file, theirs.len())),
            );
        }
        for (a, b) in by_place(theirs, mine) {
            if a.rect
                .iter()
                .zip(&b.rect)
                .any(|(x, y)| (x - y).abs() > PIXEL)
            {
                found(
                    "picture place or size",
                    Some(Probe::Value(Box::new((*a).clone()))),
                );
            }
            let shown = |picture: &Picture| picture.alpha * picture.factor / 255;
            if (shown(a) - shown(b)).abs() > ALPHA_TOLERANCE {
                found("picture alpha", Some(Probe::Value(Box::new((*a).clone()))));
            }
            if a.blend != b.blend {
                found("picture blend", None);
            }
            if a.tint.is_some() && b.tint.is_some() && a.tint != b.tint {
                found("picture tint", None);
            }
            let uv_apart = match (a.uv, b.uv) {
                (Some(a), Some(b)) => a.iter().zip(&b).any(|(x, y)| (x - y).abs() > PIXEL),
                _ => false,
            };
            if uv_apart {
                found("picture texture part", None);
            }
            if a.turn.is_some() && b.turn.is_some() && a.turn != b.turn {
                found("picture turn", Some(Probe::Value(Box::new((*a).clone()))));
            }
            if a.sampling.is_some() && b.sampling.is_some() && a.sampling != b.sampling {
                found("picture sampling", None);
            }
            if a.states.is_some() && b.states.is_some() && drawn_states(a) != drawn_states(b) {
                found("picture states", None);
            }
        }
    }
}

fn compare(pc: &Page, ours: &Page, findings: &mut Vec<Finding>) {
    let mut found = |kind: &'static str, probe: Option<Probe>| {
        findings.push((kind, pc.clone(), probe.map(|probe| (probe, ours.frame))));
    };
    compare_pictures(pc, ours, &mut found);
    if reordered(pc, ours) {
        found("picture order", None);
    }
    if pc.clear.is_some() && ours.clear.is_some() && pc.clear != ours.clear {
        found("clear colour", None);
    }
    if let (Some(a), Some(b)) = (&pc.captures, &ours.captures) {
        if a.len() != b.len() {
            found("capture count", None);
        } else if a.iter().zip(b).any(|(a, b)| {
            a[1..]
                .iter()
                .zip(&b[1..])
                .any(|(x, y)| (x - y).abs() > PIXEL)
        }) {
            found("capture place", None);
        }
    }
    if pc.glyphs.is_none() || ours.glyphs.is_none() {
        return;
    }
    if pc.glyphs != ours.glyphs {
        found("glyph count", None);
    }
    let boxes_apart = match (pc.glyph_box, ours.glyph_box) {
        (Some(a), Some(b)) => a.iter().zip(&b).any(|(x, y)| (x - y).abs() > 1.0),
        (a, b) => a.is_some() != b.is_some(),
    };
    if boxes_apart {
        found("glyph box", None);
    }
    if pc.glyphs == ours.glyphs && !boxes_apart && pc.glyph_hash != ours.glyph_hash {
        found("glyph rects", None);
    }
    if let (Some(a), Some(b)) = (&pc.glyph_lines, &ours.glyph_lines)
        && pc.glyphs == ours.glyphs
        && !boxes_apart
        && lines_apart(a, b)
    {
        found("glyph line", None);
    }
    if let (Some(a), Some(b)) = (&pc.glyph_colours, &ours.glyph_colours)
        && colours_apart(a, b)
    {
        found("glyph colours", None);
    }
}

/// Whether two pages' glyph colours (`fill/edge` ARGB to a count) differ past one alpha step a colour: the PC
/// records some pages with the last glyph's fade at 0xfe where ours holds 0xff (pages-last: 76 of 76 glyph colour
/// findings on g-078, g-079, g-083, `glyph-fe.py`), as pictures pass within `ALPHA_TOLERANCE`.
fn colours_apart(pc: &BTreeMap<String, i64>, ours: &BTreeMap<String, i64>) -> bool {
    let glyphs = |counts: &BTreeMap<String, i64>| -> Option<Vec<[u32; 2]>> {
        let mut glyphs = Vec::new();
        for (pair, &count) in counts {
            let (fill, edge) = pair.split_once('/')?;
            let glyph = [
                u32::from_str_radix(fill, 16).ok()?,
                u32::from_str_radix(edge, 16).ok()?,
            ];
            glyphs.extend(std::iter::repeat_n(glyph, usize::try_from(count).ok()?));
        }
        glyphs.sort_unstable();
        Some(glyphs)
    };
    let (Some(a), Some(b)) = (glyphs(pc), glyphs(ours)) else {
        return pc != ours;
    };
    let alpha = |colour: u32| i64::from(colour >> 24);
    let apart = |p: u32, o: u32| {
        p & 0x00ff_ffff != o & 0x00ff_ffff || (alpha(p) - alpha(o)).abs() > ALPHA_TOLERANCE
    };
    a.len() != b.len()
        || a.iter()
            .zip(&b)
            .any(|(x, y)| apart(x[0], y[0]) || apart(x[1], y[1]))
}

/// A picture's states as they draw: under a source-alpha blend (D3D9 `SRCALPHA`, 5) a texel of alpha 0 adds nothing,
/// so the PC's alpha test that drops only those (on, reference 1, `GREATEREQUAL` 7: moving-11 row 125) draws as no
/// test (off, reference 0, `ALWAYS` 8), as ours draws (pages-last: every picture of g-083 on both sides).
fn drawn_states(picture: &Picture) -> Option<[i64; 5]> {
    let [op, test, write, reference, function] = picture.states?;
    let drops_only_clear = test == 1 && reference == 1 && function == 7;
    if picture.blend[0] == 5 && drops_only_clear {
        return Some([op, 0, write, 0, 8]);
    }
    picture.states
}

/// A file's copies pair by place: the nearest pair of rects first, ties in draw order. Paired in draw order, one
/// file drawn several times a page reads its copies' fields crossed (moving-11: l-061's 20 turn findings).
fn by_place<'a>(pc: &[&'a Picture], ours: &[&'a Picture]) -> Vec<(&'a Picture, &'a Picture)> {
    let distance = |a: &Picture, b: &Picture| -> i64 {
        a.rect.iter().zip(&b.rect).map(|(x, y)| (x - y).abs()).sum()
    };
    let mut candidates: Vec<(i64, usize, usize)> = pc
        .iter()
        .enumerate()
        .flat_map(|(i, a)| {
            ours.iter()
                .enumerate()
                .map(move |(j, b)| (distance(a, b), i, j))
        })
        .collect();
    candidates.sort_unstable();
    let mut pc_used = vec![false; pc.len()];
    let mut ours_used = vec![false; ours.len()];
    let mut pairs = Vec::new();
    for (_, i, j) in candidates {
        if pc_used[i] || ours_used[j] {
            continue;
        }
        pc_used[i] = true;
        ours_used[j] = true;
        pairs.push((pc[i], ours[j]));
    }
    pairs
}

/// Lines of the same count whose rects differ, or whose boxes sit over a pixel apart; or a different count of lines.
fn lines_apart(pc: &[GlyphLine], ours: &[GlyphLine]) -> bool {
    pc.len() != ours.len()
        || pc.iter().zip(ours).any(|(a, b)| {
            a.0 != b.0 || a.2 != b.2 || a.1.iter().zip(&b.1).any(|(x, y)| (x - y).abs() > 1.0)
        })
}

/// Two pictures both pages draw, overlapping, in the other order. A picture is keyed by its file, its top-left to
/// 2 px and its count at that key, so a file drawn on more items on one side still pairs by place (moving-8's
/// `order2.py`: keyed by file alone, 73 of 296 pages read as reordered).
fn reordered(pc: &Page, ours: &Page) -> bool {
    let keyed = |page: &Page| -> Vec<(OrderKey, [i64; 4])> {
        let mut counts: BTreeMap<(String, i64, i64), usize> = BTreeMap::new();
        page.pictures
            .iter()
            .map(|picture| {
                let near = |edge: i64| (edge + ORDER_GRID / 2).div_euclid(ORDER_GRID);
                let place = (
                    picture.file.clone(),
                    near(picture.rect[0]),
                    near(picture.rect[1]),
                );
                let count = counts.entry(place.clone()).or_default();
                *count += 1;
                ((place.0, place.1, place.2, *count), picture.rect)
            })
            .collect()
    };
    let at: BTreeMap<_, usize> = keyed(ours)
        .into_iter()
        .enumerate()
        .map(|(index, (key, _))| (key, index))
        .collect();
    let shared: Vec<(usize, [i64; 4])> = keyed(pc)
        .into_iter()
        .filter_map(|(key, rect)| Some((*at.get(&key)?, rect)))
        .collect();
    let overlap =
        |a: [i64; 4], b: [i64; 4]| a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3];
    shared.iter().enumerate().any(|(index, &(first, a))| {
        shared[index + 1..]
            .iter()
            .any(|&(later, b)| first > later && overlap(a, b))
    })
}

fn report(pc: &[Page], ours: &[Page], frames: &[Frame]) -> String {
    let mut findings = Vec::new();
    let keyed = pc.iter().chain(ours).all(|page| page.key.is_some());
    let mut paired = 0;
    let mut beyond = 0;
    if keyed {
        let mut mine: BTreeMap<_, _> = BTreeMap::new();
        for page in ours {
            if mine.insert(page.key.clone(), page).is_some() {
                findings.push(("key repeated in ours", page.clone(), None));
            }
        }
        let theirs: BTreeSet<_> = pc.iter().map(|page| page.key.clone()).collect();
        let reached: BTreeSet<String> = pc.iter().map(Page::label).collect();
        let last = pc.last().and_then(|page| page.key.clone());
        for page in pc {
            match mine.get(&page.key) {
                Some(other) => {
                    paired += 1;
                    compare(page, other, &mut findings);
                }
                None => findings.push(("page only on the PC", page.clone(), None)),
            }
        }
        for page in mine.values().filter(|page| !theirs.contains(&page.key)) {
            let after_last = match (&last, &page.key) {
                (
                    Some((label, message, segment)),
                    Some((page_label, page_message, page_segment)),
                ) => {
                    let further = (page_message, page_segment) > (message, segment);
                    label == page_label && further
                }
                _ => false,
            };
            if reached.contains(&page.label()) && !after_last {
                findings.push(("page only in ours", (*page).clone(), None));
            } else {
                beyond += 1;
            }
        }
    } else {
        for (a, b) in pc.iter().zip(ours) {
            paired += 1;
            compare(a, b, &mut findings);
        }
        for page in pc.iter().skip(ours.len()) {
            findings.push(("page only on the PC", page.clone(), None));
        }
        for page in ours.iter().skip(pc.len()) {
            findings.push(("page only in ours", page.clone(), None));
        }
    }
    let (clock, findings): (Vec<Finding>, Vec<Finding>) =
        findings.into_iter().partition(|(kind, _, probe)| {
            probe.as_ref().is_some_and(|(probe, frame)| {
                frame.is_some_and(|frame| is_clock(kind, probe, frame, frames))
            })
        });
    let mut kinds: BTreeMap<(bool, &str), Vec<&Page>> = BTreeMap::new();
    for (kind, page, _) in &findings {
        kinds.entry((page.moving, kind)).or_default().push(page);
    }
    let mut clocks: BTreeMap<(bool, &str), usize> = BTreeMap::new();
    for (kind, page, _) in &clock {
        *clocks.entry((page.moving, kind)).or_default() += 1;
    }
    let mut out = format!(
        "pages: PC {}, ours {}, paired {paired} by {}\n",
        pc.len(),
        ours.len(),
        if keyed {
            "label, message and segment"
        } else {
            "ordinal"
        }
    );
    let with_findings = findings
        .iter()
        .map(|(_, page, _)| page.ordinal)
        .collect::<BTreeSet<_>>();
    let _ = writeln!(out, "pages with a finding: {}", with_findings.len());
    let _ = writeln!(out, "our pages past the PC's run: {beyond}");
    for ((moving, kind), count) in &clocks {
        let page = if *moving { "moving" } else { "still" };
        let _ = writeln!(out, "the clock, {page}: {kind} {count}");
    }
    out.push_str("page\tkind\tfindings\tlabels\tfirst pages\n");
    for ((moving, kind), pages) in &kinds {
        let page = if *moving { "moving" } else { "still" };
        let labels: BTreeSet<String> = pages.iter().map(|page| page.label()).collect();
        let first: Vec<String> = pages.iter().take(SHOWN).map(|page| page.place()).collect();
        let _ = writeln!(
            out,
            "{page}\t{kind}\t{}\t{}\t{}",
            pages.len(),
            labels.into_iter().collect::<Vec<_>>().join(","),
            first.join("; ")
        );
    }
    out
}

pub fn main(args: &[String]) -> Result<(), String> {
    let (pc, ours, frames_path) = match args {
        [pc, ours] => (pc, ours, None),
        [flag, frames, pc, ours] if flag == "--frames" => (pc, ours, Some(frames)),
        _ => {
            return Err(
                "usage: tools page-diff [--frames <ours-frames.jsonl>] <pc.jsonl> <ours.jsonl>"
                    .to_owned(),
            );
        }
    };
    let read = |path: &str| {
        std::fs::read_to_string(Path::new(path)).map_err(|error| format!("{path}: {error}"))
    };
    let frames = match frames_path {
        Some(path) => frames(&read(path)?),
        None => Vec::new(),
    };
    print!(
        "{}",
        report(&parse(&read(pc)?), &parse(&read(ours)?), &frames)
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = r#"{"ev":"page","call":"_ms_page","page":1,"frame":5,"moving":false,"pictures":[["00000000000000aa",0,0,327680,184320,255,255,5,6]],"glyphs":2,"glyph_box":[10,20,50,41],"glyph_hash":"0"}"#;

    #[test]
    fn equal_runs_have_no_findings_and_a_moved_picture_and_a_lost_glyph_are_found() {
        let pc = parse(&format!("{PAGE}\n{PAGE}\n"));
        let same = report(&pc, &parse(&format!("{PAGE}\n{PAGE}\n")), &[]);
        assert!(same.contains("paired 2 by ordinal"));
        assert!(same.contains("pages with a finding: 0"));

        let moved = PAGE
            .replace("327680", "328000")
            .replace("\"glyphs\":2", "\"glyphs\":1");
        let shifted_within_a_pixel = PAGE.replace("327680", "327900");
        let ours = parse(&format!("{shifted_within_a_pixel}\n{moved}\n"));
        let found = report(&pc, &ours, &[]);
        assert!(found.contains("pages with a finding: 1"));
        assert!(found.contains("picture place or size\t1\t?\tpage 1"));
        assert!(found.contains("glyph count\t1"));
    }

    #[test]
    fn an_unshown_page_is_not_paired_and_an_extra_page_is_found() {
        let unshown = r#"{"ev":"page","call":"_ms_page","page":2,"frame":null}"#;
        let pc = parse(&format!("{PAGE}\n{unshown}\n"));
        let found = report(&pc, &parse(&format!("{PAGE}\n{PAGE}\n")), &[]);
        assert!(found.contains("pages: PC 1, ours 2, paired 1"));
        assert!(found.contains("page only in ours\t1"));
    }

    #[test]
    fn keys_pair_alpha_compares_shown_and_ours_past_the_pcs_labels_are_counted() {
        let keyed = PAGE.replace(
            "\"page\":1,",
            "\"page\":1,\"label\":\"a\",\"message\":7,\"segment\":0,",
        );
        let pc = parse(&keyed.replace(",255,255,5,6]", ",255,128,5,6]"));
        let ours_page = keyed
            .replace(",255,255,5,6]", ",128,255,5,6]")
            .replace("\"glyphs\":2", "\"glyphs\":null");
        let elsewhere = ours_page.replace("\"label\":\"a\"", "\"label\":\"b\"");
        let found = report(
            &pc,
            &parse(&format!("{ours_page}\n{ours_page}\n{elsewhere}\n")),
            &[],
        );
        assert!(found.contains("paired 1 by label, message and segment"));
        assert!(found.contains("our pages past the PC's run: 1"));
        assert!(found.contains("key repeated in ours\t1"));
        assert!(!found.contains("picture alpha"));
        assert!(!found.contains("glyph"));
    }

    #[test]
    fn a_finding_on_a_page_the_pc_marks_moving_is_counted_after_the_still_ones() {
        let moving = PAGE.replace("\"moving\":false", "\"moving\":true");
        let pc = parse(&format!("{moving}\n{PAGE}\n"));
        let faded = PAGE.replace(",255,255,5,6]", ",100,255,5,6]");
        let found = report(&pc, &parse(&format!("{faded}\n{faded}\n")), &[]);
        let still = found.find("still\tpicture alpha\t1\t").unwrap();
        let moved = found.find("moving\tpicture alpha\t1\t").unwrap();
        assert!(still < moved);
    }

    /// Two overlapping pictures drawn the other way round are found; apart, or with one file drawn twice on one side,
    /// they are not (moving-8: 223 pages drew two pictures the wrong way round and no tool said so).
    #[test]
    fn overlapping_pictures_in_the_other_order_are_found() {
        let back = r#"["00000000000000aa",0,0,327680,184320,255,255,5,6]"#;
        let front = r#"["00000000000000bb",25600,25600,51200,51200,255,255,5,6]"#;
        let apart = r#"["00000000000000cc",256000,25600,281600,51200,255,255,5,6]"#;
        let with = |pictures: &[&str]| {
            PAGE.replace(
                &format!(
                    "[{}]",
                    r#"["00000000000000aa",0,0,327680,184320,255,255,5,6]"#
                ),
                &format!("[{}]", pictures.join(",")),
            )
        };
        let pc = parse(&with(&[back, front, apart]));
        let swapped = report(&pc, &parse(&with(&[front, back, apart])), &[]);
        assert!(swapped.contains("picture order\t1"));
        let apart_swapped = report(&pc, &parse(&with(&[back, apart, front])), &[]);
        assert!(!apart_swapped.contains("picture order"));
        let second_back = r#"["00000000000000aa",128000,0,327680,184320,255,255,5,6]"#;
        let more = report(&pc, &parse(&with(&[second_back, back, front, apart])), &[]);
        assert!(!more.contains("picture order"));
    }

    /// Fields moving-9 added: each is judged when both records carry it, and an older record without them is read.
    #[test]
    fn glyph_rects_and_colours_tint_and_the_clear_are_judged() {
        let new = PAGE.replace("255,5,6]", r#"255,5,6,"ffffff"]"#).replace(
            r#""glyph_hash":"0""#,
            r#""glyph_hash":"0","glyph_colours":{"ff000000/ffffffff":2},"clear":"ff000000""#,
        );
        let pc = parse(&new);
        assert!(report(&pc, &parse(&new), &[]).contains("pages with a finding: 0"));
        assert!(report(&pc, &parse(PAGE), &[]).contains("pages with a finding: 0"));
        let ours = new
            .replace(r#""ffffff"]"#, r#""808080"]"#)
            .replace(r#""glyph_hash":"0""#, r#""glyph_hash":"1""#)
            .replace("ff000000/ffffffff", "ff000000/ff000000")
            .replace(r#""clear":"ff000000""#, r#""clear":"ffffffff""#);
        let found = report(&pc, &parse(&ours), &[]);
        for kind in [
            "picture tint",
            "glyph rects",
            "glyph colours",
            "clear colour",
        ] {
            assert!(found.contains(&format!("{kind}\t1")), "{kind}: {found}");
        }
    }

    /// A colour quad compares on the display only: the PC's page-size black quad and ours clipped to the display agree.
    #[test]
    fn a_colour_quad_compares_clipped_to_the_display() {
        let black = |rect: &str| {
            PAGE.replace(
                r#""00000000000000aa",0,0,327680,184320"#,
                &format!(r#""8ac7b3f360f0ee5d",{rect}"#),
            )
        };
        let pc = parse(&black("-399360,-61440,419840,552960"));
        let ours = parse(&black("0,0,327680,184320"));
        assert!(report(&pc, &ours, &[]).contains("pages with a finding: 0"));
        let short = parse(&black("0,0,327680,100000"));
        assert!(report(&pc, &short, &[]).contains("picture place or size\t1"));
    }

    #[test]
    fn texture_part_turn_sampling_states_glyph_lines_and_captures_are_judged() {
        let new = PAGE
            .replace(
                "255,5,6]",
                r#"255,5,6,"ffffff",[0,0,2560,1280],0,[2,2,0],[1,0,15,0,8]]"#,
            )
            .replace(
                r#""glyph_hash":"0""#,
                r#""glyph_hash":"0","glyph_lines":[["a",10,20,50,41,2]],"captures":[[1,0,0,512,512]]"#,
            );
        let pc = parse(&new);
        assert!(report(&pc, &parse(&new), &[]).contains("pages with a finding: 0"));
        assert!(report(&pc, &parse(PAGE), &[]).contains("pages with a finding: 0"));
        let unknown = new
            .replace("[2,2,0]", "null")
            .replace("[0,0,2560,1280]", "null");
        assert!(report(&pc, &parse(&unknown), &[]).contains("pages with a finding: 0"));
        let ours = new
            .replace("[0,0,2560,1280],0,", "[0,0,2560,768],2,")
            .replace("[2,2,0]", "[1,1,0]")
            .replace("[1,0,15,0,8]", "[1,1,15,0,8]")
            .replace(r#"["a",10"#, r#"["b",10"#)
            .replace("[[1,0,0,512,512]]", "[[4,0,0,1024,512]]");
        let found = report(&pc, &parse(&ours), &[]);
        let more = new.replace("[[1,0,0,512,512]]", "[[1,0,0,512,512],[1,0,0,1,1]]");
        assert!(report(&pc, &parse(&more), &[]).contains("capture count\t1"));
        for kind in [
            "picture texture part",
            "picture turn",
            "picture sampling",
            "picture states",
            "glyph line",
            "capture place",
        ] {
            assert!(found.contains(&format!("{kind}\t1")), "{kind}: {found}");
        }
    }

    #[test]
    fn a_glyph_one_alpha_step_short_of_ours_is_no_colour_finding() {
        let page = |colours: &str| {
            PAGE.replace(
                r#""glyph_hash":"0""#,
                &format!(r#""glyph_hash":"0","glyph_colours":{colours}"#),
            )
        };
        let ours = page(r#"{"ffffffff/ff000000":2}"#);
        let pc = page(r#"{"feffffff/fe000000":1,"ffffffff/ff000000":1}"#);
        assert!(report(&parse(&pc), &parse(&ours), &[]).contains("pages with a finding: 0"));
        let fainter = page(r#"{"fdffffff/fd000000":1,"ffffffff/ff000000":1}"#);
        assert!(report(&parse(&fainter), &parse(&ours), &[]).contains("glyph colours\t1"));
        let other = page(r#"{"fffffffe/ff000000":1,"ffffffff/ff000000":1}"#);
        assert!(report(&parse(&other), &parse(&ours), &[]).contains("glyph colours\t1"));
    }

    #[test]
    fn an_alpha_test_that_drops_only_clear_texels_under_a_source_alpha_blend_is_no_test() {
        let ours = PAGE.replace("255,5,6]", r#"255,5,6,"ffffff",null,0,null,[1,0,15,0,8]]"#);
        let pc = ours.replace("[1,0,15,0,8]", "[1,1,15,1,7]");
        assert!(report(&parse(&pc), &parse(&ours), &[]).contains("pages with a finding: 0"));
        let added = pc.replace("255,5,6,", "255,2,2,");
        let ours_added = ours.replace("255,5,6,", "255,2,2,");
        assert!(report(&parse(&added), &parse(&ours_added), &[]).contains("picture states\t1"));
    }

    #[test]
    fn copies_of_one_file_pair_by_place_not_draw_order() {
        let copy = |x: i64, turn: i64| {
            format!(
                r#"["00000000000000aa",{x},0,{},256,255,255,5,6,"ffffff",null,{turn}]"#,
                x + 256
            )
        };
        let page = |first: String, second: String| {
            PAGE.replace(
                r#"[["00000000000000aa",0,0,327680,184320,255,255,5,6]]"#,
                &format!("[{first},{second}]"),
            )
        };
        let pc = parse(&page(copy(0, 0), copy(51200, 2)));
        let ours = parse(&page(copy(51200, 2), copy(0, 0)));
        assert!(report(&pc, &ours, &[]).contains("pages with a finding: 0"));
        let turned = parse(&page(copy(51200, 0), copy(0, 2)));
        assert!(report(&pc, &turned, &[]).contains("picture turn\t2"));
    }

    /// moving-11: the clock class from moving-1's `classify.py`. A PC alpha that ours' own picture reaches 200 ms
    /// after ours' page is the clock, counted apart; one that ours never shows in the second after is a finding, and
    /// so is a turn ours never shows; a turn ours shows 100 ms on (a cycling SVG's flip) is the clock.
    #[test]
    fn a_value_ours_reaches_after_its_page_is_the_clock() {
        let at = |alpha: i64, turn: i64| {
            PAGE.replace(
                "255,255,5,6]",
                &format!(r#"{alpha},255,5,6,"ffffff",null,{turn}]"#),
            )
        };
        let frame = |frame: i64, ms: i64, alpha: i64, turn: i64| {
            at(alpha, turn).replace(
                r#""ev":"page","call":"_ms_page","page":1,"frame":5"#,
                &format!(r#""ev":"frame","frame":{frame},"ms":{ms}"#),
            )
        };
        let ours = parse(&at(100, 0));
        let ours_frames = frames(
            &[
                frame(5, 1000, 100, 0),
                frame(6, 1100, 140, 2),
                frame(7, 1300, 200, 0),
            ]
            .join("\n"),
        );
        let pc = parse(&at(180, 0));
        let found = report(&pc, &ours, &ours_frames);
        assert!(found.contains("pages with a finding: 0"), "{found}");
        assert!(
            found.contains("the clock, still: picture alpha 1"),
            "{found}"
        );
        assert!(report(&pc, &ours, &[]).contains("picture alpha\t1"));
        let beyond = parse(&at(250, 0));
        assert!(report(&beyond, &ours, &ours_frames).contains("picture alpha\t1"));
        let turned = parse(&at(100, 2));
        assert!(report(&turned, &ours, &ours_frames).contains("the clock, still: picture turn 1"));
        let mirrored = parse(&at(100, 1));
        assert!(report(&mirrored, &ours, &ours_frames).contains("picture turn\t1"));
    }

    /// main-27: a cycling SVG's flip that ours draws, but past the window, passes between two of ours' frames
    /// where ours' turn changes, as a place or an alpha does; a flip ours never draws, or one past a picture
    /// that holds its turn, stays a finding.
    #[test]
    fn a_turn_ours_cycle_draws_passes_between_frames_where_ours_turns() {
        let at = |turn: i64| {
            PAGE.replace(
                "255,255,5,6]",
                &format!(r#"255,255,5,6,"ffffff",null,{turn}]"#),
            )
        };
        let frame = |frame: i64, ms: i64, turn: i64| {
            at(turn).replace(
                r#""ev":"page","call":"_ms_page","page":1,"frame":5"#,
                &format!(r#""ev":"frame","frame":{frame},"ms":{ms}"#),
            )
        };
        let cycling = frames(
            &[
                frame(5, 1000, 0),
                frame(6, 1033, 2),
                frame(7, 1067, 0),
                frame(8, 5000, 1),
            ]
            .join("\n"),
        );
        let ours = parse(&at(0));
        let flip = parse(&at(1));
        assert!(
            report(&flip, &ours, &cycling).contains("the clock, still: picture turn 1"),
            "{}",
            report(&flip, &ours, &cycling)
        );
        let never = parse(&at(3));
        assert!(report(&never, &ours, &cycling).contains("picture turn\t1"));
        let holding = frames(&[frame(5, 1000, 0), frame(6, 1033, 0), frame(8, 5000, 1)].join("\n"));
        assert!(report(&flip, &ours, &holding).contains("picture turn\t1"));
    }

    /// moving-11: a fading copy that moves to another index between frames still pairs by its rect.
    #[test]
    fn a_fading_copy_pairs_across_frames_by_rect() {
        let quad = |x: i64, alpha: i64| {
            format!(
                r#"["00000000000000aa",{x},0,{},256,{alpha},255,5,6]"#,
                x + 256
            )
        };
        let page = |quads: &[String]| {
            PAGE.replace(
                r#"[["00000000000000aa",0,0,327680,184320,255,255,5,6]]"#,
                &format!("[{}]", quads.join(",")),
            )
        };
        let frame = |number: i64, ms: i64, quads: &[String]| {
            page(quads).replace(
                r#""ev":"page","call":"_ms_page","page":1,"frame":5"#,
                &format!(r#""ev":"frame","frame":{number},"ms":{ms}"#),
            )
        };
        let ours = parse(&page(&[quad(0, 240)]));
        let ours_frames = frames(
            &[
                frame(5, 1000, &[quad(0, 240)]),
                frame(6, 1100, &[quad(51200, 255), quad(0, 160)]),
            ]
            .join("\n"),
        );
        let pc = parse(&page(&[quad(0, 200)]));
        let found = report(&pc, &ours, &ours_frames);
        assert!(
            found.contains("the clock, still: picture alpha 1"),
            "{found}"
        );
    }

    #[test]
    fn a_picture_wholly_off_the_display_is_not_compared() {
        let with = |extra: &str| {
            PAGE.replace(
                "255,5,6]]",
                &format!(r#"255,5,6],["00000000000000bb",{extra},255,255,5,6]]"#),
            )
        };
        let pc = parse(&with("327680,-20480,655360,225280"));
        assert!(report(&pc, &parse(PAGE), &[]).contains("pages with a finding: 0"));
        let edge = parse(&with("327424,-20480,655360,225280"));
        assert!(report(&edge, &parse(PAGE), &[]).contains("picture only on the PC\t1"));
    }
}
