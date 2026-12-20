//! `--drawlist <file> --at-ms <times>`: the draw list at exact engine times, in the PC recorder's record
//! (research/drawlist.md). A time's list is the scene of the last frame at or before it, drawn at the time itself;
//! the text the frame drew is laid over it unchanged.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufWriter, Write as _};
use std::path::Path;

use engine::Engine;
use gfx::{DrawList, Quad, Source, Target, TextureId};

pub struct Recorder {
    out: BufWriter<File>,
    /// Requested engine times in us, ascending.
    times: Vec<u64>,
    next: usize,
    lines: String,
}

/// Engine times in us from `ms,ms,...` (each ms may carry a fraction, as `drawlist-diff --times` prints frame times
/// such as 7533.333) or `from..to` (every whole ms between, both ends included) or `from..to:step`.
pub fn parse_times(spec: &str) -> Result<Vec<u64>, String> {
    let bad = || format!("--at-ms takes ms,ms,... or from..to[:step], not {spec}");
    let Some((from, rest)) = spec.split_once("..") else {
        let mut times = spec
            .split(',')
            .map(micros)
            .collect::<Option<Vec<u64>>>()
            .ok_or_else(bad)?;
        times.sort_unstable();
        times.dedup();
        return Ok(times);
    };
    let (to, step) = rest.split_once(':').unwrap_or((rest, "1"));
    let [Ok(from), Ok(to), Ok(step @ 1..)] = [from, to, step].map(str::parse::<u64>) else {
        return Err(bad());
    };
    Ok((from..=to)
        .step_by(usize::try_from(step).map_err(|_| bad())?)
        .map(|ms| ms * 1000)
        .collect())
}

/// `ms` with up to three decimals, in us.
fn micros(ms: &str) -> Option<u64> {
    let (whole, fraction) = ms.split_once('.').unwrap_or((ms, ""));
    if fraction.len() > 3 || !fraction.bytes().all(|digit| digit.is_ascii_digit()) {
        return None;
    }
    let fraction = format!("{fraction:0<3}").parse::<u64>().ok()?;
    Some(whole.parse::<u64>().ok()? * 1000 + fraction)
}

impl Recorder {
    pub fn new(path: &Path, times: Vec<u64>) -> Result<Self, String> {
        let file = File::create(path).map_err(|error| format!("{}: {error}", path.display()))?;
        Ok(Self {
            out: BufWriter::new(file),
            times,
            next: 0,
            lines: String::new(),
        })
    }

    pub const fn done(&self) -> bool {
        self.next == self.times.len()
    }

    /// Writes every requested time that frame `frame` shows, its scene placed at the time itself. `list` is the frame's list, whose display pass holds
    /// `scene_quads` scene quads and then the text's. `count` gives a movie texture's packet count at a clock.
    pub fn frame(
        &mut self,
        frame: u64,
        engine: &Engine,
        list: &DrawList,
        scene_quads: usize,
        count: impl Fn(TextureId, u64, bool) -> Result<Option<u64>, String>,
        name: impl Fn(&Quad) -> Option<String>,
    ) -> Result<(), String> {
        let text = list
            .passes
            .iter()
            .rfind(|pass| pass.target == Target::Display)
            .map_or(&[][..], |pass| &pass.quads[scene_quads..]);
        while let Some(&time) = self.times.get(self.next) {
            if engine::frame_at(time) > frame {
                break;
            }
            self.next += 1;
            if engine::frame_at(time) < frame {
                continue;
            }
            let scene = engine.scene_at(time);
            let mut at = scene.frame(time);
            if let Some(display) = at
                .passes
                .iter_mut()
                .rfind(|pass| pass.target == Target::Display)
            {
                display.quads.extend_from_slice(text);
            }
            let mut movies = HashMap::new();
            for (texture, clock, once) in scene.movie_clocks(time) {
                if let Some(shown) = count(texture, clock, once)? {
                    movies.insert(texture, shown);
                }
            }
            trace::drawlist::write(&mut self.lines, frame, time, &at, |quad| {
                let named = name(quad)?;
                let Source::Texture(texture) = quad.source else {
                    return Some(named);
                };
                Some(match movies.get(&texture) {
                    Some(shown) => format!("{named}@{shown}"),
                    None => named,
                })
            });
            self.out
                .write_all(self.lines.as_bytes())
                .map_err(|error| error.to_string())?;
            self.lines.clear();
        }
        Ok(())
    }

    pub fn finish(mut self) -> Result<(), String> {
        self.out.flush().map_err(|error| error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_keep_their_fraction_of_a_ms() {
        assert_eq!(
            parse_times("7533.333,100,7.5"),
            Ok(vec![7500, 100_000, 7_533_333])
        );
        assert_eq!(parse_times("0..20:10"), Ok(vec![0, 10_000, 20_000]));
        assert!(parse_times("1.2345").is_err());
        assert!(parse_times("1.-5").is_err());
    }
}
