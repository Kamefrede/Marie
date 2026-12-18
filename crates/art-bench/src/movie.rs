//! The `movie` step's bookkeeping: where the movie sits on screen, and which frames came late or never came.

use std::fmt::Write as _;

use crate::scene::{ms, percentile};

const SCREEN: [f32; 2] = [960.0, 544.0];
/// One frame at 30 fps.
const FRAME_US: u64 = 33_333;
const FRAME_MS: u64 = 33;

/// The movie fitted inside the 960x544 screen, centred.
///
/// A triangle strip of (x, y, u, v) in normalised device coordinates: top-left, bottom-left, top-right,
/// bottom-right. The decoder pads each frame to `padded`, so the texture coordinates stop at the picture's own edge.
#[must_use]
pub fn letterbox(size: [u32; 2], padded: [u32; 2]) -> [[f32; 4]; 4] {
    let [width, height] = size.map(to_f32);
    let scale = (SCREEN[0] / width).min(SCREEN[1] / height);
    let half_x = width * scale / SCREEN[0];
    let half_y = height * scale / SCREEN[1];
    let u = width / to_f32(padded[0]);
    let v = height / to_f32(padded[1]);
    [
        [-half_x, half_y, 0.0, 0.0],
        [-half_x, -half_y, 0.0, v],
        [half_x, half_y, u, 0.0],
        [half_x, -half_y, u, v],
    ]
}

fn to_f32(value: u32) -> f32 {
    f32::from(u16::try_from(value).unwrap_or(u16::MAX))
}

/// Every video frame the step showed and what each call cost, in microseconds.
#[derive(Default)]
pub struct Playback {
    first: Option<(u64, u64)>,
    last_timestamp_ms: Option<u64>,
    last_shown_us: Option<u64>,
    pub size: [u32; 2],
    pub shown: u32,
    /// Shown more than one frame after its timestamp, counted from the first frame.
    pub late: u32,
    /// Frames the timestamps skip over: the player dropped them.
    pub skipped: u64,
    /// Takes that returned the frame already shown.
    pub repeated: u32,
    pub take_us: Vec<u64>,
    pub draw_us: Vec<u64>,
    pub interval_us: Vec<u64>,
}

impl Playback {
    /// Records a frame with presentation time `timestamp_ms`, taken at `now_us`. Returns false, and counts a
    /// repeat, when the player handed back the frame it handed last: `Vita3K`'s player returns a frame on every call.
    pub fn shown(&mut self, now_us: u64, timestamp_ms: u64) -> bool {
        if self.last_timestamp_ms == Some(timestamp_ms) {
            self.repeated += 1;
            return false;
        }
        self.shown += 1;
        let (start_us, start_timestamp) = *self.first.get_or_insert((now_us, timestamp_ms));
        let due_us = start_us + timestamp_ms.saturating_sub(start_timestamp) * 1000;
        if now_us > due_us + FRAME_US {
            self.late += 1;
        }
        if let Some(last) = self.last_timestamp_ms {
            let gap = timestamp_ms.saturating_sub(last);
            self.skipped += ((gap + FRAME_MS / 2) / FRAME_MS).saturating_sub(1);
        }
        if let Some(last) = self.last_shown_us {
            self.interval_us.push(now_us - last);
        }
        self.last_timestamp_ms = Some(timestamp_ms);
        self.last_shown_us = Some(now_us);
        true
    }

    /// When the first frame was shown, on the caller's clock.
    #[must_use]
    pub fn first_shown_us(&self) -> Option<u64> {
        self.first.map(|(us, _)| us)
    }

    /// The counts and the p50/p99 of each timing, as JSON object fields.
    #[must_use]
    pub fn json_fields(&mut self) -> String {
        let mut fields = format!(
            "\"width\":{},\"height\":{},\"frames_shown\":{},\"frames_late\":{},\"frames_skipped\":{},\"frames_repeated\":{},\"last_timestamp_ms\":{}",
            self.size[0],
            self.size[1],
            self.shown,
            self.late,
            self.skipped,
            self.repeated,
            self.last_timestamp_ms.unwrap_or(0),
        );
        for (name, samples) in [
            ("take", &mut self.take_us),
            ("draw", &mut self.draw_us),
            ("interval", &mut self.interval_us),
        ] {
            samples.sort_unstable();
            let _ = write!(
                fields,
                ",\"{name}_ms_p50\":{},\"{name}_ms_p99\":{}",
                ms(percentile(samples, 50)),
                ms(percentile(samples, 99)),
            );
        }
        fields
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_4_by_3_movie_fills_the_height_and_stops_at_its_padding() {
        let strip = letterbox([800, 600], [800, 608]);
        let half_x = 800.0 * (544.0 / 600.0) / 960.0;
        assert!((strip[0][0] + half_x).abs() < 1e-6);
        assert!((strip[0][1] - 1.0).abs() < 1e-6);
        assert!((strip[3][3] - 600.0 / 608.0).abs() < 1e-6);
        assert!((strip[3][2] - 1.0).abs() < 1e-6);
    }

    #[test]
    fn counts_dropped_and_late_frames() {
        let mut playback = Playback::default();
        // On time, on time, then the player skips two frames (100 -> 200 ms), then one frame shown 50 ms late.
        for (now_us, timestamp_ms) in [
            (1_000_000, 0),
            (1_033_000, 33),
            (1_066_000, 66),
            (1_100_000, 100),
            (1_200_000, 200),
            (1_283_000, 233),
            (1_290_000, 233),
        ] {
            playback.shown(now_us, timestamp_ms);
        }
        assert_eq!(playback.shown, 6);
        assert_eq!(playback.repeated, 1);
        assert_eq!(playback.skipped, 2);
        assert_eq!(playback.late, 1);
        assert_eq!(playback.first_shown_us(), Some(1_000_000));
        let fields = playback.json_fields();
        assert!(fields.contains("\"frames_skipped\":2"), "{fields}");
        assert!(fields.contains("\"interval_ms_p50\":34.000"), "{fields}");
    }
}
