//! `tools drawlist-diff [--offset-ms <ms>] <pc.jsonl> <marie.jsonl>`: compares the PC recorder's draw list with
//! marie's `--drawlist` records (research/drawlist.md), quad by quad.
//!
//! The PC's draws are typed by the path that issued them (research/drawlist.md "What the PC draws"): `picture`,
//! `fill`, `transition`, `movie`, `glyph`. Marie's quads are typed by their texture name. Within a frame, quads pair
//! up by kind and their order within that kind. A glyph is one PC `dl_quad` (its edge copies batched in one draw)
//! against marie's run of quads on one `glyph:` texture: the edge copies, then the fill, whose box is compared.
//!
//! Frames align by engine ms. The PC's clock starts at an arbitrary value and the PC presents before it draws
//! anything, so both sides are anchored at their first frame that draws a quad; `--offset-ms` gives the marie ms that
//! matches the PC's first `dl_frame` instead. Each PC frame is compared with marie's latest record at or before the
//! aligned time; the gap between the two times is reported, since a coarse `--at-ms` step leaves tweens apart.
//! `tools drawlist-diff --times <pc.jsonl> <marie.jsonl>` prints those aligned times as an `--at-ms` list, so a
//! second marie run can write exactly them.
//!
//! Differences are exact: no tolerance. Equal findings on consecutive frames merge into one span.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use serde_json::Value;

/// How many difference spans are printed in full.
const SHOWN: usize = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Picture,
    Fill,
    Transition,
    Movie,
    Mask,
    Glyph,
    Other,
}

#[derive(Debug, Clone, PartialEq)]
struct Quad {
    kind: Kind,
    /// Left, top, right, bottom in the PC's 1280x720 pixels; `None` where the PC logs no vertices (`dp`).
    dest: Option<[f64; 4]>,
    /// The ARGB colour factor; `None` where the PC's vertices carry no diffuse colour.
    fill: Option<u32>,
    /// A glyph's edge colour.
    edge: Option<u32>,
    blend: Option<[i64; 4]>,
    /// The stable texture name; the PC has one only from drawlist-3 on.
    texture: Option<String>,
}

#[derive(Debug, Default)]
struct Frame {
    ms: i64,
    quads: Vec<Quad>,
}

fn hex(value: &Value) -> Option<u32> {
    u32::from_str_radix(value.as_str()?.trim_start_matches("0x"), 16).ok()
}

fn floats<const N: usize>(value: &Value) -> Option<[f64; N]> {
    let list = value.as_array()?;
    let mut out = [0.0; N];
    if list.len() != N {
        return None;
    }
    for (slot, item) in out.iter_mut().zip(list) {
        *slot = item.as_f64()?;
    }
    Some(out)
}

fn blend(value: &Value) -> Option<[i64; 4]> {
    let list = value.as_array()?;
    let mut out = [0; 4];
    if list.len() != 4 {
        return None;
    }
    for (slot, item) in out.iter_mut().zip(list) {
        *slot = item.as_i64()?;
    }
    Some(out)
}

fn read_lines(path: &Path) -> Result<Vec<Value>, String> {
    let text =
        std::fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(text
        .lines()
        .filter(|line| line.contains("\"dl_"))
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect())
}

/// The PC's draw path, by the return address of its D3D9 call.
fn pc_kind(draw: &Value) -> Option<Kind> {
    let call = draw["call"].as_str()?;
    if call == "clear" || call == "stretch" {
        return None;
    }
    if call == "dipup" {
        return Some(Kind::Glyph);
    }
    Some(match draw["ret"].as_str()? {
        "0x510352" => Kind::Picture,
        "0x5101d2" => Kind::Fill,
        "0x513315" | "0x513622" => Kind::Transition,
        "0x508c9d" => Kind::Movie,
        _ => Kind::Other,
    })
}

/// Bounding box and diffuse colour of an `UP` draw's logged vertices.
fn vertices(draw: &Value) -> (Option<[f64; 4]>, Option<u32>) {
    let Some(list) = draw["v"].as_array().filter(|list| !list.is_empty()) else {
        return (None, None);
    };
    let mut box_ = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for vertex in list {
        let (Some(x), Some(y)) = (vertex[0].as_f64(), vertex[1].as_f64()) else {
            return (None, None);
        };
        box_ = [
            box_[0].min(x),
            box_[1].min(y),
            box_[2].max(x),
            box_[3].max(y),
        ];
    }
    let diffuse = list[0].as_array().and_then(|v| v.iter().find_map(hex));
    (Some(box_), diffuse)
}

fn read_pc(path: &Path) -> Result<Vec<Frame>, String> {
    let mut glyph_quads: BTreeMap<(i64, i64), Value> = BTreeMap::new();
    let mut draws: BTreeMap<i64, Vec<Value>> = BTreeMap::new();
    let mut frames = Vec::new();
    for event in read_lines(path)? {
        let frame = event["frame"].as_i64().unwrap_or(-1);
        match event["ev"].as_str() {
            Some("dl_quad") => {
                glyph_quads.insert((frame, event["order"].as_i64().unwrap_or(-1)), event);
            }
            Some("dl_draw") => draws.entry(frame).or_default().push(event),
            Some("dl_frame") => frames.push((frame, event["ms"].as_i64().unwrap_or(0))),
            _ => {}
        }
    }
    Ok(frames
        .into_iter()
        .map(|(frame, ms)| {
            let mut list = draws.remove(&frame).unwrap_or_default();
            list.sort_by_key(|draw| draw["order"].as_i64());
            let quads = list
                .iter()
                .filter_map(|draw| {
                    let kind = pc_kind(draw)?;
                    let texture = draw["texture"].as_str().map(str::to_owned);
                    let blend = blend(&draw["blend"]);
                    if kind == Kind::Glyph {
                        let quad = glyph_quads.get(&(frame, draw["quad"].as_i64()?))?;
                        return Some(Quad {
                            kind,
                            dest: floats::<4>(&quad["dest"]),
                            fill: hex(&quad["fill"]),
                            edge: hex(&quad["edge"]),
                            blend,
                            texture,
                        });
                    }
                    let (dest, fill) = vertices(draw);
                    Some(Quad {
                        kind,
                        dest,
                        fill,
                        edge: None,
                        blend,
                        texture,
                    })
                })
                .collect();
            Frame { ms, quads }
        })
        .collect())
}

fn marie_kind(texture: &str) -> Kind {
    match texture
        .split_once(':')
        .map_or(texture, |(prefix, _)| prefix)
    {
        "dzi" | "png" => Kind::Picture,
        "fill" => Kind::Fill,
        "capture" => Kind::Transition,
        "movie" => Kind::Movie,
        "mask" => Kind::Mask,
        "glyph" => Kind::Glyph,
        _ => Kind::Other,
    }
}

/// Marie's display quads per frame, with each glyph's edge copies folded into its fill quad. Quads drawn into a
/// capture target are left out: the PC's capture is not in its draw list.
fn read_marie(path: &Path) -> Result<Vec<Frame>, String> {
    let mut frames = Vec::new();
    let mut quads: Vec<Value> = Vec::new();
    for event in read_lines(path)? {
        match event["ev"].as_str() {
            Some("dl_quad") => quads.push(event),
            Some("dl_frame") => {
                let mut frame = Frame {
                    ms: event["ms"].as_i64().unwrap_or(0),
                    quads: Vec::new(),
                };
                let mut edge: Option<u32> = None;
                let mut drawn: Vec<Value> = std::mem::take(&mut quads);
                drawn.sort_by_key(|quad| quad["order"].as_i64());
                for (index, quad) in drawn.iter().enumerate() {
                    if quad["target"].as_str() != Some("display") {
                        continue;
                    }
                    let texture = quad["texture"].as_str().unwrap_or("").to_owned();
                    let kind = marie_kind(&texture);
                    let fill = hex(&quad["fill"]);
                    let next_same = drawn
                        .get(index + 1)
                        .is_some_and(|next| next["texture"].as_str() == Some(texture.as_str()));
                    if kind == Kind::Glyph && next_same {
                        edge = edge.or(fill);
                        continue;
                    }
                    frame.quads.push(Quad {
                        kind,
                        dest: floats::<4>(&quad["dest"]),
                        fill,
                        edge: if kind == Kind::Glyph {
                            edge.take()
                        } else {
                            None
                        },
                        blend: blend(&quad["blend"]),
                        texture: Some(texture),
                    });
                }
                frames.push(frame);
            }
            _ => {}
        }
    }
    Ok(frames)
}

fn first_drawing_ms(frames: &[Frame]) -> Option<i64> {
    frames
        .iter()
        .find(|frame| !frame.quads.is_empty())
        .map(|frame| frame.ms)
}

/// For each PC frame inside marie's time range: its index and the marie time it aligns to.
fn aligned(
    pc: &[Frame],
    marie: &[Frame],
    offset: Option<i64>,
) -> Result<Vec<(usize, i64)>, String> {
    let shift = if let Some(offset) = offset {
        offset - pc.first().map_or(0, |frame| frame.ms)
    } else {
        let pc_first = first_drawing_ms(pc).ok_or("the PC list draws no quad")?;
        let marie_first = first_drawing_ms(marie).ok_or("marie's list draws no quad")?;
        marie_first - pc_first
    };
    let (Some(start), Some(end)) = (marie.first(), marie.last()) else {
        return Err("marie's list has no frame".to_owned());
    };
    Ok(pc
        .iter()
        .enumerate()
        .map(|(index, frame)| (index, frame.ms + shift))
        .filter(|&(_, ms)| ms >= start.ms && ms <= end.ms)
        .collect())
}

const fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Picture => "picture",
        Kind::Fill => "fill",
        Kind::Transition => "transition",
        Kind::Movie => "movie",
        Kind::Mask => "mask",
        Kind::Glyph => "glyph",
        Kind::Other => "other",
    }
}

fn channels(a: u32, b: u32) -> String {
    let delta = |shift: u32| i64::from((b >> shift) & 0xff) - i64::from((a >> shift) & 0xff);
    format!(
        "a{:+} r{:+} g{:+} b{:+}",
        delta(24),
        delta(16),
        delta(8),
        delta(0)
    )
}

/// What differs between a PC quad and marie's, as finding texts (marie minus PC).
fn compare(pc: &Quad, marie: &Quad) -> Vec<String> {
    let mut out = Vec::new();
    // Exact by design: any difference in the logged floats is a finding.
    if let (Some(a), Some(b)) = (pc.dest, marie.dest)
        && a.map(f64::to_bits) != b.map(f64::to_bits)
    {
        let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2], b[3] - a[3]];
        out.push(format!(
            "dest {:?} vs PC {:?}: l{:+} t{:+} r{:+} b{:+} px",
            b, a, d[0], d[1], d[2], d[3]
        ));
    }
    if let (Some(a), Some(b)) = (pc.fill, marie.fill)
        && a != b
    {
        out.push(format!(
            "fill {b:#010x} vs PC {a:#010x}: {}",
            channels(a, b)
        ));
    }
    if let (Some(a), Some(b)) = (pc.edge, marie.edge)
        && a != b
    {
        out.push(format!(
            "edge {b:#010x} vs PC {a:#010x}: {}",
            channels(a, b)
        ));
    }
    if let (Some(a), Some(b)) = (pc.blend, marie.blend)
        && a != b
    {
        out.push(format!("blend {b:?} vs PC {a:?}"));
    }
    if let (Some(a), Some(b)) = (&pc.texture, &marie.texture)
        && a != b
    {
        out.push(format!("texture {b} vs PC {a}"));
    }
    out
}

/// A quad's texture and box; a movie's frame number is dropped so one movie's frames read as one span.
fn describe(quad: &Quad) -> String {
    let texture = quad
        .texture
        .as_deref()
        .map(|name| name.split_once('@').map_or(name, |(movie, _)| movie));
    match (texture, quad.dest) {
        (Some(texture), Some(dest)) => format!("{texture} at {dest:?}"),
        (None, Some(dest)) => format!("at {dest:?}"),
        (Some(texture), None) => texture.to_owned(),
        (None, None) => "no geometry logged".to_owned(),
    }
}

/// The PC quad a marie quad pairs with: the same texture name when both have one, else the nearest box (sum of the
/// four edges' distances), else the first left in draw order.
fn nearest(candidates: &[(usize, &Quad)], quad: &Quad) -> Option<usize> {
    if let Some(name) = &quad.texture
        && let Some(at) = candidates
            .iter()
            .position(|(_, pc)| pc.texture.as_ref() == Some(name))
    {
        return Some(at);
    }
    let distance = |pc: &Quad| -> Option<f64> {
        let (a, b) = (pc.dest?, quad.dest?);
        Some(a.iter().zip(b).map(|(x, y)| (x - y).abs()).sum())
    };
    let closest = candidates
        .iter()
        .enumerate()
        .filter_map(|(at, (_, pc))| Some((at, distance(pc)?)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(at, _)| at);
    closest.or_else(|| (!candidates.is_empty()).then_some(0))
}

/// Per-frame finding texts, each keyed by the quad it is about (kind and index within its kind).
fn diff_frame(pc: &Frame, marie: &Frame) -> Vec<String> {
    let mut out = Vec::new();
    let kinds = |frame: &Frame| -> Vec<Kind> { frame.quads.iter().map(|quad| quad.kind).collect() };
    let mut by_kind: BTreeMap<Kind, (Vec<&Quad>, Vec<&Quad>)> = BTreeMap::new();
    for quad in &pc.quads {
        by_kind.entry(quad.kind).or_default().0.push(quad);
    }
    for quad in &marie.quads {
        by_kind.entry(quad.kind).or_default().1.push(quad);
    }
    let mut counts_differ = false;
    for (kind, (pcs, maries)) in &by_kind {
        let name = kind_name(*kind);
        counts_differ |= pcs.len() != maries.len();
        let mut unmatched: Vec<(usize, &Quad)> = pcs.iter().copied().enumerate().collect();
        for theirs in maries {
            let Some(at) = nearest(&unmatched, theirs) else {
                out.push(format!("{name}: only in marie, {}", describe(theirs)));
                continue;
            };
            let (pc_index, ours) = unmatched.remove(at);
            out.extend(
                compare(ours, theirs)
                    .into_iter()
                    .map(|finding| format!("{name} {pc_index}: {finding}")),
            );
        }
        for (pc_index, ours) in unmatched {
            out.push(format!(
                "{name} {pc_index}: only on the PC, {}",
                describe(ours)
            ));
        }
    }
    if !counts_differ && kinds(pc) != kinds(marie) {
        out.push("order: the kinds are drawn in another sequence".to_owned());
    }
    out
}

struct Span {
    first_ms: i64,
    last_ms: i64,
    frames: usize,
    /// The position in the compared pairs of the span's last frame.
    last: usize,
}

fn run(pc_path: &Path, marie_path: &Path, offset: Option<i64>) -> Result<(), String> {
    let pc = read_pc(pc_path)?;
    let marie = read_marie(marie_path)?;
    let pairs = aligned(&pc, &marie, offset)?;
    let mut spans: BTreeMap<String, Vec<Span>> = BTreeMap::new();
    let mut gaps: Vec<i64> = Vec::new();
    let mut frames_differing = 0;
    let mut counts = [0usize; 2];
    for (position, &(index, ms)) in pairs.iter().enumerate() {
        let at = marie.partition_point(|frame| frame.ms <= ms);
        let Some(theirs) = at.checked_sub(1).and_then(|at| marie.get(at)) else {
            continue;
        };
        gaps.push(ms - theirs.ms);
        let ours = &pc[index];
        counts[0] += ours.quads.len();
        counts[1] += theirs.quads.len();
        let findings = diff_frame(ours, theirs);
        if !findings.is_empty() {
            frames_differing += 1;
        }
        for finding in findings {
            let list = spans.entry(finding).or_default();
            match list.last_mut() {
                Some(span) if span.last + 1 == position => {
                    span.last_ms = ms;
                    span.frames += 1;
                    span.last = position;
                }
                _ => list.push(Span {
                    first_ms: ms,
                    last_ms: ms,
                    frames: 1,
                    last: position,
                }),
            }
        }
    }
    gaps.sort_unstable();
    let mut report = String::new();
    let _ = writeln!(
        report,
        "frames compared {} (PC {} in {}, marie {} records); PC quads {}, marie quads {}; frames with a difference {}",
        pairs.len(),
        pc.len(),
        pc_path.display(),
        marie.len(),
        counts[0],
        counts[1],
        frames_differing,
    );
    let _ = writeln!(
        report,
        "time gap to marie's record (ms): median {}, max {}",
        gaps.get(gaps.len() / 2).copied().unwrap_or(0),
        gaps.last().copied().unwrap_or(0)
    );
    let mut rows: Vec<(&String, &Span)> = spans
        .iter()
        .flat_map(|(finding, list)| list.iter().map(move |span| (finding, span)))
        .collect();
    rows.sort_by_key(|(finding, span)| (span.first_ms, (*finding).clone()));
    let _ = writeln!(
        report,
        "difference spans {} (marie ms first..last, frames, finding):",
        rows.len()
    );
    for (finding, span) in rows.iter().take(SHOWN) {
        let _ = writeln!(
            report,
            "  {}..{} x{}: {finding}",
            span.first_ms, span.last_ms, span.frames
        );
    }
    if rows.len() > SHOWN {
        let _ = writeln!(report, "  ... {} more", rows.len() - SHOWN);
    }
    print!("{report}");
    if rows.is_empty() {
        Ok(())
    } else {
        Err(format!("{} difference spans", rows.len()))
    }
}

pub fn main(args: &[String]) -> Result<(), String> {
    let mut args = args;
    let mut times_only = false;
    let mut offset = None;
    loop {
        match args {
            [flag, rest @ ..] if flag == "--times" => {
                times_only = true;
                args = rest;
            }
            [flag, ms, rest @ ..] if flag == "--offset-ms" => {
                offset = Some(ms.parse().map_err(|_| format!("bad --offset-ms {ms}"))?);
                args = rest;
            }
            [pc, marie] if times_only => return times(Path::new(pc), Path::new(marie), offset),
            [pc, marie] => return run(Path::new(pc), Path::new(marie), offset),
            _ => return Err(
                "usage: tools drawlist-diff [--times] [--offset-ms <ms>] <pc.jsonl> <marie.jsonl>"
                    .to_owned(),
            ),
        }
    }
}

/// Prints the marie times the PC frames align to, as one `--at-ms` list.
fn times(pc_path: &Path, marie_path: &Path, offset: Option<i64>) -> Result<(), String> {
    let pc = read_pc(pc_path)?;
    let marie = read_marie(marie_path)?;
    let mut list: Vec<i64> = aligned(&pc, &marie, offset)?
        .into_iter()
        .map(|(_, ms)| ms)
        .collect();
    list.dedup();
    let text: Vec<String> = list.iter().map(i64::to_string).collect();
    println!("{}", text.join(","));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(name: &str, lines: &[&str]) -> std::path::PathBuf {
        let path =
            std::env::temp_dir().join(format!("drawlist-diff-{}-{name}", std::process::id()));
        std::fs::write(&path, lines.join("\n")).unwrap_or_default();
        path
    }

    /// A PC picture fading in under a glyph, against marie's same frame with the glyph 28 px lower and a lighter fill.
    #[test]
    fn pairs_by_kind_and_folds_glyph_edges() {
        let pc = write(
            "pc.jsonl",
            &[
                r#"{"ev":"dl_frame","frame":0,"ms":1000,"quads":0}"#,
                r#"{"ev":"dl_draw","frame":1,"order":1,"call":"clear","ret":"0x517106","blend":[1,5,6,1]}"#,
                r#"{"ev":"dl_draw","frame":1,"order":2,"call":"dpup","ret":"0x510352","fvf":"0x102","blend":[1,5,6,1],"v":[[0,0,0,0,0],[1280,0,0,1,0],[1280,720,0,1,1],[0,720,0,0,1]]}"#,
                r#"{"ev":"dl_quad","frame":1,"order":3,"dest":[10,20,28,39],"src":[0,0,18,19],"texture":"0x1","flags":"0x0","fill":"0xffffffff","fill_2":"0xffffffff","edge":"0xff000000"}"#,
                r#"{"ev":"dl_draw","frame":1,"order":4,"call":"dipup","ret":"0x5172a3","quad":3,"blend":[1,5,6,1]}"#,
                r#"{"ev":"dl_frame","frame":1,"ms":1100,"quads":1}"#,
            ],
        );
        let marie = write(
            "marie.jsonl",
            &[
                r#"{"ev":"dl_quad","frame":0,"order":0,"target":"display","dest":[0,0,1280,720],"src":[0,0,1,1],"texture":"dzi:a.dzi#0/0","fill":"0xffffffff","blend":[1,5,6,1]}"#,
                r#"{"ev":"dl_quad","frame":0,"order":1,"target":"display","dest":[11,48,29,67],"src":[0,0,1,1],"texture":"glyph:65","fill":"0xff000000","blend":[1,5,6,1]}"#,
                r#"{"ev":"dl_quad","frame":0,"order":2,"target":"display","dest":[10,48,28,67],"src":[0,0,1,1],"texture":"glyph:65","fill":"0xfffefefe","blend":[1,5,6,1]}"#,
                r#"{"ev":"dl_frame","frame":0,"ms":0,"quads":3}"#,
            ],
        );
        let pc_frames = read_pc(&pc).unwrap_or_default();
        let marie_frames = read_marie(&marie).unwrap_or_default();
        let findings = diff_frame(&pc_frames[1], &marie_frames[0]);
        assert_eq!(
            findings,
            [
                "glyph 0: dest [10.0, 48.0, 28.0, 67.0] vs PC [10.0, 20.0, 28.0, 39.0]: l+0 t+28 r+0 b+28 px",
                "glyph 0: fill 0xfffefefe vs PC 0xffffffff: a+0 r-1 g-1 b-1",
            ]
        );
        let pairs = aligned(&pc_frames, &marie_frames, None).unwrap_or_default();
        assert_eq!(pairs, [(1, 0)]);
    }
}
