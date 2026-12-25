//! The story's clock on the Vita: a story frame is two of the display's vblanks, so the story runs at the screen's
//! 29.97 frames a second and no frame is ever stepped only because the two clocks drifted apart.

/// The vblanks a story frame lasts.
const FRAME_VBLANKS: i32 = 2;
/// A vblank's time at 60,000 / 1,001 Hz.
const VBLANK_US: u64 = 16_683;

/// What the frame loop does with a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pace {
    /// The frame is early: wait for this vblank count, then step and draw it.
    Wait(i32),
    /// The screen is past the frame: step it without drawing, to catch up.
    Skip,
    Draw,
}

pub struct ScreenClock {
    next: u64,
    /// The vblank count `next` is due at.
    due: i32,
    /// The count the last frame's work started at.
    woke: i32,
}

impl ScreenClock {
    /// A clock at `frame`'s time at vblank count `vblank`: a save's frame starts it there.
    pub const fn start(frame: u64, vblank: i32) -> Self {
        Self {
            next: frame,
            due: vblank,
            woke: vblank,
        }
    }

    /// What to do with `frame` at `vblank`, after the last frame's measured work took `worked_us`.
    ///
    /// A frame the engine jumped to restarts the clock at it. So does a suspend: the count may stand still through one, run on,
    /// or start over, so a count that fell back, or that ran more than [`engine::SUSPEND`] past what `worked_us` explains,
    /// is one, whether or not the resume was heard yet.
    pub fn pace(&mut self, frame: u64, vblank: i32, worked_us: u64) -> Pace {
        let passed = u64::try_from(vblank.wrapping_sub(self.woke));
        let slept = passed.map_or(true, |vblanks| {
            (vblanks * VBLANK_US).saturating_sub(worked_us) > engine::SUSPEND
        });
        if frame != self.next || slept {
            *self = Self::start(frame, vblank);
        }
        let due = self.due;
        self.next = frame + 1;
        self.due = due.wrapping_add(FRAME_VBLANKS);
        self.woke = vblank;
        match vblank.wrapping_sub(due) {
            ..-1 => {
                self.woke = due.wrapping_sub(1);
                Pace::Wait(self.woke)
            }
            -1..=0 => Pace::Draw,
            1.. => Pace::Skip,
        }
    }

    /// The device came back from a suspend: the next frame restarts the clock, so the story goes on from the frame it
    /// slept on.
    pub const fn resumed(&mut self) {
        self.next = u64::MAX;
    }
}

#[cfg(test)]
mod tests {
    use super::{Pace, ScreenClock};

    /// Process time in thirds of a us, in which a vblank at 60,000 / 1,001 Hz is whole.
    const US: u64 = 3;
    const VBLANK: u64 = 50_050;

    /// A frame loop as vita-app's, on a screen whose flips stand two vblanks or more, one flip waiting at most.
    struct Loop {
        clock: ScreenClock,
        now: u64,
        /// What the count reads past the vblanks of `now`.
        offset: i32,
        frame: u64,
        worked_us: u64,
        /// The vblank each drawn frame became visible at.
        flips: Vec<(u64, u64)>,
    }

    impl Loop {
        const fn new(offset: i32) -> Self {
            Self {
                clock: ScreenClock::start(0, offset),
                now: 0,
                offset,
                frame: 0,
                worked_us: 0,
                flips: Vec::new(),
            }
        }

        fn vcount(&self) -> i32 {
            i32::try_from(self.now / VBLANK)
                .unwrap()
                .wrapping_add(self.offset)
        }

        fn frame(&mut self, step_us: u64, draw_us: u64) {
            let pace = self.clock.pace(self.frame, self.vcount(), self.worked_us);
            if let Pace::Wait(until) = pace {
                while self.vcount().wrapping_sub(until) < 0 {
                    self.now = (self.now / VBLANK + 1) * VBLANK;
                }
            }
            self.now += step_us * US;
            self.worked_us = step_us;
            if pace != Pace::Skip {
                self.now += draw_us * US;
                let last = self.flips.last().map(|&(_, vblank)| vblank);
                let flip = (self.now / VBLANK + 1).max(last.map_or(0, |last| last + 2));
                self.now = self.now.max(last.unwrap_or(0) * VBLANK);
                self.flips.push((self.frame, flip));
            }
            self.frame += 1;
        }

        fn drawn(&self) -> Vec<u64> {
            self.flips.iter().map(|&(frame, _)| frame).collect()
        }
    }

    #[test]
    fn ten_minutes_show_every_frame_once_for_two_vblanks() {
        // A count that wraps on the way, and draws from quick to nearly a frame long.
        for (offset, draw_us) in [(0, 5_000), (i32::MAX - 100, 16_000), (7, 30_000)] {
            let mut run = Loop::new(offset);
            for _ in 0..18_000 {
                run.frame(500, draw_us + run.frame % 7 * 200);
            }
            assert_eq!(run.drawn(), (0..18_000).collect::<Vec<_>>());
            let stood: Vec<u64> = run.flips.windows(2).map(|w| w[1].1 - w[0].1).collect();
            assert!(stood[4..].iter().all(|&vblanks| vblanks == 2));
        }
    }

    #[test]
    fn a_long_frame_is_caught_up_undrawn() {
        let mut run = Loop::new(0);
        for frame in 0..300 {
            run.frame(if frame == 90 { 2_000_000 } else { 500 }, 8_000);
        }
        let undrawn = 300 - run.flips.len() as u64;
        assert!(undrawn.abs_diff(59) <= 1, "{undrawn} undrawn");
        let vblanks = run.now / VBLANK;
        assert!(vblanks.abs_diff(2 * 300) <= 3, "{vblanks} vblanks");
    }

    #[test]
    fn a_suspend_goes_on_from_the_frame_it_slept_on() {
        const TEN_MINUTES: i32 = 35_964;
        for (heard, counted) in [
            (true, TEN_MINUTES),
            (false, TEN_MINUTES),
            (true, 0),
            (false, 0),
            (true, -5_000),
            (false, -5_000),
        ] {
            let mut run = Loop::new(5_000);
            for frame in 0..300 {
                if frame == 90 {
                    run.offset += counted;
                    if heard {
                        run.clock.resumed();
                    }
                }
                run.frame(500, 8_000);
            }
            assert_eq!(run.flips.len(), 300, "heard {heard}, counted {counted}");
            let vblanks = run.now / VBLANK;
            assert!(vblanks.abs_diff(2 * 300) <= 3, "{vblanks} vblanks");
        }
    }

    #[test]
    fn a_loaded_saves_frame_is_due_at_once() {
        let mut clock = ScreenClock::start(0, 60);
        assert_eq!(clock.pace(26_500, 60, 0), Pace::Draw);
        assert_eq!(clock.pace(26_501, 60, 0), Pace::Wait(61));
    }
}
