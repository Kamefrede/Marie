//! A held D-pad button's repeat, with the PC's keyboard delay and rate at Windows' defaults. Only the button pressed
//! last repeats.

pub const DELAY_MS: u64 = 500;
pub const RATE_MS: u64 = 33;

#[derive(Debug, Default)]
pub struct Repeat {
    held: Option<(u32, u64)>,
}

impl Repeat {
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
