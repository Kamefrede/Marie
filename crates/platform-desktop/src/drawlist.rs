//! `--drawlist <file> --at-ms <times>`: the draw list at exact engine times, in the PC recorder's record
//! (research/drawlist.md). A time's list is the scene of the last frame at or before it, drawn at the time itself;
//! the text the frame drew is laid over it, the message window's art and page text faded for the time. A time may
//! name the two tween passes before it, `ms@prev@prevprev`, as `drawlist-diff --times` prints the PC's: the window's
//! elements land two passes late. A pass not named is one PC pass ([`engine::PASS`]) before the time or pass after it, as
//! the live engine takes them. A fourth
//! value names the time the page's reveal is sampled at, the PC's reveal clock for that frame (`dl_frame`'s `now`); not
//! named, the time of the frame the time shows, as the live engine samples it.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs::File;
use std::io::{BufWriter, Write as IoWrite};
use std::path::Path;

use gfx::{DrawList, Pass, Quad, Source, Target, TextureId};
use scene::Mark;
use scene::Micros;
use scene::Scene;

/// What a frame drew, and how to draw its scene and its page text at a record's time and two passes before.
pub struct Shown<'a, S, W, L> {
    pub list: &'a DrawList,
    pub scene_at: S,
    pub window_at: W,
    /// Every mark's quads but the page's, in the marks' order, for the texts a time's scene shows.
    pub texts_at: L,
}

pub struct Recorder {
    out: BufWriter<File>,
    /// Requested engine times in us, ascending, each followed by the times of the two tween passes before it and the
    /// page reveal's time.
    times: Vec<[u64; 4]>,
    next: usize,
    lines: String,
}

/// Engine times in us from `ms,ms,...` (each ms may carry a fraction, as `drawlist-diff --times` prints frame times
/// such as 7533.333, and the times of the two passes before it after `@`s) or `from..to` (every whole ms between,
/// both ends included) or `from..to:step`, each with the times of its two passes before and its reveal time.
pub fn parse_times(spec: &str) -> Result<Vec<[u64; 4]>, String> {
    let bad = || {
        format!("--at-ms takes ms[@prev[@prevprev[@reveal]]],... or from..to[:step], not {spec}")
    };
    let mut times = if let Some((from, rest)) = spec.split_once("..") {
        let (to, step) = rest.split_once(':').unwrap_or((rest, "1"));
        let [Ok(from), Ok(to), Ok(step @ 1..)] = [from, to, step].map(str::parse::<u64>) else {
            return Err(bad());
        };
        (from..=to)
            .step_by(usize::try_from(step).map_err(|_| bad())?)
            .map(|ms| vec![ms * 1000])
            .collect()
    } else {
        spec.split(',')
            .map(|named| named.split('@').map(micros).collect::<Option<Vec<u64>>>())
            .collect::<Option<Vec<Vec<u64>>>>()
            .ok_or_else(bad)?
    };
    let mut passes = Vec::with_capacity(times.len());
    for named in &mut times {
        if named.len() > 4 {
            return Err(bad());
        }
        while let (Some(&last), 1..=2) = (named.last(), named.len()) {
            named.push(last.saturating_sub(engine::PASS));
        }
        let reveal = named
            .get(3)
            .copied()
            .unwrap_or_else(|| engine::frame_time(engine::frame_at(named[0])));
        passes.push([named[0], named[1], named[2], reveal]);
    }
    passes.sort_unstable();
    passes.dedup_by_key(|[time, ..]| *time);
    Ok(passes)
}

/// `ms` with up to three decimals, in us.
fn micros(ms: &str) -> Option<u64> {
    let (whole, fraction) = ms.split_once('.').unwrap_or((ms, ""));
    if fraction.len() > 3 || !fraction.bytes().all(|digit| digit.is_ascii_digit()) {
        return None;
    }
    let fraction = format!("{fraction:0<3}").parse::<u64>().ok()?;
    Some(whole.parse::<u64>().ok()? * 1000 + fraction)
}

impl Recorder {
    pub fn new(path: &Path, times: Vec<[u64; 4]>) -> Result<Self, String> {
        let file = File::create(path).map_err(|error| format!("{}: {error}", path.display()))?;
        Ok(Self {
            out: BufWriter::new(file),
            times,
            next: 0,
            lines: String::new(),
        })
    }

    pub const fn done(&self) -> bool {
        self.next == self.times.len()
    }

    /// Writes every requested time that frame `frame` shows, and returns each with its list. `count` gives a movie
    /// texture's packet count at a clock.
    pub fn frame<S, W, L>(
        &mut self,
        frame: u64,
        shown: &Shown<'_, S, W, L>,
        count: impl Fn(TextureId, u64, bool) -> Result<Option<u64>, String>,
        name: impl Fn(&Quad) -> Option<trace::drawlist::Named>,
    ) -> Result<Vec<(u64, DrawList)>, String>
    where
        S: Fn(u64, u64, u64) -> Scene,
        W: Fn(u64, u64, u64) -> Vec<Quad>,
        L: Fn(&[Mark]) -> Vec<Vec<Quad>>,
    {
        let mut written = Vec::new();
        while let Some(&[time, prev, prevprev, reveal]) = self.times.get(self.next) {
            if engine::frame_at(time) > frame {
                break;
            }
            self.next += 1;
            if engine::frame_at(time) < frame {
                continue;
            }
            let scene = (shown.scene_at)(time, prev, prevprev);
            let (mut at, marks) = scene.marked_frame(time);
            scene::text::splice(
                &mut at,
                &marks,
                || (shown.window_at)(reveal, prev, prevprev),
                &(shown.texts_at)(&marks),
            );
            // The scene captures only at the frame's own time, which a time inside the frame never equals: the
            // capture the frame took is in the screen the time shows, and names the transition's mask.
            let taken: Vec<Pass> = shown
                .list
                .passes
                .iter()
                .filter(|pass| {
                    pass.target != Target::Display
                        && !at.passes.iter().any(|drawn| drawn.target == pass.target)
                })
                .cloned()
                .collect();
            let display_at = at.passes.len().saturating_sub(1);
            at.passes.splice(display_at..display_at, taken);
            let mut movies = HashMap::new();
            for (texture, clock, once) in scene.movie_clocks(time) {
                if let Some(packets) = count(texture, clock, once)? {
                    movies.insert(texture, packets);
                }
            }
            trace::drawlist::write(&mut self.lines, frame, time, &at, |quad| {
                let mut named = name(quad)?;
                if let Source::Texture(texture) = quad.source
                    && let Some(shown) = movies.get(&texture)
                {
                    named.texture = format!("{}@{shown}", named.texture);
                }
                Some(named)
            });
            self.out
                .write_all(self.lines.as_bytes())
                .map_err(|error| error.to_string())?;
            self.lines.clear();
            written.push((time, at));
        }
        Ok(written)
    }

    pub fn finish(mut self) -> Result<(), String> {
        self.out.flush().map_err(|error| error.to_string())
    }
}

/// Where a page call stands in the script: the PC recorder's `page` key.
#[derive(Clone, Default, PartialEq, Eq, Hash)]
pub struct Key {
    label: Option<String>,
    message: Option<u32>,
    segment: u32,
}

impl Key {
    pub const fn new(label: String, message: u32, segment: u32) -> Self {
        Self {
            label: Some(label),
            message: Some(message),
            segment,
        }
    }
}

/// How long after a page call a PC plan at normal pace clicks it on (`on-call _ms_page from <n> after 1000 revealed`).
const CLICK_AFTER: Micros = 1_000_000;

/// `--drawlist <file> --at-pages`: at each `_ms_page` and `_ms_pause` call, one `page_key` line per call keyed as the
/// PC recorder keys its `page` record (label, message index, segment since that message), then the draw list of the
/// frame after the call, as the PC's record is of the next frame it presents, which `tools page-fold` folds into the `page` record.
///
/// With `--page-times <pc.jsonl>`, a page whose key the PC's records hold stays on screen as long as the PC's did: the
/// skip's turn ([`engine::Skip::turn_at`]) waits until the engine's clock has moved on as far as the PC's `t_us` did
/// from that page to its next, so a fade or pan under the page is caught where the PC caught it.
pub struct Pages {
    out: BufWriter<File>,
    key: Key,
    calls: Vec<(&'static str, Key)>,
    /// The page calls of the frame before, recorded on this one.
    shown: Vec<(&'static str, Key)>,
    count: u64,
    lines: String,
    holds: HashMap<Key, Micros>,
    /// `--at-frames`: every frame's list is written, not only a page's.
    every_frame: bool,
    /// When the page last called turns: once it is recorded, and no sooner than the PC turned it.
    turn_at: Option<Micros>,
    /// The frame of the first `_ms_page` or `_ms_pause` call.
    first_page: Option<u64>,
    /// `--skip-after-page`: how long after the first page call the skip button is held.
    skip_after_page: Option<u64>,
    /// `--skip-until`: the page whose call lets the skip button go, as a PC plan's `until-call` releases Ctrl.
    skip_until: Option<Key>,
    /// Whether `skip_until`'s page was called: from then on every page is clicked on [`CLICK_AFTER`] its call.
    released: bool,
    /// When the page last called is clicked on, once the skip has let go.
    click_at: Option<Micros>,
    /// Whether the frame before showed its screen whole: a page too long for the window types on over further screens,
    /// each turned by its own click and none by a page call.
    was_revealed: bool,
}

/// Each PC `page` record's key and the `t_us` from it to the record after it.
pub fn page_holds(records: &str) -> HashMap<Key, Micros> {
    let pages: Vec<(Key, Micros)> = records
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|record| record["ev"] == "page")
        .filter_map(|record| {
            let key = Key {
                label: record["label"].as_str().map(str::to_owned),
                message: record["message"]
                    .as_u64()
                    .and_then(|message| u32::try_from(message).ok()),
                segment: u32::try_from(record["segment"].as_u64()?).ok()?,
            };
            Some((key, record["t_us"].as_u64()?))
        })
        .collect();
    pages
        .windows(2)
        .map(|pair| (pair[0].0.clone(), pair[1].1.saturating_sub(pair[0].1)))
        .collect()
}

/// Forwards every event to `inner` and, under `--at-pages`, keeps the frame's page calls.
pub struct PageSink<'p, S> {
    pub pages: Option<&'p mut Pages>,
    pub inner: &'p mut S,
}

impl<S: trace::Sink> trace::Sink for PageSink<'_, S> {
    fn event(&mut self, event: &trace::Event<'_>) {
        self.inner.event(event);
        let Some(pages) = &mut self.pages else {
            return;
        };
        let key = &mut pages.key;
        match event {
            trace::Event::Label { name } => key.label = Some((*name).to_owned()),
            trace::Event::Msg { index, .. } => {
                key.message = Some(*index);
                key.segment = 0;
            }
            trace::Event::Call {
                name: name @ ("_ms_page" | "_ms_pause"),
                ..
            } => {
                let call = if *name == "_ms_page" {
                    "_ms_page"
                } else {
                    "_ms_pause"
                };
                pages.calls.push((call, key.clone()));
                key.segment += 1;
            }
            _ => {}
        }
    }
}

impl Pages {
    pub fn new(
        path: &Path,
        holds: HashMap<Key, Micros>,
        every_frame: bool,
        skip_after_page: Option<u64>,
        skip_until: Option<Key>,
    ) -> Result<Self, String> {
        // A key no PC page has never lets the skip go: main-40's plans named the run's start label for a page in a
        // later label, and four runs held the skip through pages the PC read at normal pace (main-41).
        if let Some(until) = skip_until
            .as_ref()
            .filter(|until| !holds.is_empty() && !holds.contains_key(until))
        {
            return Err(format!(
                "--skip-until {} {} {}: the PC's page records hold no such page",
                until.label.as_deref().unwrap_or("null"),
                until
                    .message
                    .map_or_else(|| "null".to_owned(), |message| message.to_string()),
                until.segment
            ));
        }
        let file = File::create(path).map_err(|error| format!("{}: {error}", path.display()))?;
        Ok(Self {
            out: BufWriter::new(file),
            key: Key::default(),
            calls: Vec::new(),
            shown: Vec::new(),
            count: 0,
            lines: String::new(),
            holds,
            every_frame,
            turn_at: None,
            first_page: None,
            skip_after_page,
            skip_until,
            released: false,
            click_at: None,
            was_revealed: false,
        })
    }

    /// Puts `skip`'s next page turn off until the PC turned the page, and, under `--skip-after-page`, holds its button
    /// from that long after the first page on. Once `--skip-until`'s page was called the button is up, and true asks
    /// for the click that turns the page on.
    pub fn steer(&mut self, skip: &mut engine::Skip, frame: u64) -> bool {
        if let Some(due) = self.turn_at {
            skip.turn_at(due);
        }
        if let Some(after) = self.skip_after_page {
            let from = self
                .first_page
                .map(|first| engine::frame_time(first) + after * 1000);
            skip.held = from.is_some_and(|from| engine::frame_time(frame) >= from);
        }
        if !self.released {
            return false;
        }
        skip.held = false;
        let due = self
            .click_at
            .is_some_and(|at| engine::frame_time(frame) >= at);
        if due {
            self.click_at = None;
        }
        due
    }

    /// Writes the page calls of the frame before `frame`, which drew `list`, and keeps this frame's for the next: a
    /// page is recorded on the frame after its call, as the PC's record takes the next presented frame.
    ///
    /// A call made while the page still types waits for the frame that shows it `revealed`: the PC's script reaches
    /// `_ms_page` and `_ms_pause` only once the reveal ends (all 111 first pages of game-1 job-2, typed without skip,
    /// show every glyph, the last at alpha 0xfe or 0xff; main-35), where ours' script calls them at once.
    pub fn frame(
        &mut self,
        frame: u64,
        list: &DrawList,
        revealed: bool,
        name: impl FnMut(&Quad) -> Option<trace::drawlist::Named>,
    ) -> Result<(), String> {
        let called = if revealed {
            std::mem::take(&mut self.calls)
        } else {
            Vec::new()
        };
        if let Some((_, key)) = called.last() {
            let hold = self.holds.get(key).copied().unwrap_or_default();
            let recorded = engine::frame_time(frame + 2);
            self.turn_at = Some((engine::frame_time(frame) + hold).max(recorded));
        }
        if self.first_page.is_none() && !called.is_empty() {
            self.first_page = Some(frame);
        }
        if let Some(until) = &self.skip_until {
            self.released |= called.iter().any(|(_, key)| key == until);
        }
        let was_revealed = std::mem::replace(&mut self.was_revealed, revealed);
        let screen_ended = revealed && !was_revealed;
        if self.released && (screen_ended || !called.is_empty()) {
            self.click_at = Some(engine::frame_time(frame) + CLICK_AFTER);
        }
        let shown = std::mem::replace(&mut self.shown, called);
        if shown.is_empty() && !self.every_frame {
            return Ok(());
        }
        for (call, key) in shown {
            self.count += 1;
            let label = key.label.as_deref().map_or_else(
                || "null".to_owned(),
                |label| format!("\"{}\"", label.replace('\\', "\\\\").replace('"', "\\\"")),
            );
            let message = key
                .message
                .map_or_else(|| "null".to_owned(), |message| message.to_string());
            let _ = writeln!(
                self.lines,
                "{{\"ev\":\"page_key\",\"call\":\"{call}\",\"page\":{},\"label\":{label},\"message\":{message},\"segment\":{},\"frame\":{frame}}}",
                self.count, key.segment
            );
        }
        trace::drawlist::write(
            &mut self.lines,
            frame,
            engine::frame_time(frame),
            list,
            name,
        );
        self.out
            .write_all(self.lines.as_bytes())
            .map_err(|error| error.to_string())?;
        self.lines.clear();
        Ok(())
    }

    pub fn finish(mut self) -> Result<(), String> {
        self.out.flush().map_err(|error| error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Quiet;

    impl trace::Sink for Quiet {
        fn event(&mut self, _: &trace::Event<'_>) {}
    }

    /// The PC recordings' plans hold Ctrl from 300 ms after the first `_ms_page` or `_ms_pause` (`on-call _ms_page max
    /// 1 after 300`, `on-call _ms_pause max 1 after 300`): ours' skip starts there too. A label opening on a pause
    /// (`r_4_4_o`) held ours at it for the whole run while only `_ms_page` counted (main-34, main-35).
    #[test]
    fn skip_after_page_holds_the_skip_from_that_long_after_the_first_page() {
        let path = std::env::temp_dir().join(format!("marie-skip-{}.jsonl", std::process::id()));
        let mut pages = Pages::new(&path, HashMap::new(), true, Some(300), None).unwrap();
        let mut skip = engine::Skip::default();
        let mut held_at = |pages: &mut Pages, frame: u64, page: bool| {
            if page {
                pages.calls.push(("_ms_pause", Key::default()));
            }
            pages
                .frame(frame, &DrawList::default(), true, |_| None)
                .unwrap();
            pages.steer(&mut skip, frame + 1);
            skip.held
        };
        assert!(!held_at(&mut pages, 10, false), "no page yet");
        assert!(
            !held_at(&mut pages, 30, true),
            "the first page call, a pause"
        );
        assert!(!held_at(&mut pages, 37, false), "267 ms after it");
        assert!(held_at(&mut pages, 38, false), "300 ms after it");
        drop(pages);
        let _ = std::fs::remove_file(path);
    }

    /// A PC plan at normal pace holds Ctrl until a page call (`until-call _ms_page <n>`), then clicks each page 1 s
    /// after its call: ours lets the skip go at `--skip-until`'s page and clicks as the plan does (main-38's pan ran
    /// with ours' skip still held where the PC's had let go).
    #[test]
    fn skip_until_lets_the_skip_go_at_that_page_and_clicks_each_page_a_second_after_its_call() {
        let path = std::env::temp_dir().join(format!("marie-until-{}.jsonl", std::process::id()));
        let until = Key::new("l".to_owned(), 2, 0);
        let mut pages =
            Pages::new(&path, HashMap::new(), true, Some(300), Some(until.clone())).unwrap();
        let mut skip = engine::Skip::default();
        let mut step = |pages: &mut Pages, frame: u64, called: Option<Key>| {
            if let Some(key) = called {
                pages.calls.push(("_ms_page", key));
            }
            pages
                .frame(frame, &DrawList::default(), true, |_| None)
                .unwrap();
            let click = pages.steer(&mut skip, frame + 1);
            (skip.held, click)
        };
        assert_eq!(
            step(&mut pages, 10, Some(Key::new("l".to_owned(), 1, 0))),
            (false, false)
        );
        assert_eq!(
            step(&mut pages, 20, None),
            (true, false),
            "held after the first page"
        );
        assert_eq!(
            step(&mut pages, 30, Some(until)),
            (false, false),
            "let go at its page"
        );
        assert_eq!(
            step(&mut pages, 58, None),
            (false, false),
            "967 ms after the call"
        );
        assert_eq!(
            step(&mut pages, 59, None),
            (false, true),
            "1 s after it: the click"
        );
        assert_eq!(
            step(&mut pages, 60, None),
            (false, false),
            "one click a page"
        );
        assert_eq!(
            step(&mut pages, 70, Some(Key::new("l".to_owned(), 3, 0))),
            (false, false)
        );
        assert_eq!(
            step(&mut pages, 99, None),
            (false, true),
            "the next page's click"
        );
        drop(pages);
        let _ = std::fs::remove_file(path);
    }

    /// Ours' larger text cuts a long page into screens the PC has not: after its one page call each further screen
    /// needs a click too (main-43: `ma_10_m_10f` stayed on 23011's second screen).
    #[test]
    fn after_the_release_each_further_screen_of_a_page_is_clicked_on_too() {
        let path = std::env::temp_dir().join(format!("marie-screens-{}.jsonl", std::process::id()));
        let until = Key::new("l".to_owned(), 2, 0);
        let mut pages =
            Pages::new(&path, HashMap::new(), true, Some(300), Some(until.clone())).unwrap();
        let mut skip = engine::Skip::default();
        pages.calls.push(("_ms_page", until));
        let clicks: Vec<u64> = (30..140)
            .filter(|&frame| {
                let types_the_second_screen = (61..80).contains(&frame);
                pages
                    .frame(
                        frame,
                        &DrawList::default(),
                        !types_the_second_screen,
                        |_| None,
                    )
                    .unwrap();
                pages.steer(&mut skip, frame + 1)
            })
            .collect();
        assert_eq!(clicks, [59, 109], "1 s after each screen shows whole");
        drop(pages);
        let _ = std::fs::remove_file(path);
    }

    /// A `--skip-until` page named by the wrong label matches no call, so ours held the skip to the run's end while the
    /// PC read at normal pace (main-41: `ma_10_m_10f`'s plan named its start label for a page of `ma_10_m_10g`).
    #[test]
    fn a_skip_until_page_the_pc_never_recorded_is_refused() {
        let path =
            std::env::temp_dir().join(format!("marie-until-key-{}.jsonl", std::process::id()));
        let records = concat!(
            "{\"ev\":\"page\",\"label\":\"b\",\"message\":2,\"segment\":0,\"t_us\":1000}\n",
            "{\"ev\":\"page\",\"label\":\"b\",\"message\":2,\"segment\":1,\"t_us\":2000}\n"
        );
        let wrong = Pages::new(
            &path,
            page_holds(records),
            true,
            Some(300),
            Some(Key::new("a".to_owned(), 2, 0)),
        );
        assert_eq!(
            wrong.err().as_deref(),
            Some("--skip-until a 2 0: the PC's page records hold no such page")
        );
        let right = Pages::new(
            &path,
            page_holds(records),
            true,
            Some(300),
            Some(Key::new("b".to_owned(), 2, 0)),
        );
        assert!(right.is_ok());
        drop(right);
        let _ = std::fs::remove_file(path);
    }

    /// The PC's script calls `_ms_page` once the page has typed out: ours' call made while it types is recorded, and
    /// starts the skip's clock, from the first frame that shows the whole page.
    #[test]
    fn a_page_called_while_it_types_is_recorded_once_it_shows_whole() {
        let path = std::env::temp_dir().join(format!("marie-typing-{}.jsonl", std::process::id()));
        let mut pages = Pages::new(&path, HashMap::new(), false, Some(300), None).unwrap();
        let mut skip = engine::Skip::default();
        pages.calls.push(("_ms_page", Key::default()));
        for frame in 30..38 {
            pages
                .frame(frame, &DrawList::default(), false, |_| None)
                .unwrap();
        }
        assert_eq!(pages.count, 0, "not while it types");
        pages
            .frame(38, &DrawList::default(), true, |_| None)
            .unwrap();
        assert_eq!(pages.count, 0, "recorded on the frame after");
        pages
            .frame(39, &DrawList::default(), true, |_| None)
            .unwrap();
        assert_eq!(pages.count, 1);
        pages.steer(&mut skip, 46);
        assert!(!skip.held, "267 ms after the whole page");
        pages.steer(&mut skip, 47);
        assert!(skip.held, "300 ms after it");
        drop(pages);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn a_page_turns_when_the_pc_turned_it_and_no_sooner_than_it_is_recorded() {
        let records = concat!(
            r#"{"t_us":1000000,"ev":"page","label":"a","message":7,"segment":0,"frame":1}"#,
            "\n",
            r#"{"t_us":1183000,"ev":"page","label":"a","message":7,"segment":1,"frame":null}"#,
            "\n",
            r#"{"t_us":9000000,"ev":"page","label":"a","message":8,"segment":0,"frame":3}"#,
        );
        let path = std::env::temp_dir().join(format!("marie-pages-{}.jsonl", std::process::id()));
        let mut pages = Pages::new(&path, page_holds(records), false, None, None).unwrap();
        let mut quiet = Quiet;
        let mut call = |pages: &mut Pages, events: &[trace::Event<'_>], frame: u64| {
            let mut sink = PageSink {
                pages: Some(pages),
                inner: &mut quiet,
            };
            for event in events {
                trace::Sink::event(&mut sink, event);
            }
            pages
                .frame(frame, &DrawList::default(), true, |_| None)
                .unwrap();
        };
        let page = trace::Event::Call {
            name: "_ms_page",
            start: None,
        };
        call(
            &mut pages,
            &[
                trace::Event::Label { name: "a" },
                trace::Event::Msg { index: 7, hash: 0 },
                page,
            ],
            30,
        );
        assert_eq!(
            pages.turn_at,
            Some(engine::frame_time(30) + 183_000),
            "as long as the PC held it"
        );
        assert_eq!(pages.count, 0, "recorded on the frame after its call");
        call(&mut pages, &[], 31);
        assert_eq!(pages.count, 1);
        call(
            &mut pages,
            &[trace::Event::Msg { index: 8, hash: 0 }, page],
            40,
        );
        assert_eq!(
            pages.turn_at,
            Some(engine::frame_time(42)),
            "the PC's last page has no next to time it"
        );
        call(
            &mut pages,
            &[trace::Event::Msg { index: 9, hash: 0 }, page],
            41,
        );
        assert_eq!(
            pages.turn_at,
            Some(engine::frame_time(43)),
            "a page the PC never showed is not held"
        );
        drop(pages);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn times_keep_their_fraction_of_a_ms() {
        assert_eq!(
            parse_times("7533.333@7525@7509@7530,100,7.5,50@40"),
            Ok(vec![
                [7500, 0, 0, 0],
                [50_000, 40_000, 23_334, 33_333],
                [100_000, 83_334, 66_668, 100_000],
                [7_533_333, 7_525_000, 7_509_000, 7_530_000]
            ])
        );
        assert_eq!(
            parse_times("0..40:20"),
            Ok(vec![
                [0, 0, 0, 0],
                [20_000, 3334, 0, 0],
                [40_000, 23_334, 6668, 33_333]
            ])
        );
        assert!(parse_times("1@2@3@4@5").is_err());
        assert!(parse_times("1.2345").is_err());
        assert!(parse_times("1.-5").is_err());
    }

    #[test]
    fn each_time_returns_the_list_it_wrote() {
        let path =
            std::env::temp_dir().join(format!("marie-drawlist-{}.jsonl", std::process::id()));
        let mut recorder = Recorder::new(
            &path,
            vec![
                [40_000, 30_000, 20_000, 36_000],
                [50_000, 40_000, 30_000, 46_000],
            ],
        )
        .unwrap();
        let window = Quad {
            source: Source::Texture(TextureId(7)),
            uv: [0.0, 0.0, 1.0, 1.0],
            corners: [[0.0, 0.0], [0.0, 8.0], [8.0, 0.0], [8.0, 8.0]],
            colour: [1.0; 4],
            program: gfx::Program::Texture,
            blend: gfx::Blend::Alpha,
            pc_texels: None,
        };
        let scene = Scene {
            white: TextureId(0),
            layers: Vec::new(),
            window: Vec::new(),
            overlap: None,
            effect: None,
            aspect: format::tf::Aspect::Wide,
            staged: 0,
        };
        let asked = std::cell::RefCell::new(Vec::new());
        let revealed = std::cell::RefCell::new(Vec::new());
        let list = scene.frame(engine::frame_time(1));
        let shown = Shown {
            list: &list,
            scene_at: |time, prev, prevprev| {
                asked.borrow_mut().push([time, prev, prevprev]);
                scene.clone()
            },
            texts_at: |_: &[Mark]| Vec::new(),
            window_at: |reveal, _, _| {
                revealed.borrow_mut().push(reveal);
                vec![window]
            },
        };

        let written = recorder
            .frame(1, &shown, |_, _, _| Ok(None), |_| None)
            .unwrap();
        recorder.finish().unwrap();
        std::fs::remove_file(&path).unwrap();

        let expected = |time| {
            let mut at = scene.frame(time);
            at.passes.last_mut().unwrap().quads.push(window);
            (time, at)
        };
        assert_eq!(written, vec![expected(40_000), expected(50_000)]);
        assert_eq!(
            *asked.borrow(),
            vec![[40_000, 30_000, 20_000], [50_000, 40_000, 30_000]]
        );
        assert_eq!(*revealed.borrow(), vec![36_000, 46_000]);
    }

    /// A masked change captured on frame 3782 of `r_6_6_i` (126,066.666 ms): the times inside that frame are not its
    /// frame time, and each list still holds the capture and its mask, as the screen the time shows does.
    #[test]
    fn a_time_inside_a_capturing_frame_keeps_the_capture() {
        let path = std::env::temp_dir().join(format!(
            "marie-drawlist-capture-{}.jsonl",
            std::process::id()
        ));
        let frame_time = engine::frame_time(3782);
        let mask = scene::Mask {
            texture: TextureId(9),
            size: [1024, 512],
            aspect: format::tf::Aspect::Wide,
        };
        let mut scene = Scene {
            white: TextureId(0),
            layers: Vec::new(),
            window: Vec::new(),
            overlap: None,
            effect: None,
            aspect: format::tf::Aspect::Wide,
            staged: 0,
        };
        scene.begin_overlap(
            frame_time,
            frame_time,
            1_000_000,
            gfx::CaptureSlot(0),
            Some(mask),
        );
        let list = scene.frame(frame_time);
        let shown = Shown {
            list: &list,
            scene_at: |_, _, _| scene.clone(),
            window_at: |_, _, _| Vec::new(),
            texts_at: |_: &[Mark]| Vec::new(),
        };
        let inside = frame_time + 1000;
        let mut recorder = Recorder::new(&path, vec![[inside, inside, inside, inside]]).unwrap();

        let written = recorder
            .frame(3782, &shown, |_, _, _| Ok(None), |_| None)
            .unwrap();
        recorder.finish().unwrap();
        std::fs::remove_file(&path).unwrap();

        let [(_, at)] = written.as_slice() else {
            panic!("one list: {written:?}");
        };
        let captures: Vec<_> = at
            .passes
            .iter()
            .filter(|pass| pass.target == Target::Capture(gfx::CaptureSlot(0)))
            .collect();
        let [capture] = captures.as_slice() else {
            panic!("one capture pass: {:?}", at.passes);
        };
        assert!(
            capture
                .quads
                .iter()
                .any(|quad| quad.source == Source::Texture(mask.texture))
        );
        assert_eq!(
            at.passes.last().map(|pass| pass.target),
            Some(Target::Display)
        );
    }
}
