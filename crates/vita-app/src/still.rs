//! The pictures a run left on screen, still, without the exact copy they can have: what a player could see differ from
//! the PC, counted for the soak driver.

use std::collections::BTreeMap;

/// Frames in a row a picture stands before it counts: two seconds, past the decode of a large copy.
const STILL_FRAMES: u32 = 60;

/// How long each picture has gone without its copy, and those that did for over [`STILL_FRAMES`].
#[derive(Debug, Default)]
pub struct Still {
    frames: BTreeMap<String, u32>,
    /// Each stay that counted: its picture and the frame it passed the limit on.
    pub over: Vec<(String, u64)>,
}

impl Still {
    /// Records that `without` are the pictures on screen without their copy on `frame`; any other picture starts anew.
    pub fn frame<'a>(&mut self, frame: u64, without: impl IntoIterator<Item = &'a str>) {
        let mut before = std::mem::take(&mut self.frames);
        for key in without {
            let (key, stood) = before
                .remove_entry(key)
                .unwrap_or_else(|| (key.to_owned(), 0));
            if stood == STILL_FRAMES {
                self.over.push((key.clone(), frame));
            }
            self.frames.insert(key, stood + 1);
        }
    }

    /// The frames in a row `key` has stood without its copy, up to the last recorded one.
    pub fn stood(&self, key: &str) -> u32 {
        self.frames.get(key).copied().unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::Still;

    #[test]
    fn a_picture_counts_once_a_stay_of_over_60_frames_in_a_row() {
        let mut still = Still::default();
        for frame in 0..60 {
            still.frame(frame, ["a", "b"]);
        }
        assert_eq!(still.over, [], "60 frames are not over 60");
        assert_eq!((still.stood("a"), still.stood("c")), (60, 0));
        for frame in 60..200 {
            still.frame(frame, ["a"]);
        }
        assert_eq!(still.over, [("a".to_owned(), 60)]);
        still.frame(200, []);
        for frame in 201..262 {
            still.frame(frame, ["a"]);
        }
        assert_eq!(
            still.over,
            [("a".to_owned(), 60), ("a".to_owned(), 261)],
            "its copy came, and went again"
        );
    }
}
