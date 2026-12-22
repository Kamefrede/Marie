//! A device's frame loop paced by [`engine::pace`] is at frame 30 N after N seconds, within one frame, whatever its
//! draws cost: a fast draw waits, a late frame or a long load is caught up by stepping without drawing, and a display
//! flipping every second vblank at 59.94 Hz sets the pace with one undrawn frame each time it falls behind.

use engine::{Pace, frame_at, pace};

type Micros = u64;

/// Runs a loop for `seconds` on a made-up clock: stepping costs `step` us, drawing `draw(frame)` us. Returns the
/// frame the loop is on at the end and the frames it drew.
fn run(seconds: u64, step: Micros, draw: impl Fn(u64) -> Micros) -> (u64, Vec<u64>) {
    let end = seconds * 1_000_000;
    let mut clock = 0;
    let mut frame = 0;
    let mut drawn = Vec::new();
    while clock < end {
        match pace(frame, clock) {
            Pace::Wait(us) => {
                clock += us;
                continue;
            }
            Pace::Skip => clock += step,
            Pace::Draw => {
                clock += step + draw(frame);
                drawn.push(frame);
            }
        }
        frame += 1;
    }
    (frame, drawn)
}

#[test]
fn a_fast_draw_waits_for_its_frame() {
    let (frame, drawn) = run(10, 100, |_| 5_000);
    assert!(frame.abs_diff(300) <= 1, "frame {frame}");
    assert_eq!(drawn.len() as u64, frame);
}

#[test]
fn late_frames_are_caught_up_not_slowed() {
    let late = |frame| if frame % 7 == 0 { 80_000 } else { 20_000 };
    let (frame, drawn) = run(10, 100, late);
    assert!(frame.abs_diff(300) <= 1, "frame {frame}");
    assert!(drawn.len() < 300, "{} drawn", drawn.len());
}

#[test]
fn a_long_load_jumps_to_the_clock() {
    let load = |frame| if frame == 30 { 2_000_000 } else { 10_000 };
    let (frame, drawn) = run(5, 100, load);
    assert!(frame.abs_diff(150) <= 1, "frame {frame}");
    let after = drawn.iter().find(|&&drawn| drawn > 30).copied();
    assert_eq!(after, Some(frame_at(3_000_100 + 1_000_000 / 60)));
}

/// Two 59.94 Hz vblanks, the display's shortest flip.
const TWO_VBLANKS: Micros = 2 * 1_000_000 * 1001 / 60_000;

#[test]
fn a_display_two_vblanks_a_flip_draws_all_but_one_frame_in_1000() {
    let flip = |_| TWO_VBLANKS - 100;
    let (frame, drawn) = run(100, 100, flip);
    assert!(frame.abs_diff(3_000) <= 1, "frame {frame}");
    let skipped = frame - drawn.len() as u64;
    assert_eq!(skipped, 3, "{skipped} skipped");
}

#[test]
fn a_draw_always_slower_than_a_frame_still_keeps_the_clock() {
    let (frame, drawn) = run(10, 100, |_| 45_000);
    assert!(frame.abs_diff(300) <= 1, "frame {frame}");
    assert!(drawn.len() < 300);
}
