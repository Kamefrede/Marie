//! A device's frame loop paced by [`engine::pace`] is at frame 30 N after N seconds, within one frame, whatever its
//! draws cost: a fast draw waits, a late frame or a long load is caught up by stepping without drawing.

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
    assert_eq!(after, Some(frame_at(3_000_100)));
}

#[test]
fn a_draw_always_slower_than_a_frame_still_keeps_the_clock() {
    let (frame, drawn) = run(10, 100, |_| 45_000);
    assert!(frame.abs_diff(300) <= 1, "frame {frame}");
    assert!(drawn.len() < 300);
}
