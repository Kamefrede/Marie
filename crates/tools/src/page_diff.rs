//! `tools page-diff <pc.jsonl> <ours.jsonl>`: compares settled pages, the recorder's `page` records
//! (`recorder/proxy/src/drawlist/page.rs`) against the same records from our engine.
//!
//! A page is paired by its label, message id and segment when both records carry them, else by its ordinal among
//! the shown pages (records with a `frame`) of each run: both runs start at one place and take the same picks.
//! Pictures pair by file hash, in order within one file. A rect edge 1 px or less apart and an alpha 1 of 255 or
//! less apart pass. Findings are counted by kind; each kind lists its labels and its first three pages.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;

use serde_json::Value;

/// Rects are in 1/256 px.
const PIXEL: i64 = 256;
const ALPHA_TOLERANCE: i64 = 1;
const SHOWN: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Picture {
    file: String,
    rect: [i64; 4],
    alpha: i64,
    factor: i64,
    blend: [i64; 2],
}

#[derive(Debug, Clone, PartialEq)]
struct Page {
    /// Label, message id and segment, when the record carries them.
    key: Option<(String, i64, i64)>,
    ordinal: usize,
    pictures: Vec<Picture>,
    glyphs: i64,
    glyph_box: Option<[f64; 4]>,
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

fn picture(value: &Value) -> Option<Picture> {
    let list = value.as_array()?;
    let number = |at: usize| list.get(at).and_then(Value::as_i64);
    Some(Picture {
        file: list.first()?.as_str()?.to_owned(),
        rect: [number(1)?, number(2)?, number(3)?, number(4)?],
        alpha: number(5)?,
        factor: number(6)?,
        blend: [number(7)?, number(8)?],
    })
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
        .collect::<Option<Vec<_>>>()?;
    let glyph_box = event["glyph_box"].as_array().and_then(|list| {
        let numbers: Vec<f64> = list.iter().filter_map(Value::as_f64).collect();
        <[f64; 4]>::try_from(numbers).ok()
    });
    Some(Page {
        key,
        ordinal,
        pictures,
        glyphs: event["glyphs"].as_i64()?,
        glyph_box,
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

/// One finding: its kind and the page it was found on.
type Finding = (&'static str, Page);

fn compare(pc: &Page, ours: &Page, findings: &mut Vec<Finding>) {
    let mut found = |kind: &'static str| findings.push((kind, pc.clone()));
    let mut by_file: BTreeMap<&str, (Vec<&Picture>, Vec<&Picture>)> = BTreeMap::new();
    for picture in &pc.pictures {
        by_file.entry(&picture.file).or_default().0.push(picture);
    }
    for picture in &ours.pictures {
        by_file.entry(&picture.file).or_default().1.push(picture);
    }
    for (theirs, mine) in by_file.values() {
        if theirs.len() > mine.len() {
            found("picture only on the PC");
        }
        if mine.len() > theirs.len() {
            found("picture only in ours");
        }
        for (a, b) in theirs.iter().zip(mine) {
            if a.rect
                .iter()
                .zip(&b.rect)
                .any(|(x, y)| (x - y).abs() > PIXEL)
            {
                found("picture place or size");
            }
            if (a.alpha - b.alpha).abs() > ALPHA_TOLERANCE
                || (a.factor - b.factor).abs() > ALPHA_TOLERANCE
            {
                found("picture alpha");
            }
            if a.blend != b.blend {
                found("picture blend");
            }
        }
    }
    if pc.glyphs != ours.glyphs {
        found("glyph count");
    }
    let boxes_apart = match (pc.glyph_box, ours.glyph_box) {
        (Some(a), Some(b)) => a.iter().zip(&b).any(|(x, y)| (x - y).abs() > 1.0),
        (a, b) => a.is_some() != b.is_some(),
    };
    if boxes_apart {
        found("glyph box");
    }
}

fn report(pc: &[Page], ours: &[Page]) -> String {
    let mut findings = Vec::new();
    let keyed = pc.iter().chain(ours).all(|page| page.key.is_some());
    let mut paired = 0;
    if keyed {
        let mine: BTreeMap<_, _> = ours.iter().map(|page| (page.key.clone(), page)).collect();
        let theirs: BTreeSet<_> = pc.iter().map(|page| page.key.clone()).collect();
        for page in pc {
            match mine.get(&page.key) {
                Some(other) => {
                    paired += 1;
                    compare(page, other, &mut findings);
                }
                None => findings.push(("page only on the PC", page.clone())),
            }
        }
        for page in ours.iter().filter(|page| !theirs.contains(&page.key)) {
            findings.push(("page only in ours", page.clone()));
        }
    } else {
        for (a, b) in pc.iter().zip(ours) {
            paired += 1;
            compare(a, b, &mut findings);
        }
        for page in pc.iter().skip(ours.len()) {
            findings.push(("page only on the PC", page.clone()));
        }
        for page in ours.iter().skip(pc.len()) {
            findings.push(("page only in ours", page.clone()));
        }
    }
    let mut kinds: BTreeMap<&str, Vec<&Page>> = BTreeMap::new();
    for (kind, page) in &findings {
        kinds.entry(kind).or_default().push(page);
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
        .map(|(_, page)| page.ordinal)
        .collect::<BTreeSet<_>>();
    let _ = writeln!(out, "pages with a finding: {}", with_findings.len());
    out.push_str("kind\tfindings\tlabels\tfirst pages\n");
    for (kind, pages) in &kinds {
        let labels: BTreeSet<String> = pages.iter().map(|page| page.label()).collect();
        let first: Vec<String> = pages.iter().take(SHOWN).map(|page| page.place()).collect();
        let _ = writeln!(
            out,
            "{kind}\t{}\t{}\t{}",
            pages.len(),
            labels.into_iter().collect::<Vec<_>>().join(","),
            first.join("; ")
        );
    }
    out
}

pub fn main(args: &[String]) -> Result<(), String> {
    let [pc, ours] = args else {
        return Err("usage: tools page-diff <pc.jsonl> <ours.jsonl>".to_owned());
    };
    let read = |path: &str| {
        std::fs::read_to_string(Path::new(path)).map_err(|error| format!("{path}: {error}"))
    };
    print!("{}", report(&parse(&read(pc)?), &parse(&read(ours)?)));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = r#"{"ev":"page","call":"_ms_page","page":1,"frame":5,"moving":false,"pictures":[["00000000000000aa",0,0,327680,184320,255,255,5,6]],"glyphs":2,"glyph_box":[10,20,50,41],"glyph_hash":"0"}"#;

    #[test]
    fn equal_runs_have_no_findings_and_a_moved_picture_and_a_lost_glyph_are_found() {
        let pc = parse(&format!("{PAGE}\n{PAGE}\n"));
        let same = report(&pc, &parse(&format!("{PAGE}\n{PAGE}\n")));
        assert!(same.contains("paired 2 by ordinal"));
        assert!(same.contains("pages with a finding: 0"));

        let moved = PAGE
            .replace("327680", "328000")
            .replace("\"glyphs\":2", "\"glyphs\":1");
        let shifted_within_a_pixel = PAGE.replace("327680", "327900");
        let ours = parse(&format!("{shifted_within_a_pixel}\n{moved}\n"));
        let found = report(&pc, &ours);
        assert!(found.contains("pages with a finding: 1"));
        assert!(found.contains("picture place or size\t1\t?\tpage 1"));
        assert!(found.contains("glyph count\t1"));
    }

    #[test]
    fn an_unshown_page_is_not_paired_and_an_extra_page_is_found() {
        let unshown = r#"{"ev":"page","call":"_ms_page","page":2,"frame":null}"#;
        let pc = parse(&format!("{PAGE}\n{unshown}\n"));
        let found = report(&pc, &parse(&format!("{PAGE}\n{PAGE}\n")));
        assert!(found.contains("pages: PC 1, ours 2, paired 1"));
        assert!(found.contains("page only in ours\t1"));
    }
}
