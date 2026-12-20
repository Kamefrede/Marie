//! `--drawlist <file> --at-ms <times>`: the draw list at exact engine times, in the PC recorder's record
//! (research/drawlist.md). A time's list is the scene of the last frame at or before it, drawn at the time itself;
//! the text the frame drew is laid over it unchanged.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufWriter, Write as _};
use std::path::Path;

use gfx::{DrawList, Quad, Source, Target, TextureId};
use scene::Scene;

pub struct Recorder {
    out: BufWriter<File>,
    /// Requested engine times in ms, ascending.
    times: Vec<u64>,
    next: usize,
    lines: String,
}

/// Engine times from `ms,ms,...` or `from..to` (every ms between, both ends included) or `from..to:step`.
pub fn parse_times(spec: &str) -> Result<Vec<u64>, String> {
    let bad = || format!("--at-ms takes ms,ms,... or from..to[:step], not {spec}");
    let Some((from, rest)) = spec.split_once("..") else {
        let mut times = spec
            .split(',')
            .map(str::parse)
            .collect::<Result<Vec<u64>, _>>()
            .map_err(|_| bad())?;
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
        .collect())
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

    /// Writes every requested time that frame `frame` shows. `list` is the frame's list, whose display pass holds
    /// `scene_quads` scene quads and then the text's.
    pub fn frame(
        &mut self,
        frame: u64,
        scene: &Scene,
        list: &DrawList,
        scene_quads: usize,
        name: impl Fn(&Quad) -> Option<String>,
    ) -> Result<(), String> {
        let text = list
            .passes
            .iter()
            .rfind(|pass| pass.target == Target::Display)
            .map_or(&[][..], |pass| &pass.quads[scene_quads..]);
        while let Some(&ms) = self.times.get(self.next) {
            let time = ms * 1000;
            if engine::frame_at(time) > frame {
                break;
            }
            self.next += 1;
            if engine::frame_at(time) < frame {
                continue;
            }
            let mut at = scene.frame(time);
            if let Some(display) = at
                .passes
                .iter_mut()
                .rfind(|pass| pass.target == Target::Display)
            {
                display.quads.extend_from_slice(text);
            }
            let movies: HashMap<TextureId, u64> = scene
                .movie_frames(time)
                .into_iter()
                .map(|(texture, shown, _)| (texture, shown))
                .collect();
            trace::drawlist::write(&mut self.lines, frame, ms, &at, |quad| {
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
