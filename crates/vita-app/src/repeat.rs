//! A held D-pad button's repeat, as the PC's pad poller (`0x4ff890`) repeats a held button: its key again after the
//! keyboard delay, `(SPI_GETKEYBOARDDELAY + 1) * 250` ms (500 ms when the call fails, Windows' default delay 1 gives
//! 500 too), then every `(31 - SPI_GETKEYBOARDSPEED) * 367 / 31 + 33` ms (33 at Windows' default speed 31). Only the
//! button pressed last repeats; a new press starts its own delay.

/// The delay before the first repeat, in ms.
pub const DELAY_MS: u64 = 500;
/// The time between repeats, in ms.
pub const RATE_MS: u64 = 33;

/// The button repeating and when it next repeats.
#[derive(Debug, Default)]
pub struct Repeat {
    held: Option<(u32, u64)>,
}

impl Repeat {
    /// Takes the sample at `now_ms`: the buttons `held`, and those of them `pressed` since the last sample, a bit
    /// each. Returns the button that repeats at this sample, if any.
    pub fn sample(&mut self, now_ms: u64, held: u32, pressed: u32) -> Option<u32> {
        if let Some(button) = highest_bit(pressed) {
            self.held = Some((button, now_ms + DELAY_MS));
            return None;
        }
        let (button, due) = self.held?;
        if held & button == 0 {
            self.held = None;
            return None;
        }
        if now_ms < due {
            return None;
        }
        self.held = Some((button, now_ms + RATE_MS));
        Some(button)
    }
}

const fn highest_bit(bits: u32) -> Option<u32> {
    if bits == 0 {
        None
    } else {
        Some(1 << bits.ilog2())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UP: u32 = 0x10;
    const DOWN: u32 = 0x40;

    /// Samples every 33 ms from `from_ms` to `to_ms` with `held` pressed at the first, the times that repeat.
    fn repeats(repeat: &mut Repeat, from_ms: u64, to_ms: u64, held: u32) -> Vec<u64> {
        (from_ms..=to_ms)
            .step_by(33)
            .filter(|&now| {
                let pressed = if now == from_ms { held } else { 0 };
                repeat.sample(now, held, pressed).is_some()
            })
            .collect()
    }

    #[test]
    fn a_held_button_repeats_after_the_delay_then_at_the_rate() {
        let mut repeat = Repeat::default();
        let times = repeats(&mut repeat, 0, 700, UP);
        assert_eq!(times.first(), Some(&528), "the first sample past 500 ms");
        assert!(times.windows(2).all(|pair| pair[1] - pair[0] == 33));
        assert_eq!(times.len(), 6);
    }

    #[test]
    fn a_release_stops_it_and_a_new_press_starts_its_own_delay() {
        let mut repeat = Repeat::default();
        repeats(&mut repeat, 0, 600, UP);
        assert_eq!(repeat.sample(633, 0, 0), None, "released");
        assert_eq!(
            repeat.sample(666, UP, 0),
            None,
            "held again without a press"
        );
        assert_eq!(repeats(&mut repeat, 700, 1250, DOWN), [1228]);
    }

    #[test]
    fn only_the_button_pressed_last_repeats() {
        let mut repeat = Repeat::default();
        repeat.sample(0, UP, UP);
        repeat.sample(100, UP | DOWN, DOWN);
        assert_eq!(
            repeat.sample(550, UP | DOWN, 0),
            None,
            "Down's delay runs from 100"
        );
        assert_eq!(repeat.sample(600, UP | DOWN, 0), Some(DOWN));
    }
}
