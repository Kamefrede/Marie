//! Requires our metrics to equal the PC's at its ink-box read (`0x50d3b0`): width, height and top from FreeType, and
//! the left bearing from the font's `hmtx` side bearing, which the PC's slot holds unscaled. The font and the trace are
//! game data and stay out of git, so the test reads them from `MARIE_GLYPH_FONT` (the game's AnticCezanne Pro M
//! `.otf`) and `MARIE_GLYPH_BOX_TRACE` (a recorder `run-N-trace.jsonl` with `glyph_box` events). It skips when either
//! is unset.

fn field<'a>(line: &'a str, name: &str, close: char) -> &'a str {
    let key = format!("\"{name}\":");
    let start = line
        .find(&key)
        .unwrap_or_else(|| panic!("no {name}: {line}"))
        + key.len();
    let rest = &line[start..];
    &rest[..rest
        .find(close)
        .unwrap_or_else(|| panic!("unclosed {name}: {line}"))]
}

#[test]
fn pc_slot_metrics_match_at_25_ppem() {
    let (Some(font), Some(trace)) = (
        std::env::var_os("MARIE_GLYPH_FONT"),
        std::env::var_os("MARIE_GLYPH_BOX_TRACE"),
    ) else {
        eprintln!(
            "skipped: set MARIE_GLYPH_FONT and MARIE_GLYPH_BOX_TRACE to compare against the PC's slot metrics"
        );
        return;
    };
    let mut face = glyph::Face::new(std::sync::Arc::<[u8]>::from(
        std::fs::read(font).expect("the font reads"),
    ))
    .expect("the font opens");
    face.set_pixel_size(25).expect("25 ppem");
    let trace = std::fs::read_to_string(trace).expect("the trace reads");
    let mut boxes = 0;
    for line in trace
        .lines()
        .filter(|line| line.contains("\"ev\":\"glyph_box\""))
    {
        let code_point: u32 = field(line, "code_point", ',')
            .parse()
            .expect("a code point");
        let pc: Vec<i32> = field(line, "metrics", ']')
            .trim_start_matches('[')
            .split(',')
            .map(|value| value.trim().parse().expect("a metric"))
            .collect();
        let ours = face.load(code_point).expect("the glyph loads");
        let ours = [
            ours.width,
            ours.height,
            i32::from(ours.side_bearing),
            ours.bearing_y,
        ];
        assert_eq!(
            ours,
            pc[..4],
            "U+{code_point:04X}: width, height, left and top bearing"
        );
        boxes += 1;
    }
    assert_eq!(
        boxes, 66,
        "the recorder-wine-5 run-box trace holds 66 glyph boxes"
    );
}
