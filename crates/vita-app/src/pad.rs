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

/// One sample: the held buttons, the first finger on the panel, in display px, and how many are on it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Sample {
    pub buttons: u32,
    pub touch: Option<[f32; 2]>,
    pub fingers: u32,
}

#[derive(Debug, Default)]
pub struct Pad {
    last: Sample,
    repeat: Repeat,
    /// Whether the system confirms on Circle, as a Japanese Vita does.
    circle_confirms: bool,
    /// The most fingers on the front panel since the touch went down.
    fingers: u32,
}

impl Pad {
    pub fn new(circle_confirms: bool) -> Self {
        Self {
            circle_confirms,
            ..Self::default()
        }
    }

    /// What `now`, sampled at `now_ms`, sends. While `reading`, a held button's repeat starts none of the reader's
    /// commands (skip, the menu, the backlog): their press alone does. Down's still turns pages.
    pub fn inputs(&mut self, now_ms: u64, now: Sample, reading: bool) -> Vec<Input> {
        let mut inputs = Vec::new();
        let pressed = now.buttons & !self.last.buttons;
        let (confirm, cancel) = if self.circle_confirms {
            (CIRCLE, CROSS)
        } else {
            (CROSS, CIRCLE)
        };
        if pressed & confirm != 0 {
            inputs.push(Input::Confirm);
        }
        if pressed & cancel != 0 {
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
