//! Logs when each glyph of a page first becomes visible.
//!
//! `MARIE_RECORDER_TEXT_TIMING` picks the hooks: a comma-separated subset of `range`, `fade` and `frame`. Unset means
//! all three, empty means none.
#![allow(unsafe_code)]

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicI32, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

use detour::{Transaction, TypedDetour};

use crate::{clock, input, trace};

const RANGE: usize = 0x0062_e4b0;
const FADE: usize = 0x0062_e830;
const RECORD_SIZE: usize = 0x38;

type Range = extern "C" fn(usize, i32, i32);
type Fade = extern "C" fn(usize, f32);

static RANGE_DETOUR: OnceLock<TypedDetour<Range>> = OnceLock::new();
static FADE_DETOUR: OnceLock<TypedDetour<Fade>> = OnceLock::new();
static FRAME: AtomicU32 = AtomicU32::new(0);
static PRESENT_RESULT: AtomicI32 = AtomicI32::new(0);
static TIMING: OnceLock<Timing> = OnceLock::new();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timing {
    pub range: bool,
    pub fade: bool,
    pub frame: bool,
}

pub fn timing() -> Timing {
    *TIMING.get_or_init(|| {
        let value = std::env::var("MARIE_RECORDER_TEXT_TIMING").ok();
        let (timing, unknown) = parse_timing(value.as_deref());
        let unknown: Vec<String> = unknown.iter().map(|name| trace::string(name)).collect();
        trace::event(&format!(
            "\"ev\":\"text_timing\",\"range\":{},\"fade\":{},\"frame\":{},\"unknown\":[{}]",
            timing.range,
            timing.fade,
            timing.frame,
            unknown.join(",")
        ));
        timing
    })
}

fn parse_timing(value: Option<&str>) -> (Timing, Vec<&str>) {
    let Some(value) = value else {
        let all = Timing {
            range: true,
            fade: true,
            frame: true,
        };
        return (all, Vec::new());
    };
    let mut timing = Timing {
        range: false,
        fade: false,
        frame: false,
    };
    let mut unknown = Vec::new();
    for name in value
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
    {
        match name {
            "range" => timing.range = true,
            "fade" => timing.fade = true,
            "frame" => timing.frame = true,
            _ => unknown.push(name),
        }
    }
    (timing, unknown)
}

struct Shown {
    page: u32,
    records: usize,
    count: usize,
    drawn: Vec<bool>,
    drawn_count: usize,
    highest: Option<usize>,
    /// Records first drawn since the last `Present`.
    fresh: usize,
    range: (i32, i32),
    fade: Option<f32>,
    complete: bool,
}

#[derive(Default)]
struct State {
    objects: HashMap<usize, Shown>,
    latest: usize,
    /// The object whose segment was set last, which is the message text: the name plate's page gets no segment.
    segment: usize,
}

impl State {
    fn segment_shown(&self) -> bool {
        self.objects
            .get(&self.segment)
            .is_none_or(|shown| shown.fade.is_some_and(|progress| progress >= 1.0))
    }
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut guard = STATE.lock().unwrap_or_else(PoisonError::into_inner);
    f(guard.get_or_insert_with(State::default))
}

fn stamp() -> String {
    format!(
        "\"frame\":{},\"ms\":{}",
        FRAME.load(Ordering::Relaxed),
        clock::engine_ms()
    )
}

/// # Safety
/// `address` must hold a live, readable `T`.
const unsafe fn read<T: Copy>(address: usize) -> T {
    // SAFETY: the caller's contract.
    unsafe { core::ptr::with_exposed_provenance::<T>(address).read_unaligned() }
}

/// # Safety
/// `at` must map into the allow-listed exe, whose functions sit at these VAs with these signatures.
pub unsafe fn enable(
    at: fn(usize) -> usize,
    transaction: &mut Transaction<'static>,
) -> Result<(), detour::Error> {
    let timing = timing();
    if timing.range {
        // SAFETY: the function there is cdecl and takes (widget, from, to).
        let target = unsafe { core::mem::transmute::<usize, Range>(at(RANGE)) };
        // SAFETY: target and hook share the signature, and every caller passes all arguments.
        let detour = unsafe { TypedDetour::new(target, range_hook as Range) }?;
        transaction.enable(RANGE_DETOUR.get_or_init(|| detour));
    }
    if timing.fade {
        // SAFETY: the function there is cdecl and takes (widget, f32).
        let target = unsafe { core::mem::transmute::<usize, Fade>(at(FADE)) };
        // SAFETY: as above.
        let detour = unsafe { TypedDetour::new(target, fade_hook as Fade) }?;
        transaction.enable(FADE_DETOUR.get_or_init(|| detour));
    }
    Ok(())
}

pub fn page(object: usize, page: u32, records: usize, count: usize) {
    input::on_page();
    with_state(|state| {
        state.latest = object;
        let range = state
            .objects
            .get(&object)
            .map_or((0, 0), |shown| shown.range);
        state.objects.insert(
            object,
            Shown {
                page,
                records,
                count,
                drawn: vec![false; count],
                drawn_count: 0,
                highest: None,
                fresh: 0,
                range,
                fade: None,
                complete: false,
            },
        );
    });
}

/// The records may have moved even when the layout is unchanged.
pub fn reformatted(object: usize, records: usize) {
    with_state(|state| {
        if let Some(shown) = state.objects.get_mut(&object) {
            shown.records = records;
        }
    });
}

pub fn drawn(record: usize) {
    with_state(|state| {
        let Some(shown) = state.objects.values_mut().find(|shown| {
            record >= shown.records && record < shown.records + shown.count * RECORD_SIZE
        }) else {
            return;
        };
        let index = (record - shown.records) / RECORD_SIZE;
        if core::mem::replace(&mut shown.drawn[index], true) {
            return;
        }
        shown.drawn_count += 1;
        shown.fresh += 1;
        shown.highest = shown.highest.max(Some(index));
    });
}

pub fn progress() -> String {
    with_state(|state| {
        state.objects.get(&state.latest).map_or_else(
            || "\"page\":null,\"revealed\":0,\"glyphs\":0".to_owned(),
            |shown| {
                format!(
                    "\"page\":{},\"revealed\":{},\"glyphs\":{}",
                    shown.page, shown.drawn_count, shown.count
                )
            },
        )
    })
}

/// True with no segment yet, as no reveal can be cut short.
pub fn segment_shown() -> bool {
    with_state(|state| state.segment_shown())
}

pub fn frames() -> u32 {
    FRAME.load(Ordering::Relaxed)
}

pub fn frame_end(result: i32) {
    let mut lines = Vec::new();
    if PRESENT_RESULT.swap(result, Ordering::Relaxed) != result {
        lines.push(format!(
            "\"ev\":\"present_result\",{},\"hr\":\"{:#010x}\"",
            stamp(),
            result.cast_unsigned()
        ));
    }
    with_state(|state| {
        for (object, shown) in &mut state.objects {
            if shown.fresh == 0 {
                continue;
            }
            let mut line = String::new();
            let _ = write!(
                line,
                "\"ev\":\"text_reveal\",{},\"page\":{},\"object\":\"{object:#x}\",\"count\":{},\"index\":{},\"new\":{},\"records\":{}",
                stamp(),
                shown.page,
                shown.drawn_count,
                shown.highest.unwrap_or(0),
                shown.fresh,
                shown.count
            );
            shown.fresh = 0;
            lines.push(line);
        }
    });
    for line in lines {
        trace::event(&line);
    }
    FRAME.fetch_add(1, Ordering::Relaxed);
}

const fn object_of(widget: usize) -> usize {
    if widget == 0 {
        return 0;
    }
    // SAFETY: a live widget holds its text object at `+0x1c`.
    unsafe { read(widget + 0x1c) }
}

extern "C" fn range_hook(widget: usize, from: i32, to: i32) {
    let detour = RANGE_DETOUR
        .get()
        .expect("the detour is stored before it is enabled");
    detour.original().call(widget, from, to);
    let object = object_of(widget);
    if object == 0 {
        return;
    }
    let page = with_state(|state| {
        state.segment = object;
        state.objects.get_mut(&object).map_or(0, |shown| {
            shown.range = (from, to);
            shown.fade = None;
            shown.page
        })
    });
    trace::event(&format!(
        "\"ev\":\"text_range\",{},\"page\":{page},\"object\":\"{object:#x}\",\"from\":{from},\"to\":{to}",
        stamp()
    ));
}

fn fade_worth_logging(last: Option<f32>, progress: f32) -> bool {
    match last {
        None => true,
        Some(last) if last.to_bits() == progress.to_bits() => false,
        Some(last) => progress == 0.0 || progress >= 1.0 || last == 0.0,
    }
}

extern "C" fn fade_hook(widget: usize, progress: f32) {
    let detour = FADE_DETOUR
        .get()
        .expect("the detour is stored before it is enabled");
    detour.original().call(widget, progress);
    let object = object_of(widget);
    if object == 0 {
        return;
    }
    let logged = with_state(|state| {
        let shown = state.objects.get_mut(&object)?;
        let log = fade_worth_logging(shown.fade, progress);
        shown.fade = Some(progress);
        let to = usize::try_from(shown.range.1).unwrap_or(0);
        let complete = progress >= 1.0 && to >= shown.count && !shown.complete;
        shown.complete |= complete;
        Some((log, complete, shown.page, shown.range, shown.count))
    });
    let Some((log, complete, page, (from, to), count)) = logged else {
        return;
    };
    if log {
        trace::event(&format!(
            "\"ev\":\"text_fade\",{},\"page\":{page},\"object\":\"{object:#x}\",\"from\":{from},\"to\":{to},\"progress\":{progress}",
            stamp()
        ));
    }
    if complete {
        trace::event(&format!(
            "\"ev\":\"text_complete\",{},\"page\":{page},\"object\":\"{object:#x}\",\"records\":{count}",
            stamp()
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::{Shown, State, Timing, fade_worth_logging, parse_timing};

    fn shown(page: u32, fade: Option<f32>) -> Shown {
        Shown {
            page,
            records: 0,
            count: 0,
            drawn: vec![],
            drawn_count: 0,
            highest: None,
            fresh: 0,
            range: (0, 0),
            fade,
            complete: false,
        }
    }

    #[test]
    fn a_name_page_started_after_the_message_does_not_hold_its_clicks() {
        let (message, name) = (0x10, 0x20);
        let mut state = State {
            latest: name,
            segment: message,
            ..State::default()
        };
        state.objects.insert(message, shown(118, Some(0.5)));
        state.objects.insert(name, shown(119, None));
        assert!(!state.segment_shown());
        state.objects.insert(message, shown(118, Some(1.0)));
        assert!(state.segment_shown());
        state.objects.insert(message, shown(120, None));
        assert!(!state.segment_shown());
    }

    #[test]
    fn text_timing_picks_hooks_by_name() {
        let all = Timing {
            range: true,
            fade: true,
            frame: true,
        };
        let none = Timing {
            range: false,
            fade: false,
            frame: false,
        };
        assert_eq!(parse_timing(None), (all, vec![]));
        assert_eq!(parse_timing(Some("")), (none, vec![]));
        assert_eq!(parse_timing(Some("range,fade,frame")), (all, vec![]));
        assert_eq!(
            parse_timing(Some(" fade , present")),
            (Timing { fade: true, ..none }, vec!["present"])
        );
    }

    #[test]
    fn a_fade_logs_its_start_first_step_and_end() {
        let values = [0.0, 0.0, 0.1, 0.2, 0.5, 1.0, 1.0, 0.0];
        let mut last = None;
        let logged: Vec<f32> = values
            .into_iter()
            .filter(|&progress| {
                let log = fade_worth_logging(last, progress);
                last = Some(progress);
                log
            })
            .collect();
        assert_eq!(logged, [0.0, 0.1, 1.0, 0.0]);
    }
}
