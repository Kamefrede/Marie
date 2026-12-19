//! The PC recorder's reveal events (`recorder/proxy/src/reveal.rs`) for marie's shown page, so `tools text-timeline`
//! compares marie's reveal with a reference run: `text_range` when a segment starts, `text_fade` at its first progress,
//! first step and 1, `text_reveal` on each frame the drawn set grew, and `text_complete` when the page's last segment
//! shows whole. A record counts as drawn on the first frame its alpha is above 0, as the PC's glyph draw skips the rest.
//!
//! The PC knows a page's record count when it starts; marie knows it once the page clears. So the events wait in
//! [`RevealLog`] until the page's `text_page` line is written.

use scene::text::Reveal;

#[derive(Default)]
pub struct RevealLog {
    lines: Vec<String>,
    range: Option<(usize, usize)>,
    drawn: Vec<bool>,
    drawn_count: usize,
    highest: usize,
    fade: Option<f32>,
    /// The frame and engine ms the current segment first showed whole.
    shown: Option<(u64, u64)>,
}

impl RevealLog {
    /// Logs frame `frame` of page `page`, which holds `records` records so far and showed `reveal`.
    pub fn frame(&mut self, page: u32, frame: u64, records: usize, reveal: Reveal) {
        if records == 0 {
            return;
        }
        let ms = engine::frame_time(frame) / 1000;
        let stamp = format!("\"frame\":{frame},\"ms\":{ms},\"page\":{page}");
        let (from, to) = (reveal.from, reveal.to);
        if self.range != Some((from, to)) {
            self.range = Some((from, to));
            self.fade = None;
            self.shown = None;
            self.lines.push(format!(
                "{{\"ev\":\"text_range\",{stamp},\"from\":{from},\"to\":{to}}}"
            ));
        }
        let progress = reveal.progress;
        if worth_logging(self.fade, progress) {
            self.lines.push(format!(
                "{{\"ev\":\"text_fade\",{stamp},\"from\":{from},\"to\":{to},\"progress\":{progress}}}"
            ));
        }
        self.fade = Some(progress);
        if progress >= 1.0 && self.shown.is_none() {
            self.shown = Some((frame, ms));
        }
        self.drawn.resize(records, false);
        let mut fresh = 0;
        for (index, drawn) in self.drawn.iter_mut().enumerate() {
            if *drawn || reveal.alpha(index) <= 0.0 {
                continue;
            }
            *drawn = true;
            fresh += 1;
            self.highest = self.highest.max(index);
        }
        if fresh == 0 {
            return;
        }
        self.drawn_count += fresh;
        self.lines.push(format!(
            "{{\"ev\":\"text_reveal\",{stamp},\"count\":{},\"index\":{},\"new\":{fresh},\"records\":{records}}}",
            self.drawn_count, self.highest
        ));
    }

    /// Ends page `page` of `records` records: its events, with `text_complete` when its last segment reached the
    /// page's end and showed whole.
    pub fn finish(&mut self, page: u32, records: usize) -> Vec<String> {
        let finished = std::mem::take(self);
        let mut lines = finished.lines;
        if let (Some((_, to)), Some((frame, ms))) = (finished.range, finished.shown)
            && to >= records
        {
            lines.push(format!(
                "{{\"ev\":\"text_complete\",\"frame\":{frame},\"ms\":{ms},\"page\":{page},\"records\":{records}}}"
            ));
        }
        lines
    }
}

/// Which `text_fade` values the recorder logs: the start, the first step after it and the end.
fn worth_logging(last: Option<f32>, progress: f32) -> bool {
    match last {
        None => true,
        Some(last) if last.to_bits() == progress.to_bits() => false,
        Some(last) => progress == 0.0 || progress >= 1.0 || last == 0.0,
    }
}
