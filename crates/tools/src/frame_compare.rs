//! `tools frame-compare`: two 960x544 frames, each a binary PPM, compared per channel. With an edge band (a PGM of
//! the same size, non-zero on the band, as `tools replay` writes), pixels on the band are counted apart, because two
//! rasterisers may cover a quad's edge pixels differently. Passes at a maximum difference of 1 outside the band.

use std::fs;
use std::path::Path;

use gfx::{HEIGHT, WIDTH};

const TOLERANCE: u8 = 1;

pub fn run(a: &Path, b: &Path, edges: Option<&Path>) -> Result<(), String> {
    let pixels = WIDTH as usize * HEIGHT as usize;
    let (a_rgb, b_rgb) = (read(a, "P6", pixels * 3)?, read(b, "P6", pixels * 3)?);
    let band = match edges {
        Some(edges) => read(edges, "P5", pixels)?,
        None => vec![0; pixels],
    };
    let mut max_outside = 0;
    let mut max_on_band = 0;
    let mut differing = 0;
    let mut over_outside = 0;
    let mut histogram = [0_usize; 256];
    for ((pa, pb), on_band) in a_rgb
        .as_chunks::<3>()
        .0
        .iter()
        .zip(b_rgb.as_chunks::<3>().0)
        .zip(&band)
    {
        let worst = pa
            .iter()
            .zip(pb)
            .map(|(ca, cb)| ca.abs_diff(*cb))
            .max()
            .unwrap_or(0);
        differing += usize::from(worst > 0);
        if *on_band == 0 {
            max_outside = max_outside.max(worst);
            over_outside += usize::from(worst > TOLERANCE);
            histogram[usize::from(worst)] += 1;
        } else {
            max_on_band = max_on_band.max(worst);
        }
    }
    let spread: Vec<String> = histogram
        .iter()
        .enumerate()
        .filter(|(_, count)| **count > 0)
        .map(|(diff, count)| format!("{diff}:{count}"))
        .collect();
    let summary = format!(
        "{} vs {}: max channel diff {max_outside} outside the edge band, {max_on_band} on it; {differing} px differ, \
         {over_outside} px over {TOLERANCE} outside the band; outside-band diff:pixels {}",
        a.display(),
        b.display(),
        spread.join(" ")
    );
    if max_outside > TOLERANCE {
        return Err(format!("FAIL {summary}"));
    }
    println!("PASS {summary}");
    Ok(())
}

/// The pixel bytes of a binary PPM or PGM with exactly the header `magic`, 960x544 and maximum 255.
fn read(path: &Path, magic: &str, len: usize) -> Result<Vec<u8>, String> {
    let bytes = fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let header = format!("{magic}\n{WIDTH} {HEIGHT}\n255\n");
    let pixels = bytes.strip_prefix(header.as_bytes()).ok_or_else(|| {
        format!(
            "{} is not a {magic} {WIDTH}x{HEIGHT} image with this exact header",
            path.display()
        )
    })?;
    if pixels.len() != len {
        return Err(format!(
            "{} holds {} pixel bytes, not {len}",
            path.display(),
            pixels.len()
        ));
    }
    Ok(pixels.to_vec())
}
