//! A device's frame loop is at frame 30 N after N seconds, within one frame, whatever its draws cost.

use engine::{Pace, frame_at, pace};

type Micros = u64;

/// Times are in us. Returns the frame the loop is on at the end and the frames it drew.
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

/// At frame 90: a load of `load` us and a suspend of `slept` us, inside the load when there is one. The power callback
/// is heard `heard` us after the resume, or never.
#[derive(Clone, Copy)]
struct After90 {
    load: Micros,
    slept: Micros,
    counted: bool,
    heard: Option<Micros>,
}

const AWAKE: After90 = After90 {
    load: 0,
    slept: 0,
    counted: false,
    heard: None,
};

const STEP: Micros = 34;
const DRAW: Micros = 10_000;

fn run_with(seconds: u64, after: After90) -> (u64, u64) {
    let end = seconds * 1_000_000;
    let mut now = 0;
    let mut clock = engine::Clock::start(0, now);
    let mut frame = 0;
    let mut worked = 0;
    let mut skipped = 0;
    let mut heard_at = None;
    while now < end {
        if heard_at.is_some_and(|at| now >= at) {
            heard_at = None;
            clock.resumed();
        }
        let pace = clock.pace(frame, now, worked);
        if let Pace::Wait(us) = pace {
            now += us;
        }
        worked = STEP;
        if frame == 90 {
            let counted = if after.counted { after.slept } else { 0 };
            let (in_load, outside) = if after.load > 0 {
                (counted, 0)
            } else {
                (0, counted)
            };
            worked += after.load + in_load;
            now += outside;
        }
        now += worked;
        match pace {
            Pace::Skip => skipped += 1,
            Pace::Wait(_) | Pace::Draw => now += DRAW,
        }
        if frame == 90 {
            heard_at = after.heard.map(|delay| now + delay);
        }
        frame += 1;
    }
    (frame, skipped)
}

const TEN_MINUTES: Micros = 600_000_000;

#[test]
fn a_suspend_goes_on_from_the_frame_it_slept_on_whenever_the_resume_is_heard() {
    let (awake, _) = run_with(10, AWAKE);
    for heard in [Some(0), Some(100_000), Some(5_000_000), None] {
        for counted in [true, false] {
            let seconds = 10 + 600 * u64::from(counted);
            let slept = After90 {
                slept: TEN_MINUTES,
                counted,
                heard,
                ..AWAKE
            };
            let (frame, skipped) = run_with(seconds, slept);
            // A resume heard after the clock's jump restarts the clock again, and each restart draws its frame up to
            // half a frame early.
            assert!(
                frame.abs_diff(awake) <= 2,
                "heard {heard:?} counted {counted}: frame {frame}, awake {awake}"
            );
            assert_eq!(skipped, 0, "heard {heard:?} counted {counted}");
        }
    }
}

#[test]
fn a_long_load_is_caught_up_not_taken_for_a_suspend() {
    let (awake, _) = run_with(10, AWAKE);
    let load = After90 {
        load: 2_000_000,
        ..AWAKE
    };
    let (frame, skipped) = run_with(10, load);
    assert!(frame.abs_diff(awake) <= 1, "frame {frame}, awake {awake}");
    assert!(skipped.abs_diff(60) <= 1, "{skipped} skipped");
}

/// The load's measured time hides a suspend inside it, so only the power callback can tell.
#[test]
fn a_suspend_during_a_load_is_seen_only_by_the_callback() {
    let in_load = |heard| After90 {
        load: 500_000,
        slept: TEN_MINUTES,
        counted: true,
        heard,
    };
    let (frame, skipped) = run_with(610, in_load(Some(0)));
    let (awake, _) = run_with(10, AWAKE);
    assert!(
        frame.abs_diff(awake - 15) <= 1,
        "frame {frame}, awake {awake}"
    );
    assert_eq!(skipped, 0);
    let (_, skipped) = run_with(610, in_load(Some(100_000)));
    assert!(skipped.abs_diff(100_000 / STEP) <= 1, "{skipped} skipped");
    let (_, skipped) = run_with(610, in_load(None));
    assert!(skipped >= 17_999, "{skipped} skipped");
}

#[test]
fn a_loaded_saves_frame_is_due_at_once() {
    const SAVED: u64 = 26_500;
    let now = 1_000_000;
    let mut clock = engine::Clock::start(SAVED, now);
    assert_eq!(clock.pace(SAVED, now, 0), Pace::Draw);
    let next = now + 1_000_000 / 30;
    assert_eq!(clock.pace(SAVED + 1, next, 0), Pace::Draw);
    let second = now + 1_000_000;
    assert_eq!(clock.pace(SAVED + 2, second, 1_000_000), Pace::Skip);
}
