//! `tools text-diff <a.jsonl> <b.jsonl>`: compares the text layout two recorder traces logged (`text_page` events from
//! `recorder/proxy/src/text.rs`). Pages pair up by their code-point sequence, in order. Each pair is compared on its
//! rect, line breaks, line tops and every record's pen and ink box. The bitmap sizes (`text_tex`) and the drawn quads
//! (`text_quad`) are expected to differ between back buffers, so they are summarised per run, not diffed.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::Value;

/// How many mismatches are printed in full.
const SHOWN: usize = 10;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Record {
    code: i64,
    pen: [i64; 4],
    ink: [i64; 4],
    size: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Page {
    number: i64,
    rect: [i64; 4],
    records: Vec<Record>,
}

impl Page {
    fn codes(&self) -> Vec<i64> {
        self.records.iter().map(|record| record.code).collect()
    }

    /// The first record index of each line: a line starts wherever the pen box's top changes.
    fn breaks(&self) -> Vec<usize> {
        (0..self.records.len())
            .filter(|&index| {
                index == 0 || self.records[index].pen[1] != self.records[index - 1].pen[1]
            })
            .collect()
    }
}

#[derive(Default)]
struct Run {
    pages: Vec<Page>,
    /// `text_tex` size → count.
    tex_sizes: BTreeMap<i64, usize>,
    /// `text_font` pixel sizes in order of appearance, deduplicated.
    font_pixels: Vec<i64>,
    /// Drawn quads: (dest height, texture height) → count.
    quads: BTreeMap<(String, String), usize>,
}

fn numbers<const N: usize>(value: &Value) -> Option<[i64; N]> {
    let list = value.as_array()?;
    if list.len() != N {
        return None;
    }
    let mut out = [0; N];
    for (slot, item) in out.iter_mut().zip(list) {
        *slot = item.as_i64()?;
    }
    Some(out)
}

fn parse_page(event: &Value) -> Option<Page> {
    let records = event["glyphs"]
        .as_array()?
        .iter()
        .map(|glyph| {
            let [code, pl, pt, pr, pb, il, it, ir, ib, size] = numbers::<10>(glyph)?;
            Some(Record {
                code,
                pen: [pl, pt, pr, pb],
                ink: [il, it, ir, ib],
                size,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Page {
        number: event["page"].as_i64()?,
        rect: numbers::<4>(&event["rect"])?,
        records,
    })
}

fn height(rect: &Value) -> String {
    match (rect[1].as_f64(), rect[3].as_f64()) {
        (Some(top), Some(bottom)) => format!("{}", bottom - top),
        _ => "?".to_owned(),
    }
}

fn parse(text: &str) -> Result<Run, String> {
    let mut run = Run::default();
    for (number, line) in text.lines().enumerate() {
        if !line.contains("\"ev\":\"text_") {
            continue;
        }
        let event: Value =
            serde_json::from_str(line).map_err(|error| format!("line {}: {error}", number + 1))?;
        match event["ev"].as_str() {
            Some("text_page") => run.pages.push(
                parse_page(&event)
                    .ok_or_else(|| format!("line {}: malformed text_page", number + 1))?,
            ),
            Some("text_tex") => {
                if let Some(size) = event["size"].as_i64() {
                    *run.tex_sizes.entry(size).or_default() += 1;
                }
            }
            Some("text_font") => {
                if let Some(pixels) = event["pixels"].as_i64()
                    && !run.font_pixels.contains(&pixels)
                {
                    run.font_pixels.push(pixels);
                }
            }
            Some("text_quad") => {
                let key = (height(&event["dest"]), event["texture_size"][1].to_string());
                *run.quads.entry(key).or_default() += 1;
            }
            _ => {}
        }
    }
    Ok(run)
}

#[derive(Default)]
struct Diff {
    pairs: usize,
    lines: usize,
    records: usize,
    unmatched_a: usize,
    unmatched_b: usize,
    mismatches: Vec<String>,
    /// Mismatches by kind: `rect`, `line starts`, then per record the first that differs of `line top`, `pen x`,
    /// `ink` and `size`.
    kinds: BTreeMap<&'static str, usize>,
}

impl Diff {
    fn push(&mut self, kind: &'static str, mismatch: String) {
        *self.kinds.entry(kind).or_default() += 1;
        self.mismatches.push(mismatch);
    }
}

fn compare_pair(a: &Page, b: &Page, diff: &mut Diff) {
    diff.pairs += 1;
    let label = format!("pages {} / {}", a.number, b.number);
    if a.rect != b.rect {
        diff.push(
            "rect",
            format!("{label}: rect {:?} vs {:?}", a.rect, b.rect),
        );
    }
    let (breaks_a, breaks_b) = (a.breaks(), b.breaks());
    diff.lines += breaks_a.len();
    if breaks_a != breaks_b {
        diff.push(
            "line starts",
            format!("{label}: line starts {breaks_a:?} vs {breaks_b:?}"),
        );
    }
    for (index, (ra, rb)) in a.records.iter().zip(&b.records).enumerate() {
        diff.records += 1;
        let kind = if ra.pen[1] != rb.pen[1] || ra.pen[3] != rb.pen[3] {
            "line top"
        } else if ra.pen != rb.pen {
            "pen x"
        } else if ra.ink != rb.ink {
            "ink"
        } else if ra.size != rb.size {
            "size"
        } else {
            continue;
        };
        diff.push(kind, format!(
            "{label} record {index} (code point {}): pen {:?} vs {:?}, ink {:?} vs {:?}, size {} vs {}",
            ra.code, ra.pen, rb.pen, ra.ink, rb.ink, ra.size, rb.size
        ));
    }
}

/// Pairs each page of `a` with the next unused page of `b` holding the same code points.
fn compare(a: &Run, b: &Run) -> Diff {
    let mut diff = Diff::default();
    let mut used = vec![false; b.pages.len()];
    for page in &a.pages {
        let codes = page.codes();
        let partner =
            (0..b.pages.len()).find(|&index| !used[index] && b.pages[index].codes() == codes);
        match partner {
            Some(index) => {
                used[index] = true;
                compare_pair(page, &b.pages[index], &mut diff);
            }
            None => diff.unmatched_a += 1,
        }
    }
    diff.unmatched_b = used.iter().filter(|&&taken| !taken).count();
    diff
}

fn describe(name: &str, run: &Run) -> String {
    format!(
        "{name}: {} pages, layout font px {:?}, TextTex sizes {:?}, quads (dest height, texture height) {:?}",
        run.pages.len(),
        run.font_pixels,
        run.tex_sizes,
        run.quads
    )
}

pub fn run(a: &Path, b: &Path) -> Result<(), String> {
    let read = |path: &Path| {
        std::fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))
    };
    let (run_a, run_b) = (parse(&read(a)?)?, parse(&read(b)?)?);
    let diff = compare(&run_a, &run_b);
    println!("{}", describe("a", &run_a));
    println!("{}", describe("b", &run_b));
    println!(
        "pages compared {}, lines {}, records {}, unmatched a {} b {}, mismatches {}",
        diff.pairs,
        diff.lines,
        diff.records,
        diff.unmatched_a,
        diff.unmatched_b,
        diff.mismatches.len()
    );
    println!("mismatches by kind {:?}", diff.kinds);
    for mismatch in diff.mismatches.iter().take(SHOWN) {
        println!("  {mismatch}");
    }
    if diff.pairs == 0 {
        return Err("no page pairs: nothing was compared".to_owned());
    }
    if diff.mismatches.is_empty() {
        Ok(())
    } else {
        Err(format!("{} layout mismatches", diff.mismatches.len()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page_line(page: u32, glyphs: &str) -> String {
        format!(
            "{{\"seq\":1,\"t_us\":2,\"ev\":\"text_page\",\"page\":{page},\"object\":\"0x10\",\"rect\":[0,0,600,200],\"count\":3,\"glyphs\":[{glyphs}]}}"
        )
    }

    const SAME_LINE: &str =
        "[65,0,0,13,25,1,2,12,20,20],[66,13,0,26,25,14,2,25,20,20],[67,26,0,39,25,27,2,38,20,20]";
    const BROKEN: &str =
        "[65,0,0,13,25,1,2,12,20,20],[66,13,0,26,25,14,2,25,20,20],[67,0,37,13,62,1,39,12,57,20]";

    #[test]
    fn parses_every_text_event_and_skips_the_rest() {
        let trace = [
            "{\"seq\":0,\"t_us\":1,\"ev\":\"attach\"}".to_owned(),
            page_line(1, SAME_LINE),
            "{\"seq\":2,\"t_us\":3,\"ev\":\"text_tex\",\"page\":1,\"code_point\":65,\"size\":25,\"texture\":\"0x1\"}".to_owned(),
            "{\"seq\":3,\"t_us\":4,\"ev\":\"text_font\",\"page\":1,\"size\":20,\"scale\":1.25,\"pixels\":25}".to_owned(),
            "{\"seq\":4,\"t_us\":5,\"ev\":\"text_quad\",\"page\":1,\"index\":0,\"code_point\":65,\"dest\":[1,2,12,20],\"texture_size\":[11,19],\"world\":[]}".to_owned(),
        ]
        .join("\n");
        let run = parse(&trace).expect("parses");
        assert_eq!(run.pages.len(), 1);
        assert_eq!(run.pages[0].records[1].pen, [13, 0, 26, 25]);
        assert_eq!(run.tex_sizes.get(&25), Some(&1));
        assert_eq!(run.font_pixels, [25]);
        assert_eq!(run.quads.get(&("18".to_owned(), "19".to_owned())), Some(&1));
    }

    #[test]
    fn breaks_start_where_the_pen_top_changes() {
        let run = parse(&page_line(1, BROKEN)).expect("parses");
        assert_eq!(run.pages[0].breaks(), [0, 2]);
    }

    #[test]
    fn identical_layouts_at_different_bitmap_sizes_match() {
        let a = parse(&page_line(1, SAME_LINE)).expect("parses");
        let b = parse(
            &[
                page_line(4, "[90,0,0,9,25,0,0,9,25,20]"),
                page_line(5, SAME_LINE),
            ]
            .join("\n"),
        )
        .expect("parses");
        let diff = compare(&a, &b);
        assert_eq!((diff.pairs, diff.lines, diff.records), (1, 1, 3));
        assert_eq!((diff.unmatched_a, diff.unmatched_b), (0, 1));
        assert_eq!(diff.mismatches, Vec::<String>::new());
    }

    #[test]
    fn a_moved_break_is_a_mismatch() {
        let a = parse(&page_line(1, SAME_LINE)).expect("parses");
        let b = parse(&page_line(1, BROKEN)).expect("parses");
        let diff = compare(&a, &b);
        assert_eq!(diff.pairs, 1);
        assert_eq!(diff.mismatches.len(), 2, "{:?}", diff.mismatches);
        assert!(diff.mismatches[0].contains("line starts [0] vs [0, 2]"));
        assert_eq!(
            diff.kinds,
            BTreeMap::from([("line starts", 1), ("line top", 1)])
        );
    }

    #[test]
    fn a_malformed_page_is_an_error() {
        let error = parse(&page_line(1, "[65,0,0]")).err().expect("fails");
        assert!(error.contains("malformed text_page"));
    }
}
