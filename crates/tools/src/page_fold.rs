//! `tools page-fold <pages.jsonl> <out.jsonl>`: our settled pages as the `page` records the recorder writes on the
//! PC (`recorder/proxy/src/drawlist/page.rs`), for `tools page-diff`, from the lists `marie --drawlist <file>
//! --at-pages` writes. The input may be a FIFO, so a whole route's lists never touch the disk.
//!
//! Each frame's `page_key` lines name the page calls it ran, and its `dl_*` lines are read as `drawlist-diff` reads
//! them ([`crate::drawlist_diff::page_quads`]). A picture is its file's [`picture_hash`], its rect in 1/256 px, its
//! fill's alpha as the record's `alpha` (`factor` 255), its blend and its fill's RGB tint; the glyphs fold into a count,
//! their box, a hash of every glyph rect in draw order and a count per fill and edge ARGB pair (`glyph_colours`), as the
//! recorder folds the PC's; `clear` is the display clear's ARGB.
//!
//! `tools page-fold --frames <pages.jsonl> <out.jsonl>` reads the lists `marie --at-frames` writes and also folds every
//! frame into a `frame` record (its frame and ms, then the page record's fields), so a moving picture can be followed
//! around a page.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, BufWriter, Write as _};
use std::path::Path;

use serde_json::Value;

use crate::drawlist_diff::{PagePicture, PageQuads, page_quads};

const SUBPIXEL: f64 = 256.0;
const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0100_0000_01b3;

fn fnv(seed: u64, bytes: &[u8]) -> u64 {
    bytes.iter().fold(seed, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(FNV_PRIME)
    })
}

/// The hash both sides give a picture's name: FNV-1a 64 of its lowercase path with `/` separators, no leading `./`
/// and nothing from its first `@`.
pub fn picture_hash(name: &str) -> u64 {
    let file = name.split('@').next().unwrap_or(name);
    let file = file.replace('\\', "/").to_lowercase();
    let file = file.strip_prefix("./").unwrap_or(&file);
    fnv(FNV_OFFSET, file.as_bytes())
}

pub fn main(args: &[String]) -> Result<(), String> {
    let (frames, args) = match args {
        [flag, rest @ ..] if flag == "--frames" => (true, rest),
        _ => (false, args),
    };
    let [input, out] = args else {
        return Err("usage: tools page-fold [--frames] <pages.jsonl> <out.jsonl>".to_owned());
    };
    let input = Path::new(input);
    let file =
        std::fs::File::open(input).map_err(|error| format!("{}: {error}", input.display()))?;
    let out_path = Path::new(out);
    let out = std::fs::File::create(out_path)
        .map_err(|error| format!("{}: {error}", out_path.display()))?;
    let mut out = BufWriter::new(out);
    let pages = fold(BufReader::new(file), &mut out, frames)?;
    out.flush().map_err(|error| error.to_string())?;
    println!("{pages} page records in {}", out_path.display());
    Ok(())
}

/// Writes a `page` record for every `page_key` line of `input` to `out`, and with `frames` a `frame` record for every
/// list, and returns how many page records.
fn fold(input: impl BufRead, out: &mut impl std::io::Write, frames: bool) -> Result<u64, String> {
    let mut keys: Vec<Value> = Vec::new();
    let mut events: Vec<Value> = Vec::new();
    let mut written = 0;
    for line in input.lines() {
        let line = line.map_err(|error| error.to_string())?;
        let event: Value =
            serde_json::from_str(&line).map_err(|error| format!("{error}: {line}"))?;
        match event["ev"].as_str() {
            Some("page_key") => keys.push(event),
            Some("dl_frame") => {
                let (frame, ms) = (event["frame"].clone(), event["ms"].clone());
                events.push(event);
                let captures = captures(&events);
                let record = record(&page_quads(std::mem::take(&mut events)), &captures);
                for key in std::mem::take(&mut keys) {
                    writeln!(
                        out,
                        "{{\"ev\":\"page\",\"call\":{},\"page\":{},\"label\":{},\"message\":{},\"segment\":{},\"frame\":{},\"moving\":null,{record}}}",
                        key["call"], key["page"], key["label"], key["message"], key["segment"], key["frame"]
                    )
                    .map_err(|error| error.to_string())?;
                    written += 1;
                }
                if frames {
                    writeln!(
                        out,
                        "{{\"ev\":\"frame\",\"frame\":{frame},\"ms\":{ms},{record}}}"
                    )
                    .map_err(|error| error.to_string())?;
                }
            }
            _ => events.push(event),
        }
    }
    Ok(written)
}

/// The record's `pictures`, `glyphs`, `glyph_box`, `glyph_hash`, `glyph_lines` and `left_out`, the other quads by kind.
fn record(page: &PageQuads, captures: &str) -> String {
    let pictures: Vec<String> = page.pictures.iter().map(picture_json).collect();
    let mut glyph_box: Option<[f32; 4]> = None;
    let mut glyph_hash = 0;
    let mut glyph_lines = Vec::new();
    for &dest in &page.glyphs {
        #[allow(
            clippy::cast_possible_truncation,
            reason = "the PC logs glyph rects as f32"
        )]
        let dest = dest.map(|edge| edge as f32);
        glyph_box = Some(glyph_box.map_or(dest, |held| {
            [
                held[0].min(dest[0]),
                held[1].min(dest[1]),
                held[2].max(dest[2]),
                held[3].max(dest[3]),
            ]
        }));
        let bytes: Vec<u8> = dest.iter().flat_map(|edge| edge.to_le_bytes()).collect();
        glyph_hash = fnv(glyph_hash ^ FNV_OFFSET, &bytes);
        let same_line = glyph_lines
            .last()
            .is_some_and(|(_, rect, _): &(u64, [f32; 4], u32)| {
                dest[1] < rect[3] && dest[3] > rect[1]
            });
        if !same_line {
            glyph_lines.push((0, dest, 0));
        }
        if let Some((hash, rect, glyphs)) = glyph_lines.last_mut() {
            *hash = fnv(*hash ^ FNV_OFFSET, &bytes);
            *rect = [
                rect[0].min(dest[0]),
                rect[1].min(dest[1]),
                rect[2].max(dest[2]),
                rect[3].max(dest[3]),
            ];
            *glyphs += 1;
        }
    }
    let glyph_lines: Vec<String> = glyph_lines
        .iter()
        .map(|(hash, [left, top, right, bottom], glyphs)| {
            format!("[\"{hash:016x}\",{left},{top},{right},{bottom},{glyphs}]")
        })
        .collect();
    let glyph_box = glyph_box.map_or_else(
        || "null".to_owned(),
        |held| format!("[{},{},{},{}]", held[0], held[1], held[2], held[3]),
    );
    let left_out: Vec<String> = page
        .left_out
        .iter()
        .map(|(kind, count)| format!("\"{kind}\":{count}"))
        .collect();
    let mut glyph_colours: BTreeMap<String, usize> = BTreeMap::new();
    for &(fill, edge) in &page.glyph_colours {
        let edge = edge.map_or_else(|| "none".to_owned(), |edge| format!("{edge:08x}"));
        *glyph_colours
            .entry(format!("{fill:08x}/{edge}"))
            .or_default() += 1;
    }
    let glyph_colours: Vec<String> = glyph_colours
        .iter()
        .map(|(colours, count)| format!("\"{colours}\":{count}"))
        .collect();
    let clear = page
        .clear
        .map_or_else(|| "null".to_owned(), |colour| format!("\"{colour:08x}\""));
    format!(
        "\"pictures\":[{}],\"glyphs\":{},\"glyph_box\":{glyph_box},\"glyph_hash\":\"{glyph_hash:016x}\",\"glyph_colours\":{{{}}},\"clear\":{clear},\"glyph_lines\":[{}],\"captures\":[{captures}],\"left_out\":{{{}}}",
        pictures.join(","),
        page.glyphs.len(),
        glyph_colours.join(","),
        glyph_lines.join(","),
        left_out.join(",")
    )
}

/// Each capture target the frame's last list draws into, in first-draw order: its draw count and their box in 1/256 px,
/// as the PC's record counts its draws into a render-target texture.
fn captures(events: &[Value]) -> String {
    let last = events
        .iter()
        .rev()
        .find(|event| event["ev"] == "dl_frame")
        .and_then(|event| event["frame"].as_i64());
    let mut targets: Vec<(&str, u32, [i64; 4])> = Vec::new();
    for quad in events.iter().filter(|event| event["ev"] == "dl_quad") {
        let target = quad["target"].as_str().unwrap_or("display");
        let edges: Option<Vec<i64>> = quad["dest"].as_array().map(|list| {
            list.iter()
                .filter_map(Value::as_f64)
                .map(|edge| {
                    #[allow(clippy::cast_possible_truncation, reason = "screen pixels times 256")]
                    let snapped = (edge * SUBPIXEL).round() as i64;
                    snapped
                })
                .collect()
        });
        let (Some(Ok(rect)), true) = (
            edges.map(<[i64; 4]>::try_from),
            target != "display" && quad["frame"].as_i64() == last,
        ) else {
            continue;
        };
        match targets.iter_mut().find(|(known, ..)| *known == target) {
            Some((_, draws, held)) => {
                *draws += 1;
                *held = [
                    held[0].min(rect[0]),
                    held[1].min(rect[1]),
                    held[2].max(rect[2]),
                    held[3].max(rect[3]),
                ];
            }
            None => targets.push((target, 1, rect)),
        }
    }
    targets
        .iter()
        .map(|(_, draws, [left, top, right, bottom])| {
            format!("[{draws},{left},{top},{right},{bottom}]")
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// One picture of the record, in the PC's field order.
fn picture_json(picture: &PagePicture) -> String {
    let file = picture
        .texture
        .strip_prefix("dzi:")
        .or_else(|| picture.texture.strip_prefix("png:"))
        .unwrap_or(&picture.texture);
    let [left, top, right, bottom] = picture.dest.map(|edge| {
        #[allow(clippy::cast_possible_truncation, reason = "screen pixels times 256")]
        let snapped = (edge * SUBPIXEL).round() as i64;
        snapped
    });
    let uv = picture.texels.map_or_else(
        || "null".to_owned(),
        |texels| {
            let [left, top, right, bottom] = texels.map(|edge| {
                #[allow(clippy::cast_possible_truncation, reason = "texels times 256")]
                let snapped = (edge * SUBPIXEL).round() as i64;
                snapped
            });
            format!("[{left},{top},{right},{bottom}]")
        },
    );
    // Marie has no alpha test (D3D's off, reference 0, `ALWAYS`) and writes every colour channel; its sampling is the backend's, not the list's.
    format!(
        "[\"{:016x}\",{left},{top},{right},{bottom},{},255,{},{},\"{:06x}\",{uv},{},null,[{},0,15,0,8]]",
        picture_hash(file),
        picture.fill >> 24,
        picture.blend[1],
        picture.blend[2],
        picture.fill & 0x00ff_ffff,
        picture.corners.map_or(0, turn),
        picture.blend[3]
    )
}

/// How a picture sits on screen from its texture's top-left, bottom-left, top-right and bottom-right corners, as the
/// PC's record writes it (`recorder/proxy/src/drawlist/page.rs` `turn`): 4 for a quarter turn, plus 2 when the
/// screen's `x` runs against the texture, plus 1 when its `y` does.
fn turn([top_left, bottom_left, top_right, _]: [[f64; 2]; 4]) -> u8 {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pc_loader_name_and_the_archive_path_hash_alike() {
        let archive = picture_hash("data/picture/a/b_1.dzi");
        assert_eq!(picture_hash(".\\data\\picture\\a\\b_1.dzi"), archive);
        assert_eq!(picture_hash("data\\picture\\A\\B_1.dzi@inv 100"), archive);
        assert_ne!(picture_hash("data/picture/a/b_2.dzi"), archive);
    }

    /// Two calls on one frame: both records carry its picture and its glyph, the glyph's fill moved back one unit and
    /// its edge copy folded away, keyed as the desktop keyed them, name the fill by its colour as the recorder names an untextured quad, and count
    /// the crossfade's slot quad they leave out.
    #[test]
    fn each_page_key_gets_its_frame_folded() {
        let quad = |order: u32, texture: &str, dest: [f64; 4]| {
            let [l, t, r, b] = dest;
            format!(
                "{{\"ev\":\"dl_quad\",\"frame\":5,\"order\":{order},\"target\":\"display\",\"dest\":[{l},{t},{r},{b}],\
                 \"corners\":[[{l},{t}],[{l},{b}],[{r},{t}],[{r},{b}]],\"src\":[0,0,1,1],\"texture\":\"{texture}\",\
                 \"fill\":\"0x80ffffff\",\"blend\":[1,5,6,1],\"program\":\"texture\"}}"
            )
        };
        let input = [
            "{\"ev\":\"page_key\",\"call\":\"_ms_page\",\"page\":1,\"label\":\"x\",\"message\":7,\"segment\":0,\"frame\":5}".to_owned(),
            "{\"ev\":\"page_key\",\"call\":\"_ms_pause\",\"page\":2,\"label\":\"x\",\"message\":7,\"segment\":1,\"frame\":5}".to_owned(),
            "{\"ev\":\"dl_quad\",\"frame\":5,\"order\":0,\"target\":\"capture:3\",\"dest\":[500,0,900,720],\
             \"corners\":[[500,0],[500,720],[900,0],[900,720]],\"src\":[0,0,1,1],\"texture\":\"dzi:data/old.dzi#0/cut-0_0\",\
             \"fill\":\"0xe7ffffff\",\"blend\":[1,2,2,1],\"program\":\"texture\"}".to_owned(),
            "{\"ev\":\"dl_quad\",\"frame\":5,\"order\":1,\"target\":\"capture:3\",\"dest\":[500,0,900,720],\
             \"corners\":[[500,0],[500,720],[900,0],[900,720]],\"src\":[0,0,1,1],\"texture\":\"dzi:data/new.dzi#0/cut-0_0\",\
             \"fill\":\"0x18ffffff\",\"blend\":[1,2,2,1],\"program\":\"texture\"}".to_owned(),
            "{\"ev\":\"dl_clear\",\"frame\":5,\"target\":\"display\",\"color\":\"0xff000000\",\"rect\":null}".to_owned(),
            quad(0, "png:data/a.png@inv 10", [0.0, 0.0, 1280.0, 720.0]),
            quad(1, "glyph:65", [100.0, 200.0, 120.0, 230.0]),
            quad(2, "glyph:65", [101.0, 201.0, 121.0, 231.0]),
            quad(3, "capture:3", [500.0, 0.0, 900.0, 720.0]),
            quad(4, "fill", [0.0, 0.0, 1280.0, 720.0]),
            "{\"ev\":\"dl_frame\",\"frame\":5,\"ms\":166.666,\"quads\":5,\"passes\":1}".to_owned(),
        ]
        .join("\n");
        let mut out = Vec::new();
        assert_eq!(fold(input.as_bytes(), &mut out, false), Ok(2));
        let out = String::from_utf8(out).unwrap();
        let records: Vec<Value> = out
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(records[1]["call"], "_ms_pause");
        assert_eq!(records[1]["segment"], 1);
        for record in &records {
            assert_eq!(
                record["pictures"][0],
                serde_json::json!([
                    format!("{:016x}", picture_hash("data/a.png")),
                    0,
                    0,
                    327_680,
                    184_320,
                    128,
                    255,
                    5,
                    6,
                    "ffffff",
                    null,
                    0,
                    null,
                    [1, 0, 15, 0, 8]
                ])
            );
            assert_eq!(
                record["pictures"][1][0],
                format!("{:016x}", picture_hash("colour:ffffff"))
            );
            assert_eq!(record["glyphs"], 1);
            assert_eq!(record["glyph_box"], serde_json::json!([100, 200, 120, 230]));
            assert_eq!(
                record["glyph_colours"],
                serde_json::json!({"80ffffff/80ffffff": 1})
            );
            assert_eq!(record["clear"], "ff000000");
            assert_eq!(
                record["captures"],
                serde_json::json!([[2, 128_000, 0, 230_400, 184_320]])
            );
            assert_eq!(
                record["left_out"],
                serde_json::json!({"clear": 1, "crossfade": 1})
            );
        }
    }

    /// An italic glyph's record box is its rect before the shear, as the PC logs it: `ma_8_8_b` 14831's last glyph
    /// ended at 583 on the PC and at 588.36 in marie's sheared corners (moving-3, moving-4).
    #[test]
    fn an_italic_glyph_folds_unsheared() {
        let input = [
            "{\"ev\":\"page_key\",\"call\":\"_ms_page\",\"page\":1,\"label\":\"x\",\"message\":7,\"segment\":0,\"frame\":5}",
            "{\"ev\":\"dl_clear\",\"frame\":5,\"target\":\"display\",\"color\":\"0xff000000\",\"rect\":null}",
            "{\"ev\":\"dl_quad\",\"frame\":5,\"order\":0,\"target\":\"display\",\"dest\":[571,72,588.359,92],\
             \"corners\":[[576.359,72],[571,92],[588.359,72],[583,92]],\"src\":[0,0,1,1],\"texture\":\"glyph:46\",\
             \"fill\":\"0xffffffff\",\"blend\":[1,5,6,1],\"program\":\"texture\"}",
            "{\"ev\":\"dl_frame\",\"frame\":5,\"ms\":166.666,\"quads\":1,\"passes\":1}",
        ]
        .join("\n");
        let mut out = Vec::new();
        assert_eq!(fold(input.as_bytes(), &mut out, false), Ok(1));
        let record: Value = serde_json::from_slice(&out).unwrap();
        // Its fill moved back one unit, as the PC logs a glyph's fill.
        assert_eq!(record["glyph_box"], serde_json::json!([570, 71, 582, 91]));
    }

    #[test]
    fn a_mirrored_picture_keeps_its_texels_and_turn_and_glyphs_fold_into_lines() {
        let input = [
            "{\"ev\":\"page_key\",\"call\":\"_ms_page\",\"page\":1,\"label\":\"x\",\"message\":7,\"segment\":0,\"frame\":5}",
            "{\"ev\":\"dl_quad\",\"frame\":5,\"order\":0,\"target\":\"display\",\"dest\":[0,0,256,128],\
             \"corners\":[[256,0],[256,128],[0,0],[0,128]],\"picture\":{\"texels\":[0,0,256,128],\"size\":[256,128],\
             \"pitch\":256,\"empty\":[]},\"src\":[0,0,1,1],\"texture\":\"dzi:data/a.dzi#0/0_0\",\
             \"fill\":\"0xffffffff\",\"blend\":[1,5,6,1],\"program\":\"texture\"}",
            "{\"ev\":\"dl_quad\",\"frame\":5,\"order\":1,\"target\":\"display\",\"dest\":[10,20,30,40],\"src\":[0,0,1,1],\
             \"texture\":\"glyph:65\",\"fill\":\"0xff000000\",\"blend\":[1,5,6,1],\"program\":\"texture\"}",
            "{\"ev\":\"dl_quad\",\"frame\":5,\"order\":2,\"target\":\"display\",\"dest\":[30,21,50,41],\"src\":[0,0,1,1],\
             \"texture\":\"glyph:66\",\"fill\":\"0xff000000\",\"blend\":[1,5,6,1],\"program\":\"texture\"}",
            "{\"ev\":\"dl_quad\",\"frame\":5,\"order\":3,\"target\":\"display\",\"dest\":[10,45,30,65],\"src\":[0,0,1,1],\
             \"texture\":\"glyph:67\",\"fill\":\"0xff000000\",\"blend\":[1,5,6,1],\"program\":\"texture\"}",
            "{\"ev\":\"dl_frame\",\"frame\":5,\"ms\":166.666,\"quads\":4,\"passes\":1}",
        ]
        .join("\n");
        let mut out = Vec::new();
        assert_eq!(fold(input.as_bytes(), &mut out, false), Ok(1));
        let record: Value = serde_json::from_slice(&out).unwrap();
        let picture = &record["pictures"][0];
        assert_eq!(picture[10], serde_json::json!([0, 0, 65_536, 32_768]));
        assert_eq!(picture[11], 2);
        let lines = record["glyph_lines"].as_array().unwrap();
        assert_eq!(lines.len(), 2);
        assert_eq!(
            lines[0].as_array().unwrap()[1..],
            serde_json::json!([9, 19, 49, 40, 2]).as_array().unwrap()[..]
        );
        assert_eq!(
            lines[1].as_array().unwrap()[1..],
            serde_json::json!([9, 44, 29, 64, 1]).as_array().unwrap()[..]
        );
    }

    #[test]
    fn a_turn_reads_as_the_pcs_record_writes_it() {
        let upright = [[0.0, 0.0], [0.0, 10.0], [20.0, 0.0], [20.0, 10.0]];
        assert_eq!(turn(upright), 0);
        assert_eq!(turn(upright.map(|[x, y]| [20.0 - x, 10.0 - y])), 3);
        assert_eq!(turn(upright.map(|[x, y]| [10.0 - y, x])), 6);
    }
}
