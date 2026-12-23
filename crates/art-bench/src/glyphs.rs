//! The PC glyph check: renders every glyph a recorder trace captured and compares it with the PC's bitmap.
//!
//! The trace's `glyph_face` event names the face and its darkening state; each `glyph` event names a code point, its
//! size, load flags, box, 16.16 advance and the PGM file holding the PC's 8-bit coverage.

use glyph::Face;
use glyph::raster::render;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Report {
    pub glyphs: u32,
    /// Glyphs whose box (left, top, width, rows) differs from the PC's.
    pub box_mismatches: u32,
    /// Glyphs whose 26.6 advance differs from the PC's.
    pub advance_mismatches: u32,
    /// Glyphs with any coverage byte off by more than 1.
    pub over_one: u32,
    /// The largest coverage difference over every compared pixel.
    pub max_delta: u8,
    /// The sum of absolute coverage differences, and the number of pixels compared.
    pub delta_sum: u64,
    pub pixels: u64,
}

impl Report {
    #[must_use]
    pub const fn exact(&self) -> bool {
        self.glyphs > 0
            && self.box_mismatches == 0
            && self.advance_mismatches == 0
            && self.delta_sum == 0
    }
}

struct Captured<'a> {
    code_point: u32,
    file: &'a str,
    ppem: u32,
    left: i32,
    top: i32,
    advance_16_16: i64,
}

/// Checks every `glyph` event of `trace` against `font`, reading each PC bitmap through `read_capture`.
///
/// # Errors
/// When the font does not open, a trace line lacks a field, a glyph does not load or render, or a capture does not
/// read or parse. A trace glyph drawn with other load flags or a non-identity matrix is an error too: only unhinted
/// upright glyphs were measured.
pub fn compare(
    font: Vec<u8>,
    trace: &str,
    mut read_capture: impl FnMut(&str) -> Result<Vec<u8>, String>,
) -> Result<Report, String> {
    let mut face =
        Face::new(std::sync::Arc::<[u8]>::from(font)).map_err(|error| error.to_string())?;
    let mut report = Report::default();
    let mut ppem = 0;
    for line in trace
        .lines()
        .filter(|line| line.contains("\"ev\":\"glyph\""))
    {
        let captured = parse(line).ok_or_else(|| format!("unreadable glyph event: {line}"))?;
        if captured.ppem != ppem {
            face.set_pixel_size(captured.ppem)
                .map_err(|error| error.to_string())?;
            ppem = captured.ppem;
        }
        let glyph = face
            .load(captured.code_point)
            .map_err(|error| error.to_string())?;
        let bitmap = render(&glyph.outline())
            .map_err(|error| format!("U+{:04X}: {error:?}", captured.code_point))?;
        let capture = read_capture(captured.file)?;
        let (width, rows, pc) =
            pgm(&capture).ok_or_else(|| format!("{}: not an 8-bit PGM", captured.file))?;
        report.glyphs += 1;
        if i64::from(glyph.advance) << 10 != captured.advance_16_16 {
            report.advance_mismatches += 1;
        }
        let same_box = (bitmap.width, bitmap.rows) == (width, rows)
            && (width == 0
                || rows == 0
                || (bitmap.left, bitmap.top) == (captured.left, captured.top));
        if !same_box {
            report.box_mismatches += 1;
            continue;
        }
        let deltas = bitmap
            .buffer
            .iter()
            .zip(pc)
            .map(|(&ours, &theirs)| ours.abs_diff(theirs));
        let worst = deltas.clone().max().unwrap_or(0);
        report.max_delta = report.max_delta.max(worst);
        report.delta_sum += deltas.map(u64::from).sum::<u64>();
        report.pixels += u64::from(width) * u64::from(rows);
        if worst > 1 {
            report.over_one += 1;
        }
    }
    Ok(report)
}

fn parse(line: &str) -> Option<Captured<'_>> {
    if !line.contains("\"load_flags\":2,") || !line.contains("\"matrix\":[65536,0,0,65536]") {
        return None;
    }
    let ppem = field(line, "x_ppem")?;
    (field(line, "y_ppem")? == ppem).then_some(())?;
    Some(Captured {
        code_point: u32::try_from(field(line, "code_point")?).ok()?,
        file: text_field(line, "file")?,
        ppem: u32::try_from(ppem).ok()?,
        left: i32::try_from(field(line, "left")?).ok()?,
        top: i32::try_from(field(line, "top")?).ok()?,
        advance_16_16: field(line, "advance_x")?,
    })
}

fn field(line: &str, key: &str) -> Option<i64> {
    let start = line.find(&format!("\"{key}\":"))? + key.len() + 3;
    let rest = &line[start..];
    let end = rest.find([',', '}']).unwrap_or(rest.len());
    rest[..end].parse().ok()
}

fn text_field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let start = line.find(&format!("\"{key}\":\""))? + key.len() + 4;
    let rest = &line[start..];
    Some(&rest[..rest.find('"')?])
}

/// A binary PGM with maxval 255: width, rows and the pixels, top row first.
fn pgm(bytes: &[u8]) -> Option<(u32, u32, &[u8])> {
    let mut rest = bytes.strip_prefix(b"P5")?;
    let mut header = [0u32; 3];
    for value in &mut header {
        let start = rest.iter().position(|byte| !byte.is_ascii_whitespace())?;
        let digits = rest[start..]
            .iter()
            .take_while(|byte| byte.is_ascii_digit())
            .count();
        *value = std::str::from_utf8(&rest[start..start + digits])
            .ok()?
            .parse()
            .ok()?;
        rest = &rest[start + digits..];
    }
    let [width, rows, 255] = header else {
        return None;
    };
    let pixels = rest.get(1..)?;
    let size = usize::try_from(u64::from(width) * u64::from(rows)).ok()?;
    (pixels.len() == size).then_some((width, rows, pixels))
}
