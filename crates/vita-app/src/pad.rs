//! What the pad and the front panel send the engine, by research/controls.md's map: Cross confirms and advances, Circle
//! cancels (the two swap where the system confirms on Circle), Up and Left move the focus or choice cursor back, Down
//! and Right forward, and a held D-pad button repeats as the PC's pad poller does. A finger on the front panel hovers,
//! so the button under it lights, and lifting it taps where it last was.

use engine::Input;

use crate::repeat::Repeat;

/// `sceCtrl`'s button bits.
const SELECT: u32 = 0x1;
const START: u32 = 0x8;
const UP: u32 = 0x10;
const RIGHT: u32 = 0x20;
const DOWN: u32 = 0x40;
const LEFT: u32 = 0x80;
const L: u32 = 0x100;
const R: u32 = 0x200;
const TRIANGLE: u32 = 0x1000;
const CIRCLE: u32 = 0x2000;
const CROSS: u32 = 0x4000;
const SQUARE: u32 = 0x8000;

/// The buttons one input each answers, Cross and Circle aside.
const MAP: [(u32, Input); 9] = [
    (TRIANGLE, Input::Menu),
    // Hides the window and brings it back, the PC's `H`.
    (SQUARE, Input::Hide),
    (START, Input::Auto),
    (SELECT, Input::Voice),
    (UP, Input::Back),
    (DOWN, Input::Forward),
    (LEFT, Input::Left),
    (RIGHT, Input::Right),
    // Turns a paged screen's page back, and opens the backlog at a page wait.
    (L, Input::PagePrev),
];

/// What a press of R sends: the skip button, standing in for the PC's Shift+Ctrl, and a paged screen's next page. Each
/// screen takes only the input it knows, and the reader only the first.
pub const R_PRESS: [Input; 2] = [Input::Skip, Input::PageNext];

/// One sample of the panel: the first finger on it, in display px, and how many are.
pub type Touch = (Option<[f32; 2]>, u32);

/// One sample: the held buttons, the first finger on the panel, in display px, and how many are on it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Sample {
    pub buttons: u32,
    pub touch: Option<[f32; 2]>,
    pub fingers: u32,
}

/// The samples of a frame, oldest first, from the buttons and the panel samples the two devices took since `last`. Both
/// sample at each vertical blank, so the newest of each belong together; the one with fewer held what it had before.
pub fn samples(last: Sample, buttons: &[u32], touches: &[Touch]) -> Vec<Sample> {
    let count = buttons.len().max(touches.len());
    let (no_buttons, no_touches) = (count - buttons.len(), count - touches.len());
    let mut now = last;
    (0..count)
        .map(|at| {
            if let Some(&held) = at.checked_sub(no_buttons).and_then(|at| buttons.get(at)) {
                now.buttons = held;
            }
            if let Some(&(touch, fingers)) =
                at.checked_sub(no_touches).and_then(|at| touches.get(at))
            {
                now.touch = touch;
                now.fingers = fingers;
            }
            now
        })
        .collect()
}

#[derive(Debug, Default)]
pub struct Pad {
    last: Sample,
    repeat: Repeat,
    /// Cross and Circle, or Circle and Cross where the system confirms on Circle, as a Japanese Vita does.
    confirm: u32,
    cancel: u32,
    /// The most fingers on the front panel since the touch went down.
    fingers: u32,
    /// The next frame's samples are not the game's ([`Pad::forget`]).
    forgets: bool,
    /// The buttons down since then: each counts again once it is let go.
    ignored: u32,
    /// A finger down since then: the panel counts again once it lifts.
    ignores_touch: bool,
    r_down: bool,
}

impl Pad {
    pub fn new(circle_confirms: bool) -> Self {
        let (confirm, cancel) = if circle_confirms {
            (CIRCLE, CROSS)
        } else {
            (CROSS, CIRCLE)
        };
        Self {
            confirm,
            cancel,
            forgets: true,
            ..Self::default()
        }
    }

    /// Leaves out what the pad and the panel took until now, for the next frame: presses made before the game started,
    /// in the background or in the system's keyboard are not the game's. What is still held then does nothing until
    /// it is let go.
    pub const fn forget(&mut self) {
        self.forgets = true;
        self.r_down = false;
    }

    /// Whether R was down this frame, be it for a part of it.
    pub const fn r_down(&self) -> bool {
        self.r_down
    }

    /// What a frame's `samples`, oldest first, send: a press and its release inside one frame count, once, in order.
    /// `now_ms` and `reading` are [`Pad::inputs`]'.
    pub fn frame(&mut self, now_ms: u64, samples: &[Sample], reading: bool) -> Vec<Input> {
        if self.forgets {
            return samples
                .last()
                .map_or_else(Vec::new, |&newest| self.start_from(newest));
        }
        let mut inputs: Vec<Input> = Vec::new();
        self.r_down = self.last.buttons & R != 0;
        for (at, &sample) in samples.iter().enumerate() {
            for input in self.inputs(now_ms, sample, reading) {
                // A finger's way inside one frame is its last place.
                if let (Input::Hover { .. }, Some(last @ Input::Hover { .. })) =
                    (input, inputs.last_mut())
                {
                    *last = input;
                } else {
                    inputs.push(input);
                }
            }
            let r_down = self.last.buttons & R != 0;
            self.r_down = r_down || (at > 0 && self.r_down);
        }
        inputs
    }

    /// Ends a forgetting at `newest`; the finger the game knew of is gone, without a tap.
    fn start_from(&mut self, newest: Sample) -> Vec<Input> {
        let touched = self.last.touch.is_some();
        self.forgets = false;
        self.ignores_touch = newest.touch.is_some();
        self.ignored = newest.buttons;
        self.last = Sample::default();
        self.r_down = false;
        self.repeat = Repeat::default();
        self.fingers = 0;
        if touched {
            vec![Input::Hover { x: -1.0, y: -1.0 }]
        } else {
            Vec::new()
        }
    }

    /// What `now`, sampled at `now_ms`, sends. While `reading`, a held button's repeat starts none of the reader's
    /// commands (skip, the menu, the backlog): their press alone does. Down's still turns pages.
    fn inputs(&mut self, now_ms: u64, mut now: Sample, reading: bool) -> Vec<Input> {
        self.ignored &= now.buttons;
        now.buttons &= !self.ignored;
        if self.ignores_touch {
            self.ignores_touch = now.touch.is_some();
            (now.touch, now.fingers) = (None, 0);
        }
        let mut inputs = Vec::new();
        let pressed = now.buttons & !self.last.buttons;
        if pressed & self.confirm != 0 {
            inputs.push(Input::Confirm);
        }
        if pressed & self.cancel != 0 {
            inputs.push(Input::Cancel);
        }
        let sent = |buttons: u32| {
            MAP.iter()
                .filter(move |(button, _)| buttons & button != 0)
                .map(|(_, input)| *input)
        };
        inputs.extend(sent(pressed));
        let dpad = UP | DOWN | LEFT | RIGHT;
        let repeated = self
            .repeat
            .sample(now_ms, now.buttons & dpad, pressed & dpad)
            .filter(|&button| !reading || button == DOWN);
        inputs.extend(sent(repeated.unwrap_or(0)));
        if pressed & R != 0 {
            inputs.extend(R_PRESS);
        }
        self.touch(now, &mut inputs);
        self.last = now;
        inputs
    }

    fn touch(&mut self, now: Sample, inputs: &mut Vec<Input>) {
        if now.touch.is_some() {
            self.fingers = self.fingers.max(now.fingers);
        }
        match (self.last.touch, now.touch) {
            // A three-finger tap hides the window (research/controls.md).
            (Some(_), None) if self.fingers >= 3 => {
                inputs.push(Input::Hide);
                inputs.push(Input::Hover { x: -1.0, y: -1.0 });
            }
            (None, Some([x, y])) => {
                inputs.push(Input::Hover { x, y });
                inputs.push(Input::Press { x, y });
            }
            (_, Some([x, y])) if self.last.touch != now.touch => {
                inputs.push(Input::Hover { x, y });
            }
            (Some([x, y]), None) => {
                inputs.push(Input::Tap { x, y });
                inputs.push(Input::Hover { x: -1.0, y: -1.0 });
            }
            _ => {}
        }
        if now.touch.is_none() {
            self.fingers = 0;
        }
    }
}

#[cfg(target_os = "vita")]
const _: () = {
    use platform_vita::Buttons;
    assert!(
        SELECT == Buttons::SELECT.0
            && START == Buttons::START.0
            && UP == Buttons::UP.0
            && RIGHT == Buttons::RIGHT.0
            && DOWN == Buttons::DOWN.0
            && LEFT == Buttons::LEFT.0
            && L == Buttons::L.0
            && R == Buttons::R.0
            && TRIANGLE == Buttons::TRIANGLE.0
            && CIRCLE == Buttons::CIRCLE.0
            && CROSS == Buttons::CROSS.0
            && SQUARE == Buttons::SQUARE.0
    );
};

#[cfg(test)]
mod tests;
