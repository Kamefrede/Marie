//! Renders every glyph the PC recorder captured and requires each to match the PC byte for byte.
//! The font and the capture are game data and stay out of git, so the test reads them from the paths in
//! `MARIE_GLYPH_FONT` (the game's AnticCezanne Pro M `.otf`), `MARIE_GLYPH_TRACE` (a recorder `run-N-trace.jsonl` with
//! glyph events) and `MARIE_GLYPH_DIR` (its `glyphs-N/` folder of PGM files). It skips when any is unset.

use std::path::PathBuf;

fn var(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from)
}

#[test]
fn pc_glyphs_match_byte_for_byte() {
    let (Some(font), Some(trace), Some(dir)) = (
        var("MARIE_GLYPH_FONT"),
        var("MARIE_GLYPH_TRACE"),
        var("MARIE_GLYPH_DIR"),
    ) else {
        eprintln!(
            "skipped: set MARIE_GLYPH_FONT, MARIE_GLYPH_TRACE and MARIE_GLYPH_DIR to compare against the PC capture"
        );
        return;
    };
    let read = |path: &PathBuf| {
        std::fs::read(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
    };
    let trace = String::from_utf8(read(&trace)).expect("the trace is UTF-8");
    let report = art_bench::glyphs::compare(read(&font), &trace, |file| {
        std::fs::read(dir.join(file)).map_err(|error| format!("{file}: {error}"))
    })
    .unwrap_or_else(|error| panic!("{error}"));
    eprintln!("{report:?}");
    assert_eq!(report.glyphs, 65, "the recorder-14 capture holds 65 glyphs");
    assert!(report.exact(), "{report:?}");
}
